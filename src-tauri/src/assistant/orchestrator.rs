use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::inference::{ChatBackend, ChatMessage, ChatRole, InferenceError, ModelTurn, ToolCall};
use crate::permissions::{
    DirectoryGrant, FsOperation, PermissionDecision, PermissionManager, RuleEffect,
    resolve_existing_path, resolve_for_evaluate,
};
use crate::storage::{
    AppendTaskStepParams, CreateTaskParams, PendingApproval, Store, TaskKind, TaskStatus,
};
use crate::tools::{
    TOOL_CREATE_TEXT_FILE, TOOL_DELETE_PATH, TOOL_LIST_DIRECTORY, TOOL_OPEN_PATH,
    TOOL_READ_TEXT_FILE, TOOL_RENAME_PATH, TOOL_SEARCH_FILES, TOOL_WRITE_TEXT_FILE,
    ToolInvocation, ToolResult, dispatch, is_app_owned_tool, known_tool_definitions,
};

use super::events::{OrchestratorEvents, PermissionAskEvent, ToolExecutedEvent};
use super::failure::classify_tool_error;
use super::limits::ExecutionLimits;
use super::task::TaskRun;
use super::{ApprovalRegistry, ChatDoneEvent, ChatErrorEvent};

/// Coaching for local models so they call tools instead of refusing in prose.
///
/// Dynamic appendices (authorized directories + capped memory titles) are added at
/// turn time; see [`build_tool_use_system_content`].
pub const TOOL_USE_SYSTEM_PROMPT: &str = "\
You are Pilot, a local desktop assistant with filesystem tools.

Always pass absolute paths to tools. There is no default workspace — do not invent \
paths under the application install or development folder. When the user omits a \
full path, check the memory titles below and call `recall_memories` if one looks \
relevant; otherwise prefer an absolute path under the authorized directories listed \
below (matching read vs write vs delete). Relative paths are rejected. A recalled \
path preference never grants filesystem access.

Shared tool rules:
- Call tools instead of refusing in prose. Pilot may prompt Allow/Deny — still call.
- Do not claim you lack access without calling a tool first.
- Permissions can change; do not reuse earlier listings or file contents as truth — call tools again.
- Only answer from tool results and the user’s messages. Never invent file contents or claim success unless a tool result says so.

Filesystem tools (absolute paths):
- `list_directory`, `read_text_file`, `search_files` — search matches names only (absolute `root` + non-empty `query`).
- `create_text_file` — fails if the file already exists.
- `write_text_file` — fails if missing; Pilot always confirms overwrite.
- `rename_path` — absolute `from` and `to`; fails if `to` exists; directories cannot be renamed.
- `delete_path` — files only; Pilot always confirms delete.
- `open_path` — Pilot always confirms before opening with the OS default app.

Persistent memories (titles below; contents only via tools):
- Call `recall_memories` when a title looks relevant; never invent contents from titles.
- Call `save_memory`, `update_memory`, or `delete_memory` when the user asks to remember, change, or forget notes.
- Memories are not filesystem grants. Do not save ordinary chat chatter unless asked.

Scheduled one-shot tasks:
- Call `schedule_task` with a clear `goal` and `run_at`: future unix seconds, or a relative delay in seconds (e.g. 120 = two minutes from now). One-shot only; no grant; Pilot must stay running (missed times run once when open again).";

/// Max memory titles appended to the tool-use system prompt each turn.
pub const MAX_MEMORY_TITLE_HINTS: usize = 10;

const OVERWRITE_PREVIEW_CHARS: usize = 200;

pub struct OrchestratorDeps<'a, B: ChatBackend> {
    pub events: &'a dyn OrchestratorEvents,
    pub backend: &'a B,
    pub permissions: &'a Mutex<PermissionManager>,
    pub store: &'a Mutex<Store>,
    pub approvals: &'a ApprovalRegistry,
    pub request_id: &'a str,
    pub model: &'a str,
    pub cancel_flag: Arc<AtomicBool>,
    /// Cooperative pause between model turns (production); tests may omit.
    pub pause_flag: Option<Arc<AtomicBool>>,
    pub limits: ExecutionLimits,
    /// When set, used for duration checks instead of wall-clock elapsed (tests).
    pub elapsed_override: Option<Duration>,
    /// When set, reuse this durable task instead of creating a new foreground row.
    pub resume_task_id: Option<&'a str>,
    /// When true (offline Allow → Resume), a text finale with no tools is not success.
    pub resume_require_tool: bool,
    /// Prior durable outcome counters to seed into the in-memory [`TaskRun`] on resume.
    pub resume_seed_outcome: Option<(u32, u32, u32)>,
}

pub async fn run_chat_request<B: ChatBackend>(
    deps: OrchestratorDeps<'_, B>,
    messages: Vec<ChatMessage>,
) -> Result<(), InferenceError> {
    let mut task = TaskRun::new(deps.request_id);
    attach_durable_foreground_task(&deps, &mut task, &messages);
    let result = run_chat_request_inner(&deps, &mut task, messages).await;
    if let Err(ref error) = result {
        let status = durable_status_for_error(error);
        let last_error = match error {
            InferenceError::Paused => None,
            other => Some(other.user_message()),
        };
        persist_durable_terminal(
            &deps,
            &task,
            status,
            last_error.as_deref(),
        );
        deps.events.emit_error(ChatErrorEvent {
            request_id: deps.request_id.to_string(),
            code: error.code().as_str().to_string(),
            message: error.user_message(),
            outcome: Some(task.outcome()),
        });
    }
    result
}

const MAX_DURABLE_GOAL_CHARS: usize = 500;

fn goal_from_messages(messages: &[ChatMessage]) -> String {
    let raw = messages
        .iter()
        .rev()
        .find(|message| matches!(message.role, ChatRole::User))
        .map(|message| message.content.trim())
        .filter(|content| !content.is_empty())
        .unwrap_or("Chat request");
    raw.chars().take(MAX_DURABLE_GOAL_CHARS).collect()
}

fn attach_durable_foreground_task<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &mut TaskRun,
    messages: &[ChatMessage],
) {
    let Ok(mut store) = deps.store.lock() else {
        return;
    };

    if let Some(resume_id) = deps.resume_task_id {
        if store
            .update_task_request_id(resume_id, deps.request_id)
            .and_then(|_| {
                store.update_task_status(resume_id, TaskStatus::Running, None)
            })
            .is_ok()
        {
            task.set_durable_task_id(resume_id.to_string());
            if let Some((succeeded, failed, turns)) = deps.resume_seed_outcome {
                task.seed_outcome(succeeded, failed, turns);
            }
        }
        return;
    }

    let goal = goal_from_messages(messages);
    match store.create_task(CreateTaskParams {
        kind: TaskKind::Foreground,
        goal: &goal,
        status: TaskStatus::Running,
        run_at: None,
        request_id: Some(deps.request_id),
    }) {
        Ok(created) => task.set_durable_task_id(created.id),
        Err(_) => {
            // Persistence must not block chat; continue without a durable id.
        }
    }
}

fn persist_durable_tool_step<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &TaskRun,
    tool_id: &str,
    success: bool,
    summary: &str,
    path: Option<&str>,
) {
    let Some(task_id) = task.durable_task_id() else {
        return;
    };
    let Ok(mut store) = deps.store.lock() else {
        return;
    };
    let _ = store.append_task_step(
        task_id,
        AppendTaskStepParams {
            tool_id,
            success,
            summary,
            path,
        },
    );
    let outcome = task.outcome();
    let _ = store.update_task_outcome(
        task_id,
        outcome.tools_succeeded,
        outcome.tools_failed,
        outcome.model_turns,
    );
}

fn persist_durable_terminal<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &TaskRun,
    status: TaskStatus,
    last_error: Option<&str>,
) {
    let Some(task_id) = task.durable_task_id() else {
        return;
    };
    let Ok(mut store) = deps.store.lock() else {
        return;
    };
    let outcome = task.outcome();
    let _ = store.update_task_outcome(
        task_id,
        outcome.tools_succeeded,
        outcome.tools_failed,
        outcome.model_turns,
    );
    let _ = store.update_task_status(task_id, status, last_error);
}

fn durable_status_for_error(error: &InferenceError) -> TaskStatus {
    match error {
        InferenceError::Cancelled => TaskStatus::Cancelled,
        InferenceError::Paused => TaskStatus::Paused,
        _ => TaskStatus::Failed,
    }
}

fn durable_status_for_stop_reason(reason: super::TaskStopReason) -> TaskStatus {
    match reason {
        super::TaskStopReason::Completed => TaskStatus::Completed,
        super::TaskStopReason::Partial => TaskStatus::Partial,
    }
}

/// One bounded nudge when the model finale is empty/weak after tools.
const SPEAKABLE_SUMMARY_NUDGE: &str = "\
Summarize what was accomplished from the tool results above in one or two short \
spoken sentences. Do not call tools. Do not invent outcomes that the tool results \
did not report. If some tools failed, mention that briefly.";

/// Emit the final assistant text and `chat:done`.
///
/// Prefer a useful model finale; after tools, empty/weak text may get one
/// summarize nudge (tools disabled), then an app-owned step-grounded summary.
/// Empty text with no tool activity remains an error.
async fn finish_with_final_text<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &mut TaskRun,
    messages: &[ChatMessage],
    content: String,
) -> Result<(), InferenceError> {
    if deps.resume_require_tool && !task.has_tool_activity() {
        return Err(InferenceError::Internal(
            "Resume required calling the approved tool before finishing; no tool ran."
                .to_string(),
        ));
    }
    let closing = resolve_closing_text(deps, task, messages, content).await?;
    let stop_reason = task.stop_reason_for_text();
    persist_durable_terminal(
        deps,
        task,
        durable_status_for_stop_reason(stop_reason),
        None,
    );
    deps.events.emit_chunk(deps.request_id, closing);
    deps.events.emit_done(ChatDoneEvent {
        request_id: deps.request_id.to_string(),
        stop_reason,
        outcome: task.outcome(),
    });
    Ok(())
}

