//! The HTTP face of `seshat-host`: the routes and the event stream the `SeshatOS` frontend speaks, over a local host
//! (ADR 0008, step 14.8).

mod agents;
mod analytics;
mod app;
mod automation;
mod boards;
mod browser;
mod connectors;
mod environments;
mod files;
mod github;
mod local;
mod mailbox;
mod mcp;
mod memories;
pub mod messages;
mod panels;
mod playbooks;
mod playwright;
mod projects;
mod role_sessions;
mod sandbox;
mod settings;
mod skills;
mod tasks;
mod teams;
mod web_search;
pub mod wire;
mod workflows;

use std::future::Future;
use std::sync::Arc;

pub use app::{MAX_PROMPT_BYTES, SSE_VERSION, ServeConfig, router};
use seshat_host::Host;
use tokio::net::TcpListener;

/// Serves `host` on `listener` until `shutdown` completes.
///
/// # Errors
/// The server fails.
pub async fn serve(
    host: Arc<Host>,
    listener: TcpListener,
    config: ServeConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    // A llama-server the person ran before starts again with the host.
    let autostart = Arc::clone(&host);
    tokio::spawn(async move {
        autostart.autostart_llama_server().await;
        let found = autostart.local_engines().await;
        autostart.adopt_local_engines(&found);
    });
    // The scheduled jobs run for as long as the server does.
    let stop = seshat_model_api::CancellationToken::new();
    tokio::spawn(Arc::clone(&host).run_automation(stop.clone()));
    // The roles of the teams are woken by the messages sent to them (29.3c): a role's own mode and model decide its turn, and
    // the host's default model serves a role that names none.
    let template: seshat_host::WakeTemplate = Arc::new(seshat_host::TurnRequest::new);
    // The playbook runs the process cut off go on from their checkpoints (29.6a); those at a gate keep waiting.
    let _ = host.resume_playbooks(&template);
    tokio::spawn(Arc::clone(&host).run_wakeups(template, stop.clone()));
    let result = axum::serve(listener, router(host, config))
        .with_graceful_shutdown(shutdown)
        .await;
    stop.cancel();
    result
}

/// 32 hexadecimal digits from the clock, the process and the address space: unguessable by another process that does
/// not read this one's output.
#[must_use]
pub fn random_token() -> String {
    use std::fmt::Write as _;
    use std::hash::{BuildHasher, Hasher};
    let mut text = String::new();
    for _ in 0..2 {
        // `RandomState` is seeded from the operating system's randomness.
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        let _ = write!(text, "{:016x}", hasher.finish());
    }
    text
}
