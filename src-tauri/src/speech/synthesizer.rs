use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::error::SpeechError;

/// Replaceable local text-to-speech backend.
pub trait TextToSpeech: Send + Sync {
    fn available(&self) -> bool;
    /// Load and cache the synthesis engine without playing audio.
    fn warm(&self) -> Result<(), SpeechError>;
    /// Speak `text` until finished or `cancel` is set.
    fn speak(&self, text: &str, cancel: &Arc<AtomicBool>) -> Result<(), SpeechError>;
}