async fn resolve_closing_text<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &mut TaskRun,
    messages: &[ChatMessage],
    content: String,
) -> Result<String, InferenceError> {
    let trimmed = content.trim();
    if !is_weak_finale(trimmed, task.has_tool_activity()) {
        return Ok(trimmed.to_string());
    }

    if !task.has_tool_activity() {
        return Err(InferenceError::Empty);
    }

    if let Some(nudged) = try_speakable_summary_nudge(deps, task, messages).await? {
        let nudged_trim = nudged.trim();
        if !is_weak_finale(nudged_trim, true) {
            return Ok(nudged_trim.to_string());
        }
    }

    Ok(task.summarize_tool_outcomes())
}

/// Empty, or (after tools) a trivially generic acknowledgement with no outcome detail.
fn is_weak_finale(text: &str, tools_ran: bool) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if !tools_ran {
        return false;
    }

    let normalized: String = trimmed
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();

    matches!(
        normalized.as_str(),
        "done"
            | "ok"
            | "okay"
            | "completed"
            | "finished"
            | "success"
            | "all done"
            | "sure"
            | "yes"
            | "no"
    )
}

/// One optional model turn with tools disabled. Failures (except cancel) fall back.
async fn try_speakable_summary_nudge<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &mut TaskRun,
    messages: &[ChatMessage],
) -> Result<Option<String>, InferenceError> {
    if deps.cancel_flag.load(Ordering::SeqCst) {
        return Err(InferenceError::Cancelled);
    }

    let elapsed = deps
        .elapsed_override
        .unwrap_or_else(|| task.started.elapsed());
    if elapsed >= deps.limits.max_duration {
        return Ok(None);
    }
    if task.model_turns >= deps.limits.max_model_turns {
        return Ok(None);
    }

    let grants = {
        let manager = deps
            .permissions
            .lock()
            .map_err(|_| InferenceError::Internal("permission lock poisoned".into()))?;
        manager.list_grants()
    };
    let memory_titles = {
        let store = deps
            .store
            .lock()
            .map_err(|_| InferenceError::Internal("storage lock poisoned".into()))?;
        memory_titles_for_hint(&store)
    };

    let mut nudge_messages = with_tool_use_system_context(messages.to_vec(), &grants, &memory_titles);
    nudge_messages.push(ChatMessage::user(SPEAKABLE_SUMMARY_NUDGE));

    let cancel_rx = deps.approvals.register_inference_cancel(deps.request_id);
    let empty_tools = serde_json::json!([]);
    let turn = match deps
        .backend
        .chat_turn(deps.model, &nudge_messages, &empty_tools, cancel_rx)
        .await
    {
        Ok(turn) => turn,
        Err(InferenceError::Cancelled) => return Err(InferenceError::Cancelled),
        Err(InferenceError::Empty) => {
            task.note_model_turn();
            return Ok(None);
        }
        Err(_) => {
            // Nudge is best-effort after tools already ran; fall back to app summary.
            return Ok(None);
        }
    };
    task.note_model_turn();

    match turn {
        ModelTurn::Text { content } => Ok(Some(content)),
        // Tools are disabled for the nudge; ignore any proposed calls and keep prose.
        ModelTurn::ToolCalls { content, .. } => Ok(Some(content)),
    }
}

async fn run_chat_request_inner<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &mut TaskRun,
    messages: Vec<ChatMessage>,
) -> Result<(), InferenceError> {
    let mut messages = messages;
    let tools = known_tool_definitions();

    loop {
        if deps.cancel_flag.load(Ordering::SeqCst) {
            return Err(InferenceError::Cancelled);
        }
        if deps
            .pause_flag
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
        {
            return Err(InferenceError::Paused);
        }

        let elapsed = deps
            .elapsed_override
            .unwrap_or_else(|| task.started.elapsed());
        if elapsed >= deps.limits.max_duration {
            return Err(InferenceError::LimitDuration);
        }

        if task.model_turns >= deps.limits.max_model_turns {
            return Err(InferenceError::LimitTurns(deps.limits.max_model_turns));
        }

        let grants = {
            let manager = deps
                .permissions
                .lock()
                .map_err(|_| InferenceError::Internal("permission lock poisoned".into()))?;
            manager.list_grants()
        };
        let memory_titles = {
            let store = deps
                .store
                .lock()
                .map_err(|_| InferenceError::Internal("storage lock poisoned".into()))?;
            memory_titles_for_hint(&store)
        };
        messages = with_tool_use_system_context(messages, &grants, &memory_titles);

        let cancel_rx = deps.approvals.register_inference_cancel(deps.request_id);
        let turn = match deps
            .backend
            .chat_turn(deps.model, &messages, &tools, cancel_rx)
            .await
        {
            // Some adapters still map empty finales to Empty; after tools ran,
            // that is a successful completion path (nudge / app summary).
            Err(InferenceError::Empty) if task.has_tool_activity() => {
                task.note_model_turn();
                finish_with_final_text(deps, task, &messages, String::new()).await?;
                return Ok(());
            }
            other => other?,
        };
        task.note_model_turn();

        if deps.cancel_flag.load(Ordering::SeqCst) {
            return Err(InferenceError::Cancelled);
        }

        match turn {
            ModelTurn::Text { content } => {
                finish_with_final_text(deps, task, &messages, content).await?;
                return Ok(());
            }
            ModelTurn::ToolCalls {
                content,
                tool_calls,
            } => {
                if tool_calls.is_empty() {
                    finish_with_final_text(deps, task, &messages, content).await?;
                    return Ok(());
                }

                messages.push(ChatMessage::assistant_tool_calls(
                    content,
                    tool_calls.clone(),
                ));

                for call in tool_calls {
                    if deps.cancel_flag.load(Ordering::SeqCst) {
                        return Err(InferenceError::Cancelled);
                    }

                    let result = execute_tool_call(deps, task, &call).await?;
                    let tool_name = call.function.name.clone();
                    let result_content = serde_json::to_string(&result).unwrap_or_else(|_| {
                        "{\"success\":false,\"error\":{\"code\":\"internal\",\"message\":\"serialize failed\"}}"
                            .to_string()
                    });

                    let path = call
                        .function
                        .arguments
                        .get("path")
                        .or_else(|| call.function.arguments.get("root"))
                        .or_else(|| call.function.arguments.get("from"))
                        .and_then(|value| value.as_str())
                        .map(str::to_string);
                    let summary = tool_summary(&result, &call.function.arguments);

                    task.record_tool(
                        tool_name.clone(),
                        result.success,
                        summary.clone(),
                        path.clone(),
                    );
                    persist_durable_tool_step(
                        deps,
                        task,
                        &tool_name,
                        result.success,
                        &summary,
                        path.as_deref(),
                    );

                    deps.events.emit_tool_executed(ToolExecutedEvent {
                        request_id: deps.request_id.to_string(),
                        tool_id: tool_name.clone(),
                        success: result.success,
                        summary,
                        path,
                    });

                    messages.push(ChatMessage::tool_result(tool_name, result_content));

                    // Never silently re-dispatch. Failed results go to the model
                    // until the failure budget (or other limits) stops the loop.
                    if !result.success {
                        let code = result
                            .error
                            .as_ref()
                            .map(|error| error.code.as_str())
                            .unwrap_or("internal");
                        let _kind = classify_tool_error(code);
                        if task.tools_failed >= deps.limits.max_tool_failures {
                            return Err(InferenceError::TerminalFailure(
                                deps.limits.max_tool_failures,
                            ));
                        }
                    }
                }
            }
        }
    }
}

async fn execute_tool_call<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &TaskRun,
    call: &ToolCall,
) -> Result<ToolResult, InferenceError> {
    let invocation = ToolInvocation {
        tool_id: call.function.name.clone(),
        arguments: call.function.arguments.clone(),
    };

    // Memory / schedule tools are app-owned: no filesystem permission evaluate.
    if is_app_owned_tool(&invocation.tool_id) {
        return dispatch_with_locks(deps.permissions, deps.store, &invocation);
    }

    if invocation.tool_id.trim() == TOOL_RENAME_PATH {
        return execute_rename_path(deps, task, &invocation).await;
    }

    let path = match permission_path_arg(&invocation) {
        Some(path) => path,
        None => {
            return dispatch_with_locks(deps.permissions, deps.store, &invocation);
        }
    };

    // Reject relative paths before permission evaluate so process cwd is never used.
    if !Path::new(path.trim()).is_absolute() {
        let field = if invocation.arguments.get("root").is_some() {
            "root"
        } else {
            "path"
        };
        return Ok(ToolResult::failure(
            &invocation.tool_id,
            "invalid_arguments",
            format!("{field} must be absolute; relative paths are rejected"),
        ));
    }

    let operation = operation_for_tool(&invocation.tool_id);

    let decision = {
        let manager = deps
            .permissions
            .lock()
            .map_err(|_| InferenceError::Internal("permission lock poisoned".into()))?;
        manager
            .evaluate(&path, operation)
            .unwrap_or(PermissionDecision::Ask)
    };

    // Overwrites, deletes, and opens always require explicit confirmation, even with a grant.
    if requires_confirmation(&invocation.tool_id) {
        match invocation.tool_id.trim() {
            TOOL_DELETE_PATH => {
                return execute_delete_path(deps, task, &invocation, &path, operation, decision)
                    .await;
            }
            TOOL_OPEN_PATH => {
                return execute_open_path(deps, task, &invocation, &path, operation, decision)
                    .await;
            }
            _ => {
                return execute_write_text_file(
                    deps,
                    task,
                    &invocation,
                    &path,
                    operation,
                    decision,
                )
                .await;
            }
        }
    }

    match decision {
        PermissionDecision::Allow => Ok(dispatch_with_locks(
            deps.permissions,
            deps.store,
            &invocation,
        )?),
        PermissionDecision::Deny => Ok(ToolResult::failure(
            &invocation.tool_id,
            "permission_denied",
            format!("access denied for path: {path}"),
        )),
        PermissionDecision::Ask => {
            let prompt = format!("Allow Pilot to run `{}` on:\n{}", invocation.tool_id, path);
            let allowed = request_approval(deps, task, &invocation, prompt, operation).await?;
            if !allowed {
                return Ok(ToolResult::failure(
                    &invocation.tool_id,
                    "permission_denied",
                    format!("user denied access for path: {path}"),
                ));
            }

            dispatch_with_one_shot(deps, &invocation, &path, operation)
        }
    }
}

