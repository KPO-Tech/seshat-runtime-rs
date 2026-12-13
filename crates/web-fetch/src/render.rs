//! The seam to a browser: `web_fetch` asks a [`PageRenderer`] for a page whose scripts must run, and knows nothing of how.

use std::fmt::Debug;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use seshat_agent_tools::CancellationToken;
use seshat_core_egress::EgressClient;

/// A page as a renderer left it, once its scripts ran.
#[derive(Clone, Debug)]
pub struct RenderedPage {
    /// The address the page ended on, after redirects.
    pub final_url: String,
    /// Its HTML as the scripts left it.
    pub html: String,
}

/// What a renderer's answer is made of.
pub type RenderFuture<'a> = Pin<Box<dyn Future<Output = Result<RenderedPage, String>> + Send + 'a>>;

/// Opens a page in a browser and returns what it shows once its scripts ran (the crate `seshat-web-browser` has one).
pub trait PageRenderer: Send + Sync + Debug {
    /// Opens `url`, answering its requests through `http`, and returns its HTML as the scripts left it. Stops at once
    /// when `cancel` is cancelled; `limit` bounds the wait once the page has come.
    fn render<'a>(
        &'a self,
        http: &'a EgressClient,
        url: &'a str,
        limit: Duration,
        cancel: &'a CancellationToken,
    ) -> RenderFuture<'a>;
}
