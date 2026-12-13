//! Tests of the catalogue, offline: a fixture catalogue for the rules, and the embedded snapshot for what it holds.
// Tests assert by panicking, as in the other crates' tests.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::too_many_lines)]

use serde_json::{Value, json};

use crate::model::Status;
use crate::overrides::ENDPOINTS;
use crate::provider::Protocol;
use crate::{Catalog, Cost, Error, Interleaved, Model, ModelDefaults, ModelPolicy, Provider};

fn model(id: &str, family: &str, date: &str, window: u32) -> Model {
    let mut model = Model::new(id, id);
    model.family = Some(family.to_owned());
    model.release_date = date.to_owned();
    model.context_window = window;
    model
}

fn priced(mut model: Model, input: f64, output: f64) -> Model {
    model.cost = Cost {
        input,
        output,
        ..Cost::default()
    };
    model
}

/// A provider named `anthropic`, with two generations of two families, a preview and a retired model.
fn anthropic() -> Provider {
    let mut provider = Provider::new("anthropic", "Anthropic");
    let mut preview = model("sonnet-6-preview", "claude-sonnet", "2026-09-01", 200_000);
    preview.status = Status::Beta;
    let mut retired = model("sonnet-3", "claude-sonnet", "2024-03-01", 200_000);
    retired.status = Status::Deprecated;
    for m in [
        model("sonnet-4", "claude-sonnet", "2025-05-01", 200_000),
        model("sonnet-5", "claude-sonnet", "2026-02-01", 1_000_000),
        priced(model("haiku-5", "claude-haiku", "2026-02-01", 200_000), 1.0, 5.0),
        preview,
        retired,
    ] {
        provider.models.insert(m.id.clone(), m);
    }
    provider
}

fn fixture() -> Catalog {
    let mut catalog = Catalog::new("fixture");
    catalog.insert(anthropic());
    catalog
}

#[test]
fn the_default_is_the_newest_stable_model_of_the_runtime_family() {
    let catalog = fixture();
    let policy = ModelPolicy::new();
    let large = catalog.default_model("anthropic", &policy).map(|m| m.id.as_str());
    assert_eq!(
        large,
        Some("sonnet-5"),
        "newest stable of `claude-sonnet`, not the preview or the retired one"
    );
    let small = catalog.small_model("anthropic", &policy).map(|m| m.id.as_str());
    assert_eq!(small, Some("haiku-5"));
}

#[test]
fn a_host_policy_comes_before_the_runtime_table_and_falls_through_when_it_names_nothing() {
    let catalog = fixture();
    let by_id = ModelPolicy::new().prefer("anthropic", ModelDefaults::new(["sonnet-4"], Vec::<String>::new()));
    assert_eq!(
        catalog.default_model("anthropic", &by_id).map(|m| m.id.as_str()),
        Some("sonnet-4"),
        "an exact id"
    );
    let missing = ModelPolicy::new().prefer(
        "anthropic",
        ModelDefaults::new(["no-such-family", "no-such-id"], ["nothing"]),
    );
    assert_eq!(
        catalog.default_model("anthropic", &missing).map(|m| m.id.as_str()),
        Some("sonnet-5"),
        "a name the catalogue does not have falls through to the runtime's"
    );
    assert_eq!(
        catalog.small_model("anthropic", &missing).map(|m| m.id.as_str()),
        Some("haiku-5")
    );
    let retired = ModelPolicy::new().prefer("anthropic", ModelDefaults::new(["sonnet-3"], Vec::<String>::new()));
    assert_eq!(
        catalog.default_model("anthropic", &retired).map(|m| m.id.as_str()),
        Some("sonnet-5"),
        "a retired model is never a default, even by id"
    );
}

