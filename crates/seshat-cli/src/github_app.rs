//! The GitHub App people sign in to Studio with (22.1a): a product choice, so it lives in the program, not in the host.
//! Its client id and its short name are public identifiers (they show on GitHub's own pages). The device flow needs no
//! client secret, and the program holds none, nor the app's private key.

use seshat_host::GitHubApp;

/// The app "Seshat Studio", registered by `KPO-Tech`.
#[must_use]
pub fn app() -> GitHubApp {
    GitHubApp::new("Iv23likQIix5WGCa5BWi", "seshat-studio")
}
