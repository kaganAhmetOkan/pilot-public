//! In-process one-shot scheduled task runner (Phase 8).
//!
//! Due tasks fire only while Pilot is running. Missed due times are claimed
//! once on the next poll/startup. No recurrence.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager};

use crate::assistant::{self, AssistantState, OrchestratorDeps};
use crate::inference::ChatMessage;
use crate::permissions::PermissionState;
use crate::storage::{StorageState, TaskKind, TaskStatus};

/// Max concurrent scheduled (background) runs.
pub const MAX_BACKGROUND_RUNNING: u32 = 1;
const POLL_INTERVAL: Duration = Duration::from_secs(2);

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Start the background poll loop. Safe to call once after app state is managed.
pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        // Catch up immediately on startup, then poll.
        let _ = poll_once(&app).await;
        loop {
            tokio::time::sleep(POLL_INTERVAL).await;
            let _ = poll_once(&app).await;
        }
    });
}

/// Claim and spawn at most one due scheduled task if capacity allows.
pub async fn poll_once(app: &AppHandle) -> Result<u32, String> {
    let Some(storage) = app.try_state::<StorageState>() else {
        return Ok(0);
    };
    let Some(assistant) = app.try_state::<AssistantState>() else {
        return Ok(0);
    };
    let Some(_permissions) = app.try_state::<PermissionState>() else {
        return Ok(0);
    };

    let now = now_unix_secs();
    let background_running = storage.with_store_ref(|store| {
        store.count_tasks(Some(TaskKind::Scheduled), TaskStatus::Running)
    })?;
    if background_running >= MAX_BACKGROUND_RUNNING {
        return Ok(0);
    }

    let due = storage.with_store_ref(|store| store.list_due_scheduled(now))?;
    let Some(candidate) = due.into_iter().next() else {
        return Ok(0);
    };

    let claimed = storage.with_store(|store| store.claim_scheduled_task(&candidate.id, now))?;
    if !claimed {
        return Ok(0);
    }

    spawn_scheduled_run(app, &assistant, candidate.id, candidate.goal);
    Ok(1)
}

fn spawn_scheduled_run(app: &AppHandle, assistant: &AssistantState, task_id: String, goal: String) {
    let request_id = format!("sched-{}", now_unix_secs());
    let cancel_flag = assistant.begin_request(&request_id);
    let pause_flag = assistant.pause_flag(&request_id);
    let model = assistant.default_model();
    let client = assistant.client().clone();
    let app = app.clone();

    let _ = app.try_state::<StorageState>().map(|storage| {
        storage.with_store(|store| store.update_task_request_id(&task_id, &request_id))
    });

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

        let messages = vec![ChatMessage::user(goal)];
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
            resume_task_id: Some(&task_id),
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        let _ = assistant::run_chat_request(deps, messages).await;
        assistant_state.clear_request(&request_id);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{CreateTaskParams, Store};
    use std::path::{Path, PathBuf};

    fn temp_store() -> (TempDirGuard, Store) {
        let dir = TempDirGuard::new();
        let store = Store::open(&dir.path().join("sched.db")).expect("open");
        (dir, store)
    }

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "pilot-sched-test-{}-{}-{}",
                std::process::id(),
                now_unix_secs(),
                n
            ));
            std::fs::create_dir_all(&path).expect("mkdir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn claim_due_scheduled_is_single_fire() {
        let (_dir, mut store) = temp_store();
        let now = now_unix_secs();
        let task = store
            .create_task(CreateTaskParams {
                kind: TaskKind::Scheduled,
                goal: "List notes later",
                status: TaskStatus::Pending,
                run_at: Some(now - 10),
                request_id: None,
            })
            .expect("create");

        assert!(store.claim_scheduled_task(&task.id, now).expect("claim1"));
        assert!(!store.claim_scheduled_task(&task.id, now).expect("claim2"));
        assert_eq!(
            store.get_task(&task.id).expect("get").status,
            TaskStatus::Running
        );
    }

    #[test]
    fn background_running_cap_is_one() {
        assert_eq!(MAX_BACKGROUND_RUNNING, 1);
    }
}
