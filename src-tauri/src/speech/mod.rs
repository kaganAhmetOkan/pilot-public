mod audio;
mod error;
mod models;
mod recognizer;
mod sherpa_stt;
mod sherpa_tts;
mod synthesizer;

#[cfg(test)]
mod unsupported;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use ts_rs::TS;

pub use error::SpeechError;
pub use models::models_root_from_app_data;
pub use recognizer::{ListenCallbacks, SpeechToText};
pub use synthesizer::TextToSpeech;

use sherpa_stt::SherpaSpeechToText;
use sherpa_tts::SherpaTextToSpeech;

#[cfg(test)]
use unsupported::UnsupportedTextToSpeech;

pub const EVENT_SPEECH_STATE: &str = "speech:state";
pub const EVENT_SPEECH_ERROR: &str = "speech:error";
pub const EVENT_SPEECH_PARTIAL: &str = "speech:partial";
pub const EVENT_SPEECH_FINAL: &str = "speech:final";

/// Soft cap so a runaway model finale cannot flood TTS.
pub const MAX_SPEAK_CHARS: usize = 8_000;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "speech/")]
pub enum SpeechPlaybackState {
    Idle,
    Listening,
    Processing,
    Speaking,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "speech/")]
pub struct SpeechStateEvent {
    pub state: SpeechPlaybackState,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "speech/")]
pub struct SpeechErrorEvent {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "speech/")]
pub struct SpeechPartialEvent {
    pub text: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "speech/")]
pub struct SpeechFinalEvent {
    pub text: String,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "speech/")]
pub struct SpeechListenStopRequest {
    /// When true (default), emit `speech:final` with captured text. When false, discard.
    #[serde(default = "default_commit_true")]
    pub commit: bool,
}

fn default_commit_true() -> bool {
    true
}

struct ActiveSpeak {
    generation: u64,
    cancel: Arc<AtomicBool>,
}

struct ActiveListen {
    generation: u64,
    cancel: Arc<AtomicBool>,
    commit: Arc<AtomicBool>,
}

/// App-owned speech controller (TTS + STT; one speak and one listen at a time).
pub struct SpeechState {
    tts: Box<dyn TextToSpeech>,
    stt: Box<dyn SpeechToText>,
    speak_generation: AtomicU64,
    listen_generation: AtomicU64,
    active_speak: Mutex<Option<ActiveSpeak>>,
    active_listen: Mutex<Option<ActiveListen>>,
}

impl SpeechState {
    pub fn new(tts: Box<dyn TextToSpeech>, stt: Box<dyn SpeechToText>) -> Self {
        Self {
            tts,
            stt,
            speak_generation: AtomicU64::new(0),
            listen_generation: AtomicU64::new(0),
            active_speak: Mutex::new(None),
            active_listen: Mutex::new(None),
        }
    }

    /// Build default backends with models under `{app_data}/speech/models`.
    pub fn with_models_root(models_root: PathBuf) -> Self {
        Self::new(
            default_tts(models_root.clone()),
            default_stt(models_root),
        )
    }

    pub fn tts_available(&self) -> bool {
        self.tts.available()
    }

    pub fn stt_available(&self) -> bool {
        self.stt.available()
    }

