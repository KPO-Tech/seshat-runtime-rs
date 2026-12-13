//! The reviewed table of endpoints for providers whose models.dev entry names a vendor SDK instead of an OpenAI-compatible
//! endpoint, so the catalogue gives no base URL.
//!
//! The table is applied to the **embedded** catalogue only, so a fetched catalogue can never move a provider (see
//! [`Catalog::merge`](crate::Catalog::merge)), and it survives every refresh. A test fails when a rebuilt snapshot starts
//! giving a URL for one of these providers: then compare the two and drop the line or fix it.

use crate::catalog::Catalog;
use crate::provider::Protocol;

/// A provider id, the base URL it is called at with the generic OpenAI-compatible client, and the page of the provider's
/// documentation that gives that URL, for whoever reviews the table.
pub(crate) const ENDPOINTS: &[(&str, &str, &str)] = &[
    (
        "groq",
        "https://api.groq.com/openai/v1",
        "https://console.groq.com/docs/openai",
    ),
    ("xai", "https://api.x.ai/v1", "https://docs.x.ai/docs/api-reference"),
    (
        "cerebras",
        "https://api.cerebras.ai/v1",
        "https://inference-docs.cerebras.ai/resources/openai",
    ),
    (
        "togetherai",
        "https://api.together.xyz/v1",
        "https://docs.together.ai/docs/openai-api-compatibility",
    ),
    (
        "deepinfra",
        "https://api.deepinfra.com/v1/openai",
        "https://deepinfra.com/docs/openai_api",
    ),
    (
        "cohere",
        "https://api.cohere.ai/compatibility/v1",
        "https://docs.cohere.com/docs/compatibility-api",
    ),
    ("mistral", "https://api.mistral.ai/v1", "https://docs.mistral.ai/api/"),
];

/// Providers whose models.dev entry gives the URL but names a vendor SDK, though the endpoint speaks the `OpenAI` chat
/// completions protocol: the id and the page of the documentation that says so.
pub(crate) const OPENAI_PROTOCOL: &[(&str, &str)] =
    &[("openrouter", "https://openrouter.ai/docs/api-reference/overview")];

/// Gives the providers of the table their URL and the OpenAI-compatible protocol.
pub(crate) fn apply(catalog: &mut Catalog) {
    for (id, url, _source) in ENDPOINTS {
        if let Some(provider) = catalog.providers.get_mut(*id) {
            provider.base_url = Some((*url).to_owned());
            provider.protocol = Some(Protocol::OpenAiCompatible);
        }
    }
    for (id, _source) in OPENAI_PROTOCOL {
        if let Some(provider) = catalog.providers.get_mut(*id) {
            provider.protocol = Some(Protocol::OpenAiCompatible);
        }
    }
}
