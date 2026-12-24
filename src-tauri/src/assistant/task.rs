use std::time::Instant;

use serde::Serialize;
use ts_rs::TS;

/// App-owned summary of what a request actually did (not model prose).
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "chat/")]
pub struct TaskOutcome {
    pub tools_succeeded: u32,
    pub tools_failed: u32,
    pub model_turns: u32,
}

/// Why a request finished with `chat:done` (success path).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "chat/")]
pub enum TaskStopReason {
    Completed,
    Partial,
}

/// One recorded tool attempt within a [`TaskRun`].
#[derive(Debug, Clone)]
pub struct TaskStep {
    pub tool_id: String,
    pub success: bool,
    pub summary: String,
    pub path: Option<String>,
}

/// Max tool steps included in an app-owned speakable closing.
const MAX_SUMMARY_STEPS: usize = 8;

/// In-memory progress for a single `chat_send` request.
///
/// When [`Self::durable_task_id`] is set, steps and terminal status are also
/// written to SQLite (Phase 8).
#[derive(Debug)]
pub struct TaskRun {
    #[allow(dead_code)] // Kept for correlation / tests; durable row stores request_id too.
    request_id: String,
    durable_task_id: Option<String>,
    pub started: Instant,
    pub model_turns: u32,
    steps: Vec<TaskStep>,
    pub tools_succeeded: u32,
    pub tools_failed: u32,
}

impl TaskRun {
    pub fn new(request_id: impl Into<String>) -> Self {
        Self {
            request_id: request_id.into(),
            durable_task_id: None,
            started: Instant::now(),
            model_turns: 0,
            steps: Vec::new(),
            tools_succeeded: 0,
            tools_failed: 0,
        }
    }

    pub fn set_durable_task_id(&mut self, id: impl Into<String>) {
        self.durable_task_id = Some(id.into());
    }

    pub fn durable_task_id(&self) -> Option<&str> {
        self.durable_task_id.as_deref()
    }

    /// Seed counters from a durable row so resume write-through accumulates.
    pub fn seed_outcome(&mut self, tools_succeeded: u32, tools_failed: u32, model_turns: u32) {
        self.tools_succeeded = tools_succeeded;
        self.tools_failed = tools_failed;
        self.model_turns = model_turns;
    }

    pub fn note_model_turn(&mut self) {
        self.model_turns = self.model_turns.saturating_add(1);
    }

    pub fn record_tool(
        &mut self,
        tool_id: impl Into<String>,
        success: bool,
        summary: impl Into<String>,
        path: Option<String>,
    ) {
        if success {
            self.tools_succeeded = self.tools_succeeded.saturating_add(1);
        } else {
            self.tools_failed = self.tools_failed.saturating_add(1);
        }
        self.steps.push(TaskStep {
            tool_id: tool_id.into(),
            success,
            summary: summary.into(),
            path,
        });
    }

    #[cfg(test)]
    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn steps(&self) -> &[TaskStep] {
        &self.steps
    }

    pub fn outcome(&self) -> TaskOutcome {
        TaskOutcome {
            tools_succeeded: self.tools_succeeded,
            tools_failed: self.tools_failed,
            model_turns: self.model_turns,
        }
    }

    /// True when at least one tool was dispatched during this request.
    pub fn has_tool_activity(&self) -> bool {
        self.tools_succeeded > 0 || self.tools_failed > 0
    }

    pub fn stop_reason_for_text(&self) -> TaskStopReason {
        if self.tools_failed > 0 {
            TaskStopReason::Partial
        } else {
            TaskStopReason::Completed
        }
    }

    /// App-owned closing grounded only in recorded tool steps (never invents outcomes).
    pub fn summarize_tool_outcomes(&self) -> String {
        let steps = self.steps();
        if steps.is_empty() {
            return "No tool steps were recorded.".to_string();
        }

        let mut sentences: Vec<String> = steps
            .iter()
            .take(MAX_SUMMARY_STEPS)
            .map(|step| {
                let mut text = step.summary.trim().to_string();
                if text.is_empty() {
                    text = match (&step.path, step.success) {
                        (Some(path), true) => format!("{} succeeded at {path}", step.tool_id),
                        (Some(path), false) => format!("{} failed at {path}", step.tool_id),
                        (None, true) => format!("{} succeeded", step.tool_id),
                        (None, false) => format!("{} failed", step.tool_id),
                    };
                } else if let Some(path) = &step.path
                    && !text.contains(path.as_str())
                {
                    text = format!("{text} ({path})");
                }
                if !text.ends_with('.') && !text.ends_with('!') && !text.ends_with('?') {
                    text.push('.');
                }
                text
            })
            .collect();

        if steps.len() > MAX_SUMMARY_STEPS {
            sentences.push(format!(
                "And {} more tool steps.",
                steps.len() - MAX_SUMMARY_STEPS
            ));
        }

        sentences.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_counts_match_recorded_steps() {
        let mut task = TaskRun::new("req-1");
        assert_eq!(task.request_id(), "req-1");
        let _ = task.started.elapsed();

        task.note_model_turn();
        task.record_tool("list_directory", true, "ok", Some("/tmp".into()));
        task.note_model_turn();
        task.record_tool("read_text_file", false, "missing", None);
        task.note_model_turn();

        assert_eq!(
            task.outcome(),
            TaskOutcome {
                tools_succeeded: 1,
                tools_failed: 1,
                model_turns: 3,
            }
        );
        assert_eq!(task.stop_reason_for_text(), TaskStopReason::Partial);
        assert_eq!(task.steps().len(), 2);
        assert_eq!(task.steps()[0].tool_id, "list_directory");
        assert!(task.steps()[0].success);
        assert_eq!(task.steps()[0].summary, "ok");
        assert_eq!(task.steps()[0].path.as_deref(), Some("/tmp"));
        assert!(!task.steps()[1].success);

        let summary = task.summarize_tool_outcomes();
        assert!(summary.contains("ok"), "{summary}");
        assert!(summary.contains("missing"), "{summary}");
        assert!(summary.contains('.'), "{summary}");
    }

    #[test]
    fn summarize_tool_outcomes_uses_only_recorded_steps() {
        let mut task = TaskRun::new("req-sum");
        task.record_tool(
            "read_text_file",
            true,
            "read_text_file succeeded",
            Some(r"C:\tmp\a.txt".into()),
        );
        task.record_tool(
            "create_text_file",
            true,
            "create_text_file created (4 bytes): C:\\tmp\\b.txt",
            Some(r"C:\tmp\b.txt".into()),
        );

        let summary = task.summarize_tool_outcomes();
        assert!(summary.contains("read_text_file succeeded"), "{summary}");
        assert!(summary.contains("created (4 bytes)"), "{summary}");
        assert!(
            !summary.to_lowercase().contains("completed 2 tool"),
            "{summary}"
        );
    }

    #[test]
    fn summarize_caps_long_step_lists() {
        let mut task = TaskRun::new("req-cap");
        for i in 0..10 {
            task.record_tool(
                format!("tool_{i}"),
                true,
                format!("tool_{i} succeeded"),
                None,
            );
        }
        let summary = task.summarize_tool_outcomes();
        assert!(summary.contains("And 2 more tool steps."), "{summary}");
        assert!(summary.contains("tool_0 succeeded"), "{summary}");
        assert!(!summary.contains("tool_9 succeeded"), "{summary}");
    }
}
