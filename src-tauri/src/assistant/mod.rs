mod events;
mod failure;
mod limits;
mod orchestrator;
pub mod scheduler;
mod task;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;
use ts_rs::TS;

use crate::inference::{InferenceErrorCode, OllamaClient};

pub use events::{PermissionAskEvent, ToolExecutedEvent};
#[cfg(test)]
pub use events::RecordingEvents;
pub use limits::ExecutionLimits;
pub use orchestrator::{OrchestratorDeps, run_chat_request};
pub use task::{TaskOutcome, TaskStopReason};

pub const EVENT_CHUNK: &str = "chat:chunk";
pub const EVENT_DONE: &str = "chat:done";
pub const EVENT_ERROR: &str = "chat:error";

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "chat/")]
pub struct ChatChunkEvent {
    pub request_id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "chat/")]
pub struct ChatDoneEvent {
    pub request_id: String,
    pub stop_reason: TaskStopReason,
    pub outcome: TaskOutcome,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "chat/")]
pub struct ChatErrorEvent {
    pub request_id: String,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TaskOutcome>,
}

struct CancelEntry {
    flag: Arc<AtomicBool>,
    pause_flag: Arc<AtomicBool>,
    inference_tx: Option<oneshot::Sender<()>>,
}

/// Tracks in-flight cancellations, pause flags, and permission approval waiters.
#[derive(Default)]
pub struct ApprovalRegistry {
    cancellations: Mutex<HashMap<String, CancelEntry>>,
    approvals: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    approval_seq: AtomicU64,
}

impl ApprovalRegistry {
    pub fn begin_request(&self, request_id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        let pause_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut map) = self.cancellations.lock()
            && let Some(previous) = map.insert(
                request_id.to_string(),
                CancelEntry {
                    flag: Arc::clone(&flag),
                    pause_flag: Arc::clone(&pause_flag),
                    inference_tx: None,
                },
            )
        {
            previous.flag.store(true, Ordering::SeqCst);
            if let Some(tx) = previous.inference_tx {
                let _ = tx.send(());
            }
        }
        flag
    }

    pub fn pause_flag(&self, request_id: &str) -> Option<Arc<AtomicBool>> {
        let Ok(map) = self.cancellations.lock() else {
            return None;
        };
        map.get(request_id)
            .map(|entry| Arc::clone(&entry.pause_flag))
    }

    /// Cooperative pause: checked between model turns (does not cancel in-flight inference).
    pub fn pause(&self, request_id: &str) -> bool {
        let Ok(map) = self.cancellations.lock() else {
            return false;
        };
        let Some(entry) = map.get(request_id) else {
            return false;
        };
        entry.pause_flag.store(true, Ordering::SeqCst);
        true
    }

    pub fn has_pending_approval(&self, approval_id: &str) -> bool {
        let Ok(map) = self.approvals.lock() else {
            return false;
        };
        map.contains_key(approval_id)
    }

    pub fn register_inference_cancel(&self, request_id: &str) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        if let Ok(mut map) = self.cancellations.lock()
            && let Some(entry) = map.get_mut(request_id)
        {
            if entry.flag.load(Ordering::SeqCst) {
                let _ = tx.send(());
            } else {
                if let Some(previous) = entry.inference_tx.replace(tx) {
                    let _ = previous.send(());
                }
            }
            return rx;
        }

        // Request unknown / already cleared — treat as cancelled.
        let _ = tx.send(());
        rx
    }

    pub fn cancel(&self, request_id: &str) -> bool {
        let Ok(mut map) = self.cancellations.lock() else {
            return false;
        };
        let Some(entry) = map.get_mut(request_id) else {
            return false;
        };
        entry.flag.store(true, Ordering::SeqCst);
        if let Some(tx) = entry.inference_tx.take() {
            let _ = tx.send(());
        }
        true
    }

    pub fn clear_request(&self, request_id: &str) {
        if let Ok(mut map) = self.cancellations.lock() {
            map.remove(request_id);
        }
    }

    pub fn next_approval_id(&self, request_id: &str) -> String {
        let seq = self.approval_seq.fetch_add(1, Ordering::SeqCst) + 1;
        format!("{request_id}-ask-{seq}")
    }

    pub fn register_approval(&self, approval_id: &str) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        match self.approvals.lock() {
            Ok(mut map) => {
                if let Some(previous) = map.insert(approval_id.to_string(), tx) {
                    let _ = previous.send(false);
                }
            }
            Err(_) => {
                // Lock poisoned — drop sender so the waiter fails closed.
                drop(tx);
            }
        }
        rx
    }

    pub fn respond(&self, approval_id: &str, allowed: bool) -> bool {
        let Ok(mut map) = self.approvals.lock() else {
            return false;
        };
        if let Some(tx) = map.remove(approval_id) {
            let _ = tx.send(allowed);
            true
        } else {
            false
        }
    }

    pub fn clear_approval(&self, approval_id: &str) {
        if let Ok(mut map) = self.approvals.lock() {
            map.remove(approval_id);
        }
    }
}

