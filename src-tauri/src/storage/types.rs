use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::permissions::{DirectoryGrant, FsOperation, RuleEffect};

/// Persisted conversation message (user/assistant transcript only).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct StoredMessage {
    pub id: String,
    /// `"user"` or `"assistant"`.
    pub role: String,
    pub content: String,
}

/// How a durable task was created.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub enum TaskKind {
    Foreground,
    Scheduled,
}

/// Durable task lifecycle status (Phase 8).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub enum TaskStatus {
    Pending,
    Running,
    WaitingAuth,
    Paused,
    Completed,
    Partial,
    Failed,
    Cancelled,
    Interrupted,
}

/// One persisted tool step for a durable task.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct StoredTaskStep {
    pub id: String,
    pub task_id: String,
    pub tool_id: String,
    pub success: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub created_at: i64,
    pub sort_index: i64,
}

/// Pending Allow/Deny payload while a durable task is `waiting_auth`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct PendingApproval {
    pub approval_id: String,
    pub tool_id: String,
    #[ts(type = "Record<string, unknown>")]
    pub arguments: Value,
    pub prompt: String,
    pub operation: FsOperation,
}

/// Durable task record. `steps` is empty on list; filled by [`super::Store::get_task`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct StoredTask {
    pub id: String,
    pub kind: TaskKind,
    pub goal: String,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_approval: Option<PendingApproval>,
    pub tools_succeeded: u32,
    pub tools_failed: u32,
    pub model_turns: u32,
    pub created_at: i64,
    pub updated_at: i64,
    pub steps: Vec<StoredTaskStep>,
}

/// Arguments for creating a durable task row.
#[derive(Debug, Clone)]
pub struct CreateTaskParams<'a> {
    pub kind: TaskKind,
    pub goal: &'a str,
    pub status: TaskStatus,
    pub run_at: Option<i64>,
    pub request_id: Option<&'a str>,
}

/// Arguments for appending a tool step.
#[derive(Debug, Clone)]
pub struct AppendTaskStepParams<'a> {
    pub tool_id: &'a str,
    pub success: bool,
    pub summary: &'a str,
    pub path: Option<&'a str>,
}

/// Re-export permission grant shape used for durable directory rules.
pub type StoredDirectoryGrant = DirectoryGrant;

impl TaskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Foreground => "foreground",
            Self::Scheduled => "scheduled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "foreground" => Some(Self::Foreground),
            "scheduled" => Some(Self::Scheduled),
            _ => None,
        }
    }
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::WaitingAuth => "waiting_auth",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "waiting_auth" => Some(Self::WaitingAuth),
            "paused" => Some(Self::Paused),
            "completed" => Some(Self::Completed),
            "partial" => Some(Self::Partial),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            "interrupted" => Some(Self::Interrupted),
            _ => None,
        }
    }
}

pub(crate) fn fs_operation_as_str(operation: FsOperation) -> &'static str {
    match operation {
        FsOperation::Read => "read",
        FsOperation::Write => "write",
        FsOperation::Delete => "delete",
    }
}

pub(crate) fn fs_operation_parse(value: &str) -> Option<FsOperation> {
    match value {
        "read" => Some(FsOperation::Read),
        "write" => Some(FsOperation::Write),
        "delete" => Some(FsOperation::Delete),
        _ => None,
    }
}

pub(crate) fn rule_effect_as_str(effect: RuleEffect) -> &'static str {
    match effect {
        RuleEffect::Allow => "allow",
        RuleEffect::Deny => "deny",
    }
}

pub(crate) fn rule_effect_parse(value: &str) -> Option<RuleEffect> {
    match value {
        "allow" => Some(RuleEffect::Allow),
        "deny" => Some(RuleEffect::Deny),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct ConversationSnapshot {
    pub messages: Vec<StoredMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct ReplaceConversationRequest {
    pub messages: Vec<StoredMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct MemoryRecord {
    pub id: String,
    pub title: String,
    pub body: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct CreateMemoryRequest {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct UpdateMemoryRequest {
    pub id: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct DeleteMemoryRequest {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "storage/")]
pub struct SearchMemoriesRequest {
    pub query: String,
    /// Max results (capped by the backend).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}
