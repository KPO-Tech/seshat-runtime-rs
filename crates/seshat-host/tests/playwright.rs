//! The Playwright engine as a host reports it: what the app offers when it opens, and that the offer is made once.
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use seshat_host::Host;

#[tokio::test]
async fn the_offer_is_made_until_the_person_answers_it_and_then_never_again() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let host = Host::open(&data).unwrap();
    let before = host.playwright_status().await;
    assert!(before.offer && !before.ready && before.package.is_none(), "{before:?}");
    assert!(
        before.settings.enabled && before.settings.headed,
        "on by default, the window shown"
    );

    let after = host.answer_playwright_offer().await.unwrap();
    assert!(!after.offer, "answered: not offered again");
    assert!(!after.ready, "declining installs nothing");

    // The answer is kept: a host opened again on the same data does not offer it.
    drop(host);
    let again = Host::open(&data).unwrap();
    assert!(!again.playwright_status().await.offer);
}