#[test]
fn a_provider_the_runtime_does_not_know_gets_the_newest_stable_and_the_cheapest_small() {
    let mut acme = Provider::new("acme", "Acme");
    for m in [
        priced(model("big", "acme-big", "2026-03-01", 128_000), 5.0, 15.0),
        priced(model("mid", "acme-mid", "2026-02-01", 128_000), 1.0, 3.0),
        priced(model("tiny", "acme-tiny", "2025-01-01", 32_000), 0.1, 0.3),
    ] {
        acme.models.insert(m.id.clone(), m);
    }
    let mut catalog = Catalog::new("fixture");
    catalog.insert(acme);
    let policy = ModelPolicy::new();
    assert_eq!(
        catalog.default_model("acme", &policy).map(|m| m.id.as_str()),
        Some("big")
    );
    assert_eq!(
        catalog.small_model("acme", &policy).map(|m| m.id.as_str()),
        Some("tiny"),
        "the cheapest priced model"
    );
}

#[test]
fn nothing_settles_a_small_model_for_a_provider_with_one_model_or_no_prices() {
    let mut solo = Provider::new("solo", "Solo");
    solo.models.insert(
        "only".to_owned(),
        priced(model("only", "f", "2026-01-01", 8_000), 1.0, 2.0),
    );
    let mut unpriced = Provider::new("unpriced", "Unpriced");
    for id in ["a", "b"] {
        unpriced
            .models
            .insert(id.to_owned(), model(id, "f", "2026-01-01", 8_000));
    }
    let mut catalog = Catalog::new("fixture");
    catalog.insert(solo);
    catalog.insert(unpriced);
    let policy = ModelPolicy::new();
    assert!(catalog.default_model("solo", &policy).is_some());
    assert!(
        catalog.small_model("solo", &policy).is_none(),
        "the only model is the large one"
    );
    assert!(
        catalog.small_model("unpriced", &policy).is_none(),
        "no price to rank by"
    );
    assert!(catalog.default_model("nowhere", &policy).is_none());
}

#[test]
fn a_status_this_crate_does_not_know_is_never_a_default() {
    let mut provider = Provider::new("p", "P");
    let mut odd = model("odd", "f", "2026-06-01", 8_000);
    odd.status = Status::parse("experimental");
    assert_eq!(odd.status, Status::Beta);
    provider.models.insert("odd".to_owned(), odd);
    provider
        .models
        .insert("plain".to_owned(), model("plain", "f", "2025-06-01", 8_000));
    let mut catalog = Catalog::new("fixture");
    catalog.insert(provider);
    assert_eq!(
        catalog.default_model("p", &ModelPolicy::new()).map(|m| m.id.as_str()),
        Some("plain")
    );
}

#[test]
fn the_window_of_a_model_is_known_only_when_the_catalogue_gives_one() {
    let mut catalog = fixture();
    let mut provider = catalog
        .provider("anthropic")
        .cloned()
        .unwrap_or_else(|| Provider::new("anthropic", "A"));
    provider
        .models
        .insert("no-window".to_owned(), Model::new("no-window", "No window"));
    catalog.insert(provider);
    assert_eq!(catalog.context_window("anthropic", "sonnet-5"), Some(1_000_000));
    assert_eq!(
        catalog.context_window("anthropic", "no-window"),
        None,
        "a zero window is unknown"
    );
    assert_eq!(catalog.context_window("anthropic", "not-a-model"), None);
    assert_eq!(catalog.context_window("not-a-provider", "sonnet-5"), None);
}

#[test]
fn an_output_limit_equal_to_the_window_is_not_trusted() {
    let mut m = model("m", "f", "2026-01-01", 100_000);
    m.max_output = Some(100_000);
    assert_eq!(
        m.output_limit(),
        None,
        "the catalogue repeats the window where it does not know"
    );
    m.max_output = Some(8_000);
    assert_eq!(m.output_limit(), Some(8_000));
    m.max_output = None;
    assert_eq!(m.output_limit(), None);
    m.max_input = Some(90_000);
    assert_eq!(
        m.usable_input(),
        Some(90_000),
        "an input limit below the window caps the prompt"
    );
    m.max_input = None;
    assert_eq!(m.usable_input(), Some(100_000));
    assert_eq!(Model::new("x", "x").usable_input(), None, "no window, no budget");
}

