use std::sync::atomic::AtomicBool;

use super::error::SpeechError;

/// Callbacks for a single listen session (partial updates + completion).
pub struct ListenCallbacks<'a> {
    pub on_partial: &'a dyn Fn(&str),
}

/// Replaceable local speech-to-text backend.
pub trait SpeechToText: Send + Sync {
    fn available(&self) -> bool;
    /// Listen until silence end or `cancel` is set. Returns accumulated text (may be empty).
    /// When `cancel` is set, still returns whatever was captured if `commit` is true.
    fn listen(
        &self,
        cancel: &AtomicBool,
        commit: &AtomicBool,
        callbacks: ListenCallbacks<'_>,
    ) -> Result<String, SpeechError>;
}
