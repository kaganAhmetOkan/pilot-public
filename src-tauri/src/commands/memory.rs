use tauri::State;

use crate::storage::{
    CreateMemoryRequest, DeleteMemoryRequest, MemoryRecord, SearchMemoriesRequest, StorageState,
    UpdateMemoryRequest,
};

#[tauri::command]
pub fn memory_list(storage: State<'_, StorageState>) -> Result<Vec<MemoryRecord>, String> {
    storage.with_store_ref(|store| store.list_memories())
}

#[tauri::command]
pub fn memory_create(
    storage: State<'_, StorageState>,
    request: CreateMemoryRequest,
) -> Result<MemoryRecord, String> {
    storage.with_store(|store| store.create_memory(&request.title, &request.body))
}

#[tauri::command]
pub fn memory_update(
    storage: State<'_, StorageState>,
    request: UpdateMemoryRequest,
) -> Result<MemoryRecord, String> {
    storage.with_store(|store| store.update_memory(&request.id, &request.title, &request.body))
}

#[tauri::command]
pub fn memory_delete(
    storage: State<'_, StorageState>,
    request: DeleteMemoryRequest,
) -> Result<(), String> {
    storage.with_store(|store| store.delete_memory(&request.id))
}

#[tauri::command]
pub fn memory_search(
    storage: State<'_, StorageState>,
    request: SearchMemoriesRequest,
) -> Result<Vec<MemoryRecord>, String> {
    storage.with_store_ref(|store| store.search_memories(&request.query, request.limit))
}
