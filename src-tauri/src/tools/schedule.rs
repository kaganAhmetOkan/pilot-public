use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::json;

use crate::storage::{CreateTaskParams, StorageError, Store, TaskKind, TaskStatus};

use super::types::{TOOL_SCHEDULE_TASK, ToolInvocation, ToolResult};

/// Max pending scheduled rows (enforced at schedule time; scheduler does not re-check).
const MAX_PENDING_SCHEDULED: u32 = 20;

/// `run_at` values in `1..=MAX_RELATIVE_DELAY_SECS` are treated as delays from now
/// (absolute unix timestamps in that range are Jan 1970 and unused as schedules).
const MAX_RELATIVE_DELAY_SECS: i64 = 7 * 24 * 60 * 60;

#[derive(Debug, Deserialize)]
struct ScheduleTaskArgs {
    goal: String,
    /// Future unix seconds, or a relative delay in seconds (`1..=MAX_RELATIVE_DELAY_SECS`).
    run_at: i64,
}

pub(super) fn dispatch_schedule(store: &mut Store, invocation: &ToolInvocation) -> ToolResult {
    let tool_id = invocation.tool_id.trim();
    if tool_id != TOOL_SCHEDULE_TASK {
        return ToolResult::failure(tool_id, "unknown_tool", format!("unknown tool: {tool_id}"));
    }

    let args: ScheduleTaskArgs = match serde_json::from_value(invocation.arguments.clone()) {
        Ok(args) => args,
        Err(error) => {
            return ToolResult::failure(
                tool_id,
                "invalid_arguments",
                format!("invalid schedule_task arguments: {error}"),
            );
        }
    };

    let goal = args.goal.trim();
    if goal.is_empty() {
        return ToolResult::failure(tool_id, "invalid_arguments", "goal is required");
    }

    let now = now_unix_secs();
    let run_at = match resolve_run_at(args.run_at, now) {
        Ok(run_at) => run_at,
        Err(message) => {
            return ToolResult::failure(tool_id, "invalid_arguments", message);
        }
    };

    match store.count_pending_scheduled() {
        Ok(count) if count >= MAX_PENDING_SCHEDULED => {
            return ToolResult::failure(
                tool_id,
                "limit_exceeded",
                format!(
                    "too many pending scheduled tasks (max {MAX_PENDING_SCHEDULED}); cancel some first"
                ),
            );
        }
        Err(error) => return map_storage_error(tool_id, error),
        Ok(_) => {}
    }

    match store.create_task(CreateTaskParams {
        kind: TaskKind::Scheduled,
        goal,
        status: TaskStatus::Pending,
        run_at: Some(run_at),
        request_id: None,
    }) {
        Ok(task) => ToolResult::success(
            tool_id,
            json!({
                "id": task.id,
                "goal": task.goal,
                "status": "pending",
                "runAt": task.run_at,
                "kind": "scheduled",
            }),
        ),
        Err(error) => map_storage_error(tool_id, error),
    }
}

/// Resolve absolute future unix seconds, or a relative delay (`1..=MAX_RELATIVE_DELAY_SECS`).
fn resolve_run_at(run_at: i64, now: i64) -> Result<i64, String> {
    if run_at > now {
        return Ok(run_at);
    }
    if run_at >= 1 && run_at <= MAX_RELATIVE_DELAY_SECS {
        return Ok(now.saturating_add(run_at));
    }
    Err(format!(
        "run_at must be a future unix timestamp (seconds) or a relative delay in seconds (1..={MAX_RELATIVE_DELAY_SECS}); got {run_at}, now {now}"
    ))
}

fn map_storage_error(tool_id: &str, error: StorageError) -> ToolResult {
    ToolResult::failure(tool_id, error.code(), error.user_message())
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}
