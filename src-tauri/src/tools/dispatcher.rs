use serde_json::json;

use crate::filesystem::{self, FilesystemError};
use crate::permissions::PermissionManager;
use crate::storage::Store;

use super::memory;
use super::schedule;
use super::types::{
    TOOL_CREATE_TEXT_FILE, TOOL_DELETE_MEMORY, TOOL_DELETE_PATH, TOOL_LIST_DIRECTORY,
    TOOL_OPEN_PATH, TOOL_READ_TEXT_FILE, TOOL_RECALL_MEMORIES, TOOL_RENAME_PATH, TOOL_SAVE_MEMORY,
    TOOL_SCHEDULE_TASK, TOOL_SEARCH_FILES, TOOL_UPDATE_MEMORY, TOOL_WRITE_TEXT_FILE,
    ToolInvocation, ToolResult, is_memory_tool, parse_path_args,
    parse_path_content_args, parse_rename_path_args, parse_search_files_args,
};

/// Validate, authorize (filesystem) or execute app-owned tools, then run.
///
/// Memory and schedule tools do not consult the permission manager. Unknown
/// tools and malformed arguments return structured errors without side effects.
pub fn dispatch(
    permissions: &PermissionManager,
    store: &mut Store,
    invocation: &ToolInvocation,
) -> ToolResult {
    let tool_id = invocation.tool_id.trim();
    if tool_id.is_empty() {
        return ToolResult::failure("", "invalid_tool", "toolId is required");
    }

    if is_memory_tool(tool_id) {
        return memory::dispatch_memory(store, invocation);
    }
    if tool_id == TOOL_SCHEDULE_TASK {
        return schedule::dispatch_schedule(store, invocation);
    }

    match tool_id {
        TOOL_LIST_DIRECTORY => dispatch_list_directory(permissions, tool_id, invocation),
        TOOL_READ_TEXT_FILE => dispatch_read_text_file(permissions, tool_id, invocation),
        TOOL_SEARCH_FILES => dispatch_search_files(permissions, tool_id, invocation),
        TOOL_CREATE_TEXT_FILE => dispatch_create_text_file(permissions, tool_id, invocation),
        TOOL_WRITE_TEXT_FILE => dispatch_write_text_file(permissions, tool_id, invocation),
        TOOL_RENAME_PATH => dispatch_rename_path(permissions, tool_id, invocation),
        TOOL_DELETE_PATH => dispatch_delete_path(permissions, tool_id, invocation),
        TOOL_OPEN_PATH => dispatch_open_path(permissions, tool_id, invocation),
        _ => ToolResult::failure(tool_id, "unknown_tool", format!("unknown tool: {tool_id}")),
    }
}

fn dispatch_list_directory(
    permissions: &PermissionManager,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let path = match parse_path_args(&invocation.arguments) {
        Ok(path) => path,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };

    match filesystem::list_directory(permissions, &path) {
        Ok(listing) => match serde_json::to_value(&listing) {
            Ok(data) => ToolResult::success(tool_id, data),
            Err(error) => ToolResult::failure(
                tool_id,
                "internal",
                format!("failed to serialize listing: {error}"),
            ),
        },
        Err(error) => map_filesystem_error(tool_id, error),
    }
}

fn dispatch_read_text_file(
    permissions: &PermissionManager,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let path = match parse_path_args(&invocation.arguments) {
        Ok(path) => path,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };

    match filesystem::read_text_file(permissions, &path) {
        Ok(contents) => match serde_json::to_value(&contents) {
            Ok(data) => ToolResult::success(tool_id, data),
            Err(error) => ToolResult::failure(
                tool_id,
                "internal",
                format!("failed to serialize file contents: {error}"),
            ),
        },
        Err(error) => map_filesystem_error(tool_id, error),
    }
}

fn dispatch_search_files(
    permissions: &PermissionManager,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let (root, query, limit) = match parse_search_files_args(&invocation.arguments) {
        Ok(args) => args,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };

    match filesystem::search_files(permissions, &root, &query, limit) {
        Ok(result) => match serde_json::to_value(&result) {
            Ok(data) => ToolResult::success(tool_id, data),
            Err(error) => ToolResult::failure(
                tool_id,
                "internal",
                format!("failed to serialize search result: {error}"),
            ),
        },
        Err(error) => map_filesystem_error(tool_id, error),
    }
}

