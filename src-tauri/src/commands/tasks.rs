use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use ts_rs::TS;

use crate::assistant::{self, AssistantState, OrchestratorDeps};
use crate::inference::ChatMessage;
use crate::permissions::{FsOperation, PermissionState, resolve_existing_path, resolve_for_evaluate};
use crate::storage::{
    AppendTaskStepParams, StorageState, StoredTask, TaskStatus,
};
use crate::tools::{TOOL_CREATE_TEXT_FILE, TOOL_RENAME_PATH};

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct GetTaskRequest {
    pub id: String,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct CancelTaskRequest {
    pub id: String,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct DeleteTaskRequest {
    pub id: String,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct PauseTaskRequest {
    pub id: String,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct ResumeTaskRequest {
    pub id: String,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct RespondTaskRequest {
    pub id: String,
    pub allowed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct DeleteTasksResult {
    pub deleted: u32,
}

const FINISHED_STATUSES: &[TaskStatus] = &[
    TaskStatus::Completed,
    TaskStatus::Partial,
    TaskStatus::Failed,
    TaskStatus::Cancelled,
    TaskStatus::Interrupted,
];

fn is_active_status(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Pending
            | TaskStatus::Running
            | TaskStatus::WaitingAuth
            | TaskStatus::Paused
    )
}

fn cancel_live_if_needed(assistant: &AssistantState, task: &StoredTask) {
    if !is_active_status(task.status) {
        return;
    }
    if let Some(request_id) = task.request_id.as_deref() {
        let _ = assistant.cancel(request_id);
    }
}

#[tauri::command]
pub fn tasks_list(storage: State<'_, StorageState>) -> Result<Vec<StoredTask>, String> {
    storage.with_store_ref(|store| store.list_tasks())
}

#[tauri::command]
pub fn tasks_get(
    storage: State<'_, StorageState>,
    request: GetTaskRequest,
) -> Result<StoredTask, String> {
    let id = request.id.trim();
    if id.is_empty() {
        return Err("id is required".to_string());
    }
    storage.with_store_ref(|store| store.get_task(id))
}

#[tauri::command]
pub fn tasks_cancel(
    storage: State<'_, StorageState>,
    assistant: State<'_, AssistantState>,
    request: CancelTaskRequest,
) -> Result<StoredTask, String> {
    let id = request.id.trim();
    if id.is_empty() {
        return Err("id is required".to_string());
    }

    let task = storage.with_store_ref(|store| store.get_task(id))?;

    if !is_active_status(task.status) {
        return Ok(task);
    }

    cancel_live_if_needed(&assistant, &task);

    storage.with_store(|store| {
        store.update_task_status(id, TaskStatus::Cancelled, Some("Cancelled by user"))
    })
}

#[tauri::command]
pub fn tasks_delete(
    storage: State<'_, StorageState>,
    assistant: State<'_, AssistantState>,
    request: DeleteTaskRequest,
) -> Result<(), String> {
    let id = request.id.trim();
    if id.is_empty() {
        return Err("id is required".to_string());
    }

    let task = storage.with_store_ref(|store| store.get_task(id))?;
    cancel_live_if_needed(&assistant, &task);
    storage.with_store(|store| store.delete_task(id))
}

#[tauri::command]
pub fn tasks_clear_finished(
    storage: State<'_, StorageState>,
) -> Result<DeleteTasksResult, String> {
    let deleted =
        storage.with_store(|store| store.delete_tasks_by_status(FINISHED_STATUSES))?;
    Ok(DeleteTasksResult { deleted })
}

#[tauri::command]
pub fn tasks_delete_all(
    storage: State<'_, StorageState>,
    assistant: State<'_, AssistantState>,
) -> Result<DeleteTasksResult, String> {
    let tasks = storage.with_store_ref(|store| store.list_tasks())?;
    for task in &tasks {
        cancel_live_if_needed(&assistant, task);
    }
    let deleted = storage.with_store(|store| store.delete_all_tasks())?;
    Ok(DeleteTasksResult { deleted })
}

#[tauri::command]
pub fn tasks_pause(
    storage: State<'_, StorageState>,
    assistant: State<'_, AssistantState>,
    request: PauseTaskRequest,
) -> Result<StoredTask, String> {
    let id = request.id.trim();
    if id.is_empty() {
        return Err("id is required".to_string());
    }

    let task = storage.with_store_ref(|store| store.get_task(id))?;
    if task.status != TaskStatus::Running {
        return Err("only running tasks can be paused".to_string());
    }

    if let Some(request_id) = task.request_id.as_deref() {
        if !assistant.pause(request_id) {
            // No live loop — mark paused directly.
            return storage.with_store(|store| {
                store.update_task_status(id, TaskStatus::Paused, None)
            });
        }
    } else {
        return storage.with_store(|store| {
            store.update_task_status(id, TaskStatus::Paused, None)
        });
    }

    // Live loop will persist Paused when it stops between turns.
    storage.with_store_ref(|store| store.get_task(id))
}

#[tauri::command]
pub fn tasks_respond(
    storage: State<'_, StorageState>,
    assistant: State<'_, AssistantState>,
    permissions: State<'_, PermissionState>,
    request: RespondTaskRequest,
) -> Result<StoredTask, String> {
    let id = request.id.trim();
    if id.is_empty() {
        return Err("id is required".to_string());
    }

    let task = storage.with_store_ref(|store| store.get_task(id))?;
    if task.status != TaskStatus::WaitingAuth {
        return Err("task is not waiting for approval".to_string());
    }
    let pending = task
        .pending_approval
        .clone()
        .ok_or_else(|| "task has no pending approval".to_string())?;

    // Live ask: wake the orchestrator waiter (never auto-allow).
    if assistant.has_pending_approval(&pending.approval_id) {
        if !assistant.respond_to_approval(&pending.approval_id, request.allowed) {
            return Err("failed to deliver approval response".to_string());
        }
        return storage.with_store_ref(|store| store.get_task(id));
    }

    // Offline / post-restart: apply decision without a live waiter.
    if request.allowed {
        apply_offline_allow(&permissions, &pending)?;
        // Keep pending_approval so Resume can inject the approved tool/args.
        storage.with_store(|store| {
            store.set_task_paused_keeping_approval(
                id,
                Some("Approved after restart. Resume to continue."),
            )
        })
    } else {
        let denied_path = path_owned_from_pending(&pending.arguments);
        storage.with_store(|store| {
            let _ = store.append_task_step(
                id,
                AppendTaskStepParams {
                    tool_id: &pending.tool_id,
                    success: false,
                    summary: "permission_denied: user denied after restart",
                    path: denied_path.as_deref(),
                },
            );
            let prior_ok = task.tools_succeeded;
            let failed = task.tools_failed.saturating_add(1);
            let _ = store.update_task_outcome(id, prior_ok, failed, task.model_turns);
            store.update_task_status(id, TaskStatus::Failed, Some("User denied approval"))
        })
    }
}

#[tauri::command]
pub fn tasks_resume(
    app: AppHandle,
    storage: State<'_, StorageState>,
    assistant: State<'_, AssistantState>,
    request: ResumeTaskRequest,
) -> Result<StoredTask, String> {
    let id = request.id.trim().to_string();
    if id.is_empty() {
        return Err("id is required".to_string());
    }

    let task = storage.with_store_ref(|store| store.get_task(&id))?;
    if task.status != TaskStatus::Paused {
        return Err("only paused tasks can be resumed".to_string());
    }

    let request_id = format!("resume-{}", uuid_like());
    let cancel_flag = assistant.begin_request(&request_id);
    let pause_flag = assistant.pause_flag(&request_id);
    let model = assistant.default_model();
    // Offline-approved continuation: pending_approval is kept on paused until Resume.
    let resume_require_tool = task.pending_approval.is_some();
    let messages = resume_messages(&task);
    let task_id_for_spawn = id.clone();
    let prior_succeeded = task.tools_succeeded;
    let prior_failed = task.tools_failed;
    let prior_turns = task.model_turns;

    storage.with_store(|store| {
        store.update_task_request_id(&id, &request_id)?;
        if resume_require_tool {
            // Clears pending_approval and sets running (approved tool already granted).
            store.clear_task_waiting_auth(&id)
        } else {
            store.update_task_status(&id, TaskStatus::Running, None)
        }
    })?;

    let client = assistant.client().clone();
    tauri::async_runtime::spawn(async move {
        let Some(assistant_state) = app.try_state::<AssistantState>() else {
            return;
        };
        let Some(permission_state) = app.try_state::<PermissionState>() else {
            return;
        };
        let Some(storage_state) = app.try_state::<StorageState>() else {
            return;
        };

        let deps = OrchestratorDeps {
            events: &app,
            backend: &client,
            permissions: &permission_state.manager,
            store: &storage_state.store,
            approvals: &assistant_state.approvals,
            request_id: &request_id,
            model: &model,
            cancel_flag,
            pause_flag,
            limits: assistant::ExecutionLimits::from_env(),
            elapsed_override: None,
            resume_task_id: Some(&task_id_for_spawn),
            resume_require_tool,
            resume_seed_outcome: Some((prior_succeeded, prior_failed, prior_turns)),
        };

        let _ = assistant::run_chat_request(deps, messages).await;
        assistant_state.clear_request(&request_id);
    });

    storage.with_store_ref(|store| store.get_task(&id))
}

fn resume_messages(task: &StoredTask) -> Vec<ChatMessage> {
    let mut lines = Vec::new();
    lines.push("Previous verified tool steps (do not repeat successes):".to_string());
    if task.steps.is_empty() {
        lines.push("- none recorded".to_string());
    } else {
        for step in &task.steps {
            let mark = if step.success { "ok" } else { "failed" };
            match &step.path {
                Some(path) => {
                    lines.push(format!("- [{mark}] {}: {} ({path})", step.tool_id, step.summary))
                }
                None => lines.push(format!("- [{mark}] {}: {}", step.tool_id, step.summary)),
            }
        }
    }
    if let Some(pending) = &task.pending_approval {
        let args = serde_json::to_string(&pending.arguments).unwrap_or_else(|_| "{}".to_string());
        lines.push(format!(
            "User already approved this tool call (one-shot grant applied). You MUST call it now before any other action or finale:\n- tool: {}\n- arguments: {args}",
            pending.tool_id
        ));
    }
    let context = lines.join("\n");
    let continue_prompt = if task.pending_approval.is_some() {
        "Continue this task. Call the approved tool now with the exact arguments above. Do not claim success without that tool result. Do not repeat earlier successful tool steps."
    } else {
        "Continue this task. Do not repeat successful tool steps. Proceed with what remains."
    };
    vec![
        ChatMessage::user(task.goal.clone()),
        ChatMessage {
            role: crate::inference::ChatRole::Assistant,
            content: context,
            tool_name: None,
            tool_calls: None,
        },
        ChatMessage::user(continue_prompt.to_string()),
    ]
}

fn apply_offline_allow(
    permissions: &PermissionState,
    pending: &crate::storage::PendingApproval,
) -> Result<(), String> {
    let path = path_from_pending_args(&pending.arguments)
        .ok_or_else(|| "pending approval has no path".to_string())?;
    let resolved = resolve_one_shot_path(&path, &pending.tool_id)
        .ok_or_else(|| format!("could not resolve path for approval: {path}"))?;

    permissions.with_manager(|manager| {
        manager.add_one_shot_allow(&resolved, pending.operation);
        if pending.tool_id.trim() == TOOL_RENAME_PATH {
            if let Some(to) = pending
                .arguments
                .get("to")
                .and_then(|value| value.as_str())
            {
                if let Some(to_resolved) = resolve_one_shot_path(to, TOOL_CREATE_TEXT_FILE) {
                    manager.add_one_shot_allow(&to_resolved, FsOperation::Write);
                }
            }
        }
    })?;
    Ok(())
}

fn path_from_pending_args(arguments: &serde_json::Value) -> Option<&str> {
    arguments
        .get("path")
        .or_else(|| arguments.get("root"))
        .or_else(|| arguments.get("from"))
        .and_then(|value| value.as_str())
}

fn path_owned_from_pending(arguments: &serde_json::Value) -> Option<String> {
    path_from_pending_args(arguments).map(str::to_string)
}

fn resolve_one_shot_path(path: &str, tool_id: &str) -> Option<std::path::PathBuf> {
    let path = Path::new(path);
    if let Ok(resolved) = resolve_existing_path(path) {
        return Some(resolved);
    }
    if tool_id.trim() == TOOL_CREATE_TEXT_FILE {
        let file_name = path.file_name()?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())?;
        let resolved_parent = resolve_existing_path(parent).ok()?;
        return Some(resolved_parent.join(file_name));
    }
    resolve_for_evaluate(path).ok()
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos}")
}
