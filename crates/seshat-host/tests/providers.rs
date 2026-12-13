//! Providers, keys, the live model list and its merge with the catalogue.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use seshat_core_egress::EgressPolicy;
use seshat_core_types::{ContentBlock, ErrorKind, ImageSource, Message, Role, ToolResultContent};
use seshat_host::{
    FileSecrets, Host, ModelSource, ProviderConfig, ProviderKind, Secrets, Selection, build_model, live_models,
    merge_models,
};
use seshat_model_api::{CancellationToken, ModelRequest, complete};
use seshat_model_catalog::{Catalog, Model, ModelDefaults, ModelPolicy, Protocol, Provider};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn host() -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    (dir, host)
}

fn catalog() -> Catalog {
    let mut catalog = Catalog::new("test");
    let mut openai = Provider::new("openai", "OpenAI");
    openai.protocol = Some(Protocol::OpenAiCompatible);
    openai.base_url = Some("https://api.openai.com/v1".into());
    openai.env = vec!["OPENAI_API_KEY".into()];
    for (id, window, vision) in [
        ("gpt-big", 400_000, true),
        ("gpt-small", 128_000, false),
        ("gpt-gone", 8_000, false),
    ] {
        let mut model = Model::new(id, id.to_uppercase());
        model.context_window = window;
        if vision {
            model.input_modalities = vec!["text".into(), "image".into()];
        }
        openai.models.insert(id.into(), model);
    }
    catalog.insert(openai);
    let mut anthropic = Provider::new("anthropic", "Anthropic");
    anthropic.protocol = Some(Protocol::Other("@ai-sdk/anthropic".into()));
    anthropic.env = vec!["ANTHROPIC_API_KEY".into()];
    let mut claude = Model::new("claude-x", "Claude X");
    claude.context_window = 200_000;
    anthropic.models.insert("claude-x".into(), claude);
    catalog.insert(anthropic);
    let mut stranger = Provider::new("stranger", "Stranger");
    stranger.protocol = Some(Protocol::OpenAiCompatible);
    stranger.base_url = Some("https://stranger.example/v1".into());
    stranger.verified = false;
    catalog.insert(stranger);
    catalog
}

fn no_env(_: &str) -> Option<String> {
    None
}

#[test]
fn a_catalogue_provider_is_added_with_its_url_and_key_variable_and_unverified_ones_are_refused() {
    let (_dir, host) = host();
    let p = host.providers();
    let added = p.add_from_catalog(&catalog(), "openai").unwrap();
    assert_eq!(
        (added.kind, added.base_url.as_str(), added.api_key_env.as_deref()),
        (
            ProviderKind::OpenAi,
            "https://api.openai.com/v1",
            Some("OPENAI_API_KEY")
        )
    );
    let claude = p.add_from_catalog(&catalog(), "anthropic").unwrap();
    assert_eq!(
        (claude.kind, claude.base_url.as_str()),
        (ProviderKind::Anthropic, "https://api.anthropic.com")
    );

    let refused = p.add_from_catalog(&catalog(), "stranger").unwrap_err();
    assert!(
        refused.message().contains("add it with its URL"),
        "{}",
        refused.message()
    );
    assert!(p.add_from_catalog(&catalog(), "nobody").is_err());

    let confirmed = p
        .upsert(ProviderConfig::new(
            "stranger",
            "Stranger",
            ProviderKind::OpenAi,
            "https://stranger.example/v1/",
        ))
        .unwrap();
    assert_eq!(
        confirmed.base_url, "https://stranger.example/v1",
        "the trailing slash is dropped"
    );
    assert_eq!(p.list().unwrap().len(), 3);
}

