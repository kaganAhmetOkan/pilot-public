//! Application-managed directory permissions.
//!
//! Standing directory grants are restored from durable storage on startup.
//! One-shot ask approvals remain process-scoped.

mod error;
mod manager;
mod path_util;
mod types;

pub use error::PermissionError;
pub use manager::PermissionManager;
pub use types::{DirectoryGrant, FsOperation, PermissionDecision, PermissionState, RuleEffect};

pub(crate) use path_util::{is_within_root, resolve_existing_path, resolve_for_evaluate};