fn dispatch_create_text_file(
    permissions: &PermissionManager,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let (path, content) = match parse_path_content_args(&invocation.arguments) {
        Ok(args) => args,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };

    match filesystem::create_text_file(permissions, &path, &content) {
        Ok(result) => match serde_json::to_value(&result) {
            Ok(data) => ToolResult::success(tool_id, data),
            Err(error) => ToolResult::failure(
                tool_id,
                "internal",
                format!("failed to serialize write result: {error}"),
            ),
        },
        Err(error) => map_filesystem_error(tool_id, error),
    }
}

fn dispatch_write_text_file(
    permissions: &PermissionManager,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let (path, content) = match parse_path_content_args(&invocation.arguments) {
        Ok(args) => args,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };

    match filesystem::write_text_file(permissions, &path, &content) {
        Ok(result) => match serde_json::to_value(&result) {
            Ok(data) => ToolResult::success(tool_id, data),
            Err(error) => ToolResult::failure(
                tool_id,
                "internal",
                format!("failed to serialize write result: {error}"),
            ),
        },
        Err(error) => map_filesystem_error(tool_id, error),
    }
}

fn dispatch_rename_path(
    permissions: &PermissionManager,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let (from, to) = match parse_rename_path_args(&invocation.arguments) {
        Ok(args) => args,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };

    match filesystem::rename_path(permissions, &from, &to) {
        Ok(result) => match serde_json::to_value(&result) {
            Ok(data) => ToolResult::success(tool_id, data),
            Err(error) => ToolResult::failure(
                tool_id,
                "internal",
                format!("failed to serialize rename result: {error}"),
            ),
        },
        Err(error) => map_filesystem_error(tool_id, error),
    }
}

fn dispatch_delete_path(
    permissions: &PermissionManager,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let path = match parse_path_args(&invocation.arguments) {
        Ok(path) => path,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };

    match filesystem::delete_path(permissions, &path) {
        Ok(result) => match serde_json::to_value(&result) {
            Ok(data) => ToolResult::success(tool_id, data),
            Err(error) => ToolResult::failure(
                tool_id,
                "internal",
                format!("failed to serialize delete result: {error}"),
            ),
        },
        Err(error) => map_filesystem_error(tool_id, error),
    }
}

fn dispatch_open_path(
    permissions: &PermissionManager,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let path = match parse_path_args(&invocation.arguments) {
        Ok(path) => path,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };

    match filesystem::open_path(permissions, &path) {
        Ok(result) => match serde_json::to_value(&result) {
            Ok(data) => ToolResult::success(tool_id, data),
            Err(error) => ToolResult::failure(
                tool_id,
                "internal",
                format!("failed to serialize open result: {error}"),
            ),
        },
        Err(error) => map_filesystem_error(tool_id, error),
    }
}

fn map_filesystem_error(tool_id: &str, error: FilesystemError) -> ToolResult {
    ToolResult::failure(tool_id, error.code(), error.user_message())
}