#[test]
fn a_record_is_checked_and_replacing_keeps_its_place() {
    let (_dir, host) = host();
    let p = host.providers();
    let make = |id: &str, name: &str, url: &str| ProviderConfig::new(id, name, ProviderKind::OpenAi, url);
    assert!(
        p.upsert(make("../x", "X", "https://a.example")).is_err(),
        "an id is never a path"
    );
    assert!(p.upsert(make("x", "  ", "https://a.example")).is_err());
    assert!(p.upsert(make("x", "X", "ftp://a.example")).is_err());
    assert!(p.upsert(make("x", "X", "https://")).is_err());

    p.upsert(make("a", "A", "https://a.example")).unwrap();
    p.upsert(make("b", "B", "https://b.example")).unwrap();
    p.upsert(make("a", "A2", "https://a2.example")).unwrap();
    let list = p.list().unwrap();
    assert_eq!(list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["A2", "B"]);

    let reopened = Host::open(host.data_dir()).unwrap();
    assert_eq!(reopened.providers().list().unwrap(), list, "kept across a reopen");
}

#[test]
fn a_key_is_found_stored_first_then_in_the_named_variable_then_in_the_catalogues() {
    let (_dir, host) = host();
    let p = host.providers();
    let catalog = catalog();
    let mut config = p.add_from_catalog(&catalog, "openai").unwrap();
    let env: HashMap<&str, &str> = HashMap::from([("OPENAI_API_KEY", "from-catalog"), ("MY_KEY", " from-record ")]);
    let lookup = |name: &str| env.get(name).map(|v| (*v).to_owned());

    assert_eq!(
        p.api_key(&config, Some(&catalog), lookup).unwrap().as_deref(),
        Some("from-catalog")
    );
    config.api_key_env = Some("MY_KEY".into());
    assert_eq!(
        p.api_key(&config, Some(&catalog), lookup).unwrap().as_deref(),
        Some("from-record"),
        "the record's variable wins over the catalogue's, and is trimmed"
    );
    p.set_key("openai", "  sk-typed  ").unwrap();
    assert_eq!(
        p.api_key(&config, Some(&catalog), lookup).unwrap().as_deref(),
        Some("sk-typed")
    );
    assert!(p.has_stored_key("openai").unwrap());
    assert!(p.clear_key("openai").unwrap() && !p.clear_key("openai").unwrap());
    assert_eq!(p.api_key(&config, None, no_env).unwrap(), None, "nothing anywhere");

    assert!(p.set_key("ghost", "k").is_err() && p.set_key("openai", "  ").is_err());
}

#[test]
fn a_key_is_in_the_private_file_and_nowhere_else() {
    let (_dir, host) = host();
    let p = host.providers();
    p.add_from_catalog(&catalog(), "openai").unwrap();
    p.set_key("openai", "sk-very-secret").unwrap();
    p.select(&Selection::new("openai", "gpt-big")).unwrap();

    let settings = std::fs::read_to_string(host.data_dir().join("settings.json")).unwrap();
    assert!(
        !settings.contains("sk-very-secret"),
        "never in the settings: {settings}"
    );
    let secrets = std::fs::read_to_string(host.data_dir().join("secrets.json")).unwrap();
    assert!(secrets.contains("sk-very-secret"));
    let shown = format!(
        "{:?} {:?}",
        FileSecrets::new(host.data_dir().join("secrets.json")),
        host
    );
    assert!(!shown.contains("sk-very-secret"), "never in a Debug output: {shown}");

    assert!(p.remove("openai").unwrap());
    assert!(
        !std::fs::read_to_string(host.data_dir().join("secrets.json"))
            .unwrap()
            .contains("sk-very-secret"),
        "removing the provider removes its key"
    );
    assert_eq!(p.selection().unwrap(), None, "and a default that named it");
}

