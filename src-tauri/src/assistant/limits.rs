use std::time::Duration;

/// Bounds for a single `chat_send` tool loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutionLimits {
    /// Maximum model turns (each tool-call or text response counts as one).
    pub max_model_turns: u32,
    /// Wall-clock bound from request start (tests may override elapsed).
    pub max_duration: Duration,
    /// Maximum failed tool results before stopping with `terminal_failure`.
    pub max_tool_failures: u32,
}

impl ExecutionLimits {
    pub const DEFAULT_MAX_MODEL_TURNS: u32 = 8;
    pub const DEFAULT_MAX_DURATION_SECS: u64 = 120;
    pub const DEFAULT_MAX_TOOL_FAILURES: u32 = 5;

    pub fn defaults() -> Self {
        Self {
            max_model_turns: Self::DEFAULT_MAX_MODEL_TURNS,
            max_duration: Duration::from_secs(Self::DEFAULT_MAX_DURATION_SECS),
            max_tool_failures: Self::DEFAULT_MAX_TOOL_FAILURES,
        }
    }

    /// Reads `PILOT_MAX_TOOL_ITERATIONS`, `PILOT_MAX_TASK_DURATION_SECS`,
    /// and `PILOT_MAX_TOOL_FAILURES`. Invalid or zero values keep the default
    /// for that field.
    pub fn from_env() -> Self {
        let mut limits = Self::defaults();

        if let Ok(raw) = std::env::var("PILOT_MAX_TOOL_ITERATIONS")
            && let Ok(value) = raw.trim().parse::<u32>()
            && value > 0
        {
            limits.max_model_turns = value;
        }

        if let Ok(raw) = std::env::var("PILOT_MAX_TASK_DURATION_SECS")
            && let Ok(value) = raw.trim().parse::<u64>()
            && value > 0
        {
            limits.max_duration = Duration::from_secs(value);
        }

        if let Ok(raw) = std::env::var("PILOT_MAX_TOOL_FAILURES")
            && let Ok(value) = raw.trim().parse::<u32>()
            && value > 0
        {
            limits.max_tool_failures = value;
        }

        limits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_documented_values() {
        let limits = ExecutionLimits::defaults();
        assert_eq!(
            limits.max_model_turns,
            ExecutionLimits::DEFAULT_MAX_MODEL_TURNS
        );
        assert_eq!(
            limits.max_duration,
            Duration::from_secs(ExecutionLimits::DEFAULT_MAX_DURATION_SECS)
        );
        assert_eq!(
            limits.max_tool_failures,
            ExecutionLimits::DEFAULT_MAX_TOOL_FAILURES
        );
    }
}