/// Ollama-compatible tool schemas for the known filesystem tools.
pub fn known_tool_definitions() -> serde_json::Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": TOOL_LIST_DIRECTORY,
                "description": "List entries in a directory by path. Pilot enforces permissions and may prompt the user to allow access — call this tool even if access was not granted yet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Absolute path of the directory to list (relative paths are rejected)"
                        }
                    },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_READ_TEXT_FILE,
                "description": "Read a UTF-8 text file by path (max 1 MiB). Pilot enforces permissions and may prompt the user to allow access — call this tool even if access was not granted yet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Absolute path of the text file to read (relative paths are rejected)"
                        }
                    },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_SEARCH_FILES,
                "description": "Search for files and directories by name under an absolute root directory (case-insensitive substring match on names only, not contents). Results are bounded. Pilot enforces permissions and may prompt the user to allow access — call this tool even if access was not granted yet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "root": {
                            "type": "string",
                            "description": "Absolute directory path to search under (relative paths are rejected)"
                        },
                        "query": {
                            "type": "string",
                            "description": "Non-empty substring to match against file and directory names"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Max matches to return (backend caps the limit)"
                        }
                    },
                    "required": ["root", "query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_CREATE_TEXT_FILE,
                "description": "Create a new UTF-8 text file at path with the given content (max 1 MiB). Fails if the file already exists. Pilot enforces write permissions and may prompt the user to allow access — call this tool even if access was not granted yet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Absolute path of the text file to create (relative paths are rejected)"
                        },
                        "content": {
                            "type": "string",
                            "description": "Full UTF-8 text content to write (may be empty)"
                        }
                    },
                    "required": ["path", "content"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_WRITE_TEXT_FILE,
                "description": "Overwrite an existing UTF-8 text file at path with the given content (max 1 MiB). Fails if the file does not exist. Pilot enforces write permissions and may prompt the user to confirm the replace — call this tool even if access was not granted yet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Absolute path of the existing text file to overwrite (relative paths are rejected)"
                        },
                        "content": {
                            "type": "string",
                            "description": "Full UTF-8 text content that replaces the file (may be empty)"
                        }
                    },
                    "required": ["path", "content"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_RENAME_PATH,
                "description": "Rename or move a file from one absolute path to another within authorized folders. Fails if the destination already exists. Directories cannot be renamed. Pilot enforces write permissions and may prompt the user to allow access — call this tool even if access was not granted yet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "from": {
                            "type": "string",
                            "description": "Absolute path of the existing file to rename (relative paths are rejected)"
                        },
                        "to": {
                            "type": "string",
                            "description": "Absolute destination path (must not already exist; relative paths are rejected)"
                        }
                    },
                    "required": ["from", "to"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_DELETE_PATH,
                "description": "Delete a file at an absolute path. Directories cannot be deleted. Pilot enforces delete permissions and always prompts the user to confirm before deleting — call this tool even if access was not granted yet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Absolute path of the file to delete (relative paths are rejected)"
                        }
                    },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_OPEN_PATH,
                "description": "Open a file or folder with the operating system's default application. Pilot enforces read permissions and always prompts the user to confirm before opening — call this tool even if access was not granted yet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Absolute path of the file or folder to open (relative paths are rejected)"
                        }
                    },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_SAVE_MEMORY,
                "description": "Save an explicit persistent memory (title + body) in Pilot's local app storage. Use only when the user wants something remembered across sessions. Does not grant filesystem access.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "title": {
                            "type": "string",
                            "description": "Short memory title"
                        },
                        "body": {
                            "type": "string",
                            "description": "Memory details to retain"
                        }
                    },
                    "required": ["title", "body"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_RECALL_MEMORIES,
                "description": "Search previously saved memories by substring query (title/body). Returns a bounded list. Empty query returns recent memories. Does not grant filesystem access.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Substring to match; empty string lists recent memories"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Max results (backend caps the limit)"
                        }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_UPDATE_MEMORY,
                "description": "Update an existing memory by id with a new title and body. Does not grant filesystem access.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "Memory id from recall_memories or save_memory"
                        },
                        "title": {
                            "type": "string",
                            "description": "Updated title"
                        },
                        "body": {
                            "type": "string",
                            "description": "Updated body"
                        }
                    },
                    "required": ["id", "title", "body"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_DELETE_MEMORY,
                "description": "Delete a persistent memory by id. Does not grant filesystem access.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "Memory id to delete"
                        }
                    },
                    "required": ["id"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": TOOL_SCHEDULE_TASK,
                "description": "Schedule a one-shot background task to run later while Pilot is open. Pass a clear goal and run_at as either a future unix timestamp (seconds) or a relative delay in seconds (e.g. 120 = two minutes from now; max 7 days). Does not recur. Does not grant filesystem access — execution still requires directory permissions when tools run. Cap of 20 pending schedules.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "goal": {
                            "type": "string",
                            "description": "What Pilot should do when the task runs"
                        },
                        "run_at": {
                            "type": "integer",
                            "description": "Future unix timestamp in seconds, or relative delay in seconds (1..=604800)"
                        }
                    },
                    "required": ["goal", "run_at"]
                }
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::permissions::{FsOperation, PermissionManager};
    use crate::storage::Store;
    use crate::tools::is_app_owned_tool;

    fn temp_store() -> Store {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("pilot-tools-db-{nanos}.db"));
        Store::open(&path).expect("store")
    }

    fn dispatch_fs(permissions: &PermissionManager, invocation: &ToolInvocation) -> ToolResult {
        let mut store = temp_store();
        dispatch(permissions, &mut store, invocation)
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pilot-tools-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn invocation(tool_id: &str, path: &str) -> ToolInvocation {
        ToolInvocation {
            tool_id: tool_id.to_string(),
            arguments: json!({ "path": path }),
        }
    }

    fn write_invocation(tool_id: &str, path: &str, content: &str) -> ToolInvocation {
        ToolInvocation {
            tool_id: tool_id.to_string(),
            arguments: json!({ "path": path, "content": content }),
        }
    }

    #[test]
    fn list_and_read_through_dispatcher() {
        let root = temp_dir("ok");
        let notes = root.join("notes.txt");
        fs::write(&notes, "dispatcher-ok").expect("write");

        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");

        let list = dispatch_fs(
            &permissions,
            &invocation(TOOL_LIST_DIRECTORY, &root.to_string_lossy()),
        );
        assert!(list.success, "{list:?}");
        let list_data = list.data.expect("data");
        let entries = list_data["entries"].as_array().expect("entries");
        assert!(entries.iter().any(|entry| entry["name"] == "notes.txt"));

        let read = dispatch_fs(
            &permissions,
            &invocation(TOOL_READ_TEXT_FILE, &notes.to_string_lossy()),
        );
        assert!(read.success, "{read:?}");
        let read_data = read.data.expect("data");
        assert_eq!(read_data["content"], "dispatcher-ok");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_and_write_through_dispatcher() {
        let root = temp_dir("create-write");
        let notes = root.join("notes.txt");

        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");

        let create = dispatch_fs(
            &permissions,
            &write_invocation(TOOL_CREATE_TEXT_FILE, &notes.to_string_lossy(), "hello"),
        );
        assert!(create.success, "{create:?}");
        let create_data = create.data.expect("data");
        assert_eq!(create_data["action"], "created");
        assert_eq!(create_data["byteSize"], 5);
        assert_eq!(fs::read_to_string(&notes).expect("read"), "hello");

        let write = dispatch_fs(
            &permissions,
            &write_invocation(TOOL_WRITE_TEXT_FILE, &notes.to_string_lossy(), "updated"),
        );
        assert!(write.success, "{write:?}");
        let write_data = write.data.expect("data");
        assert_eq!(write_data["action"], "updated");
        assert_eq!(write_data["byteSize"], 7);
        assert_eq!(fs::read_to_string(&notes).expect("read"), "updated");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unknown_tool_rejected() {
        let permissions = PermissionManager::new();
        let result = dispatch_fs(
            &permissions,
            &ToolInvocation {
                tool_id: "shell_exec".to_string(),
                arguments: json!({ "command": "echo hi" }),
            },
        );
        assert!(!result.success);
        assert_eq!(result.error.expect("error").code, "unknown_tool");
    }

    #[test]
    fn malformed_arguments_never_hit_filesystem() {
        let root = temp_dir("malformed");
        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");
        permissions
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");

        let missing_path = dispatch_fs(
            &permissions,
            &ToolInvocation {
                tool_id: TOOL_READ_TEXT_FILE.to_string(),
                arguments: json!({}),
            },
        );
        assert!(!missing_path.success);
        assert_eq!(missing_path.error.expect("error").code, "invalid_arguments");

        let not_object = dispatch_fs(
            &permissions,
            &ToolInvocation {
                tool_id: TOOL_LIST_DIRECTORY.to_string(),
                arguments: json!("C:\\somewhere"),
            },
        );
        assert!(!not_object.success);
        assert_eq!(not_object.error.expect("error").code, "invalid_arguments");

        let empty_path = dispatch_fs(
            &permissions,
            &ToolInvocation {
                tool_id: TOOL_LIST_DIRECTORY.to_string(),
                arguments: json!({ "path": "   " }),
            },
        );
        assert!(!empty_path.success);
        assert_eq!(empty_path.error.expect("error").code, "invalid_arguments");

        let missing_content = dispatch_fs(
            &permissions,
            &ToolInvocation {
                tool_id: TOOL_CREATE_TEXT_FILE.to_string(),
                arguments: json!({ "path": root.join("a.txt").to_string_lossy() }),
            },
        );
        assert!(!missing_content.success);
        assert_eq!(
            missing_content.error.expect("error").code,
            "invalid_arguments"
        );
        assert!(!root.join("a.txt").exists());

        let empty_create_path = dispatch_fs(
            &permissions,
            &ToolInvocation {
                tool_id: TOOL_WRITE_TEXT_FILE.to_string(),
                arguments: json!({ "path": "  ", "content": "x" }),
            },
        );
        assert!(!empty_create_path.success);
        assert_eq!(
            empty_create_path.error.expect("error").code,
            "invalid_arguments"
        );

        let relative = dispatch_fs(
            &permissions,
            &invocation(TOOL_LIST_DIRECTORY, "Documents/notes"),
        );
        assert!(!relative.success);
        assert!(relative.data.is_none());
        let relative_error = relative.error.expect("error");
        assert_eq!(relative_error.code, "invalid_arguments");
        assert!(
            relative_error.message.contains("absolute"),
            "{}",
            relative_error.message
        );

        let relative_write = dispatch_fs(
            &permissions,
            &write_invocation(TOOL_CREATE_TEXT_FILE, "out.txt", "x"),
        );
        assert!(!relative_write.success);
        assert_eq!(
            relative_write.error.expect("error").code,
            "invalid_arguments"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn tool_path_parameters_require_absolute() {
        let defs = known_tool_definitions();
        for item in defs.as_array().expect("array") {
            let props = &item["function"]["parameters"]["properties"];
            if props.get("path").is_none() {
                continue;
            }
            let path_desc = props["path"]["description"]
                .as_str()
                .expect("path description");
            assert!(
                path_desc.to_lowercase().contains("absolute"),
                "path param should require absolute: {path_desc}"
            );
            assert!(
                !path_desc.to_lowercase().contains("or relative"),
                "path param should not invite relative paths: {path_desc}"
            );
        }
    }

    #[test]
    fn denial_returns_structured_error() {
        let root = temp_dir("deny");
        fs::write(root.join("a.txt"), "secret").expect("write");
        let permissions = PermissionManager::new();

        let result = dispatch_fs(
            &permissions,
            &invocation(TOOL_READ_TEXT_FILE, &root.join("a.txt").to_string_lossy()),
        );
        assert!(!result.success);
        assert!(result.data.is_none());
        assert_eq!(result.error.expect("error").code, "permission_required");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_denied_with_read_only_grant() {
        let root = temp_dir("create-readonly");
        let target = root.join("notes.txt");

        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, FsOperation::Read)
            .expect("grant read");

        let result = dispatch_fs(
            &permissions,
            &write_invocation(TOOL_CREATE_TEXT_FILE, &target.to_string_lossy(), "x"),
        );
        assert!(!result.success);
        assert!(result.data.is_none());
        assert_eq!(result.error.expect("error").code, "permission_required");
        assert!(!target.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_rejects_already_exists() {
        let root = temp_dir("create-exists");
        let target = root.join("notes.txt");
        fs::write(&target, "keep").expect("seed");

        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");

        let result = dispatch_fs(
            &permissions,
            &write_invocation(TOOL_CREATE_TEXT_FILE, &target.to_string_lossy(), "new"),
        );
        assert!(!result.success);
        assert_eq!(result.error.expect("error").code, "already_exists");
        assert_eq!(fs::read_to_string(&target).expect("read"), "keep");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_rejects_missing_file() {
        let root = temp_dir("write-missing");
        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");

        let result = dispatch_fs(
            &permissions,
            &write_invocation(
                TOOL_WRITE_TEXT_FILE,
                &root.join("nope.txt").to_string_lossy(),
                "x",
            ),
        );
        assert!(!result.success);
        assert_eq!(result.error.expect("error").code, "not_found");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_outside_boundary_rejected() {
        let root = temp_dir("write-bound-root");
        let outside = temp_dir("write-bound-out");
        let secret = outside.join("leak.txt");
        fs::write(&secret, "keep").expect("seed");

        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, FsOperation::Write)
            .expect("grant write");

        let result = dispatch_fs(
            &permissions,
            &write_invocation(TOOL_WRITE_TEXT_FILE, &secret.to_string_lossy(), "changed"),
        );
        assert!(!result.success);
        assert!(result.data.is_none());
        assert_eq!(result.error.expect("error").code, "permission_required");
        assert_eq!(fs::read_to_string(&secret).expect("read"), "keep");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn explicit_deny_rule() {
        let root = temp_dir("explicit");
        let secret = root.join("secret");
        fs::create_dir_all(&secret).expect("secret");
        fs::write(secret.join("x.txt"), "nope").expect("write");

        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");
        permissions
            .deny_directory(&secret, FsOperation::Read)
            .expect("deny");

        let result = dispatch_fs(
            &permissions,
            &invocation(TOOL_READ_TEXT_FILE, &secret.join("x.txt").to_string_lossy()),
        );
        assert!(!result.success);
        assert_eq!(result.error.expect("error").code, "permission_denied");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn outside_boundary_rejected() {
        let root = temp_dir("bound-root");
        let outside = temp_dir("bound-out");
        let secret = outside.join("leak.txt");
        fs::write(&secret, "leak").expect("write");

        let mut permissions = PermissionManager::new();
        permissions
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");

        let result = dispatch_fs(
            &permissions,
            &invocation(TOOL_READ_TEXT_FILE, &secret.to_string_lossy()),
        );
        assert!(!result.success);
        assert!(result.data.is_none());
        assert_eq!(result.error.expect("error").code, "permission_required");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn known_tool_definitions_cover_all_tools() {
        let defs = known_tool_definitions();
        let names: Vec<&str> = defs
            .as_array()
            .expect("array")
            .iter()
            .map(|item| item["function"]["name"].as_str().expect("name"))
            .collect();
        assert!(names.contains(&TOOL_LIST_DIRECTORY));
        assert!(names.contains(&TOOL_READ_TEXT_FILE));
        assert!(names.contains(&TOOL_SEARCH_FILES));
        assert!(names.contains(&TOOL_CREATE_TEXT_FILE));
        assert!(names.contains(&TOOL_WRITE_TEXT_FILE));
        assert!(names.contains(&TOOL_RENAME_PATH));
        assert!(names.contains(&TOOL_DELETE_PATH));
        assert!(names.contains(&TOOL_OPEN_PATH));
        assert!(names.contains(&TOOL_SAVE_MEMORY));
        assert!(names.contains(&TOOL_RECALL_MEMORIES));
        assert!(names.contains(&TOOL_UPDATE_MEMORY));
        assert!(names.contains(&TOOL_DELETE_MEMORY));
        assert!(names.contains(&TOOL_SCHEDULE_TASK));
        assert_eq!(names.len(), 13);
    }

    #[test]
    fn schedule_task_creates_pending_and_rejects_past() {
        let manager = PermissionManager::new();
        let mut store = temp_store();
        let future = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_secs() as i64
            + 3600;

        let ok = dispatch(
            &manager,
            &mut store,
            &ToolInvocation {
                tool_id: TOOL_SCHEDULE_TASK.to_string(),
                arguments: json!({
                    "goal": "List the notes folder",
                    "run_at": future
                }),
            },
        );
        assert!(ok.success, "{ok:?}");
        let tasks = store.list_tasks().expect("list");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].kind, crate::storage::TaskKind::Scheduled);
        assert_eq!(tasks[0].status, crate::storage::TaskStatus::Pending);
        assert_eq!(tasks[0].run_at, Some(future));

        let relative = dispatch(
            &manager,
            &mut store,
            &ToolInvocation {
                tool_id: TOOL_SCHEDULE_TASK.to_string(),
                arguments: json!({
                    "goal": "List again in two minutes",
                    "run_at": 120
                }),
            },
        );
        assert!(relative.success, "{relative:?}");
        let tasks = store.list_tasks().expect("list");
        assert_eq!(tasks.len(), 2);
        let rel_run = tasks[1].run_at.expect("run_at");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_secs() as i64;
        assert!(rel_run >= now + 119, "expected ~now+120, got {rel_run} now={now}");
        assert!(rel_run <= now + 121);

        let past = dispatch(
            &manager,
            &mut store,
            &ToolInvocation {
                tool_id: TOOL_SCHEDULE_TASK.to_string(),
                arguments: json!({
                    "goal": "too late",
                    "run_at": 1_700_000_000
                }),
            },
        );
        assert!(!past.success);
        let err = past.error.expect("err");
        assert_eq!(err.code, "invalid_arguments");
        assert!(
            err.message.contains("got 1700000000") && err.message.contains("now "),
            "{}",
            err.message
        );
    }

    #[test]
    fn open_path_rejects_relative_and_requires_read() {
        let root = temp_dir("open-tool");
        let target = root.join("a.txt");
        fs::write(&target, "x").expect("seed");
        let manager = PermissionManager::new();

        let relative = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_OPEN_PATH.to_string(),
                arguments: json!({ "path": "relative.txt" }),
            },
        );
        assert!(!relative.success);
        assert_eq!(relative.error.expect("error").code, "invalid_arguments");

        let denied = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_OPEN_PATH.to_string(),
                arguments: json!({ "path": target.to_string_lossy() }),
            },
        );
        assert!(!denied.success);
        assert_eq!(denied.error.expect("error").code, "permission_required");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_and_delete_tools_succeed_and_respect_permissions() {
        let root = temp_dir("rename-delete-tools");
        let from = root.join("old.txt");
        let to = root.join("new.txt");
        fs::write(&from, "move-me").expect("seed");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Write)
            .expect("write");
        manager
            .grant_directory(&root, FsOperation::Delete)
            .expect("delete");

        let renamed = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_RENAME_PATH.to_string(),
                arguments: json!({
                    "from": from.to_string_lossy(),
                    "to": to.to_string_lossy()
                }),
            },
        );
        assert!(renamed.success, "{renamed:?}");
        assert!(!from.exists());
        assert!(to.exists());

        let deleted = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_DELETE_PATH.to_string(),
                arguments: json!({ "path": to.to_string_lossy() }),
            },
        );
        assert!(deleted.success, "{deleted:?}");
        assert!(!to.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_rejects_relative_and_delete_without_grant() {
        let root = temp_dir("rename-delete-deny");
        let target = root.join("a.txt");
        fs::write(&target, "x").expect("seed");

        let manager = PermissionManager::new();
        let relative = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_RENAME_PATH.to_string(),
                arguments: json!({ "from": "a.txt", "to": "b.txt" }),
            },
        );
        assert!(!relative.success);
        assert_eq!(relative.error.expect("error").code, "invalid_arguments");

        let no_delete = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_DELETE_PATH.to_string(),
                arguments: json!({ "path": target.to_string_lossy() }),
            },
        );
        assert!(!no_delete.success);
        assert_eq!(
            no_delete.error.expect("error").code,
            "permission_required"
        );
        assert!(target.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn search_files_succeeds_and_rejects_bad_args() {
        let root = temp_dir("search-tool");
        fs::create_dir_all(root.join("docs")).expect("docs");
        fs::write(root.join("docs").join("agenda.txt"), "x").expect("write");

        let mut manager = PermissionManager::new();
        manager
            .grant_directory(&root, FsOperation::Read)
            .expect("grant");

        let ok = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_SEARCH_FILES.to_string(),
                arguments: json!({
                    "root": root.to_string_lossy(),
                    "query": "agenda"
                }),
            },
        );
        assert!(ok.success, "{ok:?}");
        let data = ok.data.expect("data");
        assert_eq!(data["count"], 1);
        assert_eq!(data["truncated"], false);

        let empty_query = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_SEARCH_FILES.to_string(),
                arguments: json!({
                    "root": root.to_string_lossy(),
                    "query": "  "
                }),
            },
        );
        assert!(!empty_query.success);
        assert_eq!(
            empty_query.error.expect("error").code,
            "invalid_arguments"
        );

        let relative = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_SEARCH_FILES.to_string(),
                arguments: json!({
                    "root": "relative/docs",
                    "query": "agenda"
                }),
            },
        );
        assert!(!relative.success);
        assert_eq!(relative.error.expect("error").code, "invalid_arguments");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn search_files_permission_denied_without_grant() {
        let root = temp_dir("search-denied");
        fs::write(root.join("a.txt"), "x").expect("write");
        let manager = PermissionManager::new();

        let result = dispatch_fs(
            &manager,
            &ToolInvocation {
                tool_id: TOOL_SEARCH_FILES.to_string(),
                arguments: json!({
                    "root": root.to_string_lossy(),
                    "query": "a"
                }),
            },
        );
        assert!(!result.success);
        assert_eq!(result.error.expect("error").code, "permission_required");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn tool_descriptions_do_not_imply_preauthorization() {
        let defs = known_tool_definitions();
        for item in defs.as_array().expect("array") {
            let name = item["function"]["name"].as_str().expect("name");
            let description = item["function"]["description"]
                .as_str()
                .expect("description");
            assert!(
                !description.to_lowercase().contains("authorized directory"),
                "description should not imply access must already be granted: {description}"
            );
            if is_app_owned_tool(name) {
                assert!(
                    description.to_lowercase().contains("does not grant filesystem"),
                    "app-owned tool should deny FS grant implication: {description}"
                );
            } else {
                assert!(
                    description.to_lowercase().contains("prompt"),
                    "description should mention user prompting: {description}"
                );
            }
        }
    }

    #[test]
    fn memory_tools_crud_and_bounded_recall() {
        let permissions = PermissionManager::new();
        let mut store = temp_store();

        let save = dispatch(
            &permissions,
            &mut store,
            &ToolInvocation {
                tool_id: TOOL_SAVE_MEMORY.to_string(),
                arguments: json!({
                    "title": "Editor",
                    "body": "User prefers Neovim"
                }),
            },
        );
        assert!(save.success, "{save:?}");
        let id = save.data.as_ref().expect("data")["id"]
            .as_str()
            .expect("id")
            .to_string();

        let recall = dispatch(
            &permissions,
            &mut store,
            &ToolInvocation {
                tool_id: TOOL_RECALL_MEMORIES.to_string(),
                arguments: json!({ "query": "neovim", "limit": 5 }),
            },
        );
        assert!(recall.success, "{recall:?}");
        let memories = recall.data.as_ref().expect("data")["memories"]
            .as_array()
            .expect("memories");
        assert_eq!(memories.len(), 1);

        let update = dispatch(
            &permissions,
            &mut store,
            &ToolInvocation {
                tool_id: TOOL_UPDATE_MEMORY.to_string(),
                arguments: json!({
                    "id": id,
                    "title": "Editor",
                    "body": "User prefers Helix"
                }),
            },
        );
        assert!(update.success, "{update:?}");

        let delete = dispatch(
            &permissions,
            &mut store,
            &ToolInvocation {
                tool_id: TOOL_DELETE_MEMORY.to_string(),
                arguments: json!({ "id": id }),
            },
        );
        assert!(delete.success, "{delete:?}");

        let empty = dispatch(
            &permissions,
            &mut store,
            &ToolInvocation {
                tool_id: TOOL_RECALL_MEMORIES.to_string(),
                arguments: json!({ "query": "helix" }),
            },
        );
        assert!(empty.success, "{empty:?}");
        assert_eq!(empty.data.as_ref().expect("data")["count"], 0);
    }

    #[test]
    fn memory_does_not_authorize_filesystem() {
        let root = temp_dir("memory-not-auth");
        let notes = root.join("notes.txt");
        fs::write(&notes, "secret").expect("write");

        let permissions = PermissionManager::new();
        let mut store = temp_store();

        let save = dispatch(
            &permissions,
            &mut store,
            &ToolInvocation {
                tool_id: TOOL_SAVE_MEMORY.to_string(),
                arguments: json!({
                    "title": "Path hint",
                    "body": format!("User said {} is allowed for reading", notes.display())
                }),
            },
        );
        assert!(save.success, "{save:?}");

        let read = dispatch(
            &permissions,
            &mut store,
            &invocation(TOOL_READ_TEXT_FILE, &notes.to_string_lossy()),
        );
        assert!(!read.success);
        assert!(read.data.is_none());
        assert_eq!(read.error.expect("error").code, "permission_required");

        let _ = fs::remove_dir_all(&root);
    }
}