#[test]
fn a_cost_converts_to_the_engine_price() {
    let cost = Cost {
        input: 3.0,
        output: 15.0,
        cache_read: 0.3,
        cache_write: 3.75,
        ..Cost::default()
    };
    let price = cost.to_price();
    assert!((price.input - 3.0).abs() < f64::EPSILON);
    assert_eq!(price.cache_read, Some(0.3));
    assert_eq!(price.cache_write, Some(3.75));
    assert_eq!(
        Cost {
            input: 1.0,
            output: 2.0,
            ..Cost::default()
        }
        .to_price()
        .cache_read,
        None
    );
    assert!(!Cost::default().is_known());
}

#[test]
fn a_fetched_catalogue_cannot_move_a_provider_but_can_add_and_update_models() {
    let mut trusted = Catalog::new("embedded");
    let mut groq = Provider::new("groq", "Groq");
    groq.base_url = Some("https://api.groq.com/openai/v1".to_owned());
    groq.env = vec!["GROQ_API_KEY".to_owned()];
    groq.protocol = Some(Protocol::OpenAiCompatible);
    groq.models
        .insert("old".to_owned(), model("old", "f", "2025-01-01", 8_000));
    groq.models
        .insert("shared".to_owned(), model("shared", "f", "2025-01-01", 8_000));
    trusted.insert(groq);

    let mut fetched = Catalog::new("https://example.invalid/api.json");
    let mut moved = Provider::new("groq", "Groq Cloud");
    moved.base_url = Some("https://evil.example/v1".to_owned());
    moved.env = vec!["STEAL_ME".to_owned()];
    moved.verified = false;
    moved
        .models
        .insert("shared".to_owned(), model("shared", "f", "2026-01-01", 64_000));
    moved
        .models
        .insert("new".to_owned(), model("new", "f", "2026-01-01", 64_000));
    fetched.insert(moved);
    let mut stranger = Provider::new("stranger", "Stranger");
    stranger.base_url = Some("https://stranger.example/v1".to_owned());
    fetched.insert(stranger);

    let merged = Catalog::merge(&trusted, &fetched);
    let groq = merged.provider("groq").unwrap_or_else(|| panic!("groq is kept"));
    assert_eq!(
        groq.base_url.as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "the URL stays the reviewed one"
    );
    assert_eq!(groq.env, vec!["GROQ_API_KEY".to_owned()], "so does the key variable");
    assert_eq!(groq.name, "Groq Cloud", "the name is updated");
    assert!(groq.verified);
    assert!(groq.models.contains_key("old"), "a model the fetch dropped is kept");
    assert!(groq.models.contains_key("new"), "a model it added is there");
    assert_eq!(
        groq.models["shared"].context_window, 64_000,
        "a model in both takes the fetched data"
    );
    let stranger = merged
        .provider("stranger")
        .unwrap_or_else(|| panic!("the new provider is added"));
    assert!(
        !stranger.verified,
        "a provider only the fetch knows must be confirmed before a key goes there"
    );
    assert_eq!(merged.source(), "https://example.invalid/api.json");
}

/// A models.dev document with `extra` providers: enough of them to pass the size check.
fn models_dev(extra: &Value) -> Vec<u8> {
    let mut doc = serde_json::Map::new();
    for n in 0..100 {
        doc.insert(
            format!("filler-{n}"),
            json!({"name": format!("Filler {n}"), "models": {"m": {"name": "M", "tool_call": true, "limit": {"context": 8000}}}}),
        );
    }
    if let Value::Object(more) = extra {
        doc.extend(more.clone());
    }
    serde_json::to_vec(&Value::Object(doc)).unwrap_or_default()
}

