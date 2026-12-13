//! Embeddings (13.4): `/api/embed`.

use serde::Deserialize;
use serde_json::json;

use super::OllamaEngine;

/// The vectors of a batch of texts.
#[derive(Clone, Debug, PartialEq)]
pub struct Embeddings {
    /// One vector per input text, in the order of the inputs.
    pub vectors: Vec<Vec<f32>>,
    /// The tokens the engine read, when it says.
    pub tokens: Option<u64>,
}

#[derive(Deserialize)]
struct Answer {
    embeddings: Vec<Vec<f32>>,
    prompt_eval_count: Option<u64>,
}

impl OllamaEngine {
    /// Turns `inputs` into vectors with the embedding model `model`.
    ///
    /// # Errors
    ///
    /// [`seshat_core_types::ErrorKind::InvalidInput`] when the model is not installed, [`seshat_core_types::ErrorKind::Provider`]
    /// when it cannot embed or the answer does not hold one vector per input.
    pub async fn embed(&self, model: &str, inputs: &[String]) -> seshat_core_types::Result<Embeddings> {
        let answer: Answer = self
            .call("/api/embed", Some(json!({ "model": model, "input": inputs })), None)
            .await?;
        if answer.embeddings.len() != inputs.len() {
            return Err(seshat_core_types::Error::new(
                seshat_core_types::ErrorKind::Provider,
                format!(
                    "Ollama returned {} vectors for {} texts",
                    answer.embeddings.len(),
                    inputs.len()
                ),
            ));
        }
        Ok(Embeddings {
            vectors: answer.embeddings,
            tokens: answer.prompt_eval_count,
        })
    }
}
