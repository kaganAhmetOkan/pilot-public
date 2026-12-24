use serde_json::Value;
use tauri::State;

use crate::permissions::PermissionState;
use crate::storage::StorageState;
use crate::tools::{ToolInvocation, ToolResult, dispatch, known_tool_definitions};

/// Manually invoke a known tool through the trusted dispatcher.
/// Used for verification and later orchestrator wiring — not a general FS API.
#[tauri::command]
pub fn tools_invoke(
    permissions: State<'_, PermissionState>,
    storage: State<'_, StorageState>,
    request: ToolInvocation,
) -> Result<ToolResult, String> {
    permissions.with_manager(|manager| {
        let mut store = storage
            .store
            .lock()
            .map_err(|_| "storage lock poisoned".to_string())?;
        Ok(dispatch(manager, &mut store, &request))
    })?
}

#[tauri::command]
pub fn tools_list_definitions() -> Value {
    known_tool_definitions()
}
