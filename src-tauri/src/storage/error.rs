use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("storage path must be absolute: {0}")]
    RelativePath(PathBuf),

    #[error("failed to create storage directory '{path}': {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to open database '{path}': {source}")]
    Open {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },

    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("invalid message role: {0}")]
    InvalidRole(String),

    #[error("message id is required")]
    EmptyMessageId,

    #[error("memory id is required")]
    EmptyMemoryId,

    #[error("memory title is required")]
    EmptyMemoryTitle,

    #[error("memory body is required")]
    EmptyMemoryBody,

    #[error("memory not found: {0}")]
    MemoryNotFound(String),

    #[error("task id is required")]
    EmptyTaskId,

    #[error("task goal is required")]
    EmptyTaskGoal,

    #[error("tool id is required")]
    EmptyToolId,

    #[error("task not found: {0}")]
    TaskNotFound(String),

    #[error("directory grant id is required")]
    EmptyGrantId,

    #[error("directory grant path is required")]
    EmptyGrantPath,

    #[error("directory grant not found: {0}")]
    GrantNotFound(String),

    #[error("invalid stored task kind: {0}")]
    InvalidTaskKind(String),

    #[error("invalid stored task status: {0}")]
    InvalidTaskStatus(String),

    #[error("invalid stored grant operation: {0}")]
    InvalidGrantOperation(String),

    #[error("invalid stored grant effect: {0}")]
    InvalidGrantEffect(String),

    #[error("failed to resolve app data directory: {0}")]
    AppDataDir(String),

    #[error("{0}")]
    Internal(String),
}

impl StorageError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::RelativePath(_) => "relative_path",
            Self::CreateDir { .. } => "create_dir",
            Self::Open { .. } => "open",
            Self::Database(_) => "database",
            Self::InvalidRole(_) => "invalid_role",
            Self::EmptyMessageId => "empty_message_id",
            Self::EmptyMemoryId => "empty_memory_id",
            Self::EmptyMemoryTitle => "empty_memory_title",
            Self::EmptyMemoryBody => "empty_memory_body",
            Self::MemoryNotFound(_) => "memory_not_found",
            Self::EmptyTaskId => "empty_task_id",
            Self::EmptyTaskGoal => "empty_task_goal",
            Self::EmptyToolId => "empty_tool_id",
            Self::TaskNotFound(_) => "task_not_found",
            Self::EmptyGrantId => "empty_grant_id",
            Self::EmptyGrantPath => "empty_grant_path",
            Self::GrantNotFound(_) => "grant_not_found",
            Self::InvalidTaskKind(_) => "invalid_task_kind",
            Self::InvalidTaskStatus(_) => "invalid_task_status",
            Self::InvalidGrantOperation(_) => "invalid_grant_operation",
            Self::InvalidGrantEffect(_) => "invalid_grant_effect",
            Self::AppDataDir(_) => "app_data_dir",
            Self::Internal(_) => "internal",
        }
    }

    pub fn user_message(&self) -> String {
        self.to_string()
    }
}