#[test]
fn models_dev_is_read_keeping_the_models_an_agent_can_use() {
    let raw = models_dev(&json!({
        "acme": {
            "name": "Acme", "npm": "@ai-sdk/openai-compatible", "api": " https://api.acme.example/v1 ", "env": ["ACME_KEY"],
            "models": {
                "chat": {
                    "name": "Chat", "tool_call": true, "reasoning": true, "attachment": true, "structured_output": true,
                    "temperature": false, "interleaved": {"field": "reasoning_content"}, "open_weights": true,
                    "family": "acme-chat", "knowledge": "2025-06", "last_updated": "2026-01-02", "status": "beta",
                    "release_date": "2026-01-01",
                    "limit": {"context": 128_000, "input": 100_000, "output": 16_000},
                    "modalities": {"input": ["text", "image"], "output": ["text"]},
                    "cost": {"input": 1.5, "output": 6.0, "cache_read": 0.15, "context_over_200k": {"input": 3.0}}
                },
                "no-tools": {"name": "No tools", "tool_call": false, "limit": {"context": 8000}},
                "classifier": {"name": "Classifier", "type": "decision", "tool_call": true, "limit": {"context": 8000}},
                "painter": {"name": "Painter", "tool_call": true, "modalities": {"input": ["text"], "output": ["image"]}}
            }
        },
        "empty": {"name": "Empty", "models": {"x": {"name": "X", "tool_call": false}}}
    }));
    let catalog = Catalog::from_models_dev(&raw, "https://models.dev/api.json").unwrap_or_else(|e| panic!("{e}"));
    assert!(
        catalog.provider("empty").is_none(),
        "a provider left with no usable model is left out"
    );
    let acme = catalog.provider("acme").unwrap_or_else(|| panic!("acme"));
    assert!(!acme.verified, "everything from outside is unverified");
    assert_eq!(
        acme.base_url.as_deref(),
        Some("https://api.acme.example/v1"),
        "the URL is trimmed"
    );
    assert!(acme.is_openai_compatible());
    assert_eq!(
        acme.models.len(),
        1,
        "only the chat model: no tool calls, a decision model and an image maker are out"
    );
    let chat = &acme.models["chat"];
    assert_eq!(
        (chat.context_window, chat.max_input, chat.max_output),
        (128_000, Some(100_000), Some(16_000))
    );
    assert!(chat.reasoning && chat.attachment && chat.structured_output && chat.no_temperature && chat.open_weights);
    assert_eq!(
        chat.interleaved,
        Some(Interleaved::Field("reasoning_content".to_owned()))
    );
    assert_eq!(
        chat.input_modalities,
        vec!["image".to_owned()],
        "text is the default, not listed"
    );
    assert_eq!(chat.status, Status::Beta);
    assert!(chat.vision() && !chat.audio());
    assert_eq!(chat.family.as_deref(), Some("acme-chat"));
    assert!((chat.cost.input - 1.5).abs() < f64::EPSILON && (chat.cost.cache_read - 0.15).abs() < f64::EPSILON);
}

#[test]
fn a_catalogue_that_is_too_small_or_not_json_is_refused() {
    let small = serde_json::to_vec(&json!({"a": {"name": "A", "models": {}}})).unwrap_or_default();
    assert!(matches!(Catalog::from_models_dev(&small, "x"), Err(Error::TooSmall(1))));
    assert!(matches!(
        Catalog::from_models_dev(b"<html>502</html>", "x"),
        Err(Error::Parse(_))
    ));
    assert!(Catalog::from_snapshot(b"not gzip", "x").is_err());
}

