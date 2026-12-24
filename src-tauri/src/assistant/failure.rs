//! Tool failure policy for the orchestrator loop.
//!
//! - The app **never** silently re-dispatches a tool or broadens permissions to recover.
//! - Failed tool results are returned to the model; the model may continue until the
//!   failure budget or other execution limits stop the request.
//! - [`classify_tool_error`] documents which codes are expected to be useful for
//!   model retries vs codes that should not be auto-retried by the app.

/// Whether a failed tool result is a candidate for *model* retry with different args.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolFailureKind {
    /// Model may usefully retry (e.g. `not_found`, `already_exists`, `io`).
    Recoverable,
    /// App must not auto-retry; still fed to the model until the failure budget.
    NonRetryable,
}

/// Classify a tool error `code` string from filesystem / dispatcher results.
pub fn classify_tool_error(code: &str) -> ToolFailureKind {
    match code {
        "permission_denied"
        | "permission_required"
        | "invalid_arguments"
        | "invalid_tool"
        | "unknown_tool" => ToolFailureKind::NonRetryable,
        _ => ToolFailureKind::Recoverable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_non_retryable_codes() {
        for code in [
            "permission_denied",
            "permission_required",
            "invalid_arguments",
            "invalid_tool",
            "unknown_tool",
        ] {
            assert_eq!(
                classify_tool_error(code),
                ToolFailureKind::NonRetryable,
                "{code}"
            );
        }
    }

    #[test]
    fn classifies_recoverable_codes() {
        for code in ["not_found", "already_exists", "io", "too_large", "not_utf8"] {
            assert_eq!(
                classify_tool_error(code),
                ToolFailureKind::Recoverable,
                "{code}"
            );
        }
    }
}
