use tauri::State;

use crate::storage::{ConversationSnapshot, ReplaceConversationRequest, StorageState};

#[tauri::command]
pub fn conversation_get(
    storage: State<'_, StorageState>,
) -> Result<ConversationSnapshot, String> {
    storage.with_store_ref(|store| store.get_conversation())
}

#[tauri::command]
pub fn conversation_replace(
    storage: State<'_, StorageState>,
    request: ReplaceConversationRequest,
) -> Result<ConversationSnapshot, String> {
    storage.with_store(|store| store.replace_conversation(&request.messages))
}

#[tauri::command]
pub fn conversation_clear(storage: State<'_, StorageState>) -> Result<(), String> {
    storage.with_store(|store| store.clear_conversation())
}
