//! Ollama's models from the host: download one by name with its progress, delete one, read what it is (15.7a).
//!
//! The pull is a stream in `seshat-model-local`; here it runs in the background and its progress is kept in a list the page
//! asks for, like the downloads from Hugging Face.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use seshat_core_egress::EgressClient;
use seshat_core_types::{Error, ErrorKind};
use seshat_model_local::ollama::{self, OllamaEngine};
use seshat_model_local::{CancellationToken, LocalEngine, LocalModel, ModelManager};

use crate::host::Host;
use crate::models::downloads::{DownloadState, lock};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// One download of a model by Ollama.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PullInfo {
    /// The model asked for (`qwen3:0.6b`).
    pub name: String,
    /// What it is doing.
    pub state: DownloadState,
    /// What Ollama said last (`pulling manifest`, `verifying sha256 digest`).
    pub status: String,
    /// The size of all the layers seen so far.
    pub total: u64,
    /// How much has arrived, over all of them.
    pub completed: u64,
    /// Why it failed.
    pub error: Option<String>,
}

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::InvalidInput, message.to_owned())
}

/// A model name Ollama can be asked for: no spaces, no control characters, not empty, not absurdly long.
fn check_name(name: &str) -> seshat_core_types::Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.len() > 200 || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid("a model name has no spaces, like `qwen3:0.6b`"));
    }
    Ok(name)
}

impl Host {
    /// The Ollama of this machine: at the address of its provider when one is set up, else where it listens by default.
    pub(crate) fn ollama_engine(&self) -> seshat_core_types::Result<OllamaEngine> {
        let url = self.providers().get("ollama")?.map_or_else(
            || ollama::resolve_url(std::env::var("OLLAMA_HOST").ok().as_deref()),
            |p| p.base_url,
        );
        Ok(OllamaEngine::new(
            EgressClient::new(self.egress(), CONNECT_TIMEOUT)?,
            url,
        ))
    }

    /// The downloads by Ollama, oldest first.
    #[must_use]
    pub fn ollama_pulls(&self) -> Vec<PullInfo> {
        lock(&self.downloads.pulls).clone()
    }

    /// Starts downloading a model by name, in the background. One that is already coming is returned as it is.
    ///
    /// # Errors
    /// The name is not a model name, or Ollama cannot be reached with a client.
    pub fn start_ollama_pull(&self, name: &str) -> seshat_core_types::Result<PullInfo> {
        let name = check_name(name)?.to_owned();
        if let Some(running) = lock(&self.downloads.pulls)
            .iter()
            .find(|p| p.name == name && p.state == DownloadState::Running)
        {
            return Ok(running.clone());
        }
        let engine = self.ollama_engine()?;
        let info = PullInfo {
            name: name.clone(),
            state: DownloadState::Running,
            status: "starting".to_owned(),
            total: 0,
            completed: 0,
            error: None,
        };
        {
            let mut pulls = lock(&self.downloads.pulls);
            pulls.retain(|p| p.name != name);
            pulls.push(info.clone());
        }
        let cancel = CancellationToken::new();
        lock(&self.downloads.cancels).insert(format!("pull:{name}"), cancel.clone());
        let registry = Arc::clone(&self.downloads);
        tokio::spawn(async move {
            let outcome = run_pull(&engine, &name, &registry, cancel).await;
            lock(&registry.cancels).remove(&format!("pull:{name}"));
            if let Some(item) = lock(&registry.pulls).iter_mut().find(|p| p.name == name) {
                match outcome {
                    Ok(()) => item.state = DownloadState::Done,
                    Err(error) if error.kind() == ErrorKind::Cancelled => item.state = DownloadState::Cancelled,
                    Err(error) => {
                        item.state = DownloadState::Failed;
                        item.error = Some(error.to_string());
                    }
                }
            }
        });
        Ok(info)
    }

    /// Stops a download by Ollama; `false` when none runs under that name.
    pub fn cancel_ollama_pull(&self, name: &str) -> bool {
        lock(&self.downloads.cancels)
            .get(&format!("pull:{}", name.trim()))
            .is_some_and(|token| {
                token.cancel();
                true
            })
    }

    /// Deletes a model from Ollama.
    ///
    /// # Errors
    /// The name is not a model name, Ollama does not answer, or it has no such model.
    pub async fn delete_ollama_model(&self, name: &str) -> seshat_core_types::Result<()> {
        self.ollama_engine()?.delete(check_name(name)?).await
    }

    /// What Ollama says about a model: its family, size in parameters, quantisation, context, what it can do.
    ///
    /// # Errors
    /// The name is not a model name, Ollama does not answer, or it has no such model.
    pub async fn describe_ollama_model(&self, name: &str) -> seshat_core_types::Result<LocalModel> {
        self.ollama_engine()?.describe(check_name(name)?).await
    }
}

/// Follows the stream to its end, keeping the list up to date: the sizes of all the layers added together.
async fn run_pull(
    engine: &OllamaEngine,
    name: &str,
    registry: &crate::models::downloads::Downloads,
    cancel: CancellationToken,
) -> seshat_core_types::Result<()> {
    let mut layers: HashMap<String, (u64, u64)> = HashMap::new();
    let mut steps = engine.pull(name, cancel);
    while let Some(step) = steps.next().await {
        let step = step?;
        if let (Some(digest), Some(total)) = (&step.digest, step.total) {
            layers.insert(digest.clone(), (total, step.completed.unwrap_or(0)));
        }
        let total: u64 = layers.values().map(|l| l.0).sum();
        let completed: u64 = layers.values().map(|l| l.1).sum();
        if let Some(item) = lock(&registry.pulls).iter_mut().find(|p| p.name == name) {
            item.status = step.status;
            item.total = total;
            item.completed = completed.min(total);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check_name;

    #[test]
    fn a_model_name_has_no_spaces_and_is_not_empty() {
        assert_eq!(check_name(" qwen3:0.6b ").unwrap(), "qwen3:0.6b");
        assert_eq!(check_name("hf.co/org/model:Q4_K_M").unwrap(), "hf.co/org/model:Q4_K_M");
        assert!(check_name("").is_err());
        assert!(check_name("two words").is_err());
        assert!(check_name("a\nb").is_err());
    }
}
