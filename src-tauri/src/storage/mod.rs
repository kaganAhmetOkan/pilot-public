//! Local durable storage under the OS app data directory.
//!
//! Conversation history, persistent memories, directory grants, and durable
//! task records live here. One-shot permission approvals and in-flight cancel
//! waiters remain process-scoped and are never stored.

mod error;
mod store;
mod types;

pub use error::StorageError;
pub use store::Store;
pub use types::{
    AppendTaskStepParams, ConversationSnapshot, CreateMemoryRequest, CreateTaskParams,
    DeleteMemoryRequest, MemoryRecord, PendingApproval, ReplaceConversationRequest,
    SearchMemoriesRequest, StoredMessage, StoredTask, StoredTaskStep, TaskKind, TaskStatus,
    UpdateMemoryRequest,
};

use std::sync::Mutex;

/// Tauri-managed wrapper around [`Store`].
pub struct StorageState {
    pub store: Mutex<Store>,
}

impl StorageState {
    pub fn new(store: Store) -> Self {
        Self {
            store: Mutex::new(store),
        }
    }

    pub fn with_store<F, T>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&mut Store) -> Result<T, StorageError>,
    {
        let mut guard = self
            .store
            .lock()
            .map_err(|_| "storage lock poisoned".to_string())?;
        f(&mut guard).map_err(|error| error.user_message())
    }

    pub fn with_store_ref<F, T>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&Store) -> Result<T, StorageError>,
    {
        let guard = self
            .store
            .lock()
            .map_err(|_| "storage lock poisoned".to_string())?;
        f(&guard).map_err(|error| error.user_message())
    }
}
