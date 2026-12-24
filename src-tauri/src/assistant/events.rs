use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter};
use ts_rs::TS;

use super::{
    ChatChunkEvent, ChatDoneEvent, ChatErrorEvent, EVENT_CHUNK, EVENT_DONE, EVENT_ERROR,
};

pub const EVENT_PERMISSION_ASK: &str = "permission:ask";
pub const EVENT_TOOL_EXECUTED: &str = "tool:executed";

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "chat/")]
pub struct PermissionAskEvent {
    pub request_id: String,
    pub approval_id: String,
    pub tool_id: String,
    #[ts(type = "Record<string, unknown>")]
    pub arguments: Value,
    pub prompt: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "chat/")]
pub struct ToolExecutedEvent {
    pub request_id: String,
    pub tool_id: String,
    pub success: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Sink for orchestrator → frontend (or test) observability events.
///
/// Production uses [`AppHandle`]; tests use [`RecordingEvents`] so
/// `run_chat_request` can run without Tauri.
pub trait OrchestratorEvents: Send + Sync {
    fn emit_chunk(&self, request_id: &str, text: String);
    fn emit_done(&self, event: ChatDoneEvent);
    fn emit_error(&self, event: ChatErrorEvent);
    fn emit_tool_executed(&self, event: ToolExecutedEvent);
    fn emit_permission_ask(&self, event: PermissionAskEvent);
}

impl OrchestratorEvents for AppHandle {
    fn emit_chunk(&self, request_id: &str, text: String) {
        let _ = self.emit(
            EVENT_CHUNK,
            ChatChunkEvent {
                request_id: request_id.to_string(),
                text,
            },
        );
    }

    fn emit_done(&self, event: ChatDoneEvent) {
        let _ = self.emit(EVENT_DONE, event);
    }

    fn emit_error(&self, event: ChatErrorEvent) {
        let _ = self.emit(EVENT_ERROR, event);
    }

    fn emit_tool_executed(&self, event: ToolExecutedEvent) {
        let _ = self.emit(EVENT_TOOL_EXECUTED, event);
    }

    fn emit_permission_ask(&self, event: PermissionAskEvent) {
        let _ = self.emit(EVENT_PERMISSION_ASK, event);
    }
}

/// Records orchestrator events for full-loop tests without an `AppHandle`.
#[cfg(test)]
#[derive(Default)]
pub struct RecordingEvents {
    pub chunks: std::sync::Mutex<Vec<(String, String)>>,
    pub dones: std::sync::Mutex<Vec<ChatDoneEvent>>,
    pub errors: std::sync::Mutex<Vec<ChatErrorEvent>>,
    pub tools: std::sync::Mutex<Vec<ToolExecutedEvent>>,
    pub asks: std::sync::Mutex<Vec<PermissionAskEvent>>,
}

#[cfg(test)]
impl OrchestratorEvents for RecordingEvents {
    fn emit_chunk(&self, request_id: &str, text: String) {
        self.chunks
            .lock()
            .expect("chunks lock")
            .push((request_id.to_string(), text));
    }

    fn emit_done(&self, event: ChatDoneEvent) {
        self.dones.lock().expect("dones lock").push(event);
    }

    fn emit_error(&self, event: ChatErrorEvent) {
        self.errors.lock().expect("errors lock").push(event);
    }

    fn emit_tool_executed(&self, event: ToolExecutedEvent) {
        self.tools.lock().expect("tools lock").push(event);
    }

    fn emit_permission_ask(&self, event: PermissionAskEvent) {
        self.asks.lock().expect("asks lock").push(event);
    }
}