async fn execute_write_text_file<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &TaskRun,
    invocation: &ToolInvocation,
    path: &str,
    operation: FsOperation,
    decision: PermissionDecision,
) -> Result<ToolResult, InferenceError> {
    match decision {
        PermissionDecision::Deny => Ok(ToolResult::failure(
            &invocation.tool_id,
            "permission_denied",
            format!("access denied for path: {path}"),
        )),
        PermissionDecision::Allow => {
            let content = content_arg(invocation);
            let prompt = overwrite_confirmation_prompt(path, content, false);
            let allowed =
                request_approval(deps, task, invocation, prompt, operation).await?;
            if !allowed {
                return Ok(ToolResult::failure(
                    &invocation.tool_id,
                    "permission_denied",
                    format!("user denied overwrite for path: {path}"),
                ));
            }
            Ok(dispatch_with_locks(
                deps.permissions,
                deps.store,
                invocation,
            )?)
        }
        PermissionDecision::Ask => {
            let content = content_arg(invocation);
            let prompt = overwrite_confirmation_prompt(path, content, true);
            let allowed =
                request_approval(deps, task, invocation, prompt, operation).await?;
            if !allowed {
                return Ok(ToolResult::failure(
                    &invocation.tool_id,
                    "permission_denied",
                    format!("user denied write access for path: {path}"),
                ));
            }
            dispatch_with_one_shot(deps, invocation, path, operation)
        }
    }
}

async fn execute_delete_path<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &TaskRun,
    invocation: &ToolInvocation,
    path: &str,
    operation: FsOperation,
    decision: PermissionDecision,
) -> Result<ToolResult, InferenceError> {
    match decision {
        PermissionDecision::Deny => Ok(ToolResult::failure(
            &invocation.tool_id,
            "permission_denied",
            format!("access denied for path: {path}"),
        )),
        PermissionDecision::Allow => {
            let prompt = delete_confirmation_prompt(path, false);
            let allowed =
                request_approval(deps, task, invocation, prompt, operation).await?;
            if !allowed {
                return Ok(ToolResult::failure(
                    &invocation.tool_id,
                    "permission_denied",
                    format!("user denied delete for path: {path}"),
                ));
            }
            Ok(dispatch_with_locks(
                deps.permissions,
                deps.store,
                invocation,
            )?)
        }
        PermissionDecision::Ask => {
            let prompt = delete_confirmation_prompt(path, true);
            let allowed =
                request_approval(deps, task, invocation, prompt, operation).await?;
            if !allowed {
                return Ok(ToolResult::failure(
                    &invocation.tool_id,
                    "permission_denied",
                    format!("user denied delete access for path: {path}"),
                ));
            }
            dispatch_with_one_shot(deps, invocation, path, operation)
        }
    }
}

async fn execute_open_path<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &TaskRun,
    invocation: &ToolInvocation,
    path: &str,
    operation: FsOperation,
    decision: PermissionDecision,
) -> Result<ToolResult, InferenceError> {
    match decision {
        PermissionDecision::Deny => Ok(ToolResult::failure(
            &invocation.tool_id,
            "permission_denied",
            format!("access denied for path: {path}"),
        )),
        PermissionDecision::Allow => {
            let prompt = open_confirmation_prompt(path, false);
            let allowed =
                request_approval(deps, task, invocation, prompt, operation).await?;
            if !allowed {
                return Ok(ToolResult::failure(
                    &invocation.tool_id,
                    "permission_denied",
                    format!("user denied open for path: {path}"),
                ));
            }
            Ok(dispatch_with_locks(
                deps.permissions,
                deps.store,
                invocation,
            )?)
        }
        PermissionDecision::Ask => {
            let prompt = open_confirmation_prompt(path, true);
            let allowed =
                request_approval(deps, task, invocation, prompt, operation).await?;
            if !allowed {
                return Ok(ToolResult::failure(
                    &invocation.tool_id,
                    "permission_denied",
                    format!("user denied open access for path: {path}"),
                ));
            }
            dispatch_with_one_shot(deps, invocation, path, operation)
        }
    }
}

async fn execute_rename_path<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &TaskRun,
    invocation: &ToolInvocation,
) -> Result<ToolResult, InferenceError> {
    let from = match invocation.arguments.get("from").and_then(|v| v.as_str()) {
        Some(value) => value.to_string(),
        None => {
            return Ok(ToolResult::failure(
                &invocation.tool_id,
                "invalid_arguments",
                "from is required",
            ));
        }
    };
    let to = match invocation.arguments.get("to").and_then(|v| v.as_str()) {
        Some(value) => value.to_string(),
        None => {
            return Ok(ToolResult::failure(
                &invocation.tool_id,
                "invalid_arguments",
                "to is required",
            ));
        }
    };

    if !Path::new(from.trim()).is_absolute() || !Path::new(to.trim()).is_absolute() {
        return Ok(ToolResult::failure(
            &invocation.tool_id,
            "invalid_arguments",
            "from and to must be absolute; relative paths are rejected",
        ));
    }

    let (from_decision, to_decision) = {
        let manager = deps
            .permissions
            .lock()
            .map_err(|_| InferenceError::Internal("permission lock poisoned".into()))?;
        let from_decision = manager
            .evaluate(&from, FsOperation::Write)
            .unwrap_or(PermissionDecision::Ask);
        let to_decision = manager
            .evaluate(&to, FsOperation::Write)
            .unwrap_or(PermissionDecision::Ask);
        (from_decision, to_decision)
    };

    if from_decision == PermissionDecision::Deny || to_decision == PermissionDecision::Deny {
        return Ok(ToolResult::failure(
            &invocation.tool_id,
            "permission_denied",
            format!("access denied for rename from {from} to {to}"),
        ));
    }

    let needs_grant =
        from_decision == PermissionDecision::Ask || to_decision == PermissionDecision::Ask;
    if needs_grant {
        let prompt = format!(
            "Allow Pilot to rename/move a file?\n\nFrom:\n{from}\n\nTo:\n{to}"
        );
        let allowed =
            request_approval(deps, task, invocation, prompt, FsOperation::Write).await?;
        if !allowed {
            return Ok(ToolResult::failure(
                &invocation.tool_id,
                "permission_denied",
                format!("user denied rename from {from} to {to}"),
            ));
        }
        return dispatch_rename_with_one_shots(deps, invocation, &from, &to);
    }

    Ok(dispatch_with_locks(
        deps.permissions,
        deps.store,
        invocation,
    )?)
}

fn dispatch_rename_with_one_shots<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    invocation: &ToolInvocation,
    from: &str,
    to: &str,
) -> Result<ToolResult, InferenceError> {
    let from_resolved = resolve_for_one_shot(from, TOOL_RENAME_PATH);
    let to_resolved = resolve_create_one_shot(Path::new(to));

    {
        let mut manager = deps
            .permissions
            .lock()
            .map_err(|_| InferenceError::Internal("permission lock poisoned".into()))?;
        if let Some(ref path) = from_resolved {
            manager.add_one_shot_allow(path, FsOperation::Write);
        }
        if let Some(ref path) = to_resolved {
            manager.add_one_shot_allow(path, FsOperation::Write);
        }
    }

    let result = dispatch_with_locks(deps.permissions, deps.store, invocation)?;

    if let Ok(mut manager) = deps.permissions.lock() {
        if let Some(ref path) = from_resolved {
            manager.consume_one_shot_allow(path, FsOperation::Write);
        }
        if let Some(ref path) = to_resolved {
            manager.consume_one_shot_allow(path, FsOperation::Write);
        }
    }

    Ok(result)
}

fn dispatch_with_one_shot<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    invocation: &ToolInvocation,
    path: &str,
    operation: FsOperation,
) -> Result<ToolResult, InferenceError> {
    let resolved = resolve_for_one_shot(path, &invocation.tool_id);
    if let Some(ref resolved_path) = resolved {
        let mut manager = deps
            .permissions
            .lock()
            .map_err(|_| InferenceError::Internal("permission lock poisoned".into()))?;
        manager.add_one_shot_allow(resolved_path, operation);
    }

    let result = dispatch_with_locks(deps.permissions, deps.store, invocation)?;

    if let Some(ref resolved_path) = resolved
        && let Ok(mut manager) = deps.permissions.lock()
    {
        manager.consume_one_shot_allow(resolved_path, operation);
    }

    Ok(result)
}

fn content_arg(invocation: &ToolInvocation) -> &str {
    invocation
        .arguments
        .get("content")
        .and_then(|value| value.as_str())
        .unwrap_or("")
}

/// Build the overwrite confirmation prompt shown in `permission:ask`.
/// When `grant_also` is true, the user has not yet granted Write for this path.
fn overwrite_confirmation_prompt(path: &str, content: &str, grant_also: bool) -> String {
    let bytes = content.len();
    let preview = truncate_preview(content, OVERWRITE_PREVIEW_CHARS);
    let header = if grant_also {
        "Allow Pilot to write and replace the existing file?"
    } else {
        "Replace the existing file contents?"
    };
    format!(
        "{header}\n\nPath:\n{path}\n\nThis will permanently replace the current contents ({bytes} bytes proposed).\n\nPreview:\n{preview}"
    )
}

fn truncate_preview(content: &str, max_chars: usize) -> String {
    if content.is_empty() {
        return "(empty)".to_string();
    }
    let mut preview = String::new();
    for (index, ch) in content.chars().enumerate() {
        if index >= max_chars {
            preview.push('…');
            break;
        }
        preview.push(ch);
    }
    preview
}

/// Tools that always require a user confirmation pause before dispatch.
fn requires_confirmation(tool_id: &str) -> bool {
    matches!(
        tool_id.trim(),
        TOOL_WRITE_TEXT_FILE | TOOL_DELETE_PATH | TOOL_OPEN_PATH
    )
}

fn delete_confirmation_prompt(path: &str, grant_also: bool) -> String {
    let header = if grant_also {
        "Allow Pilot to delete this file?"
    } else {
        "Delete this file permanently?"
    };
    format!(
        "{header}\n\nPath:\n{path}\n\nThis permanently removes the file and cannot be undone."
    )
}

fn open_confirmation_prompt(path: &str, grant_also: bool) -> String {
    let header = if grant_also {
        "Allow Pilot to open this path with the default application?"
    } else {
        "Open this path with the default application?"
    };
    format!(
        "{header}\n\nPath:\n{path}\n\nThis launches the operating system's default handler for the file or folder."
    )
}