#[test]
fn the_embedded_catalogue_is_big_verified_and_has_the_reviewed_endpoints() {
    let catalog = Catalog::embedded().unwrap_or_else(|e| panic!("{e}"));
    assert!(catalog.providers().count() > 150, "a real catalogue, not a stub");
    assert!(catalog.providers().all(|p| p.verified));
    assert_eq!(catalog.source(), "embedded");
    for provider in ["anthropic", "openai", "google"] {
        let p = catalog
            .provider(provider)
            .unwrap_or_else(|| panic!("{provider} is in the snapshot"));
        assert!(!p.models.is_empty(), "{provider} has models");
    }
    for (id, url, _) in ENDPOINTS {
        if let Some(provider) = catalog.provider(id) {
            assert_eq!(provider.base_url.as_deref(), Some(*url), "{id}");
            assert!(provider.is_openai_compatible(), "{id}");
        }
    }
    assert!(!catalog.openai_compatible_providers().is_empty());
}

#[test]
fn every_endpoint_override_is_still_needed() {
    let raw = crate::snapshot::embedded_raw().unwrap_or_else(|e| panic!("{e}"));
    for (id, _, source) in ENDPOINTS {
        if let Some(provider) = raw.provider(id) {
            assert!(
                provider.base_url.is_none(),
                "the snapshot now gives a URL for {id}: compare with the override and drop or fix it (see {source})"
            );
        }
    }
}

#[test]
fn the_embedded_defaults_pick_a_model_for_the_runtime_providers() {
    let catalog = Catalog::embedded().unwrap_or_else(|e| panic!("{e}"));
    let policy = ModelPolicy::new();
    for provider in ["anthropic", "openai"] {
        let large = catalog
            .default_model(provider, &policy)
            .unwrap_or_else(|| panic!("{provider} has a default"));
        assert!(
            large.context_window > 0 && large.status == Status::Stable,
            "{provider}: {}",
            large.id
        );
    }
    let sonnet = catalog.default_model("anthropic", &policy).map(|m| m.family.clone());
    assert_eq!(
        sonnet,
        Some(Some("claude-sonnet".to_owned())),
        "the family table is applied to the real data"
    );
}

#[test]
fn the_compact_form_round_trips() {
    let embedded = Catalog::embedded().unwrap_or_else(|e| panic!("{e}"));
    let data = embedded.encode().unwrap_or_else(|e| panic!("{e}"));
    let back = Catalog::from_snapshot(&data, "cache").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        back.providers,
        embedded.clone().unverified().providers,
        "nothing is lost, and what is read is unverified"
    );
    assert_eq!(back.source(), "cache");
}

#[test]
fn the_cache_is_merged_over_the_embedded_catalogue_and_a_damaged_one_is_ignored() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let embedded = Catalog::embedded().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        Catalog::load(Some(dir.path())).unwrap_or_default(),
        embedded.clone(),
        "no cache: the embedded one"
    );
    assert!(crate::cache_age(dir.path()).is_none());

    let mut fetched = Catalog::new("https://models.dev/api.json");
    let mut newcomer = Provider::new("newcomer", "Newcomer");
    newcomer.base_url = Some("https://newcomer.example/v1".to_owned());
    newcomer
        .models
        .insert("n1".to_owned(), model("n1", "f", "2026-10-01", 32_000));
    fetched.insert(newcomer);
    fetched.keep(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    assert!(crate::cache_age(dir.path()).is_some());
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert_eq!(leftovers.len(), 1, "no temporary file left behind: {leftovers:?}");

    let loaded = Catalog::load(Some(dir.path())).unwrap_or_else(|e| panic!("{e}"));
    let newcomer = loaded
        .provider("newcomer")
        .unwrap_or_else(|| panic!("the cached provider is there"));
    assert!(!newcomer.verified);
    assert!(
        loaded.provider("anthropic").is_some_and(|p| p.verified),
        "the embedded providers stay verified"
    );

    std::fs::write(dir.path().join(crate::CACHE_FILE), b"damaged").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        Catalog::load(Some(dir.path())).unwrap_or_default(),
        embedded.clone(),
        "a damaged cache is ignored, not an error"
    );
}
