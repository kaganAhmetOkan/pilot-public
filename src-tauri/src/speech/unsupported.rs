use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::error::SpeechError;
use super::recognizer::{ListenCallbacks, SpeechToText};
use super::synthesizer::TextToSpeech;

/// Stub synthesizer / recognizer for platforms without a Windows adapter.
pub struct UnsupportedTextToSpeech;

impl TextToSpeech for UnsupportedTextToSpeech {
    fn available(&self) -> bool {
        false
    }

    fn warm(&self) -> Result<(), SpeechError> {
        Err(SpeechError::Unavailable)
    }

    fn speak(&self, _text: &str, _cancel: &Arc<AtomicBool>) -> Result<(), SpeechError> {
        Err(SpeechError::Unavailable)
    }
}

impl SpeechToText for UnsupportedTextToSpeech {
    fn available(&self) -> bool {
        false
    }

    fn listen(
        &self,
        _cancel: &AtomicBool,
        _commit: &AtomicBool,
        _callbacks: ListenCallbacks<'_>,
    ) -> Result<String, SpeechError> {
        Err(SpeechError::Unavailable)
    }
}
