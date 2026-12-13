//! `web_fetch` in the browser: one page in a fresh private context, opened, read once its scripts ran, and closed.

use std::time::Duration;

use seshat_agent_tools::CancellationToken;
use seshat_core_egress::EgressClient;

use super::Browser;
use super::page::{Context, Page, Resources, Shared};

/// A page as the browser left it.
pub(crate) struct Rendered {
    pub(crate) final_url: String,
    pub(crate) html: String,
}

impl Browser {
    /// Opens `url` in a fresh, private context that loads only what text needs, answers its requests through `http`
    /// until it has settled (or `limit` is reached once the page has come), and returns its HTML as the scripts left it.
    pub(crate) async fn render(
        &self,
        http: &EgressClient,
        url: &str,
        limit: Duration,
        cancel: &CancellationToken,
    ) -> Result<Rendered, String> {
        let (link, _busy) = self.connection().await?;
        tokio::select! {
            () = cancel.cancelled() => Err("the fetch was cancelled".to_owned()),
            rendered = async {
                let context = Context::open(&link, None, true, false).await?;
                let page = context.page(http, Shared::of(Resources::Text)).await?;
                page.navigate(url, limit).await?;
                read(&page).await
            } => rendered,
        }
    }
}

/// The page's address and HTML as its scripts left them.
pub(crate) async fn read(page: &Page) -> Result<Rendered, String> {
    let value = page
        .evaluate("[location.href, document.documentElement ? document.documentElement.outerHTML : '']")
        .await?;
    let (Some(final_url), Some(html)) = (value[0].as_str(), value[1].as_str()) else {
        return Err("the page could not be read".to_owned());
    };
    Ok(Rendered {
        final_url: final_url.to_owned(),
        html: html.to_owned(),
    })
}

impl seshat_web_fetch::PageRenderer for Browser {
    fn render<'a>(
        &'a self,
        http: &'a EgressClient,
        url: &'a str,
        limit: Duration,
        cancel: &'a CancellationToken,
    ) -> seshat_web_fetch::RenderFuture<'a> {
        Box::pin(async move {
            let page = Browser::render(self, http, url, limit, cancel).await?;
            Ok(seshat_web_fetch::RenderedPage {
                final_url: page.final_url,
                html: page.html,
            })
        })
    }
}