pub struct AssistantState {
    pub approvals: ApprovalRegistry,
    client: OllamaClient,
}

impl Default for AssistantState {
    fn default() -> Self {
        Self::new(OllamaClient::from_env())
    }
}

impl AssistantState {
    pub fn new(client: OllamaClient) -> Self {
        Self {
            approvals: ApprovalRegistry::default(),
            client,
        }
    }

    pub fn default_model(&self) -> String {
        self.client.default_model().to_string()
    }

    pub fn client(&self) -> &OllamaClient {
        &self.client
    }

    pub fn begin_request(&self, request_id: &str) -> Arc<AtomicBool> {
        self.approvals.begin_request(request_id)
    }

    pub fn cancel(&self, request_id: &str) -> bool {
        self.approvals.cancel(request_id)
    }

    pub fn pause(&self, request_id: &str) -> bool {
        self.approvals.pause(request_id)
    }

    pub fn pause_flag(&self, request_id: &str) -> Option<Arc<AtomicBool>> {
        self.approvals.pause_flag(request_id)
    }

    pub fn clear_request(&self, request_id: &str) {
        self.approvals.clear_request(request_id);
    }

    pub fn respond_to_approval(&self, approval_id: &str, allowed: bool) -> bool {
        self.approvals.respond(approval_id, allowed)
    }

    pub fn has_pending_approval(&self, approval_id: &str) -> bool {
        self.approvals.has_pending_approval(approval_id)
    }
}

pub fn emit_error_code(
    app: &AppHandle,
    request_id: &str,
    code: InferenceErrorCode,
    message: impl Into<String>,
) {
    let _ = app.emit(
        EVENT_ERROR,
        ChatErrorEvent {
            request_id: request_id.to_string(),
            code: code.as_str().to_string(),
            message: message.into(),
            outcome: None,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_sets_flag_and_fires_inference() {
        let registry = ApprovalRegistry::default();
        let flag = registry.begin_request("req-1");
        let mut rx = registry.register_inference_cancel("req-1");
        assert!(registry.cancel("req-1"));
        assert!(flag.load(Ordering::SeqCst));
        assert!(rx.try_recv().is_ok());
    }

    #[tokio::test]
    async fn approval_respond_async() {
        let registry = ApprovalRegistry::default();
        let rx = registry.register_approval("apr-2");
        assert!(registry.respond("apr-2", false));
        assert!(!rx.await.unwrap());
    }

    #[tokio::test]
    async fn register_then_respond_allow_wakes_waiter() {
        let registry = ApprovalRegistry::default();
        let id = registry.next_approval_id("req-allow");
        let rx = registry.register_approval(&id);
        assert!(registry.respond(&id, true));
        assert!(rx.await.unwrap());
        assert!(!registry.respond(&id, true), "approval should be consumed");
    }
}
