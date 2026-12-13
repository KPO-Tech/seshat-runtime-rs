//! The Google provider of the catalogue is called through the native Gemini API.

use seshat_host::{ProviderKind, Providers};
use seshat_model_catalog::Catalog;

#[test]
fn google_is_a_gemini_provider() {
    let catalog = Catalog::embedded().unwrap_or_else(|e| panic!("{e}"));
    let config = Providers::config_from_catalog(catalog, "google").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(config.kind, ProviderKind::Gemini);
    assert_eq!(config.base_url, "https://generativelanguage.googleapis.com/v1beta");
}
