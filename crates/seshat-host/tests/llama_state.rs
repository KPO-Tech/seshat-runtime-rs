//! What the host remembers about llama-server: the start with the host is on until turned off, and there is nothing to restart
//! before a model has run.
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use seshat_core_types::ErrorKind;
use seshat_host::Host;

#[tokio::test]
async fn the_start_with_the_host_is_on_by_default_and_a_restart_needs_a_model() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    assert!(host.llama_autostart());
    host.set_llama_autostart(false).unwrap();
    assert!(!host.llama_autostart());
    host.set_llama_autostart(true).unwrap();
    assert!(host.llama_autostart());

    assert!(host.llama_last_model().is_none());
    let status = host.llama_server_status().await;
    assert!(!status.running && status.last_model.is_none() && status.autostart);
    assert_eq!(
        host.restart_llama_server().await.unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    // Nothing to start: the start with the host does nothing, and does not fail.
    host.autostart_llama_server().await;
    assert!(!host.llama_server_status().await.running);
}