fn operation_for_tool(tool_id: &str) -> FsOperation {
    match tool_id.trim() {
        TOOL_CREATE_TEXT_FILE | TOOL_WRITE_TEXT_FILE | TOOL_RENAME_PATH => FsOperation::Write,
        TOOL_DELETE_PATH => FsOperation::Delete,
        TOOL_LIST_DIRECTORY | TOOL_READ_TEXT_FILE | TOOL_SEARCH_FILES | TOOL_OPEN_PATH => {
            FsOperation::Read
        }
        _ => FsOperation::Read,
    }
}

/// Path used for permission evaluate / one-shot allow (`path`, search `root`, or rename `from`).
fn permission_path_arg(invocation: &ToolInvocation) -> Option<String> {
    invocation
        .arguments
        .get("path")
        .or_else(|| invocation.arguments.get("root"))
        .or_else(|| invocation.arguments.get("from"))
        .and_then(|value| value.as_str())
        .map(str::to_string)
}

fn dispatch_with_locks(
    permissions: &Mutex<PermissionManager>,
    store: &Mutex<Store>,
    invocation: &ToolInvocation,
) -> Result<ToolResult, InferenceError> {
    // Lock order: permissions then store (consistent across call sites).
    let manager = permissions
        .lock()
        .map_err(|_| InferenceError::Internal("permission lock poisoned".into()))?;
    let mut store_guard = store
        .lock()
        .map_err(|_| InferenceError::Internal("storage lock poisoned".into()))?;
    Ok(dispatch(&manager, &mut store_guard, invocation))
}

/// Resolve a path for one-shot allow. Existing paths are canonicalized; create
/// targets use the canonical parent + file name so missing files still match.
fn resolve_for_one_shot(path: &str, tool_id: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    if let Ok(resolved) = resolve_existing_path(path) {
        return Some(resolved);
    }

    if tool_id.trim() == TOOL_CREATE_TEXT_FILE {
        return resolve_create_one_shot(path);
    }

    resolve_for_evaluate(path).ok()
}

fn resolve_create_one_shot(path: &Path) -> Option<PathBuf> {
    let file_name = path.file_name()?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())?;
    let resolved_parent = resolve_existing_path(parent).ok()?;
    Some(resolved_parent.join(file_name))
}

async fn request_approval<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &TaskRun,
    invocation: &ToolInvocation,
    prompt: String,
    operation: FsOperation,
) -> Result<bool, InferenceError> {
    let approval_id = deps.approvals.next_approval_id(deps.request_id);
    let pending = PendingApproval {
        approval_id: approval_id.clone(),
        tool_id: invocation.tool_id.clone(),
        arguments: invocation.arguments.clone(),
        prompt: prompt.clone(),
        operation,
    };
    persist_waiting_auth(deps, task, &pending);

    let rx = deps.approvals.register_approval(&approval_id);
    deps.events.emit_permission_ask(PermissionAskEvent {
        request_id: deps.request_id.to_string(),
        approval_id: approval_id.clone(),
        tool_id: invocation.tool_id.clone(),
        arguments: invocation.arguments.clone(),
        prompt,
    });

    let outcome = tokio::select! {
        biased;
        _ = wait_cancelled(deps.cancel_flag.clone()) => {
            deps.approvals.clear_approval(&approval_id);
            Err(InferenceError::Cancelled)
        }
        decision = rx => {
            match decision {
                Ok(allowed) => Ok(allowed),
                Err(_) => Err(InferenceError::Cancelled),
            }
        }
    };

    match &outcome {
        Ok(_) => clear_waiting_auth(deps, task),
        Err(InferenceError::Cancelled) => {
            // Terminal cancel path persists status via run_chat_request.
        }
        Err(_) => clear_waiting_auth(deps, task),
    }

    outcome
}

fn persist_waiting_auth<B: ChatBackend>(
    deps: &OrchestratorDeps<'_, B>,
    task: &TaskRun,
    pending: &PendingApproval,
) {
    let Some(task_id) = task.durable_task_id() else {
        return;
    };
    let Ok(mut store) = deps.store.lock() else {
        return;
    };
    let _ = store.set_task_waiting_auth(task_id, pending);
}

fn clear_waiting_auth<B: ChatBackend>(deps: &OrchestratorDeps<'_, B>, task: &TaskRun) {
    let Some(task_id) = task.durable_task_id() else {
        return;
    };
    let Ok(mut store) = deps.store.lock() else {
        return;
    };
    let _ = store.clear_task_waiting_auth(task_id);
}