#[test]
fn the_default_model_is_chosen_or_suggested_from_the_providers_that_can_be_called() {
    let (_dir, host) = host();
    let p = host.providers();
    let catalog = catalog();
    let policy = ModelPolicy::new()
        .prefer("openai", ModelDefaults::new(["gpt-big"], ["gpt-small"]))
        .prefer("anthropic", ModelDefaults::new(["claude-x"], ["claude-x"]));
    p.add_from_catalog(&catalog, "openai").unwrap();
    p.add_from_catalog(&catalog, "anthropic").unwrap();
    assert_eq!(
        p.selection_or_suggestion(&catalog, &policy, no_env).unwrap(),
        None,
        "no key anywhere"
    );

    let anthropic_only = |n: &str| (n == "ANTHROPIC_API_KEY").then(|| "k".to_owned());
    let suggested = p
        .selection_or_suggestion(&catalog, &policy, anthropic_only)
        .unwrap()
        .unwrap();
    assert_eq!(suggested.provider, "anthropic", "the first provider that has a key");

    p.set_key("openai", "sk").unwrap();
    assert_eq!(
        p.selection_or_suggestion(&catalog, &policy, no_env).unwrap(),
        Some(Selection::new("openai", "gpt-big"))
    );

    p.select(&Selection::new("anthropic", "claude-x")).unwrap();
    assert_eq!(
        p.selection_or_suggestion(&catalog, &policy, no_env).unwrap(),
        Some(Selection::new("anthropic", "claude-x")),
        "a choice beats a suggestion"
    );
    assert!(p.select(&Selection::new("ghost", "m")).is_err() && p.select(&Selection::new("openai", " ")).is_err());
}

#[test]
fn a_local_url_needs_no_key_and_a_hosted_one_says_what_to_set() {
    let local = ProviderConfig::new("lm", "LM Studio", ProviderKind::OpenAi, "http://localhost:1234/v1");
    assert!(local.is_local());
    assert!(ProviderConfig::new("a", "A", ProviderKind::OpenAi, "http://127.0.0.1/v1").is_local());
    assert!(!ProviderConfig::new("a", "A", ProviderKind::OpenAi, "https://localhost.evil.example/v1").is_local());
    assert!(!ProviderConfig::new("a", "A", ProviderKind::OpenAi, "https://user@api.openai.com/localhost").is_local());

    assert!(build_model(&local, "m", None, Arc::new(EgressPolicy::allow_all())).is_ok());
    let mut hosted = ProviderConfig::new("openai", "OpenAI", ProviderKind::OpenAi, "https://api.openai.com/v1");
    hosted.api_key_env = Some("OPENAI_API_KEY".into());
    let error = build_model(&hosted, "m", None, Arc::new(EgressPolicy::allow_all()))
        .err()
        .unwrap();
    assert_eq!(error.kind(), ErrorKind::Auth);
    assert!(error.message().contains("OPENAI_API_KEY"), "{}", error.message());
    assert!(build_model(&hosted, "m", Some("sk"), Arc::new(EgressPolicy::allow_all())).is_ok());
    let claude = ProviderConfig::new(
        "anthropic",
        "Anthropic",
        ProviderKind::Anthropic,
        "https://api.anthropic.com",
    );
    assert!(build_model(&claude, "m", Some("k"), Arc::new(EgressPolicy::allow_all())).is_ok());
    assert!(build_model(&claude, "m", None, Arc::new(EgressPolicy::allow_all())).is_err());
}

/// A one-answer-at-a-time HTTP server on loopback that records the request heads it receives.
struct Server {
    url: String,
    heads: Arc<Mutex<Vec<String>>>,
}

async fn serve(status: &'static str, body: &'static str) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let heads = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&heads);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buffer = vec![0u8; 8192];
            let n = socket.read(&mut buffer).await.unwrap_or(0);
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buffer[..n]).to_lowercase());
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    Server { url, heads }
}

#[tokio::test]
async fn the_live_list_of_an_openai_compatible_provider_is_asked_with_the_bearer_key() {
    let server = serve(
        "200 OK",
        r#"{"data":[{"id":"gpt-big"},{"id":"text-embedding-3"},{"id":"mystery-1"}]}"#,
    )
    .await;
    let config = ProviderConfig::new("x", "X", ProviderKind::OpenAi, format!("{}/v1/", server.url));
    let ids = live_models(&config, Some("sk-test"), Arc::new(EgressPolicy::allow_all()))
        .await
        .unwrap();
    assert_eq!(ids, ["gpt-big", "text-embedding-3", "mystery-1"]);
    let head = server.heads.lock().unwrap()[0].clone();
    assert!(head.starts_with("get /v1/models "), "{head}");
    assert!(head.contains("authorization: bearer sk-test"), "{head}");
}

