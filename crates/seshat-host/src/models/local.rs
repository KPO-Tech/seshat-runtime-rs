//! The local model engines on this machine: which answer, and which models they hold (15.3).

use std::time::Duration;

use seshat_core_egress::EgressClient;
use seshat_model_local::{LocalEngine, LocalModel, llamacpp, ollama, vllm};

use crate::host::Host;
use crate::models::providers::{ProviderConfig, ProviderKind};

/// How long to wait for a connection to a local engine: a closed port answers at once, a firewall does not.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// An engine on this machine answers in milliseconds, and a closed port is refused: on Windows the refusal takes about two
/// seconds, which every page that asks would wait for. A short wait is enough for the address of this machine.
const LOOPBACK_TIMEOUT: Duration = Duration::from_millis(700);

/// How long to wait for a connection to the engine at `url`.
fn connect_timeout(url: &str) -> Duration {
    if ["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .any(|host| url.contains(host))
    {
        LOOPBACK_TIMEOUT
    } else {
        CONNECT_TIMEOUT
    }
}

/// What one engine answered.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineStatus {
    /// The id of its provider (`ollama`, `llamacpp`, `vllm`).
    pub id: &'static str,
    /// A name to show.
    pub name: &'static str,
    /// The address it was asked at.
    pub url: String,
    /// Whether it answered.
    pub running: bool,
    /// Its version, when it says.
    pub version: Option<String>,
    /// The models it holds; empty when it does not answer.
    pub models: Vec<LocalModel>,
}

/// The address of an engine: the one of its provider when the person set one up (without the `/v1` the OpenAI-style
/// engines are called at), else its default.
fn address(configured: Option<&str>, default: &str) -> String {
    configured.map_or_else(
        || default.to_owned(),
        |url| {
            let url = url.trim_end_matches('/');
            url.strip_suffix("/v1").unwrap_or(url).to_owned()
        },
    )
}

async fn probe<E: LocalEngine>(id: &'static str, name: &'static str, engine: &E, url: String) -> EngineStatus {
    let (detected, models) = tokio::join!(engine.detect(), engine.installed());
    EngineStatus {
        id,
        name,
        url,
        running: detected.is_ok(),
        version: detected.ok().and_then(|d| d.version),
        models: models.unwrap_or_default(),
    }
}

impl Host {
    /// Sets up as a provider each engine that answers and has none yet: the person installed it, so it is theirs to use
    /// without a setup step. It is not offered in the chat until the person turns it on (a local engine often holds
    /// title or embedding models only). An engine that is already a provider is left as it is.
    pub fn adopt_local_engines(&self, engines: &[EngineStatus]) {
        let configured = self.providers().list().unwrap_or_default();
        for engine in engines.iter().filter(|e| e.running) {
            if configured.iter().any(|p| p.id == engine.id) {
                continue;
            }
            let config = match engine.id {
                "ollama" => ProviderConfig::new("ollama", "Ollama", ProviderKind::Ollama, engine.url.clone()),
                "llamacpp" => ProviderConfig::new(
                    "llamacpp",
                    "llama.cpp",
                    ProviderKind::OpenAi,
                    format!("{}/v1", engine.url),
                ),
                "vllm" => ProviderConfig::new("vllm", "vLLM", ProviderKind::OpenAi, format!("{}/v1", engine.url)),
                _ => continue,
            };
            let config = ProviderConfig {
                enabled: false,
                ..config
            };
            let _ = self.providers().upsert(config);
        }
    }

    /// Asks Ollama, llama.cpp and vLLM whether they answer, at the address of their provider when one is set up and at
    /// their default one otherwise, and which models they hold. All three are asked at once and none is an error: an
    /// engine that is not running is reported as such.
    pub async fn local_engines(&self) -> Vec<EngineStatus> {
        let configured = self.providers().list().unwrap_or_default();
        let url_of = |id: &str| configured.iter().find(|p| p.id == id).map(|p| p.base_url.clone());
        let ollama_url =
            url_of("ollama").unwrap_or_else(|| ollama::resolve_url(std::env::var("OLLAMA_HOST").ok().as_deref()));
        let llama_url = address(url_of("llamacpp").as_deref(), llamacpp::DEFAULT_URL);
        let vllm_url = address(url_of("vllm").as_deref(), vllm::DEFAULT_URL);
        let client = |url: &str| EgressClient::new(self.egress(), connect_timeout(url));
        let (Ok(ollama_client), Ok(llama_client), Ok(vllm_client)) =
            (client(&ollama_url), client(&llama_url), client(&vllm_url))
        else {
            return Vec::new();
        };
        let ollama_engine = ollama::OllamaEngine::new(ollama_client, &ollama_url);
        let llama_engine = llamacpp::LlamaCppEngine::new(llama_client, &llama_url);
        let vllm_engine = vllm::VllmEngine::new(vllm_client, &vllm_url);
        let (a, b, c) = tokio::join!(
            probe("ollama", "Ollama", &ollama_engine, ollama_url.clone()),
            probe("llamacpp", "llama.cpp", &llama_engine, llama_url.clone()),
            probe("vllm", "vLLM", &vllm_engine, vllm_url.clone()),
        );
        vec![a, b, c]
    }
}

#[cfg(test)]
mod tests {
    use super::{CONNECT_TIMEOUT, LOOPBACK_TIMEOUT, address, connect_timeout};

    #[test]
    fn a_local_engine_gets_a_short_wait_and_a_remote_one_the_long_one() {
        assert_eq!(connect_timeout("http://localhost:8000"), LOOPBACK_TIMEOUT);
        assert_eq!(connect_timeout("http://127.0.0.1:8080"), LOOPBACK_TIMEOUT);
        assert_eq!(connect_timeout("http://gpu-box:8000"), CONNECT_TIMEOUT);
    }

    #[test]
    fn the_engine_address_drops_the_openai_root() {
        assert_eq!(address(Some("http://gpu:8080/v1"), "d"), "http://gpu:8080");
        assert_eq!(address(Some("http://gpu:8080/"), "d"), "http://gpu:8080");
        assert_eq!(address(None, "http://localhost:8000"), "http://localhost:8000");
    }
}

#[cfg(test)]
mod adoption_tests {
    use super::EngineStatus;
    use crate::Host;

    fn engine(id: &'static str, url: &str, running: bool) -> EngineStatus {
        EngineStatus {
            id,
            name: id,
            url: url.to_owned(),
            running,
            version: None,
            models: Vec::new(),
        }
    }

    #[test]
    fn an_engine_found_running_is_set_up_but_not_offered_in_the_chat() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path().join("data")).unwrap();
        host.adopt_local_engines(&[
            engine("ollama", "http://localhost:11434", true),
            engine("llamacpp", "http://127.0.0.1:8080", true),
            engine("vllm", "http://localhost:8000", false),
        ]);
        let providers = host.providers().list().unwrap();
        let ids: Vec<&str> = providers.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["ollama", "llamacpp"], "a stopped engine is not set up");
        assert!(
            providers.iter().all(|p| !p.enabled),
            "off in the chat until the person turns it on"
        );

        let mut on = providers[0].clone();
        on.enabled = true;
        host.providers().upsert(on).unwrap();
        host.adopt_local_engines(&[engine("ollama", "http://localhost:11434", true)]);
        assert!(
            host.providers().list().unwrap()[0].enabled,
            "an engine already set up is left as the person left it"
        );
    }
}
