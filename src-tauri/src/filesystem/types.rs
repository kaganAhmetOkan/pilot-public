use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Maximum text-file size the read tool will load (1 MiB).
pub const MAX_TEXT_FILE_BYTES: u64 = 1024 * 1024;

/// Default / maximum number of `search_files` matches returned.
pub const DEFAULT_SEARCH_LIMIT: usize = 100;
pub const MAX_SEARCH_LIMIT: usize = 100;

/// Maximum directory depth walked by `search_files` (root = depth 0).
pub const MAX_SEARCH_DEPTH: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub struct DirEntryInfo {
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub struct DirectoryListing {
    pub path: String,
    pub entries: Vec<DirEntryInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub struct TextFileContents {
    pub path: String,
    pub content: String,
    #[ts(type = "number")]
    pub byte_size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub enum TextFileWriteAction {
    Created,
    Updated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub struct TextFileWriteResult {
    pub path: String,
    #[ts(type = "number")]
    pub byte_size: u64,
    pub action: TextFileWriteAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub struct SearchMatch {
    pub path: String,
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub struct FileSearchResult {
    pub root: String,
    pub query: String,
    pub matches: Vec<SearchMatch>,
    pub truncated: bool,
    #[ts(type = "number")]
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub struct RenamePathResult {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub struct DeletePathResult {
    pub path: String,
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "filesystem/")]
pub struct OpenPathResult {
    pub path: String,
    pub opened: bool,
}
