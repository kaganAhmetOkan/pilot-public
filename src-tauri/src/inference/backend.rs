use serde_json::Value;
use tokio::sync::oneshot;

use super::error::InferenceError;
use super::types::{ChatMessage, ModelTurn};

/// Replaceable inference backend used by the orchestrator.
pub trait ChatBackend: Send + Sync {
    fn chat_turn(
        &self,
        model: &str,
        messages: &[ChatMessage],
        tools: &Value,
        cancel_rx: oneshot::Receiver<()>,
    ) -> impl std::future::Future<Output = Result<ModelTurn, InferenceError>> + Send;
}
