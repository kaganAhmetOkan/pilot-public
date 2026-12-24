use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use tauri::{AppHandle, Manager};

use super::error::StorageError;
use super::types::{
    AppendTaskStepParams, ConversationSnapshot, CreateTaskParams, MemoryRecord, PendingApproval,
    StoredDirectoryGrant, StoredMessage, StoredTask, StoredTaskStep, TaskKind, TaskStatus,
    fs_operation_as_str, fs_operation_parse, rule_effect_as_str, rule_effect_parse,
};
use crate::permissions::DirectoryGrant;

pub const DEFAULT_CONVERSATION_ID: &str = "default";
pub const DB_FILE_NAME: &str = "pilot.db";
pub const DEFAULT_MEMORY_SEARCH_LIMIT: u32 = 5;
pub const MAX_MEMORY_SEARCH_LIMIT: u32 = 20;

/// Durable local store (SQLite) for conversation, memories, grants, and tasks.
pub struct Store {
    conn: Connection,
    #[allow(dead_code)] // Exposed via db_path(); kept for diagnostics/tests.
    db_path: PathBuf,
}

impl Store {
    /// Open (or create) a database at an absolute path. Creates parent dirs.
    ///
    /// Callers must supply an absolute path. Production uses
    /// [`Self::open_in_app_data`]; tests may use a temp directory.
    pub fn open(db_path: &Path) -> Result<Self, StorageError> {
        if !db_path.is_absolute() {
            return Err(StorageError::RelativePath(db_path.to_path_buf()));
        }

        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| StorageError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let conn = Connection::open(db_path).map_err(|source| StorageError::Open {
            path: db_path.to_path_buf(),
            source,
        })?;
        conn.pragma_update(None, "foreign_keys", true)?;

        let store = Self {
            conn,
            db_path: db_path.to_path_buf(),
        };
        store.migrate()?;
        store.ensure_default_conversation()?;
        Ok(store)
    }