    /// Cancel in-flight TTS.
    pub fn stop_speak(&self) {
        self.speak_generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.active_speak.lock()
            && let Some(active) = guard.take()
        {
            active.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Cancel in-flight listen. `commit` controls whether captured text is kept.
    /// Does not bump generation so the listen worker can still emit `speech:final`.
    pub fn stop_listen(&self, commit: bool) {
        if let Ok(mut guard) = self.active_listen.lock()
            && let Some(active) = guard.as_mut()
        {
            active.commit.store(commit, Ordering::SeqCst);
            active.cancel.store(true, Ordering::SeqCst);
        }
    }

    pub fn begin_speak(&self) -> Result<(u64, Arc<AtomicBool>), SpeechError> {
        if !self.tts.available() {
            return Err(SpeechError::Unavailable);
        }

        self.stop_listen(false);

        if let Ok(mut guard) = self.active_speak.lock()
            && let Some(active) = guard.take()
        {
            active.cancel.store(true, Ordering::SeqCst);
        }

        let generation = self
            .speak_generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.active_speak.lock() {
            *guard = Some(ActiveSpeak {
                generation,
                cancel: Arc::clone(&cancel),
            });
        }
        Ok((generation, cancel))
    }

    pub fn begin_listen(&self) -> Result<(u64, Arc<AtomicBool>, Arc<AtomicBool>), SpeechError> {
        if !self.stt.available() {
            return Err(SpeechError::Unavailable);
        }

        self.stop_speak();

        if let Ok(mut guard) = self.active_listen.lock()
            && let Some(active) = guard.take()
        {
            active.commit.store(false, Ordering::SeqCst);
            active.cancel.store(true, Ordering::SeqCst);
        }

        let generation = self
            .listen_generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let commit = Arc::new(AtomicBool::new(true));
        if let Ok(mut guard) = self.active_listen.lock() {
            *guard = Some(ActiveListen {
                generation,
                cancel: Arc::clone(&cancel),
                commit: Arc::clone(&commit),
            });
        }
        Ok((generation, cancel, commit))
    }

    pub fn clear_speak_if_current(&self, generation: u64) {
        if let Ok(mut guard) = self.active_speak.lock()
            && guard
                .as_ref()
                .is_some_and(|active| active.generation == generation)
        {
            guard.take();
        }
    }

    pub fn clear_listen_if_current(&self, generation: u64) {
        if let Ok(mut guard) = self.active_listen.lock()
            && guard
                .as_ref()
                .is_some_and(|active| active.generation == generation)
        {
            guard.take();
        }
    }

    pub fn is_speak_current(&self, generation: u64) -> bool {
        self.speak_generation.load(Ordering::SeqCst) == generation
    }

    pub fn is_listen_current(&self, generation: u64) -> bool {
        self.listen_generation.load(Ordering::SeqCst) == generation
    }

    pub fn warm_blocking(&self) -> Result<(), SpeechError> {
        self.tts.warm()
    }

    pub fn speak_blocking(&self, text: &str, cancel: &Arc<AtomicBool>) -> Result<(), SpeechError> {
        self.tts.speak(text, cancel)
    }

    pub fn listen_blocking(
        &self,
        cancel: &AtomicBool,
        commit: &AtomicBool,
        callbacks: ListenCallbacks<'_>,
    ) -> Result<String, SpeechError> {
        self.stt.listen(cancel, commit, callbacks)
    }
}

/// Factory for the active TTS backend. Swap implementations here for later A/B tests.
fn default_tts(models_root: PathBuf) -> Box<dyn TextToSpeech> {
    Box::new(SherpaTextToSpeech::new(models_root))
}

/// Factory for the active STT backend. Swap implementations here for later A/B tests.
fn default_stt(models_root: PathBuf) -> Box<dyn SpeechToText> {
    Box::new(SherpaSpeechToText::new(models_root))
}

pub fn emit_state(app: &AppHandle, state: SpeechPlaybackState) {
    let _ = app.emit(EVENT_SPEECH_STATE, SpeechStateEvent { state });
}

pub fn emit_error(app: &AppHandle, error: &SpeechError) {
    let _ = app.emit(
        EVENT_SPEECH_ERROR,
        SpeechErrorEvent {
            code: error.code().to_string(),
            message: error.user_message(),
        },
    );
}

pub fn emit_partial(app: &AppHandle, text: impl Into<String>) {
    let _ = app.emit(
        EVENT_SPEECH_PARTIAL,
        SpeechPartialEvent { text: text.into() },
    );
}

pub fn emit_final(app: &AppHandle, text: impl Into<String>) {
    let _ = app.emit(
        EVENT_SPEECH_FINAL,
        SpeechFinalEvent { text: text.into() },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_backend_reports_unavailable() {
        let state = SpeechState::new(
            Box::new(UnsupportedTextToSpeech),
            Box::new(UnsupportedTextToSpeech),
        );
        assert!(!state.tts_available());
        assert!(!state.stt_available());
        let err = state.begin_speak().expect_err("should be unavailable");
        assert!(matches!(err, SpeechError::Unavailable));
        let err = state.begin_listen().expect_err("should be unavailable");
        assert!(matches!(err, SpeechError::Unavailable));
        let err = state.warm_blocking().expect_err("warm should be unavailable");
        assert!(matches!(err, SpeechError::Unavailable));
    }

    #[test]
    fn stop_sets_cancel_on_active_utterance() {
        let state = SpeechState::new(
            Box::new(UnsupportedTextToSpeech),
            Box::new(UnsupportedTextToSpeech),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut guard = state.active_speak.lock().expect("lock");
            *guard = Some(ActiveSpeak {
                generation: 0,
                cancel: Arc::clone(&cancel),
            });
        }
        state.stop_speak();
        assert!(cancel.load(Ordering::SeqCst));
        assert!(state.active_speak.lock().expect("lock").is_none());
    }

    #[test]
    fn stop_listen_respects_commit_flag() {
        let state = SpeechState::new(
            Box::new(UnsupportedTextToSpeech),
            Box::new(UnsupportedTextToSpeech),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let commit = Arc::new(AtomicBool::new(true));
        {
            let mut guard = state.active_listen.lock().expect("lock");
            *guard = Some(ActiveListen {
                generation: 0,
                cancel: Arc::clone(&cancel),
                commit: Arc::clone(&commit),
            });
        }
        state.stop_listen(false);
        assert!(cancel.load(Ordering::SeqCst));
        assert!(!commit.load(Ordering::SeqCst));
        assert!(state.active_listen.lock().expect("lock").is_some());
    }

    #[test]
    fn model_missing_error_code_is_stable() {
        let error = SpeechError::ModelMissing;
        assert_eq!(error.code(), "model_missing");
        assert!(error.user_message().contains("network"));
    }
}