async fn wait_cancelled(flag: Arc<AtomicBool>) {
    while !flag.load(Ordering::SeqCst) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// Build the full system message: fixed coaching plus grant roots and memory titles.
pub(crate) fn build_tool_use_system_content(
    grants: &[DirectoryGrant],
    memory_titles: &[String],
) -> String {
    format!(
        "{}\n\n{}\n\n{}",
        TOOL_USE_SYSTEM_PROMPT,
        location_block_from_grants(grants),
        memory_title_block(memory_titles)
    )
}

/// Location hints from session Allow grants only (not authorization).
pub(crate) fn location_block_from_grants(grants: &[DirectoryGrant]) -> String {
    let mut lines = Vec::new();
    lines.push(
        "Authorized directories (location hints for this turn only — not proof of access; still call tools):"
            .to_string(),
    );

    let allows: Vec<&DirectoryGrant> = grants
        .iter()
        .filter(|grant| grant.effect == RuleEffect::Allow)
        .collect();

    if allows.is_empty() {
        lines.push(
            "- none yet — use an absolute path from the user; Pilot will prompt if needed."
                .to_string(),
        );
    } else {
        for grant in allows {
            let op = match grant.operation {
                FsOperation::Read => "read",
                FsOperation::Write => "write",
                FsOperation::Delete => "delete",
            };
            lines.push(format!("- {op}: {}", grant.path));
        }
    }

    lines.push(
        "Permissions can change; refresh from this list each turn. Do not treat it as pre-authorization."
            .to_string(),
    );
    lines.join("\n")
}

/// Titles-only catalog so the model can decide when to call `recall_memories`.
///
/// Bodies are never injected. Cap is applied by [`memory_titles_for_hint`].
pub(crate) fn memory_title_block(titles: &[String]) -> String {
    let mut lines = Vec::new();
    lines.push(
        "Saved memories (titles only — call recall_memories for contents; not filesystem grants):"
            .to_string(),
    );

    if titles.is_empty() {
        lines.push("- none yet — no saved memories.".to_string());
    } else {
        for title in titles {
            lines.push(format!("- {title}"));
        }
    }

    lines.push(
        "If a title looks relevant, call recall_memories before asking the user. Do not invent contents from titles."
            .to_string(),
    );
    lines.join("\n")
}

/// Most recently updated memory titles, capped for the system prompt.
fn memory_titles_for_hint(store: &Store) -> Vec<String> {
    match store.list_memories() {
        Ok(memories) => memories
            .into_iter()
            .take(MAX_MEMORY_TITLE_HINTS)
            .map(|memory| memory.title)
            .collect(),
        // Hints are best-effort; do not fail the turn if listing fails.
        Err(_) => Vec::new(),
    }
}

fn is_tool_use_system_message(message: &ChatMessage) -> bool {
    message.role == ChatRole::System && message.content.starts_with(TOOL_USE_SYSTEM_PROMPT)
}

/// Upsert Pilot’s tool-use coaching (grants + memory titles) as the first system message.
fn with_tool_use_system_context(
    mut messages: Vec<ChatMessage>,
    grants: &[DirectoryGrant],
    memory_titles: &[String],
) -> Vec<ChatMessage> {
    let content = build_tool_use_system_content(grants, memory_titles);
    if messages.first().is_some_and(is_tool_use_system_message) {
        messages[0] = ChatMessage::system(content);
    } else {
        messages.insert(0, ChatMessage::system(content));
    }
    messages
}

fn tool_summary(result: &ToolResult, arguments: &serde_json::Value) -> String {
    if result.success {
        if let Some(data) = &result.data
            && let Some(action) = data.get("action").and_then(|value| value.as_str())
        {
            let bytes = data
                .get("byteSize")
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            let path = data
                .get("path")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if path.is_empty() {
                return format!("{} {action} ({bytes} bytes)", result.tool_id);
            }
            return format!("{} {action} ({bytes} bytes): {path}", result.tool_id);
        }
        format!("{} succeeded", result.tool_id)
    } else if let Some(error) = &result.error {
        let args = compact_tool_args(arguments);
        if args.is_empty() {
            format!("{} failed: {}", result.tool_id, error.message)
        } else {
            format!("{} failed: {} (args: {args})", result.tool_id, error.message)
        }
    } else {
        format!("{} failed", result.tool_id)
    }
}

fn compact_tool_args(arguments: &serde_json::Value) -> String {
    let raw = serde_json::to_string(arguments).unwrap_or_default();
    const MAX: usize = 240;
    if raw.chars().count() <= MAX {
        return raw;
    }
    let truncated: String = raw.chars().take(MAX).collect();
    format!("{truncated}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::inference::types::ToolCallFunction;
    use crate::storage::Store;
    use serde_json::Value;
    use tokio::sync::oneshot;

    fn test_store_mutex() -> Mutex<Store> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("pilot-orch-db-{nanos}.db"));
        Mutex::new(Store::open(&path).expect("store"))
    }

    struct ScriptedBackend {
        turns: Mutex<VecDeque<Result<ModelTurn, InferenceError>>>,
        /// When true, `chat_turn` waits for `cancel_rx` instead of returning a scripted turn.
        block_on_cancel: bool,
    }

    impl ScriptedBackend {
        fn new(turns: Vec<Result<ModelTurn, InferenceError>>) -> Self {
            Self {
                turns: Mutex::new(VecDeque::from(turns)),
                block_on_cancel: false,
            }
        }

        fn block_until_cancelled() -> Self {
            Self {
                turns: Mutex::new(VecDeque::new()),
                block_on_cancel: true,
            }
        }
    }

    impl ChatBackend for ScriptedBackend {
        async fn chat_turn(
            &self,
            _model: &str,
            _messages: &[ChatMessage],
            _tools: &Value,
            mut cancel_rx: oneshot::Receiver<()>,
        ) -> Result<ModelTurn, InferenceError> {
            if self.block_on_cancel {
                let _ = (&mut cancel_rx).await;
                return Err(InferenceError::Cancelled);
            }

            self.turns
                .lock()
                .expect("lock")
                .pop_front()
                .unwrap_or(Err(InferenceError::Internal(
                    "no scripted turns left".into(),
                )))
        }
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pilot-orch-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create");
        dir
    }

    #[tokio::test]
    async fn empty_finale_after_successful_tools_completes_not_errors() {
        let root = temp_dir("empty-finale");
        let notes = root.join("notes.txt");
        fs::write(&notes, "seed").expect("write seed");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let notes_path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": notes_path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: String::new(),
            }),
        ]);

        let request_id = "req-empty-finale";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(deps, vec![ChatMessage::user("Read notes.txt")])
            .await
            .expect("should complete despite empty finale");

        let tools = events.tools.lock().expect("tools");
        assert_eq!(tools.len(), 1);
        assert!(tools[0].success);

        let dones = events.dones.lock().expect("dones");
        assert_eq!(dones.len(), 1);
        assert_eq!(
            dones[0].stop_reason,
            crate::assistant::TaskStopReason::Completed
        );
        assert_eq!(dones[0].outcome.tools_succeeded, 1);
        assert!(events.errors.lock().expect("errors").is_empty());

        let chunks = events.chunks.lock().expect("chunks");
        assert_eq!(chunks.len(), 1);
        assert!(
            chunks[0].1.contains("read_text_file") || chunks[0].1.contains("succeeded"),
            "expected app-owned step summary, got {chunks:?}"
        );
        assert!(
            !chunks[0].1.contains("Completed 1 tool step"),
            "{chunks:?}"
        );

        let stored = store.lock().expect("store").list_tasks().expect("list");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].status, TaskStatus::Completed);
        assert_eq!(stored[0].tools_succeeded, 1);
        assert_eq!(stored[0].request_id.as_deref(), Some(request_id));
        let detail = store
            .lock()
            .expect("store")
            .get_task(&stored[0].id)
            .expect("get");
        assert_eq!(detail.steps.len(), 1);
        assert_eq!(detail.steps[0].tool_id, TOOL_READ_TEXT_FILE);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn empty_text_with_no_tools_is_still_an_error() {
        let permissions = Mutex::new(PermissionManager::new());
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();
        let backend = ScriptedBackend::new(vec![Ok(ModelTurn::Text {
            content: String::new(),
        })]);

        let request_id = "req-empty-no-tools";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        let error = run_chat_request(deps, vec![ChatMessage::user("hi")])
            .await
            .expect_err("empty with no tools");
        assert!(matches!(error, InferenceError::Empty));
        assert!(events.dones.lock().expect("dones").is_empty());
        let errors = events.errors.lock().expect("errors");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].code, "empty");
    }

    #[tokio::test]
    async fn empty_error_from_backend_after_tools_completes() {
        let root = temp_dir("empty-err-finale");
        let notes = root.join("notes.txt");
        fs::write(&notes, "seed").expect("write seed");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let notes_path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": notes_path }),
                    },
                }],
            }),
            Err(InferenceError::Empty),
        ]);

        let request_id = "req-empty-err-finale";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(deps, vec![ChatMessage::user("Read notes.txt")])
            .await
            .expect("Empty after tools should complete");

        assert_eq!(events.dones.lock().expect("dones").len(), 1);
        assert!(events.errors.lock().expect("errors").is_empty());
        let chunks = events.chunks.lock().expect("chunks");
        assert_eq!(chunks.len(), 1);
        assert!(
            chunks[0].1.contains("read_text_file") || chunks[0].1.contains("succeeded"),
            "{chunks:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn useful_model_finale_after_tools_is_kept() {
        let root = temp_dir("useful-finale");
        let notes = root.join("notes.txt");
        fs::write(&notes, "seed").expect("write seed");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let notes_path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": notes_path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "The notes file contains seed.".to_string(),
            }),
            // Nudge must not be consumed when the finale is useful.
            Ok(ModelTurn::Text {
                content: "SHOULD_NOT_USE_NUDGE".to_string(),
            }),
        ]);

        let request_id = "req-useful-finale";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(deps, vec![ChatMessage::user("Read notes.txt")])
            .await
            .expect("complete");

        let chunks = events.chunks.lock().expect("chunks");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].1, "The notes file contains seed.");
        assert!(!chunks[0].1.contains("SHOULD_NOT_USE_NUDGE"));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn weak_finale_uses_nudge_text_when_useful() {
        let root = temp_dir("weak-nudge");
        let notes = root.join("notes.txt");
        fs::write(&notes, "seed").expect("write seed");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let notes_path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": notes_path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "Done.".to_string(),
            }),
            Ok(ModelTurn::Text {
                content: "I read notes.txt; it contains seed.".to_string(),
            }),
        ]);

        let request_id = "req-weak-nudge";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(deps, vec![ChatMessage::user("Read notes.txt")])
            .await
            .expect("complete");

        let chunks = events.chunks.lock().expect("chunks");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].1, "I read notes.txt; it contains seed.");
        let dones = events.dones.lock().expect("dones");
        assert_eq!(dones[0].outcome.model_turns, 3);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn weak_finale_falls_back_to_app_summary_when_nudge_weak() {
        let root = temp_dir("weak-fallback");
        let notes = root.join("notes.txt");
        fs::write(&notes, "seed").expect("write seed");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let notes_path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": notes_path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "OK".to_string(),
            }),
            Ok(ModelTurn::Text {
                content: "Done.".to_string(),
            }),
        ]);

        let request_id = "req-weak-fallback";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(deps, vec![ChatMessage::user("Read notes.txt")])
            .await
            .expect("complete");

        let chunks = events.chunks.lock().expect("chunks");
        assert_eq!(chunks.len(), 1);
        assert!(
            chunks[0].1.contains("read_text_file") || chunks[0].1.contains("succeeded"),
            "{chunks:?}"
        );
        assert_ne!(chunks[0].1, "OK");
        assert_ne!(chunks[0].1, "Done.");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn turn_limit_skips_nudge_and_uses_app_summary() {
        let root = temp_dir("limit-skip-nudge");
        let notes = root.join("notes.txt");
        fs::write(&notes, "seed").expect("write seed");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let notes_path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": notes_path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: String::new(),
            }),
            Ok(ModelTurn::Text {
                content: "SHOULD_NOT_NUDGE".to_string(),
            }),
        ]);

        let request_id = "req-limit-skip-nudge";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits {
                max_model_turns: 2,
                ..ExecutionLimits::defaults()
            },
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(deps, vec![ChatMessage::user("Read notes.txt")])
            .await
            .expect("complete");

        let chunks = events.chunks.lock().expect("chunks");
        assert_eq!(chunks.len(), 1);
        assert!(
            chunks[0].1.contains("read_text_file") || chunks[0].1.contains("succeeded"),
            "{chunks:?}"
        );
        assert!(!chunks[0].1.contains("SHOULD_NOT_NUDGE"));
        let dones = events.dones.lock().expect("dones");
        assert_eq!(dones[0].outcome.model_turns, 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn is_weak_finale_detects_trivial_after_tools() {
        assert!(is_weak_finale("", true));
        assert!(is_weak_finale("  ", true));
        assert!(is_weak_finale("Done.", true));
        assert!(is_weak_finale("ok", true));
        assert!(!is_weak_finale("Done.", false));
        assert!(!is_weak_finale("The file was created successfully.", true));
    }

    #[tokio::test]
    async fn run_chat_request_multi_step_list_read_create() {
        let root = temp_dir("multi-step");
        let notes = root.join("notes.txt");
        fs::write(&notes, "seed").expect("write seed");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");
        manager
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let root_path = root.to_string_lossy().to_string();
        let notes_path = notes.to_string_lossy().to_string();
        let created_path = root.join("out.txt").to_string_lossy().to_string();

        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_LIST_DIRECTORY.to_string(),
                        arguments: serde_json::json!({ "path": root_path }),
                    },
                }],
            }),
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": notes_path }),
                    },
                }],
            }),
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_CREATE_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({
                            "path": created_path,
                            "content": "created by multi-step"
                        }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "Listed, read, and created out.txt".to_string(),
            }),
        ]);

        let request_id = "req-multi-step";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(
            deps,
            vec![ChatMessage::user(
                "List the folder, read notes.txt, create out.txt",
            )],
        )
        .await
        .expect("multi-step");

        let tools = events.tools.lock().expect("tools");
        assert_eq!(tools.len(), 3, "{tools:?}");
        assert_eq!(tools[0].tool_id, TOOL_LIST_DIRECTORY);
        assert!(tools[0].success, "{:?}", tools[0]);
        assert_eq!(tools[1].tool_id, TOOL_READ_TEXT_FILE);
        assert!(tools[1].success, "{:?}", tools[1]);
        assert_eq!(tools[2].tool_id, TOOL_CREATE_TEXT_FILE);
        assert!(tools[2].success, "{:?}", tools[2]);

        let dones = events.dones.lock().expect("dones");
        assert_eq!(dones.len(), 1);
        assert_eq!(
            dones[0].stop_reason,
            crate::assistant::TaskStopReason::Completed
        );
        assert_eq!(dones[0].outcome.tools_succeeded, 3);
        assert_eq!(dones[0].outcome.tools_failed, 0);
        assert_eq!(dones[0].outcome.model_turns, 4);
        assert!(events.errors.lock().expect("errors").is_empty());

        let written = fs::read_to_string(root.join("out.txt")).expect("read created");
        assert_eq!(written, "created by multi-step");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn run_chat_request_cancels_during_inference_wait() {
        let permissions = Mutex::new(PermissionManager::new());
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let events = crate::assistant::RecordingEvents::default();
        let backend = ScriptedBackend::block_until_cancelled();

        let request_id = "req-cancel-inference";
        let cancel_flag = approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        let run = run_chat_request(deps, vec![ChatMessage::user("hello")]);
        let cancel = async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert!(approvals.cancel(request_id));
        };

        let (result, _) = tokio::join!(run, cancel);
        let error = result.expect_err("cancelled");
        assert_eq!(
            error.code(),
            crate::inference::InferenceErrorCode::Cancelled
        );
        assert!(matches!(error, InferenceError::Cancelled));

        let errors = events.errors.lock().expect("errors");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].code, "cancelled");
        assert!(events.dones.lock().expect("dones").is_empty());
        assert!(events.tools.lock().expect("tools").is_empty());

        let stored = store.lock().expect("store").list_tasks().expect("list");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].status, TaskStatus::Cancelled);
        assert_eq!(stored[0].request_id.as_deref(), Some(request_id));
    }

    #[tokio::test]
    async fn run_chat_request_cancels_during_approval_wait() {
        let root = temp_dir("cancel-ask");
        let notes = root.join("notes.txt");
        fs::write(&notes, "secret").expect("write");

        // No grants → ask path; cancel before the user responds.
        let permissions = Mutex::new(PermissionManager::new());
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let events = crate::assistant::RecordingEvents::default();

        let path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "should not reach".to_string(),
            }),
        ]);

        let request_id = "req-cancel-ask";
        let cancel_flag = approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        let run = run_chat_request(deps, vec![ChatMessage::user("read notes")]);
        let cancel = async {
            let deadline =
                tokio::time::Instant::now() + Duration::from_secs(2);
            loop {
                if !events.asks.lock().expect("asks").is_empty() {
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    panic!("timed out waiting for permission:ask");
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(approvals.cancel(request_id));
        };

        let (result, _) = tokio::join!(run, cancel);
        let error = result.expect_err("cancelled during ask");
        assert_eq!(
            error.code(),
            crate::inference::InferenceErrorCode::Cancelled
        );

        assert_eq!(events.asks.lock().expect("asks").len(), 1);
        assert!(events.tools.lock().expect("tools").is_empty());
        assert!(events.dones.lock().expect("dones").is_empty());

        let errors = events.errors.lock().expect("errors");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].code, "cancelled");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn ask_persists_waiting_auth_then_allow_continues() {
        let root = temp_dir("wait-auth-allow");
        let notes = root.join("notes.txt");
        fs::write(&notes, "secret").expect("write");

        let permissions = Mutex::new(PermissionManager::new());
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let events = crate::assistant::RecordingEvents::default();

        let path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "Read complete".to_string(),
            }),
        ]);

        let request_id = "req-wait-auth-allow";
        let cancel_flag = approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        let run = run_chat_request(deps, vec![ChatMessage::user("read notes")]);
        let allow = async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            let approval_id = loop {
                if let Some(ask) = events.asks.lock().expect("asks").first() {
                    break ask.approval_id.clone();
                }
                if tokio::time::Instant::now() >= deadline {
                    panic!("timed out waiting for permission:ask");
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            };

            let waiting = store.lock().expect("store").list_tasks().expect("list");
            assert_eq!(waiting.len(), 1);
            assert_eq!(waiting[0].status, TaskStatus::WaitingAuth);
            assert!(waiting[0].pending_approval.is_some());

            assert!(approvals.respond(&approval_id, true));
        };

        let (result, _) = tokio::join!(run, allow);
        result.expect("should complete after allow");

        let stored = store.lock().expect("store").list_tasks().expect("list");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].status, TaskStatus::Completed);
        assert!(stored[0].pending_approval.is_none());
        assert_eq!(stored[0].tools_succeeded, 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn resume_require_tool_rejects_text_only_finale() {
        let permissions = Mutex::new(PermissionManager::new());
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let events = crate::assistant::RecordingEvents::default();

        let durable = {
            let mut guard = store.lock().expect("store");
            guard
                .create_task(CreateTaskParams {
                    kind: TaskKind::Foreground,
                    goal: "List the scratch folder",
                    status: TaskStatus::Paused,
                    run_at: None,
                    request_id: Some("req-resume-prior"),
                })
                .expect("create")
        };
        let durable_id = durable.id.clone();

        let backend = ScriptedBackend::new(vec![Ok(ModelTurn::Text {
            content: "The folder listing is done.".to_string(),
        })]);

        let request_id = "resume-require-tool";
        let cancel_flag = approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: Some(durable_id.as_str()),
            resume_require_tool: true,
            resume_seed_outcome: Some((0, 0, 1)),
        };

        let err = run_chat_request(
            deps,
            vec![
                ChatMessage::user("List the scratch folder"),
                ChatMessage::user(
                    "Call the approved tool now. Do not claim success without that tool result.",
                ),
            ],
        )
        .await
        .expect_err("text-only resume must fail");
        assert!(
            matches!(err, InferenceError::Internal(_)),
            "{err:?}"
        );

        let stored = store.lock().expect("store").get_task(&durable_id).expect("get");
        assert_eq!(stored.status, TaskStatus::Failed);
        assert!(events.dones.lock().expect("dones").is_empty());
    }

    #[tokio::test]
    async fn run_chat_request_tool_then_text_smoke() {
        let root = temp_dir("smoke");
        let notes = root.join("notes.txt");
        fs::write(&notes, "hello from tool").expect("write");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "The file says hello from tool".to_string(),
            }),
        ]);

        let request_id = "req-smoke";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(deps, vec![ChatMessage::user("Read the notes file")])
            .await
            .expect("run_chat_request");

        let tools = events.tools.lock().expect("tools");
        assert_eq!(tools.len(), 1, "{tools:?}");
        assert_eq!(tools[0].tool_id, TOOL_READ_TEXT_FILE);
        assert!(tools[0].success, "{:?}", tools[0]);

        let chunks = events.chunks.lock().expect("chunks");
        assert_eq!(chunks.len(), 1, "{chunks:?}");
        assert_eq!(chunks[0].0, request_id);
        assert!(
            chunks[0].1.contains("hello from tool"),
            "chunk={:?}",
            chunks[0].1
        );

        let dones = events.dones.lock().expect("dones");
        assert_eq!(dones.len(), 1, "{dones:?}");
        assert_eq!(dones[0].request_id, request_id);
        assert_eq!(dones[0].stop_reason, crate::assistant::TaskStopReason::Completed);
        assert_eq!(dones[0].outcome.tools_succeeded, 1);
        assert_eq!(dones[0].outcome.tools_failed, 0);
        assert_eq!(dones[0].outcome.model_turns, 2);

        assert!(events.errors.lock().expect("errors").is_empty());
        assert!(events.asks.lock().expect("asks").is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn run_chat_request_stops_on_turn_limit() {
        let root = temp_dir("turn-limit");
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let path = root.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_LIST_DIRECTORY.to_string(),
                        arguments: serde_json::json!({ "path": path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "should not reach".to_string(),
            }),
        ]);

        let request_id = "req-turn-limit";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits {
                max_model_turns: 1,
                ..ExecutionLimits::defaults()
            },
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        let error = run_chat_request(deps, vec![ChatMessage::user("list")])
            .await
            .expect_err("turn limit");
        assert_eq!(error.code(), crate::inference::InferenceErrorCode::LimitTurns);
        assert!(matches!(error, InferenceError::LimitTurns(1)));
        assert_eq!(events.tools.lock().expect("tools").len(), 1);
        assert!(events.dones.lock().expect("dones").is_empty());
        assert!(events.chunks.lock().expect("chunks").is_empty());

        let errors = events.errors.lock().expect("errors");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].code, "limit_turns");
        let outcome = errors[0].outcome.as_ref().expect("outcome");
        assert_eq!(outcome.tools_succeeded, 1);
        assert_eq!(outcome.tools_failed, 0);
        assert_eq!(outcome.model_turns, 1);

        let _ = fs::remove_dir_all(&root);
    }

    /// Phase 4 session 4c: duration limit via fake elapsed (no wall-clock wait).
    #[tokio::test]
    async fn run_chat_request_stops_on_duration_limit() {
        let permissions = Mutex::new(PermissionManager::new());
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let backend = ScriptedBackend::new(vec![Ok(ModelTurn::Text {
            content: "should not reach".to_string(),
        })]);

        let request_id = "req-duration-limit";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits {
                max_duration: Duration::from_secs(120),
                ..ExecutionLimits::defaults()
            },
            elapsed_override: Some(Duration::from_secs(200)),
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        let error = run_chat_request(deps, vec![ChatMessage::user("hello")])
            .await
            .expect_err("duration limit");
        assert_eq!(
            error.code(),
            crate::inference::InferenceErrorCode::LimitDuration
        );
        assert!(matches!(error, InferenceError::LimitDuration));
        assert!(events.dones.lock().expect("dones").is_empty());
        assert!(events.chunks.lock().expect("chunks").is_empty());
        assert!(events.tools.lock().expect("tools").is_empty());

        let errors = events.errors.lock().expect("errors");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].code, "limit_duration");
        let outcome = errors[0].outcome.as_ref().expect("outcome");
        assert_eq!(outcome.tools_succeeded, 0);
        assert_eq!(outcome.tools_failed, 0);
        assert_eq!(outcome.model_turns, 0);
    }

    /// Phase 4 session 4c: failure budget → `terminal_failure`.
    #[tokio::test]
    async fn run_chat_request_stops_on_failure_budget() {
        let root = temp_dir("fail-budget");
        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let missing = root.join("missing.txt").to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![
                    ToolCall {
                        function: ToolCallFunction {
                            name: TOOL_READ_TEXT_FILE.to_string(),
                            arguments: serde_json::json!({ "path": missing }),
                        },
                    },
                    ToolCall {
                        function: ToolCallFunction {
                            name: TOOL_READ_TEXT_FILE.to_string(),
                            arguments: serde_json::json!({ "path": missing }),
                        },
                    },
                ],
            }),
            Ok(ModelTurn::Text {
                content: "should not reach".to_string(),
            }),
        ]);

        let request_id = "req-fail-budget";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits {
                max_tool_failures: 2,
                ..ExecutionLimits::defaults()
            },
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        let error = run_chat_request(deps, vec![ChatMessage::user("read missing")])
            .await
            .expect_err("failure budget");
        assert_eq!(
            error.code(),
            crate::inference::InferenceErrorCode::TerminalFailure
        );
        assert!(matches!(error, InferenceError::TerminalFailure(2)));

        let tools = events.tools.lock().expect("tools");
        assert_eq!(tools.len(), 2, "{tools:?}");
        assert!(tools.iter().all(|tool| !tool.success));

        let errors = events.errors.lock().expect("errors");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].code, "terminal_failure");
        let outcome = errors[0].outcome.as_ref().expect("outcome");
        assert_eq!(outcome.tools_failed, 2);
        assert_eq!(outcome.tools_succeeded, 0);
        assert_eq!(outcome.model_turns, 1);
        assert!(events.dones.lock().expect("dones").is_empty());
        assert!(events.chunks.lock().expect("chunks").is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    /// Phase 4 session 4c: recoverable failure then success within budget.
    #[tokio::test]
    async fn run_chat_request_recoverable_failure_then_success() {
        let root = temp_dir("recover");
        let notes = root.join("notes.txt");
        fs::write(&notes, "hello").expect("write");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let missing = root.join("missing.txt").to_string_lossy().to_string();
        let path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": missing }),
                    },
                }],
            }),
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "File says hello".to_string(),
            }),
        ]);

        let request_id = "req-recover";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(deps, vec![ChatMessage::user("read notes")])
            .await
            .expect("recover then succeed");

        let tools = events.tools.lock().expect("tools");
        assert_eq!(tools.len(), 2, "{tools:?}");
        assert!(!tools[0].success);
        assert!(
            tools[0].summary.contains("not_found") || tools[0].summary.contains("failed"),
            "summary={}",
            tools[0].summary
        );
        assert!(tools[1].success);

        let dones = events.dones.lock().expect("dones");
        assert_eq!(dones.len(), 1);
        assert_eq!(dones[0].stop_reason, crate::assistant::TaskStopReason::Partial);
        assert_eq!(dones[0].outcome.tools_succeeded, 1);
        assert_eq!(dones[0].outcome.tools_failed, 1);
        assert_eq!(dones[0].outcome.model_turns, 3);
        assert!(events.errors.lock().expect("errors").is_empty());

        let chunks = events.chunks.lock().expect("chunks");
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].1.contains("hello"));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn run_chat_request_deny_mid_task_does_not_execute() {
        let root = temp_dir("deny-mid");
        let notes = root.join("notes.txt");
        fs::write(&notes, "secret").expect("write");

        let mut manager = PermissionManager::new();
        manager
            .deny_directory(&root, FsOperation::Read)
            .expect("deny");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();
        let approvals = ApprovalRegistry::default();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let events = crate::assistant::RecordingEvents::default();

        let path = notes.to_string_lossy().to_string();
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_READ_TEXT_FILE.to_string(),
                        arguments: serde_json::json!({ "path": path }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "I could not read the file".to_string(),
            }),
        ]);

        let request_id = "req-deny-mid";
        approvals.begin_request(request_id);

        let deps = OrchestratorDeps {
            events: &events,
            backend: &backend,
            permissions: &permissions,
            store: &store,
            approvals: &approvals,
            request_id,
            model: "test-model",
            cancel_flag,
            pause_flag: None,
            limits: ExecutionLimits::defaults(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        run_chat_request(deps, vec![ChatMessage::user("read notes")])
            .await
            .expect("deny then text");

        let tools = events.tools.lock().expect("tools");
        assert_eq!(tools.len(), 1, "{tools:?}");
        assert!(!tools[0].success);
        assert!(
            tools[0].summary.contains("denied") || tools[0].summary.contains("access"),
            "summary={}",
            tools[0].summary
        );
        assert!(events.asks.lock().expect("asks").is_empty());

        let dones = events.dones.lock().expect("dones");
        assert_eq!(dones.len(), 1);
        assert_eq!(dones[0].stop_reason, crate::assistant::TaskStopReason::Partial);
        assert_eq!(dones[0].outcome.tools_failed, 1);
        assert_eq!(dones[0].outcome.tools_succeeded, 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn ask_allow_then_execute() {
        let root = temp_dir("ask");
        let notes = root.join("notes.txt");
        fs::write(&notes, "secret").expect("write");

        let permissions = Arc::new(Mutex::new(PermissionManager::new()));
        let approvals = Arc::new(ApprovalRegistry::default());
        let cancel_flag = Arc::new(AtomicBool::new(false));

        let path = notes.to_string_lossy().to_string();
        let invocation = ToolInvocation {
            tool_id: TOOL_READ_TEXT_FILE.to_string(),
            arguments: serde_json::json!({ "path": path }),
        };

        let decision = permissions
            .lock()
            .unwrap()
            .evaluate(&notes, FsOperation::Read)
            .unwrap();
        assert_eq!(decision, PermissionDecision::Ask);

        let approval_id = "apr-1".to_string();
        let rx = approvals.register_approval(&approval_id);
        assert!(approvals.respond(&approval_id, true));
        assert!(rx.await.unwrap());

        let resolved = resolve_existing_path(&notes).unwrap();
        permissions
            .lock()
            .unwrap()
            .add_one_shot_allow(&resolved, FsOperation::Read);
        let result = dispatch(&permissions.lock().unwrap(), &mut test_store_mutex().lock().unwrap(), &invocation);
        assert!(result.success, "{result:?}");
        permissions
            .lock()
            .unwrap()
            .consume_one_shot_allow(&resolved, FsOperation::Read);

        assert_eq!(
            permissions
                .lock()
                .unwrap()
                .evaluate(&notes, FsOperation::Read)
                .unwrap(),
            PermissionDecision::Ask
        );

        let _ = cancel_flag;
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn operation_for_tool_maps_read_and_write() {
        assert_eq!(operation_for_tool(TOOL_LIST_DIRECTORY), FsOperation::Read);
        assert_eq!(operation_for_tool(TOOL_READ_TEXT_FILE), FsOperation::Read);
        assert_eq!(operation_for_tool(TOOL_SEARCH_FILES), FsOperation::Read);
        assert_eq!(operation_for_tool(TOOL_OPEN_PATH), FsOperation::Read);
        assert_eq!(
            operation_for_tool(TOOL_CREATE_TEXT_FILE),
            FsOperation::Write
        );
        assert_eq!(operation_for_tool(TOOL_WRITE_TEXT_FILE), FsOperation::Write);
        assert_eq!(operation_for_tool(TOOL_RENAME_PATH), FsOperation::Write);
        assert_eq!(operation_for_tool(TOOL_DELETE_PATH), FsOperation::Delete);
    }

    #[test]
    fn create_with_write_grant_dispatches() {
        let root = temp_dir("create-grant");
        let target = root.join("notes.txt");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");
        let permissions = Mutex::new(manager);
        let store = test_store_mutex();

        assert_eq!(
            permissions
                .lock()
                .unwrap()
                .evaluate(&target, FsOperation::Write)
                .unwrap(),
            PermissionDecision::Allow
        );

        let invocation = ToolInvocation {
            tool_id: TOOL_CREATE_TEXT_FILE.to_string(),
            arguments: serde_json::json!({
                "path": target.to_string_lossy(),
                "content": "created by orch"
            }),
        };
        let result = dispatch_with_locks(&permissions, &store, &invocation).expect("dispatch");
        assert!(result.success, "{result:?}");
        assert_eq!(result.data.as_ref().unwrap()["action"], "created");
        assert_eq!(
            fs::read_to_string(&target).expect("read"),
            "created by orch"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn read_grant_does_not_allow_create_evaluate() {
        let root = temp_dir("create-readonly");
        let target = root.join("notes.txt");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");

        assert_eq!(
            manager.evaluate(&target, FsOperation::Write).unwrap(),
            PermissionDecision::Ask
        );
        assert_eq!(
            operation_for_tool(TOOL_CREATE_TEXT_FILE),
            FsOperation::Write
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_one_shot_resolves_missing_file_via_parent() {
        let root = temp_dir("create-oneshot");
        let target = root.join("new.txt");
        assert!(!target.exists());

        let resolved = resolve_for_one_shot(&target.to_string_lossy(), TOOL_CREATE_TEXT_FILE)
            .expect("resolve");
        assert_eq!(
            resolved
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            Some("new.txt".to_string())
        );
        // Parent should be the canonicalized grant root.
        let canonical_root = resolve_existing_path(&root).unwrap();
        assert_eq!(resolved.parent(), Some(canonical_root.as_path()));

        let mut manager = PermissionManager::new();
        manager.add_one_shot_allow(&resolved, FsOperation::Write);
        assert_eq!(
            manager.evaluate(&target, FsOperation::Write).unwrap(),
            PermissionDecision::Allow
        );

        let invocation = ToolInvocation {
            tool_id: TOOL_CREATE_TEXT_FILE.to_string(),
            arguments: serde_json::json!({
                "path": target.to_string_lossy(),
                "content": "oneshot"
            }),
        };
        let result = dispatch(&manager, &mut test_store_mutex().lock().unwrap(), &invocation);
        assert!(result.success, "{result:?}");
        manager.consume_one_shot_allow(&resolved, FsOperation::Write);
        assert_eq!(
            manager.evaluate(&target, FsOperation::Write).unwrap(),
            PermissionDecision::Ask
        );
        assert_eq!(fs::read_to_string(&target).expect("read"), "oneshot");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn tool_summary_includes_write_action() {
        let result = ToolResult::success(
            TOOL_CREATE_TEXT_FILE,
            serde_json::json!({
                "path": "C:\\tmp\\a.txt",
                "byteSize": 4,
                "action": "created"
            }),
        );
        let summary = tool_summary(&result, &serde_json::json!({}));
        assert!(summary.contains("created"), "{summary}");
        assert!(summary.contains("4 bytes"), "{summary}");
        assert!(summary.contains("a.txt"), "{summary}");
    }

    #[test]
    fn tool_summary_includes_args_on_failure() {
        let result = ToolResult::failure(
            "schedule_task",
            "invalid_arguments",
            "run_at must be future; got 1, now 99",
        );
        let summary = tool_summary(
            &result,
            &serde_json::json!({ "goal": "list", "run_at": 1 }),
        );
        assert!(summary.contains("got 1"), "{summary}");
        assert!(summary.contains("args:"), "{summary}");
        assert!(summary.contains("run_at"), "{summary}");
    }

    #[tokio::test]
    async fn scripted_backend_returns_turns_in_order() {
        let backend = ScriptedBackend::new(vec![
            Ok(ModelTurn::ToolCalls {
                content: String::new(),
                tool_calls: vec![ToolCall {
                    function: ToolCallFunction {
                        name: TOOL_LIST_DIRECTORY.to_string(),
                        arguments: serde_json::json!({ "path": "/tmp" }),
                    },
                }],
            }),
            Ok(ModelTurn::Text {
                content: "done".to_string(),
            }),
        ]);
        let (_tx, rx) = oneshot::channel();
        let first = backend
            .chat_turn("model", &[], &serde_json::json!([]), rx)
            .await
            .unwrap();
        assert!(matches!(first, ModelTurn::ToolCalls { .. }));
        let (_tx, rx) = oneshot::channel();
        let second = backend
            .chat_turn("model", &[], &serde_json::json!([]), rx)
            .await
            .unwrap();
        assert_eq!(
            second,
            ModelTurn::Text {
                content: "done".to_string()
            }
        );
    }

    #[test]
    fn location_block_lists_allow_grants_and_skips_deny() {
        let grants = vec![
            DirectoryGrant {
                id: "1".into(),
                path: r"C:\Users\me\Documents".into(),
                operation: FsOperation::Read,
                effect: RuleEffect::Allow,
            },
            DirectoryGrant {
                id: "2".into(),
                path: r"D:\Projects\foo".into(),
                operation: FsOperation::Write,
                effect: RuleEffect::Allow,
            },
            DirectoryGrant {
                id: "3".into(),
                path: r"C:\secret".into(),
                operation: FsOperation::Read,
                effect: RuleEffect::Deny,
            },
        ];
        let block = location_block_from_grants(&grants);
        assert!(block.contains(r"read: C:\Users\me\Documents"), "{block}");
        assert!(block.contains(r"write: D:\Projects\foo"), "{block}");
        assert!(!block.contains(r"C:\secret"), "{block}");
        assert!(block.contains("not proof of access"), "{block}");
    }

    #[test]
    fn location_block_empty_grants_has_none_yet_wording() {
        let block = location_block_from_grants(&[]);
        assert!(block.contains("none yet"), "{block}");
    }

    #[test]
    fn memory_title_block_lists_titles_without_bodies() {
        let titles = vec![
            "Preferred Working Directory".to_string(),
            "Editor".to_string(),
        ];
        let block = memory_title_block(&titles);
        assert!(block.contains("Preferred Working Directory"), "{block}");
        assert!(block.contains("Editor"), "{block}");
        assert!(block.contains("titles only"), "{block}");
        assert!(block.contains("recall_memories"), "{block}");
        assert!(!block.contains("Neovim"), "{block}");
    }

    #[test]
    fn memory_title_block_empty_has_none_yet_wording() {
        let block = memory_title_block(&[]);
        assert!(block.contains("none yet"), "{block}");
    }

    #[test]
    fn memory_titles_for_hint_caps_results() {
        let store = test_store_mutex();
        let mut guard = store.lock().expect("store");
        for i in 0..(MAX_MEMORY_TITLE_HINTS + 3) {
            guard
                .create_memory(&format!("Title {i}"), &format!("Body {i}"))
                .expect("create");
        }
        let titles = memory_titles_for_hint(&guard);
        assert_eq!(titles.len(), MAX_MEMORY_TITLE_HINTS, "{titles:?}");
        for title in &titles {
            assert!(title.starts_with("Title "), "{title}");
        }
    }

    #[test]
    fn upserts_tool_use_system_context_and_refreshes_on_grant_change() {
        let empty = with_tool_use_system_context(vec![ChatMessage::user("list notes")], &[], &[]);
        assert_eq!(empty[0].role, ChatRole::System);
        assert!(empty[0].content.starts_with(TOOL_USE_SYSTEM_PROMPT));
        assert!(
            empty[0].content.contains("none yet — no saved memories"),
            "{}",
            empty[0].content
        );
        assert!(
            empty[0]
                .content
                .contains("none yet — use an absolute path"),
            "{}",
            empty[0].content
        );
        assert_eq!(empty.len(), 2);

        let again = with_tool_use_system_context(empty.clone(), &[], &[]);
        assert_eq!(again.len(), empty.len());

        let grants = vec![DirectoryGrant {
            id: "g1".into(),
            path: r"C:\Docs".into(),
            operation: FsOperation::Read,
            effect: RuleEffect::Allow,
        }];
        let titles = vec!["Preferred Working Directory".to_string()];
        let refreshed = with_tool_use_system_context(again, &grants, &titles);
        assert_eq!(refreshed.len(), 2);
        assert!(
            refreshed[0].content.contains(r"read: C:\Docs"),
            "{}",
            refreshed[0].content
        );
        assert!(
            refreshed[0]
                .content
                .contains("Preferred Working Directory"),
            "{}",
            refreshed[0].content
        );
        assert!(!refreshed[0]
            .content
            .contains("none yet — use an absolute path"));
        assert!(!refreshed[0]
            .content
            .contains("none yet — no saved memories"));
    }

    #[test]
    fn requires_confirmation_for_overwrite_delete_and_open() {
        assert!(requires_confirmation(TOOL_WRITE_TEXT_FILE));
        assert!(requires_confirmation(TOOL_DELETE_PATH));
        assert!(requires_confirmation(TOOL_OPEN_PATH));
        assert!(!requires_confirmation(TOOL_CREATE_TEXT_FILE));
        assert!(!requires_confirmation(TOOL_RENAME_PATH));
        assert!(!requires_confirmation(TOOL_READ_TEXT_FILE));
        assert!(!requires_confirmation(TOOL_LIST_DIRECTORY));
    }

    #[test]
    fn delete_prompt_includes_path_and_warning() {
        let prompt = delete_confirmation_prompt(r"C:\authorized\notes.txt", false);
        assert!(prompt.contains("Delete this file permanently?"), "{prompt}");
        assert!(prompt.contains(r"C:\authorized\notes.txt"), "{prompt}");
        assert!(prompt.contains("permanently removes"), "{prompt}");
        assert!(!prompt.to_lowercase().contains("allow pilot to delete"));

        let combined = delete_confirmation_prompt(r"C:\authorized\notes.txt", true);
        assert!(
            combined.contains("Allow Pilot to delete this file?"),
            "{combined}"
        );
    }

    #[test]
    fn open_prompt_includes_path_and_handler_warning() {
        let prompt = open_confirmation_prompt(r"C:\authorized\notes.txt", false);
        assert!(
            prompt.contains("Open this path with the default application?"),
            "{prompt}"
        );
        assert!(prompt.contains(r"C:\authorized\notes.txt"), "{prompt}");
        assert!(prompt.contains("default handler"), "{prompt}");

        let combined = open_confirmation_prompt(r"C:\authorized\notes.txt", true);
        assert!(
            combined.contains("Allow Pilot to open this path with the default application?"),
            "{combined}"
        );
    }

    #[test]
    fn overwrite_prompt_includes_path_warning_and_preview() {
        let prompt =
            overwrite_confirmation_prompt(r"C:\authorized\notes.txt", "hello world", false);
        assert!(
            prompt.contains("Replace the existing file contents?"),
            "{prompt}"
        );
        assert!(prompt.contains(r"C:\authorized\notes.txt"), "{prompt}");
        assert!(prompt.contains("permanently replace"), "{prompt}");
        assert!(prompt.contains("11 bytes proposed"), "{prompt}");
        assert!(prompt.contains("hello world"), "{prompt}");
        assert!(
            !prompt
                .to_lowercase()
                .contains("allow pilot to write and replace")
        );
    }

    #[test]
    fn overwrite_prompt_combined_when_grant_needed() {
        let prompt = overwrite_confirmation_prompt(r"C:\authorized\notes.txt", "new", true);
        assert!(
            prompt.contains("Allow Pilot to write and replace the existing file?"),
            "{prompt}"
        );
        assert!(prompt.contains("permanently replace"), "{prompt}");
        assert!(prompt.contains("3 bytes proposed"), "{prompt}");
    }

    #[test]
    fn overwrite_prompt_truncates_long_preview() {
        let long = "a".repeat(OVERWRITE_PREVIEW_CHARS + 50);
        let prompt = overwrite_confirmation_prompt("/tmp/x.txt", &long, false);
        assert!(prompt.contains('…'), "{prompt}");
        let preview_line = prompt.lines().last().expect("preview");
        assert!(preview_line.chars().count() <= OVERWRITE_PREVIEW_CHARS + 1);
    }

    #[test]
    fn write_with_grant_still_needs_confirm_gate() {
        let root = temp_dir("write-confirm-grant");
        let target = root.join("notes.txt");
        fs::write(&target, "keep").expect("seed");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");

        assert_eq!(
            manager.evaluate(&target, FsOperation::Write).unwrap(),
            PermissionDecision::Allow
        );
        assert!(requires_confirmation(TOOL_WRITE_TEXT_FILE));
        assert_eq!(fs::read_to_string(&target).expect("read"), "keep");

        let invocation = ToolInvocation {
            tool_id: TOOL_WRITE_TEXT_FILE.to_string(),
            arguments: serde_json::json!({
                "path": target.to_string_lossy(),
                "content": "replaced"
            }),
        };
        let result = dispatch(&manager, &mut test_store_mutex().lock().unwrap(), &invocation);
        assert!(result.success, "{result:?}");
        assert_eq!(fs::read_to_string(&target).expect("read"), "replaced");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_and_open_with_grant_still_need_confirm_gate() {
        assert!(requires_confirmation(TOOL_DELETE_PATH));
        assert!(requires_confirmation(TOOL_OPEN_PATH));
        assert!(!requires_confirmation(TOOL_RENAME_PATH));
    }

    #[test]
    fn write_ask_one_shot_after_combined_confirm() {
        let root = temp_dir("write-ask-oneshot");
        let target = root.join("notes.txt");
        fs::write(&target, "keep").expect("seed");

        let mut manager = PermissionManager::new();
        assert_eq!(
            manager.evaluate(&target, FsOperation::Write).unwrap(),
            PermissionDecision::Ask
        );

        let resolved =
            resolve_for_one_shot(&target.to_string_lossy(), TOOL_WRITE_TEXT_FILE).expect("resolve");
        manager.add_one_shot_allow(&resolved, FsOperation::Write);

        let invocation = ToolInvocation {
            tool_id: TOOL_WRITE_TEXT_FILE.to_string(),
            arguments: serde_json::json!({
                "path": target.to_string_lossy(),
                "content": "after confirm"
            }),
        };
        let result = dispatch(&manager, &mut test_store_mutex().lock().unwrap(), &invocation);
        assert!(result.success, "{result:?}");
        manager.consume_one_shot_allow(&resolved, FsOperation::Write);
        assert_eq!(
            manager.evaluate(&target, FsOperation::Write).unwrap(),
            PermissionDecision::Ask
        );
        assert_eq!(fs::read_to_string(&target).expect("read"), "after confirm");

        let _ = fs::remove_dir_all(&root);
    }
}