    /// Open the database under the OS app data directory (never cwd/repo).
    pub fn open_in_app_data(app: &AppHandle) -> Result<Self, StorageError> {
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|error| StorageError::AppDataDir(error.to_string()))?;
        Self::open(&dir.join(DB_FILE_NAME))
    }

    #[allow(dead_code)] // Used by path-location tests and Session 2 callers.
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    fn migrate(&self) -> Result<(), StorageError> {
        let version: i32 = self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?;

        if version < 1 {
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS conversations (
                    id TEXT PRIMARY KEY NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS messages (
                    id TEXT PRIMARY KEY NOT NULL,
                    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                    role TEXT NOT NULL,
                    content TEXT NOT NULL,
                    sort_index INTEGER NOT NULL,
                    created_at INTEGER NOT NULL
                );

                CREATE INDEX IF NOT EXISTS idx_messages_conversation
                    ON messages(conversation_id, sort_index);

                PRAGMA user_version = 1;
                ",
            )?;
        }

        let version: i32 = self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?;

        if version < 2 {
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS memories (
                    id TEXT PRIMARY KEY NOT NULL,
                    title TEXT NOT NULL,
                    body TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE INDEX IF NOT EXISTS idx_memories_updated
                    ON memories(updated_at DESC);

                PRAGMA user_version = 2;
                ",
            )?;
        }

        let version: i32 = self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?;

        if version < 3 {
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS directory_grants (
                    id TEXT PRIMARY KEY NOT NULL,
                    path TEXT NOT NULL,
                    operation TEXT NOT NULL,
                    effect TEXT NOT NULL
                );

                CREATE INDEX IF NOT EXISTS idx_directory_grants_path
                    ON directory_grants(path);

                CREATE TABLE IF NOT EXISTS tasks (
                    id TEXT PRIMARY KEY NOT NULL,
                    kind TEXT NOT NULL,
                    goal TEXT NOT NULL,
                    status TEXT NOT NULL,
                    run_at INTEGER,
                    request_id TEXT,
                    last_error TEXT,
                    tools_succeeded INTEGER NOT NULL DEFAULT 0,
                    tools_failed INTEGER NOT NULL DEFAULT 0,
                    model_turns INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE INDEX IF NOT EXISTS idx_tasks_status_updated
                    ON tasks(status, updated_at DESC);

                CREATE INDEX IF NOT EXISTS idx_tasks_run_at
                    ON tasks(run_at);

                CREATE TABLE IF NOT EXISTS task_steps (
                    id TEXT PRIMARY KEY NOT NULL,
                    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                    tool_id TEXT NOT NULL,
                    success INTEGER NOT NULL,
                    summary TEXT NOT NULL,
                    path TEXT,
                    created_at INTEGER NOT NULL,
                    sort_index INTEGER NOT NULL
                );

                CREATE INDEX IF NOT EXISTS idx_task_steps_task
                    ON task_steps(task_id, sort_index);

                PRAGMA user_version = 3;
                ",
            )?;
        }

        let version: i32 = self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?;

        if version < 4 {
            self.conn.execute_batch(
                "
                ALTER TABLE tasks ADD COLUMN pending_approval TEXT;

                PRAGMA user_version = 4;
                ",
            )?;
        }

        Ok(())
    }

    fn ensure_default_conversation(&self) -> Result<(), StorageError> {
        let now = now_secs();
        self.conn.execute(
            "INSERT OR IGNORE INTO conversations (id, updated_at) VALUES (?1, ?2)",
            params![DEFAULT_CONVERSATION_ID, now],
        )?;
        Ok(())
    }

    pub fn get_conversation(&self) -> Result<ConversationSnapshot, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, role, content FROM messages
             WHERE conversation_id = ?1
             ORDER BY sort_index ASC",
        )?;
        let rows = stmt.query_map(params![DEFAULT_CONVERSATION_ID], |row| {
            Ok(StoredMessage {
                id: row.get(0)?,
                role: row.get(1)?,
                content: row.get(2)?,
            })
        })?;

        let mut messages = Vec::new();
        for row in rows {
            messages.push(row?);
        }
        Ok(ConversationSnapshot { messages })
    }

    pub fn replace_conversation(
        &mut self,
        messages: &[StoredMessage],
    ) -> Result<ConversationSnapshot, StorageError> {
        for message in messages {
            validate_stored_message(message)?;
        }

        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM messages WHERE conversation_id = ?1",
            params![DEFAULT_CONVERSATION_ID],
        )?;

        let now = now_secs();
        {
            let mut insert = tx.prepare(
                "INSERT INTO messages (id, conversation_id, role, content, sort_index, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (index, message) in messages.iter().enumerate() {
                insert.execute(params![
                    message.id,
                    DEFAULT_CONVERSATION_ID,
                    message.role,
                    message.content,
                    index as i64,
                    now,
                ])?;
            }
        }

        tx.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now, DEFAULT_CONVERSATION_ID],
        )?;
        tx.commit()?;

        self.get_conversation()
    }

    pub fn clear_conversation(&mut self) -> Result<(), StorageError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM messages WHERE conversation_id = ?1",
            params![DEFAULT_CONVERSATION_ID],
        )?;
        tx.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now_secs(), DEFAULT_CONVERSATION_ID],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_memories(&self) -> Result<Vec<MemoryRecord>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, body, created_at, updated_at FROM memories
             ORDER BY updated_at DESC, created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(MemoryRecord {
                id: row.get(0)?,
                title: row.get(1)?,
                body: row.get(2)?,
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?;

        let mut memories = Vec::new();
        for row in rows {
            memories.push(row?);
        }
        Ok(memories)
    }

    pub fn create_memory(
        &mut self,
        title: &str,
        body: &str,
    ) -> Result<MemoryRecord, StorageError> {
        let title = require_non_empty(title, StorageError::EmptyMemoryTitle)?;
        let body = require_non_empty(body, StorageError::EmptyMemoryBody)?;
        let id = new_id();
        let now = now_secs();
        self.conn.execute(
            "INSERT INTO memories (id, title, body, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, title, body, now, now],
        )?;
        self.get_memory(&id)
    }

    pub fn update_memory(
        &mut self,
        id: &str,
        title: &str,
        body: &str,
    ) -> Result<MemoryRecord, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyMemoryId)?;
        let title = require_non_empty(title, StorageError::EmptyMemoryTitle)?;
        let body = require_non_empty(body, StorageError::EmptyMemoryBody)?;
        let now = now_secs();
        let updated = self.conn.execute(
            "UPDATE memories SET title = ?1, body = ?2, updated_at = ?3 WHERE id = ?4",
            params![title, body, now, id],
        )?;
        if updated == 0 {
            return Err(StorageError::MemoryNotFound(id.to_string()));
        }
        self.get_memory(id)
    }

    pub fn delete_memory(&mut self, id: &str) -> Result<(), StorageError> {
        let id = require_non_empty(id, StorageError::EmptyMemoryId)?;
        let deleted = self
            .conn
            .execute("DELETE FROM memories WHERE id = ?1", params![id])?;
        if deleted == 0 {
            return Err(StorageError::MemoryNotFound(id.to_string()));
        }
        Ok(())
    }

    pub fn get_memory(&self, id: &str) -> Result<MemoryRecord, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyMemoryId)?;
        self.conn
            .query_row(
                "SELECT id, title, body, created_at, updated_at FROM memories WHERE id = ?1",
                params![id],
                |row| {
                    Ok(MemoryRecord {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        body: row.get(2)?,
                        created_at: row.get(3)?,
                        updated_at: row.get(4)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| StorageError::MemoryNotFound(id.to_string()))
    }

    /// Case-insensitive substring match over title and body. Bounded results.
    pub fn search_memories(
        &self,
        query: &str,
        limit: Option<u32>,
    ) -> Result<Vec<MemoryRecord>, StorageError> {
        let limit = limit
            .unwrap_or(DEFAULT_MEMORY_SEARCH_LIMIT)
            .clamp(1, MAX_MEMORY_SEARCH_LIMIT);
        let trimmed = query.trim();
        if trimmed.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT id, title, body, created_at, updated_at FROM memories
                 ORDER BY updated_at DESC, created_at DESC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], memory_from_row)?;
            return collect_memories(rows);
        }

        let pattern = format!("%{}%", escape_like(trimmed));
        let mut stmt = self.conn.prepare(
            "SELECT id, title, body, created_at, updated_at FROM memories
             WHERE lower(title) LIKE lower(?1) ESCAPE '\\'
                OR lower(body) LIKE lower(?1) ESCAPE '\\'
             ORDER BY updated_at DESC, created_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![pattern, limit], memory_from_row)?;
        collect_memories(rows)
    }

    // --- Directory grants (standing rules; one-shots are never stored) ---

    pub fn list_directory_grants(&self) -> Result<Vec<StoredDirectoryGrant>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, path, operation, effect FROM directory_grants ORDER BY path ASC, id ASC",
        )?;
        let rows = stmt.query_map([], grant_from_row)?;
        let mut grants = Vec::new();
        for row in rows {
            grants.push(row?);
        }
        Ok(grants)
    }

    pub fn upsert_directory_grant(&mut self, grant: &DirectoryGrant) -> Result<(), StorageError> {
        let id = require_non_empty(&grant.id, StorageError::EmptyGrantId)?;
        let path = require_non_empty(&grant.path, StorageError::EmptyGrantPath)?;
        self.conn.execute(
            "INSERT INTO directory_grants (id, path, operation, effect)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
                path = excluded.path,
                operation = excluded.operation,
                effect = excluded.effect",
            params![
                id,
                path,
                fs_operation_as_str(grant.operation),
                rule_effect_as_str(grant.effect),
            ],
        )?;
        Ok(())
    }

    pub fn delete_directory_grant(&mut self, id: &str) -> Result<(), StorageError> {
        let id = require_non_empty(id, StorageError::EmptyGrantId)?;
        let deleted = self
            .conn
            .execute("DELETE FROM directory_grants WHERE id = ?1", params![id])?;
        if deleted == 0 {
            return Err(StorageError::GrantNotFound(id.to_string()));
        }
        Ok(())
    }

    // --- Durable tasks ---

    pub fn create_task(&mut self, params: CreateTaskParams<'_>) -> Result<StoredTask, StorageError> {
        let goal = require_non_empty(params.goal, StorageError::EmptyTaskGoal)?;
        let id = new_entity_id("task");
        let now = now_secs();
        let request_id = params
            .request_id
            .map(str::trim)
            .filter(|value| !value.is_empty());
        self.conn.execute(
            "INSERT INTO tasks (
                id, kind, goal, status, run_at, request_id, last_error,
                tools_succeeded, tools_failed, model_turns, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 0, 0, 0, ?7, ?8)",
            params![
                id,
                params.kind.as_str(),
                goal,
                params.status.as_str(),
                params.run_at,
                request_id,
                now,
                now,
            ],
        )?;
        self.get_task(&id)
    }

    pub fn list_tasks(&self) -> Result<Vec<StoredTask>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, goal, status, run_at, request_id, last_error, pending_approval,
                    tools_succeeded, tools_failed, model_turns, created_at, updated_at
             FROM tasks
             ORDER BY updated_at DESC, created_at DESC",
        )?;
        let rows = stmt.query_map([], task_from_row)?;
        let mut tasks = Vec::new();
        for row in rows {
            let mut task = row?;
            task.steps.clear();
            tasks.push(task);
        }
        Ok(tasks)
    }

    pub fn get_task(&self, id: &str) -> Result<StoredTask, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyTaskId)?;
        let mut task = self
            .conn
            .query_row(
                "SELECT id, kind, goal, status, run_at, request_id, last_error, pending_approval,
                        tools_succeeded, tools_failed, model_turns, created_at, updated_at
                 FROM tasks WHERE id = ?1",
                params![id],
                task_from_row,
            )
            .optional()?
            .ok_or_else(|| StorageError::TaskNotFound(id.to_string()))?;
        task.steps = self.list_task_steps(&task.id)?;
        Ok(task)
    }

    pub fn update_task_status(
        &mut self,
        id: &str,
        status: TaskStatus,
        last_error: Option<&str>,
    ) -> Result<StoredTask, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyTaskId)?;
        let now = now_secs();
        let error = last_error.map(str::trim).filter(|value| !value.is_empty());
        // Leaving waiting_auth clears any pending approval payload.
        let clear_pending = !matches!(status, TaskStatus::WaitingAuth);
        let updated = if clear_pending {
            self.conn.execute(
                "UPDATE tasks SET status = ?1, last_error = ?2, pending_approval = NULL,
                    updated_at = ?3 WHERE id = ?4",
                params![status.as_str(), error, now, id],
            )?
        } else {
            self.conn.execute(
                "UPDATE tasks SET status = ?1, last_error = ?2, updated_at = ?3 WHERE id = ?4",
                params![status.as_str(), error, now, id],
            )?
        };
        if updated == 0 {
            return Err(StorageError::TaskNotFound(id.to_string()));
        }
        self.get_task(id)
    }

    /// Persist a pending ask and mark the task `waiting_auth`.
    pub fn set_task_waiting_auth(
        &mut self,
        id: &str,
        pending: &PendingApproval,
    ) -> Result<StoredTask, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyTaskId)?;
        let payload = serde_json::to_string(pending).map_err(|error| {
            StorageError::Internal(format!("serialize pending approval: {error}"))
        })?;
        let now = now_secs();
        let updated = self.conn.execute(
            "UPDATE tasks SET status = ?1, pending_approval = ?2, last_error = NULL,
                updated_at = ?3 WHERE id = ?4",
            params![TaskStatus::WaitingAuth.as_str(), payload, now, id],
        )?;
        if updated == 0 {
            return Err(StorageError::TaskNotFound(id.to_string()));
        }
        self.get_task(id)
    }

    /// Clear pending approval and return to `running` (live ask resolved).
    pub fn clear_task_waiting_auth(&mut self, id: &str) -> Result<StoredTask, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyTaskId)?;
        let now = now_secs();
        let updated = self.conn.execute(
            "UPDATE tasks SET status = ?1, pending_approval = NULL, updated_at = ?2 WHERE id = ?3",
            params![TaskStatus::Running.as_str(), now, id],
        )?;
        if updated == 0 {
            return Err(StorageError::TaskNotFound(id.to_string()));
        }
        self.get_task(id)
    }

    /// Offline Allow: mark `paused` while keeping `pending_approval` so Resume can
    /// re-prompt the model with the approved tool/args (one-shot already applied).
    pub fn set_task_paused_keeping_approval(
        &mut self,
        id: &str,
        last_error: Option<&str>,
    ) -> Result<StoredTask, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyTaskId)?;
        let now = now_secs();
        let error = last_error.map(str::trim).filter(|value| !value.is_empty());
        let updated = self.conn.execute(
            "UPDATE tasks SET status = ?1, last_error = ?2, updated_at = ?3 WHERE id = ?4",
            params![TaskStatus::Paused.as_str(), error, now, id],
        )?;
        if updated == 0 {
            return Err(StorageError::TaskNotFound(id.to_string()));
        }
        self.get_task(id)
    }

    pub fn update_task_request_id(
        &mut self,
        id: &str,
        request_id: &str,
    ) -> Result<StoredTask, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyTaskId)?;
        let request_id = require_non_empty(request_id, StorageError::EmptyTaskId)?;
        let now = now_secs();
        let updated = self.conn.execute(
            "UPDATE tasks SET request_id = ?1, updated_at = ?2 WHERE id = ?3",
            params![request_id, now, id],
        )?;
        if updated == 0 {
            return Err(StorageError::TaskNotFound(id.to_string()));
        }
        self.get_task(id)
    }

    /// Mark every `running` task as `interrupted` (app restart recovery).
    /// Leaves `waiting_auth` and `paused` intact.
    pub fn interrupt_running_tasks(&mut self) -> Result<u32, StorageError> {
        let now = now_secs();
        let updated = self.conn.execute(
            "UPDATE tasks SET status = ?1, last_error = ?2, updated_at = ?3 WHERE status = ?4",
            params![
                TaskStatus::Interrupted.as_str(),
                "Interrupted by application restart",
                now,
                TaskStatus::Running.as_str(),
            ],
        )?;
        Ok(updated as u32)
    }

    /// Permanently remove a task row (cascades to `task_steps`).
    pub fn delete_task(&mut self, id: &str) -> Result<(), StorageError> {
        let id = require_non_empty(id, StorageError::EmptyTaskId)?;
        let deleted = self
            .conn
            .execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
        if deleted == 0 {
            return Err(StorageError::TaskNotFound(id.to_string()));
        }
        Ok(())
    }

    /// Delete every task whose status is in `statuses`. Returns rows removed.
    pub fn delete_tasks_by_status(
        &mut self,
        statuses: &[TaskStatus],
    ) -> Result<u32, StorageError> {
        if statuses.is_empty() {
            return Ok(0);
        }
        let placeholders: Vec<String> = (1..=statuses.len()).map(|i| format!("?{i}")).collect();
        let sql = format!(
            "DELETE FROM tasks WHERE status IN ({})",
            placeholders.join(", ")
        );
        let status_strs: Vec<&'static str> = statuses.iter().map(|s| s.as_str()).collect();
        let deleted = self
            .conn
            .execute(&sql, rusqlite::params_from_iter(status_strs.iter()))?;
        Ok(deleted as u32)
    }

    /// Delete every task row. Returns rows removed.
    pub fn delete_all_tasks(&mut self) -> Result<u32, StorageError> {
        let deleted = self.conn.execute("DELETE FROM tasks", [])?;
        Ok(deleted as u32)
    }

    #[allow(dead_code)] // Used by tests; startup UI may poll via tasks_list instead.
    pub fn list_waiting_auth_tasks(&self) -> Result<Vec<StoredTask>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, goal, status, run_at, request_id, last_error, pending_approval,
                    tools_succeeded, tools_failed, model_turns, created_at, updated_at
             FROM tasks
             WHERE status = ?1
             ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map(params![TaskStatus::WaitingAuth.as_str()], task_from_row)?;
        let mut tasks = Vec::new();
        for row in rows {
            let mut task = row?;
            task.steps.clear();
            tasks.push(task);
        }
        Ok(tasks)
    }

    pub fn count_pending_scheduled(&self) -> Result<u32, StorageError> {
        self.count_tasks(Some(TaskKind::Scheduled), TaskStatus::Pending)
    }

    pub fn count_tasks(
        &self,
        kind: Option<TaskKind>,
        status: TaskStatus,
    ) -> Result<u32, StorageError> {
        let count: i64 = match kind {
            Some(kind) => self.conn.query_row(
                "SELECT COUNT(*) FROM tasks WHERE kind = ?1 AND status = ?2",
                params![kind.as_str(), status.as_str()],
                |row| row.get(0),
            )?,
            None => self.conn.query_row(
                "SELECT COUNT(*) FROM tasks WHERE status = ?1",
                params![status.as_str()],
                |row| row.get(0),
            )?,
        };
        Ok(count as u32)
    }

    /// Pending scheduled tasks with `run_at <= now`, oldest due first.
    pub fn list_due_scheduled(&self, now: i64) -> Result<Vec<StoredTask>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, goal, status, run_at, request_id, last_error, pending_approval,
                    tools_succeeded, tools_failed, model_turns, created_at, updated_at
             FROM tasks
             WHERE kind = ?1 AND status = ?2 AND run_at IS NOT NULL AND run_at <= ?3
             ORDER BY run_at ASC, created_at ASC",
        )?;
        let rows = stmt.query_map(
            params![
                TaskKind::Scheduled.as_str(),
                TaskStatus::Pending.as_str(),
                now
            ],
            task_from_row,
        )?;
        let mut tasks = Vec::new();
        for row in rows {
            let mut task = row?;
            task.steps.clear();
            tasks.push(task);
        }
        Ok(tasks)
    }

    /// Atomically claim a due scheduled task (`pending` → `running`). Returns true if claimed.
    pub fn claim_scheduled_task(&mut self, id: &str, now: i64) -> Result<bool, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyTaskId)?;
        let updated = self.conn.execute(
            "UPDATE tasks SET status = ?1, updated_at = ?2, last_error = NULL
             WHERE id = ?3 AND kind = ?4 AND status = ?5
               AND run_at IS NOT NULL AND run_at <= ?6",
            params![
                TaskStatus::Running.as_str(),
                now,
                id,
                TaskKind::Scheduled.as_str(),
                TaskStatus::Pending.as_str(),
                now,
            ],
        )?;
        Ok(updated == 1)
    }

    pub fn update_task_outcome(
        &mut self,
        id: &str,
        tools_succeeded: u32,
        tools_failed: u32,
        model_turns: u32,
    ) -> Result<StoredTask, StorageError> {
        let id = require_non_empty(id, StorageError::EmptyTaskId)?;
        let now = now_secs();
        let updated = self.conn.execute(
            "UPDATE tasks SET tools_succeeded = ?1, tools_failed = ?2, model_turns = ?3,
                updated_at = ?4 WHERE id = ?5",
            params![tools_succeeded, tools_failed, model_turns, now, id],
        )?;
        if updated == 0 {
            return Err(StorageError::TaskNotFound(id.to_string()));
        }
        self.get_task(id)
    }

    pub fn append_task_step(
        &mut self,
        task_id: &str,
        params: AppendTaskStepParams<'_>,
    ) -> Result<StoredTaskStep, StorageError> {
        let task_id = require_non_empty(task_id, StorageError::EmptyTaskId)?;
        let tool_id = require_non_empty(params.tool_id, StorageError::EmptyToolId)?;
        // Ensure the parent task exists.
        let exists: bool = self
            .conn
            .query_row(
                "SELECT 1 FROM tasks WHERE id = ?1",
                params![task_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        if !exists {
            return Err(StorageError::TaskNotFound(task_id.to_string()));
        }
        let sort_index: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort_index) + 1, 0) FROM task_steps WHERE task_id = ?1",
            params![task_id],
            |row| row.get(0),
        )?;
        let id = new_entity_id("tstep");
        let now = now_secs();
        let path = params.path.map(str::trim).filter(|value| !value.is_empty());
        let summary = params.summary.trim();
        self.conn.execute(
            "INSERT INTO task_steps (
                id, task_id, tool_id, success, summary, path, created_at, sort_index
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                task_id,
                tool_id,
                if params.success { 1 } else { 0 },
                summary,
                path,
                now,
                sort_index,
            ],
        )?;
        self.conn.execute(
            "UPDATE tasks SET updated_at = ?1 WHERE id = ?2",
            params![now, task_id],
        )?;
        Ok(StoredTaskStep {
            id,
            task_id: task_id.to_string(),
            tool_id: tool_id.to_string(),
            success: params.success,
            summary: summary.to_string(),
            path: path.map(str::to_string),
            created_at: now,
            sort_index,
        })
    }

    fn list_task_steps(&self, task_id: &str) -> Result<Vec<StoredTaskStep>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, task_id, tool_id, success, summary, path, created_at, sort_index
             FROM task_steps
             WHERE task_id = ?1
             ORDER BY sort_index ASC",
        )?;
        let rows = stmt.query_map(params![task_id], |row| {
            Ok(StoredTaskStep {
                id: row.get(0)?,
                task_id: row.get(1)?,
                tool_id: row.get(2)?,
                success: row.get::<_, i64>(3)? != 0,
                summary: row.get(4)?,
                path: row.get(5)?,
                created_at: row.get(6)?,
                sort_index: row.get(7)?,
            })
        })?;
        let mut steps = Vec::new();
        for row in rows {
            steps.push(row?);
        }
        Ok(steps)
    }
}

