use serde::Deserialize;
use tauri::State;
use ts_rs::TS;

use crate::assistant::AssistantState;
use crate::permissions::{DirectoryGrant, FsOperation, PermissionDecision, PermissionState};
use crate::storage::StorageState;

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "permissions/")]
pub struct GrantDirectoryRequest {
    pub path: String,
    pub operation: FsOperation,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "permissions/")]
pub struct RevokeGrantRequest {
    pub id: String,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "permissions/")]
pub struct EvaluatePermissionRequest {
    pub path: String,
    pub operation: FsOperation,
}

#[tauri::command]
pub fn permissions_list_grants(
    state: State<'_, PermissionState>,
) -> Result<Vec<DirectoryGrant>, String> {
    state.with_manager(|manager| manager.list_grants())
}

#[tauri::command]
pub fn permissions_grant_directory(
    state: State<'_, PermissionState>,
    storage: State<'_, StorageState>,
    request: GrantDirectoryRequest,
) -> Result<DirectoryGrant, String> {
    let path = request.path.trim();
    if path.is_empty() {
        return Err("path is required".to_string());
    }

    let grant = state.with_manager(|manager| {
        manager
            .grant_directory(path, request.operation)
            .map_err(|error| error.user_message())
    })??;

    storage.with_store(|store| store.upsert_directory_grant(&grant))?;
    Ok(grant)
}

#[tauri::command]
pub fn permissions_revoke_grant(
    state: State<'_, PermissionState>,
    storage: State<'_, StorageState>,
    request: RevokeGrantRequest,
) -> Result<(), String> {
    let id = request.id.trim();
    if id.is_empty() {
        return Err("id is required".to_string());
    }

    state.with_manager(|manager| {
        manager
            .revoke_grant(id)
            .map_err(|error| error.user_message())
    })??;

    storage.with_store(|store| store.delete_directory_grant(id))?;
    Ok(())
}

#[tauri::command]
pub fn permissions_evaluate(
    state: State<'_, PermissionState>,
    request: EvaluatePermissionRequest,
) -> Result<PermissionDecision, String> {
    let path = request.path.trim();
    if path.is_empty() {
        return Err("path is required".to_string());
    }

    state.with_manager(|manager| {
        manager
            .evaluate(path, request.operation)
            .map_err(|error| error.user_message())
    })?
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "permissions/")]
pub struct PermissionRespondRequest {
    pub approval_id: String,
    pub allowed: bool,
}

#[tauri::command]
pub fn permissions_respond(
    assistant: State<'_, AssistantState>,
    request: PermissionRespondRequest,
) -> Result<(), String> {
    let approval_id = request.approval_id.trim();
    if approval_id.is_empty() {
        return Err("approvalId is required".to_string());
    }

    if !assistant.respond_to_approval(approval_id, request.allowed) {
        return Err("unknown or expired approvalId".to_string());
    }
    Ok(())
}
