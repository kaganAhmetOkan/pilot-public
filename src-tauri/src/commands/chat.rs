use serde::Deserialize;
use tauri::{AppHandle, Manager, State};
use ts_rs::TS;

use crate::assistant::AssistantState;
use crate::assistant::{self, OrchestratorDeps};
use crate::inference::{ChatMessage, ChatRole, InferenceErrorCode};
use crate::permissions::PermissionState;
use crate::storage::StorageState;

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "chat/")]
pub struct ChatSendRequest {
    pub request_id: String,
    pub messages: Vec<ChatMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "chat/")]
pub struct ChatCancelRequest {
    pub request_id: String,
}

#[tauri::command]
pub fn chat_send(
    app: AppHandle,
    assistant: State<'_, AssistantState>,
    _permissions: State<'_, PermissionState>,
    request: ChatSendRequest,
) -> Result<(), String> {
    let request_id = request.request_id.trim().to_string();
    if request_id.is_empty() {
        return Err("requestId is required".to_string());
    }

    if request.messages.is_empty() {
        assistant::emit_error_code(
            &app,
            &request_id,
            InferenceErrorCode::Internal,
            "At least one message is required",
        );
        return Ok(());
    }

    let has_user_content = request.messages.iter().any(|message| {
        matches!(message.role, ChatRole::User) && !message.content.trim().is_empty()
    });
    if !has_user_content {
        assistant::emit_error_code(
            &app,
            &request_id,
            InferenceErrorCode::Internal,
            "A non-empty user message is required",
        );
        return Ok(());
    }

    let model = request
        .model
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| assistant.default_model());

    let cancel_flag = assistant.begin_request(&request_id);
    let pause_flag = assistant.pause_flag(&request_id);
    let client = assistant.client().clone();
    let messages = request.messages;
    let request_id_for_task = request_id.clone();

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
            request_id: &request_id_for_task,
            model: &model,
            cancel_flag,
            pause_flag,
            limits: assistant::ExecutionLimits::from_env(),
            elapsed_override: None,
            resume_task_id: None,
            resume_require_tool: false,
            resume_seed_outcome: None,
        };

        let result = assistant::run_chat_request(deps, messages).await;

        assistant_state.clear_request(&request_id_for_task);

        // Terminal chat:done / chat:error (with outcome) are emitted by the orchestrator.
        let _ = result;
    });

    Ok(())
}

#[tauri::command]
pub fn chat_cancel(
    state: State<'_, AssistantState>,
    request: ChatCancelRequest,
) -> Result<(), String> {
    let request_id = request.request_id.trim();
    if request_id.is_empty() {
        return Err("requestId is required".to_string());
    }

    let _ = state.cancel(request_id);
    Ok(())
}

/// Returns the configured default inference model (env / `.env` / built-in default).
#[tauri::command]
pub fn chat_get_model(assistant: State<'_, AssistantState>) -> String {
    assistant.default_model()
}
