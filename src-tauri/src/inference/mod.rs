//! Local inference integration.
//!
//! Runtime-specific details stay in this module (currently Ollama). Shared
//! conversation and presentation code should depend on [`OllamaClient`]'s
//! public surface or the shared types/errors here — not on Ollama HTTP shapes.

pub mod backend;
pub mod error;
pub mod ollama;
pub mod types;

pub use backend::ChatBackend;
pub use error::{InferenceError, InferenceErrorCode};
pub use ollama::OllamaClient;
pub use types::{ChatMessage, ChatRole, ModelTurn, ToolCall, ToolCallFunction};
