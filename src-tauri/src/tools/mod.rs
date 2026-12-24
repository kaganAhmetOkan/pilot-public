//! Tool contracts and trusted dispatcher (model-independent).

mod dispatcher;
mod memory;
mod schedule;
mod types;

pub use dispatcher::{dispatch, known_tool_definitions};
pub use types::{ToolErrorBody, ToolInvocation, ToolResult, is_app_owned_tool};

pub(crate) use types::{
    TOOL_CREATE_TEXT_FILE, TOOL_DELETE_PATH, TOOL_LIST_DIRECTORY, TOOL_OPEN_PATH,
    TOOL_READ_TEXT_FILE, TOOL_RENAME_PATH, TOOL_SEARCH_FILES, TOOL_WRITE_TEXT_FILE,
};
