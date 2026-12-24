use serde::Serialize;
use thiserror::Error;

/// Stable error codes surfaced to the frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InferenceErrorCode {
    Unavailable,
    Model,
    Cancelled,
    Paused,
    Empty,
    LimitTurns,
    LimitDuration,
    TerminalFailure,
    Internal,
}

impl InferenceErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Model => "model",
            Self::Cancelled => "cancelled",
            Self::Paused => "paused",
            Self::Empty => "empty",
            Self::LimitTurns => "limit_turns",
            Self::LimitDuration => "limit_duration",
            Self::TerminalFailure => "terminal_failure",
            Self::Internal => "internal",
        }
    }
}

#[derive(Debug, Error)]
pub enum InferenceError {
    #[error("Local inference runtime is unavailable. Is Ollama running?")]
    Unavailable(#[source] reqwest::Error),

    #[error("{0}")]
    Model(String),

    #[error("Inference was cancelled")]
    Cancelled,

    #[error("Task was paused")]
    Paused,

    #[error("The model returned an empty response")]
    Empty,

    #[error("Tool loop exceeded {0} model turns")]
    LimitTurns(u32),

    #[error("Task exceeded the configured time limit")]
    LimitDuration,

    #[error("Tool failure budget exhausted ({0} failures)")]
    TerminalFailure(u32),

    #[error("{0}")]
    Internal(String),
}

impl InferenceError {
    pub fn code(&self) -> InferenceErrorCode {
        match self {
            Self::Unavailable(_) => InferenceErrorCode::Unavailable,
            Self::Model(_) => InferenceErrorCode::Model,
            Self::Cancelled => InferenceErrorCode::Cancelled,
            Self::Paused => InferenceErrorCode::Paused,
            Self::Empty => InferenceErrorCode::Empty,
            Self::LimitTurns(_) => InferenceErrorCode::LimitTurns,
            Self::LimitDuration => InferenceErrorCode::LimitDuration,
            Self::TerminalFailure(_) => InferenceErrorCode::TerminalFailure,
            Self::Internal(_) => InferenceErrorCode::Internal,
        }
    }

    pub fn user_message(&self) -> String {
        self.to_string()
    }
}

impl From<reqwest::Error> for InferenceError {
    fn from(error: reqwest::Error) -> Self {
        if error.is_connect() || error.is_timeout() {
            Self::Unavailable(error)
        } else {
            Self::Internal(error.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_error_codes() {
        assert_eq!(
            InferenceError::Cancelled.code(),
            InferenceErrorCode::Cancelled
        );
        assert_eq!(InferenceError::Empty.code(), InferenceErrorCode::Empty);
        assert_eq!(
            InferenceError::Model("missing".into()).code(),
            InferenceErrorCode::Model
        );
        assert_eq!(
            InferenceError::LimitTurns(8).code(),
            InferenceErrorCode::LimitTurns
        );
        assert_eq!(
            InferenceError::LimitDuration.code(),
            InferenceErrorCode::LimitDuration
        );
        assert_eq!(
            InferenceError::TerminalFailure(5).code(),
            InferenceErrorCode::TerminalFailure
        );
        assert_eq!(
            InferenceError::Internal("x".into()).code(),
            InferenceErrorCode::Internal
        );
    }

    #[test]
    fn code_strings_are_stable() {
        assert_eq!(InferenceErrorCode::Unavailable.as_str(), "unavailable");
        assert_eq!(InferenceErrorCode::Model.as_str(), "model");
        assert_eq!(InferenceErrorCode::Cancelled.as_str(), "cancelled");
        assert_eq!(InferenceErrorCode::Paused.as_str(), "paused");
        assert_eq!(InferenceErrorCode::Empty.as_str(), "empty");
        assert_eq!(InferenceErrorCode::LimitTurns.as_str(), "limit_turns");
        assert_eq!(InferenceErrorCode::LimitDuration.as_str(), "limit_duration");
        assert_eq!(
            InferenceErrorCode::TerminalFailure.as_str(),
            "terminal_failure"
        );
        assert_eq!(InferenceErrorCode::Internal.as_str(), "internal");
    }
}