#[tokio::test]
async fn the_anthropic_list_uses_its_own_headers_and_path() {
    let server = serve("200 OK", r#"{"data":[{"id":"claude-x"}]}"#).await;
    let config = ProviderConfig::new("a", "A", ProviderKind::Anthropic, server.url.clone());
    let ids = live_models(&config, Some("k-1"), Arc::new(EgressPolicy::allow_all()))
        .await
        .unwrap();
    assert_eq!(ids, ["claude-x"]);
    let head = server.heads.lock().unwrap()[0].clone();
    assert!(head.starts_with("get /v1/models "), "{head}");
    assert!(
        head.contains("x-api-key: k-1") && head.contains("anthropic-version: 2023-06-01"),
        "{head}"
    );
    assert!(!head.contains("authorization"), "{head}");
}

#[tokio::test]
async fn a_refused_key_is_an_auth_error_and_other_failures_are_told_apart() {
    let egress = || Arc::new(EgressPolicy::allow_all());
    let refused = serve("401 Unauthorized", "{}").await;
    let config = ProviderConfig::new("x", "X", ProviderKind::OpenAi, refused.url.clone());
    assert_eq!(
        live_models(&config, Some("bad"), egress()).await.unwrap_err().kind(),
        ErrorKind::Auth
    );

    let broken = serve("500 Internal Server Error", "{}").await;
    let config = ProviderConfig::new("x", "X", ProviderKind::OpenAi, broken.url.clone());
    assert_eq!(
        live_models(&config, None, egress()).await.unwrap_err().kind(),
        ErrorKind::Provider
    );

    let odd = serve("200 OK", r#"{"models": []}"#).await;
    let config = ProviderConfig::new("x", "X", ProviderKind::OpenAi, odd.url.clone());
    assert_eq!(
        live_models(&config, None, egress()).await.unwrap_err().kind(),
        ErrorKind::Provider
    );

    let config = ProviderConfig::new("x", "X", ProviderKind::OpenAi, "http://127.0.0.1:1");
    assert_eq!(
        live_models(&config, None, egress()).await.unwrap_err().kind(),
        ErrorKind::Unavailable
    );

    let config = ProviderConfig::new("x", "X", ProviderKind::OpenAi, "https://api.openai.com/v1");
    let denied = live_models(&config, Some("k"), Arc::new(EgressPolicy::deny_all()))
        .await
        .unwrap_err();
    assert_eq!(
        denied.kind(),
        ErrorKind::Denied,
        "the egress policy decides where a key may go"
    );
}

/// A server that keeps the whole body of each request and refuses it, so that nothing is asked twice.
async fn keep_bodies() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                request.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&request);
                let Some((head, body)) = text.split_once("\r\n\r\n") else {
                    if read == 0 {
                        break;
                    }
                    continue;
                };
                let length: usize = head
                    .lines()
                    .filter_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(str::to_owned)
                    })
                    .find_map(|value| value.trim().parse().ok())
                    .unwrap_or(0);
                if body.len() >= length || read == 0 {
                    seen.lock().unwrap().push(body.to_owned());
                    break;
                }
            }
            let reply = "HTTP/1.1 400 Bad Request\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}";
            let _ = socket.write_all(reply.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (url, bodies)
}

/// A question with a picture, and a tool's answer holding another.
fn with_pictures() -> ModelRequest {
    let picture = || ImageSource::Base64 {
        media_type: "image/png".into(),
        data: "UElDVFVSRQ==".into(),
    };
    ModelRequest::new(vec![
        Message::new(
            Role::User,
            vec![
                ContentBlock::text("what is this"),
                ContentBlock::Image { source: picture() },
            ],
        ),
        Message::new(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: "call-1".into(),
                name: "screenshot".into(),
                input: serde_json::json!({}),
                provider_data: None,
            }],
        ),
        Message::new(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "call-1".into(),
                content: vec![
                    ToolResultContent::Text {
                        text: "the window".into(),
                    },
                    ToolResultContent::Image { source: picture() },
                ],
                is_error: false,
            }],
        ),
    ])
}

