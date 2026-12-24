use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Filesystem operation kinds subject to permission checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "permissions/")]
pub enum FsOperation {
    Read,
    Write,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "permissions/")]
pub enum RuleEffect {
    Allow,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "permissions/")]
pub enum PermissionDecision {
    Allow,
    Deny,
    Ask,
}

/// A directory rule exposed to the frontend (grants and explicit denies).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "permissions/")]
pub struct DirectoryGrant {
    pub id: String,
    pub path: String,
    pub operation: FsOperation,
    pub effect: RuleEffect,
}

/// Tauri-managed wrapper around [`super::PermissionManager`].
pub struct PermissionState {
    pub manager: std::sync::Mutex<super::PermissionManager>,
}

impl PermissionState {
    pub fn new(manager: super::PermissionManager) -> Self {
        Self {
            manager: std::sync::Mutex::new(manager),
        }
    }

    pub fn with_manager<F, T>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&mut super::PermissionManager) -> T,
    {
        let mut guard = self
            .manager
            .lock()
            .map_err(|_| "permission state lock poisoned".to_string())?;
        Ok(f(&mut guard))
    }
}

impl Default for PermissionState {
    fn default() -> Self {
        Self::new(super::PermissionManager::new())
    }
}
