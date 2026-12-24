use std::path::PathBuf;

use thiserror::Error;

use crate::permissions::PermissionDecision;

#[derive(Debug, Error)]
pub enum FilesystemError {
    #[error("path is required")]
    EmptyPath,

    #[error("search query is required")]
    EmptyQuery,

    #[error("path does not exist: {0}")]
    NotFound(PathBuf),

    #[error("path is not a directory: {0}")]
    NotADirectory(PathBuf),

    #[error("path is not a file: {0}")]
    NotAFile(PathBuf),

    #[error("parent directory is missing for path: {0}")]
    MissingParent(PathBuf),

    #[error("path already exists: {0}")]
    AlreadyExists(PathBuf),

    #[error("access denied for path: {path}")]
    PermissionDenied {
        path: PathBuf,
        decision: PermissionDecision,
    },

    #[error("file is not valid UTF-8 text: {0}")]
    NotUtf8(PathBuf),

    #[error("file exceeds size limit ({size} bytes > {limit} bytes): {path}")]
    TooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
    },

    #[error("failed to access path '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to open path '{path}': {message}")]
    OpenFailed { path: PathBuf, message: String },
}

impl FilesystemError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::EmptyPath => "empty_path",
            Self::EmptyQuery => "invalid_arguments",
            Self::NotFound(_) => "not_found",
            Self::NotADirectory(_) => "not_a_directory",
            Self::NotAFile(_) => "not_a_file",
            Self::MissingParent(_) => "missing_parent",
            Self::AlreadyExists(_) => "already_exists",
            Self::PermissionDenied { decision, .. } => match decision {
                PermissionDecision::Deny => "permission_denied",
                PermissionDecision::Ask => "permission_required",
                PermissionDecision::Allow => "permission_denied",
            },
            Self::NotUtf8(_) => "not_utf8",
            Self::TooLarge { .. } => "too_large",
            Self::Io { .. } => "io",
            Self::OpenFailed { .. } => "open_failed",
        }
    }

    pub fn user_message(&self) -> String {
        self.to_string()
    }
}