fn memory_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryRecord> {
    Ok(MemoryRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        body: row.get(2)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

fn grant_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredDirectoryGrant> {
    let operation_raw: String = row.get(2)?;
    let effect_raw: String = row.get(3)?;
    let operation = fs_operation_parse(&operation_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidGrantOperation(operation_raw.clone())),
        )
    })?;
    let effect = rule_effect_parse(&effect_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidGrantEffect(effect_raw.clone())),
        )
    })?;
    Ok(DirectoryGrant {
        id: row.get(0)?,
        path: row.get(1)?,
        operation,
        effect,
    })
}

fn task_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredTask> {
    let kind_raw: String = row.get(1)?;
    let status_raw: String = row.get(3)?;
    let kind = TaskKind::parse(&kind_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidTaskKind(kind_raw.clone())),
        )
    })?;
    let status = TaskStatus::parse(&status_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidTaskStatus(status_raw.clone())),
        )
    })?;
    let pending_raw: Option<String> = row.get(7)?;
    let pending_approval = match pending_raw {
        Some(raw) if !raw.trim().is_empty() => Some(serde_json::from_str(&raw).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                rusqlite::types::Type::Text,
                Box::new(StorageError::Internal(format!(
                    "invalid pending approval JSON: {error}"
                ))),
            )
        })?),
        _ => None,
    };
    Ok(StoredTask {
        id: row.get(0)?,
        kind,
        goal: row.get(2)?,
        status,
        run_at: row.get(4)?,
        request_id: row.get(5)?,
        last_error: row.get(6)?,
        pending_approval,
        tools_succeeded: row.get::<_, i64>(8)? as u32,
        tools_failed: row.get::<_, i64>(9)? as u32,
        model_turns: row.get::<_, i64>(10)? as u32,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        steps: Vec::new(),
    })
}

