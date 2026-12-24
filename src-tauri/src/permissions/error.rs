use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PermissionError {
    #[error("path is required")]
    EmptyPath,

    #[error("path does not exist: {0}")]
    NotFound(PathBuf),

    #[error("path is not a directory: {0}")]
    NotADirectory(PathBuf),

    #[error("failed to resolve path '{path}': {source}")]
    Resolve {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("unknown grant id: {0}")]
    UnknownGrant(String),
}

impl PermissionError {
    pub fn user_message(&self) -> String {
        self.to_string()
    }
}