#[tokio::test]
async fn a_model_the_catalogue_knows_to_read_no_image_is_sent_a_line_in_each_pictures_place() {
    let (_dir, host) = host();
    let (url, bodies) = keep_bodies().await;
    let mut config = ProviderConfig::new("mine", "Mine", ProviderKind::OpenAi, format!("{url}/v1"));
    config.catalog_id = Some("openai".into());
    host.providers().upsert(config).unwrap();
    let catalog = catalog();
    let request = with_pictures();
    let sent = async |model: &str, catalog: Option<&Catalog>| {
        let model = host
            .model(
                &Selection::new("mine", model),
                Arc::new(EgressPolicy::allow_all()),
                catalog,
            )
            .await
            .unwrap();
        let _refused = complete(model.as_ref(), &request, CancellationToken::new()).await;
        std::mem::take(&mut *bodies.lock().unwrap()).remove(0)
    };

    let blind = sent("gpt-small", Some(&catalog)).await;
    assert!(
        !blind.contains("UElDVFVSRQ==") && !blind.contains("image_url"),
        "{blind}"
    );
    assert_eq!(blind.matches("this model reads text only").count(), 2, "{blind}");
    assert!(
        blind.contains("what is this") && blind.contains("the window"),
        "{blind}"
    );

    // One that reads them, one the catalogue does not know, and any with no catalogue: as before.
    for (model, catalog) in [
        ("gpt-big", Some(&catalog)),
        ("mystery-1", Some(&catalog)),
        ("gpt-small", None),
    ] {
        let seeing = sent(model, catalog).await;
        assert_eq!(seeing.matches("UElDVFVSRQ==").count(), 2, "{model}: {seeing}");
        assert!(!seeing.contains("reads text only"), "{model}: {seeing}");
    }
    // The conversation keeps its pictures: the request given was not changed.
    assert_eq!(request, with_pictures());
}

#[test]
fn the_merge_keeps_what_the_account_offers_adds_what_the_catalogue_lacks_and_drops_what_is_not_chat() {
    let catalog = catalog();
    let live: Vec<String> = [
        "gpt-small",
        "gpt-big",
        "text-embedding-3",
        "whisper-1",
        "zeta-1",
        "alpha-1",
        "alpha-1",
    ]
    .map(String::from)
    .to_vec();
    let merged = merge_models(Some(&catalog), Some("openai"), Some(&live));
    let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        ["gpt-big", "gpt-small", "alpha-1", "zeta-1"],
        "gpt-gone is not offered; embeddings and speech are out"
    );
    assert_eq!(merged[0].source, ModelSource::Both);
    assert_eq!((merged[0].context_window, merged[0].vision), (Some(400_000), true));
    assert_eq!(merged[2].source, ModelSource::Live);
    assert_eq!(merged[2].context_window, None);

    let offline = merge_models(Some(&catalog), Some("openai"), None);
    assert_eq!(offline.len(), 3, "no live list: the catalogue as it is");
    assert!(offline.iter().all(|m| m.source == ModelSource::Catalog));

    let unknown = merge_models(Some(&catalog), None, Some(&["only-live".to_owned()]));
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0].source, ModelSource::Live);
}

#[test]
fn a_secrets_implementation_can_replace_the_file() {
    #[derive(Default)]
    struct Memory(Mutex<HashMap<String, String>>);
    impl Secrets for Memory {
        fn get(&self, name: &str) -> seshat_core_types::Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(name).cloned())
        }
        fn set(&self, name: &str, value: &str) -> seshat_core_types::Result<()> {
            self.0.lock().unwrap().insert(name.to_owned(), value.to_owned());
            Ok(())
        }
        fn delete(&self, name: &str) -> seshat_core_types::Result<bool> {
            Ok(self.0.lock().unwrap().remove(name).is_some())
        }
    }
    let (_dir, host) = host();
    let host = host.with_secrets(Arc::new(Memory::default()));
    host.providers().add_from_catalog(&catalog(), "openai").unwrap();
    host.providers().set_key("openai", "k").unwrap();
    assert!(host.providers().has_stored_key("openai").unwrap());
    assert!(!host.data_dir().join("secrets.json").exists(), "the file was not used");
}
