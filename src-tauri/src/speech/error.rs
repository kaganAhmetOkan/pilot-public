use thiserror::Error;

#[derive(Debug, Error)]
pub enum SpeechError {
    #[error("Speech is not available on this platform.")]
    Unavailable,
    #[error("Microphone access was denied.")]
    MicDenied,
    #[error(
        "Speech models are missing or incomplete. Check your network and try Mic or Speak replies again."
    )]
    ModelMissing,
    #[error("{0}")]
    Engine(String),
}

impl SpeechError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::MicDenied => "mic_denied",
            Self::ModelMissing => "model_missing",
            Self::Engine(_) => "engine",
        }
    }

    pub fn user_message(&self) -> String {
        self.to_string()
    }
}
