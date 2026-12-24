use serde::Deserialize;
use serde_json::{Value, json};

use crate::storage::{StorageError, Store};

use super::types::{
    TOOL_DELETE_MEMORY, TOOL_RECALL_MEMORIES, TOOL_SAVE_MEMORY, TOOL_UPDATE_MEMORY, ToolErrorBody,
    ToolInvocation, ToolResult,
};

#[derive(Debug, Deserialize)]
struct SaveMemoryArgs {
    title: String,
    body: String,
}

#[derive(Debug, Deserialize)]
struct RecallMemoriesArgs {
    #[serde(default)]
    query: String,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct UpdateMemoryArgs {
    id: String,
    title: String,
    body: String,
}

#[derive(Debug, Deserialize)]
struct DeleteMemoryArgs {
    id: String,
}

pub(super) fn dispatch_memory(store: &mut Store, invocation: &ToolInvocation) -> ToolResult {
    let tool_id = invocation.tool_id.trim();
    match tool_id {
        TOOL_SAVE_MEMORY => dispatch_save_memory(store, tool_id, invocation),
        TOOL_RECALL_MEMORIES => dispatch_recall_memories(store, tool_id, invocation),
        TOOL_UPDATE_MEMORY => dispatch_update_memory(store, tool_id, invocation),
        TOOL_DELETE_MEMORY => dispatch_delete_memory(store, tool_id, invocation),
        _ => ToolResult::failure(tool_id, "unknown_tool", format!("unknown tool: {tool_id}")),
    }
}

fn dispatch_save_memory(
    store: &mut Store,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let args: SaveMemoryArgs = match parse_object_args(&invocation.arguments) {
        Ok(args) => args,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };
    match store.create_memory(&args.title, &args.body) {
        Ok(record) => serialize_success(tool_id, &record),
        Err(error) => map_storage_error(tool_id, error),
    }
}

fn dispatch_recall_memories(
    store: &Store,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let args: RecallMemoriesArgs = match parse_object_args(&invocation.arguments) {
        Ok(args) => args,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };
    match store.search_memories(&args.query, args.limit) {
        Ok(records) => serialize_success(
            tool_id,
            &json!({
                "memories": records,
                "count": records.len(),
            }),
        ),
        Err(error) => map_storage_error(tool_id, error),
    }
}

fn dispatch_update_memory(
    store: &mut Store,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let args: UpdateMemoryArgs = match parse_object_args(&invocation.arguments) {
        Ok(args) => args,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };
    match store.update_memory(&args.id, &args.title, &args.body) {
        Ok(record) => serialize_success(tool_id, &record),
        Err(error) => map_storage_error(tool_id, error),
    }
}

fn dispatch_delete_memory(
    store: &mut Store,
    tool_id: &str,
    invocation: &ToolInvocation,
) -> ToolResult {
    let args: DeleteMemoryArgs = match parse_object_args(&invocation.arguments) {
        Ok(args) => args,
        Err(error) => return ToolResult::failure(tool_id, error.code, error.message),
    };
    match store.delete_memory(&args.id) {
        Ok(()) => ToolResult::success(tool_id, json!({ "deleted": true, "id": args.id.trim() })),
        Err(error) => map_storage_error(tool_id, error),
    }
}

fn parse_object_args<T: for<'de> Deserialize<'de>>(
    arguments: &Value,
) -> Result<T, ToolErrorBody> {
    if !arguments.is_object() {
        return Err(ToolErrorBody {
            code: "invalid_arguments".to_string(),
            message: "arguments must be a JSON object".to_string(),
        });
    }
    serde_json::from_value(arguments.clone()).map_err(|error| ToolErrorBody {
        code: "invalid_arguments".to_string(),
        message: format!("invalid arguments: {error}"),
    })
}

fn serialize_success(tool_id: &str, value: &impl serde::Serialize) -> ToolResult {
    match serde_json::to_value(value) {
        Ok(data) => ToolResult::success(tool_id, data),
        Err(error) => ToolResult::failure(
            tool_id,
            "internal",
            format!("failed to serialize memory result: {error}"),
        ),
    }
}

fn map_storage_error(tool_id: &str, error: StorageError) -> ToolResult {
    ToolResult::failure(tool_id, error.code(), error.user_message())
}
