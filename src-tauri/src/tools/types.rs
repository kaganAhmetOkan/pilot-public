use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

pub const TOOL_LIST_DIRECTORY: &str = "list_directory";
pub const TOOL_READ_TEXT_FILE: &str = "read_text_file";
pub const TOOL_SEARCH_FILES: &str = "search_files";
pub const TOOL_CREATE_TEXT_FILE: &str = "create_text_file";
pub const TOOL_WRITE_TEXT_FILE: &str = "write_text_file";
pub const TOOL_RENAME_PATH: &str = "rename_path";
pub const TOOL_DELETE_PATH: &str = "delete_path";
pub const TOOL_OPEN_PATH: &str = "open_path";

pub const TOOL_SAVE_MEMORY: &str = "save_memory";
pub const TOOL_RECALL_MEMORIES: &str = "recall_memories";
pub const TOOL_UPDATE_MEMORY: &str = "update_memory";
pub const TOOL_DELETE_MEMORY: &str = "delete_memory";

pub const TOOL_SCHEDULE_TASK: &str = "schedule_task";

pub fn is_memory_tool(tool_id: &str) -> bool {
    matches!(
        tool_id.trim(),
        TOOL_SAVE_MEMORY | TOOL_RECALL_MEMORIES | TOOL_UPDATE_MEMORY | TOOL_DELETE_MEMORY
    )
}

/// App-owned tools that skip filesystem permission evaluation.
pub fn is_app_owned_tool(tool_id: &str) -> bool {
    is_memory_tool(tool_id) || tool_id.trim() == TOOL_SCHEDULE_TASK
}

/// Untrusted tool proposal (from the model or a manual invoke).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "tools/")]
pub struct ToolInvocation {
    pub tool_id: String,
    /// JSON object of tool arguments. Validated per tool before execution.
    #[ts(type = "Record<string, unknown>")]
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "tools/")]
pub struct ToolErrorBody {
    pub code: String,
    pub message: String,
}

/// Structured tool outcome. Failures never look like successful file contents.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "tools/")]
pub struct ToolResult {
    pub tool_id: String,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "unknown")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolErrorBody>,
}

impl ToolResult {
    pub fn success(tool_id: impl Into<String>, data: Value) -> Self {
        Self {
            tool_id: tool_id.into(),
            success: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn failure(
        tool_id: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            tool_id: tool_id.into(),
            success: false,
            data: None,
            error: Some(ToolErrorBody {
                code: code.into(),
                message: message.into(),
            }),
        }
    }
}

#[derive(Debug, Deserialize)]
struct PathArgs {
    path: String,
}

#[derive(Debug, Deserialize)]
struct PathContentArgs {
    path: String,
    /// Empty string is allowed; the field itself must be present and a string.
    content: String,
}

pub(super) fn parse_path_args(arguments: &Value) -> Result<String, ToolErrorBody> {
    if !arguments.is_object() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "arguments must be a JSON object with a path field".to_string(),
        });
    }

    let args: PathArgs =
        serde_json::from_value(arguments.clone()).map_err(|error| ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: format!("invalid arguments: {error}"),
        })?;

    let path = require_absolute_path(args.path.trim())?;
    Ok(path)
}

/// Parse `{ path, content }` for create/write tools. Empty `content` is allowed.
pub(super) fn parse_path_content_args(
    arguments: &Value,
) -> Result<(String, String), ToolErrorBody> {
    if !arguments.is_object() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "arguments must be a JSON object with path and content fields".to_string(),
        });
    }

    let args: PathContentArgs =
        serde_json::from_value(arguments.clone()).map_err(|error| ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: format!("invalid arguments: {error}"),
        })?;

    let path = require_absolute_path(args.path.trim())?;
    Ok((path, args.content))
}

fn require_absolute_path(path: &str) -> Result<String, ToolErrorBody> {
    if path.is_empty() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "path is required".to_string(),
        });
    }
    if !std::path::Path::new(path).is_absolute() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "path must be absolute; relative paths are rejected".to_string(),
        });
    }
    Ok(path.to_string())
}

#[derive(Debug, Deserialize)]
struct SearchFilesArgs {
    root: String,
    query: String,
    #[serde(default)]
    limit: Option<u64>,
}

/// Parse `{ root, query, limit? }` for `search_files`. Empty query is rejected.
pub(super) fn parse_search_files_args(
    arguments: &Value,
) -> Result<(String, String, Option<usize>), ToolErrorBody> {
    if !arguments.is_object() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "arguments must be a JSON object with root and query fields".to_string(),
        });
    }

    let args: SearchFilesArgs =
        serde_json::from_value(arguments.clone()).map_err(|error| ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: format!("invalid arguments: {error}"),
        })?;

    let root_raw = args.root.trim();
    if root_raw.is_empty() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "root is required".to_string(),
        });
    }
    if !std::path::Path::new(root_raw).is_absolute() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "root must be absolute; relative paths are rejected".to_string(),
        });
    }
    let root = root_raw.to_string();

    let query = args.query.trim().to_string();
    if query.is_empty() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "query is required".to_string(),
        });
    }

    let limit = match args.limit {
        None => None,
        Some(0) => {
            return Err(ToolErrorBody {
                code: "invalid_arguments".to_string(),
                message: "limit must be at least 1".to_string(),
            });
        }
        Some(value) => Some(value as usize),
    };

    Ok((root, query, limit))
}

#[derive(Debug, Deserialize)]
struct RenamePathArgs {
    from: String,
    to: String,
}

/// Parse `{ from, to }` for `rename_path`. Both paths must be absolute.
pub(super) fn parse_rename_path_args(arguments: &Value) -> Result<(String, String), ToolErrorBody> {
    if !arguments.is_object() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "arguments must be a JSON object with from and to fields".to_string(),
        });
    }

    let args: RenamePathArgs =
        serde_json::from_value(arguments.clone()).map_err(|error| ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: format!("invalid arguments: {error}"),
        })?;

    let from = require_absolute_named_path(args.from.trim(), "from")?;
    let to = require_absolute_named_path(args.to.trim(), "to")?;
    Ok((from, to))
}

fn require_absolute_named_path(path: &str, field: &str) -> Result<String, ToolErrorBody> {
    if path.is_empty() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: format!("{field} is required"),
        });
    }
    if !std::path::Path::new(path).is_absolute() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: format!("{field} must be absolute; relative paths are rejected"),
        });
    }
    Ok(path.to_string())
}