fn collect_memories(
    rows: impl IntoIterator<Item = Result<MemoryRecord, rusqlite::Error>>,
) -> Result<Vec<MemoryRecord>, StorageError> {
    let mut memories = Vec::new();
    for row in rows {
        memories.push(row?);
    }
    Ok(memories)
}

fn validate_stored_message(message: &StoredMessage) -> Result<(), StorageError> {
    if message.id.trim().is_empty() {
        return Err(StorageError::EmptyMessageId);
    }
    match message.role.as_str() {
        "user" | "assistant" => Ok(()),
        other => Err(StorageError::InvalidRole(other.to_string())),
    }
}

fn require_non_empty(value: &str, empty_error: StorageError) -> Result<&str, StorageError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(empty_error)
    } else {
        Ok(trimmed)
    }
}

fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn new_id() -> String {
    new_entity_id("mem")
}

fn new_entity_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let secs = now_secs();
    format!("{prefix}-{secs}-{n}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    fn temp_db() -> (TempDirGuard, Store) {
        // Unique subdirectory under the OS temp dir (never the repo).
        let dir = tempfile_dir();
        let db_path = dir.path().join("test-pilot.db");
        let store = Store::open(&db_path).expect("open store");
        (dir, store)
    }

    fn tempfile_dir() -> TempDirGuard {
        TempDirGuard::new()
    }

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "pilot-storage-test-{}-{}-{}",
                std::process::id(),
                now_secs(),
                n
            ));
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn rejects_relative_db_path() {
        let error = match Store::open(Path::new("pilot.db")) {
            Err(error) => error,
            Ok(_) => panic!("relative path should be rejected"),
        };
        assert!(matches!(error, StorageError::RelativePath(_)));
        assert_eq!(error.code(), "relative_path");
    }

    #[test]
    fn db_path_is_absolute_under_temp_not_cwd() {
        let (dir, store) = temp_db();
        assert!(store.db_path().is_absolute());
        assert!(store.db_path().starts_with(dir.path()));
        let cwd = env::current_dir().expect("cwd");
        assert_ne!(store.db_path().parent(), Some(cwd.as_path()));
    }

    #[test]
    fn conversation_round_trip_and_clear() {
        let (_dir, mut store) = temp_db();
        let empty = store.get_conversation().expect("get empty");
        assert!(empty.messages.is_empty());

        let messages = vec![
            StoredMessage {
                id: "m1".into(),
                role: "user".into(),
                content: "hello".into(),
            },
            StoredMessage {
                id: "m2".into(),
                role: "assistant".into(),
                content: "hi there".into(),
            },
        ];
        let saved = store
            .replace_conversation(&messages)
            .expect("replace");
        assert_eq!(saved.messages, messages);

        let loaded = store.get_conversation().expect("reload");
        assert_eq!(loaded.messages, messages);

        store.clear_conversation().expect("clear");
        assert!(store.get_conversation().expect("after clear").messages.is_empty());
    }

    #[test]
    fn replace_rejects_invalid_role() {
        let (_dir, mut store) = temp_db();
        let error = store
            .replace_conversation(&[StoredMessage {
                id: "m1".into(),
                role: "system".into(),
                content: "nope".into(),
            }])
            .expect_err("invalid role");
        assert_eq!(error.code(), "invalid_role");
    }

    #[test]
    fn memory_crud_and_bounded_search() {
        let (_dir, mut store) = temp_db();
        let a = store
            .create_memory("Preferred editor", "User likes VS Code")
            .expect("create a");
        let _b = store
            .create_memory("Project notes", "Work lives under Documents/PilotNotes")
            .expect("create b");

        let listed = store.list_memories().expect("list");
        assert_eq!(listed.len(), 2);

        let found = store
            .search_memories("vs code", Some(5))
            .expect("search");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, a.id);

        let updated = store
            .update_memory(&a.id, "Preferred editor", "User likes Neovim")
            .expect("update");
        assert!(updated.body.contains("Neovim"));

        store.delete_memory(&a.id).expect("delete");
        assert_eq!(store.list_memories().expect("list after delete").len(), 1);

        let missing = store
            .delete_memory(&a.id)
            .expect_err("already deleted");
        assert_eq!(missing.code(), "memory_not_found");
    }

    #[test]
    fn memory_create_rejects_empty_fields() {
        let (_dir, mut store) = temp_db();
        let empty_title = store
            .create_memory("  ", "body")
            .expect_err("empty title");
        assert_eq!(empty_title.code(), "empty_memory_title");
        let empty_body = store
            .create_memory("title", "   ")
            .expect_err("empty body");
        assert_eq!(empty_body.code(), "empty_memory_body");
    }

    #[test]
    fn conversation_clear_leaves_memories() {
        let (_dir, mut store) = temp_db();
        store
            .replace_conversation(&[StoredMessage {
                id: "m1".into(),
                role: "user".into(),
                content: "hello".into(),
            }])
            .expect("replace");
        store
            .create_memory("Keep me", "Independent of chat")
            .expect("create memory");

        store.clear_conversation().expect("clear chat");
        assert!(store.get_conversation().expect("get").messages.is_empty());
        assert_eq!(store.list_memories().expect("memories").len(), 1);
    }

    #[test]
    fn search_enforces_limit_cap() {
        let (_dir, mut store) = temp_db();
        for i in 0..(MAX_MEMORY_SEARCH_LIMIT + 5) {
            store
                .create_memory(&format!("Title {i}"), &format!("alpha body {i}"))
                .expect("create");
        }
        let found = store
            .search_memories("alpha", Some(100))
            .expect("search");
        assert_eq!(found.len(), MAX_MEMORY_SEARCH_LIMIT as usize);
    }

    #[test]
    fn directory_grants_persist_across_reopen() {
        let dir = tempfile_dir();
        let db_path = dir.path().join("grants.db");
        let grant = DirectoryGrant {
            id: "grant-1".into(),
            path: r"C:\Users\test\Docs".into(),
            operation: crate::permissions::FsOperation::Read,
            effect: crate::permissions::RuleEffect::Allow,
        };

        {
            let mut store = Store::open(&db_path).expect("open");
            assert!(store.list_directory_grants().expect("list").is_empty());
            store.upsert_directory_grant(&grant).expect("upsert");
            store
                .upsert_directory_grant(&DirectoryGrant {
                    id: "grant-2".into(),
                    path: r"C:\Users\test\Docs".into(),
                    operation: crate::permissions::FsOperation::Write,
                    effect: crate::permissions::RuleEffect::Allow,
                })
                .expect("upsert write");
            assert_eq!(store.list_directory_grants().expect("list").len(), 2);
        }

        let store = Store::open(&db_path).expect("reopen");
        let loaded = store.list_directory_grants().expect("reload");
        assert_eq!(loaded.len(), 2);
        assert!(loaded.iter().any(|g| g.id == "grant-1" && g.operation == crate::permissions::FsOperation::Read));
        assert!(loaded.iter().any(|g| g.id == "grant-2" && g.operation == crate::permissions::FsOperation::Write));

        let mut store = store;
        store.delete_directory_grant("grant-1").expect("delete");
        assert_eq!(store.list_directory_grants().expect("after delete").len(), 1);
        let missing = store
            .delete_directory_grant("grant-1")
            .expect_err("already deleted");
        assert_eq!(missing.code(), "grant_not_found");
    }

    #[test]
    fn task_crud_steps_and_list_without_steps() {
        let (_dir, mut store) = temp_db();
        assert!(store.list_tasks().expect("empty list").is_empty());

        let created = store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "List notes folder",
                status: TaskStatus::Running,
                run_at: None,
                request_id: Some("req-1"),
            })
            .expect("create");
        assert_eq!(created.status, TaskStatus::Running);
        assert_eq!(created.goal, "List notes folder");
        assert!(created.steps.is_empty());

        let step = store
            .append_task_step(
                &created.id,
                AppendTaskStepParams {
                    tool_id: "list_directory",
                    success: true,
                    summary: "listed 2 entries",
                    path: Some(r"C:\notes"),
                },
            )
            .expect("append");
        assert_eq!(step.sort_index, 0);
        assert!(step.success);

        store
            .update_task_outcome(&created.id, 1, 0, 2)
            .expect("outcome");
        let completed = store
            .update_task_status(&created.id, TaskStatus::Completed, None)
            .expect("status");
        assert_eq!(completed.status, TaskStatus::Completed);
        assert_eq!(completed.tools_succeeded, 1);
        assert_eq!(completed.model_turns, 2);
        assert_eq!(completed.steps.len(), 1);
        assert_eq!(completed.steps[0].tool_id, "list_directory");

        let listed = store.list_tasks().expect("list");
        assert_eq!(listed.len(), 1);
        assert!(listed[0].steps.is_empty(), "list omits steps");

        let got = store.get_task(&created.id).expect("get");
        assert_eq!(got.steps.len(), 1);

        let missing = store.get_task("missing").expect_err("not found");
        assert_eq!(missing.code(), "task_not_found");
    }

    #[test]
    fn create_task_rejects_empty_goal() {
        let (_dir, mut store) = temp_db();
        let error = store
            .create_task(CreateTaskParams {
                kind: TaskKind::Scheduled,
                goal: "   ",
                status: TaskStatus::Pending,
                run_at: Some(1_700_000_000),
                request_id: None,
            })
            .expect_err("empty goal");
        assert_eq!(error.code(), "empty_task_goal");
    }

    #[test]
    fn schema_migrates_to_version_4() {
        let (_dir, store) = temp_db();
        let version: i32 = store
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("version");
        assert_eq!(version, 4);
    }

    #[test]
    fn offline_allow_pauses_while_keeping_pending_approval() {
        let (_dir, mut store) = temp_db();
        let task = store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "List a folder",
                status: TaskStatus::Running,
                run_at: None,
                request_id: Some("req-offline"),
            })
            .expect("create");
        let pending = PendingApproval {
            approval_id: "req-offline-ask-1".into(),
            tool_id: "list_directory".into(),
            arguments: serde_json::json!({ "root": r"C:\scratch" }),
            prompt: "Allow Pilot to list?".into(),
            operation: crate::permissions::FsOperation::Read,
        };
        store
            .set_task_waiting_auth(&task.id, &pending)
            .expect("waiting");
        let paused = store
            .set_task_paused_keeping_approval(
                &task.id,
                Some("Approved after restart. Resume to continue."),
            )
            .expect("pause keep");
        assert_eq!(paused.status, TaskStatus::Paused);
        let kept = paused.pending_approval.expect("pending kept");
        assert_eq!(kept.tool_id, "list_directory");
        assert_eq!(
            paused.last_error.as_deref(),
            Some("Approved after restart. Resume to continue.")
        );
    }

    #[test]
    fn waiting_auth_persists_across_reopen() {
        let dir = tempfile_dir();
        let db_path = dir.path().join("waiting.db");
        let task_id = {
            let mut store = Store::open(&db_path).expect("open");
            let task = store
                .create_task(CreateTaskParams {
                    kind: TaskKind::Foreground,
                    goal: "Read secret notes",
                    status: TaskStatus::Running,
                    run_at: None,
                    request_id: Some("req-wait"),
                })
                .expect("create");
            let pending = PendingApproval {
                approval_id: "req-wait-ask-1".into(),
                tool_id: "read_text_file".into(),
                arguments: serde_json::json!({ "path": r"C:\notes\a.txt" }),
                prompt: "Allow Pilot to read?".into(),
                operation: crate::permissions::FsOperation::Read,
            };
            store
                .set_task_waiting_auth(&task.id, &pending)
                .expect("waiting");
            task.id
        };

        let store = Store::open(&db_path).expect("reopen");
        let loaded = store.get_task(&task_id).expect("get");
        assert_eq!(loaded.status, TaskStatus::WaitingAuth);
        let pending = loaded.pending_approval.expect("pending");
        assert_eq!(pending.approval_id, "req-wait-ask-1");
        assert_eq!(pending.tool_id, "read_text_file");
        assert_eq!(
            store.list_waiting_auth_tasks().expect("list").len(),
            1
        );

        let mut store = store;
        store
            .clear_task_waiting_auth(&task_id)
            .expect("clear");
        assert_eq!(
            store.get_task(&task_id).expect("get").status,
            TaskStatus::Running
        );
        assert!(store.get_task(&task_id).expect("get").pending_approval.is_none());
    }

    #[test]
    fn interrupt_running_tasks_leaves_terminals_and_waiting_auth() {
        let (_dir, mut store) = temp_db();
        let running = store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "in flight",
                status: TaskStatus::Running,
                run_at: None,
                request_id: Some("req-run"),
            })
            .expect("running");
        let done = store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "already done",
                status: TaskStatus::Completed,
                run_at: None,
                request_id: None,
            })
            .expect("done");
        let waiting = store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "needs approval",
                status: TaskStatus::Running,
                run_at: None,
                request_id: Some("req-wait"),
            })
            .expect("waiting create");
        store
            .set_task_waiting_auth(
                &waiting.id,
                &PendingApproval {
                    approval_id: "req-wait-ask-1".into(),
                    tool_id: "read_text_file".into(),
                    arguments: serde_json::json!({ "path": r"C:\a.txt" }),
                    prompt: "Allow?".into(),
                    operation: crate::permissions::FsOperation::Read,
                },
            )
            .expect("waiting");

        let count = store.interrupt_running_tasks().expect("interrupt");
        assert_eq!(count, 1);
        assert_eq!(
            store.get_task(&running.id).expect("get").status,
            TaskStatus::Interrupted
        );
        assert_eq!(
            store.get_task(&done.id).expect("get").status,
            TaskStatus::Completed
        );
        assert_eq!(
            store.get_task(&waiting.id).expect("get").status,
            TaskStatus::WaitingAuth
        );
    }

    #[test]
    fn delete_task_removes_steps() {
        let (_dir, mut store) = temp_db();
        let created = store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "to delete",
                status: TaskStatus::Running,
                run_at: None,
                request_id: None,
            })
            .expect("create");
        store
            .append_task_step(
                &created.id,
                AppendTaskStepParams {
                    tool_id: "list_directory",
                    success: true,
                    summary: "ok",
                    path: Some(r"C:\notes"),
                },
            )
            .expect("append");
        assert_eq!(store.get_task(&created.id).expect("get").steps.len(), 1);

        store.delete_task(&created.id).expect("delete");
        let missing = store.get_task(&created.id).expect_err("gone");
        assert_eq!(missing.code(), "task_not_found");
        let again = store.delete_task(&created.id).expect_err("already gone");
        assert_eq!(again.code(), "task_not_found");
    }

    #[test]
    fn delete_tasks_by_status_leaves_active() {
        let (_dir, mut store) = temp_db();
        let running = store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "active",
                status: TaskStatus::Running,
                run_at: None,
                request_id: None,
            })
            .expect("running");
        store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "done",
                status: TaskStatus::Completed,
                run_at: None,
                request_id: None,
            })
            .expect("completed");
        store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "failed",
                status: TaskStatus::Failed,
                run_at: None,
                request_id: None,
            })
            .expect("failed");
        store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "interrupted",
                status: TaskStatus::Interrupted,
                run_at: None,
                request_id: None,
            })
            .expect("interrupted");

        let deleted = store
            .delete_tasks_by_status(&[
                TaskStatus::Completed,
                TaskStatus::Partial,
                TaskStatus::Failed,
                TaskStatus::Cancelled,
                TaskStatus::Interrupted,
            ])
            .expect("clear finished");
        assert_eq!(deleted, 3);
        let remaining = store.list_tasks().expect("list");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, running.id);
    }

    #[test]
    fn delete_all_tasks_empties_table() {
        let (_dir, mut store) = temp_db();
        store
            .create_task(CreateTaskParams {
                kind: TaskKind::Foreground,
                goal: "a",
                status: TaskStatus::Running,
                run_at: None,
                request_id: None,
            })
            .expect("a");
        store
            .create_task(CreateTaskParams {
                kind: TaskKind::Scheduled,
                goal: "b",
                status: TaskStatus::Pending,
                run_at: Some(1_700_000_000),
                request_id: None,
            })
            .expect("b");

        let deleted = store.delete_all_tasks().expect("wipe");
        assert_eq!(deleted, 2);
        assert!(store.list_tasks().expect("list").is_empty());
        assert_eq!(store.delete_all_tasks().expect("again"), 0);
    }
}
