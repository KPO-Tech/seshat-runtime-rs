//! Fetching the public catalogue (feature `refresh`). The only part of this crate that uses the network, and the only one a
//! host has to call for the catalogue to follow the public one. It goes through the host's egress client, so the host's
//! policy decides where it may go.

use std::path::Path;
use std::time::Duration;

use reqwest::header::{ACCEPT, HeaderValue};
use seshat_core_egress::EgressClient;

use crate::cache::cache_age;
use crate::catalog::Catalog;
use crate::error::{Error, Result};
use crate::snapshot::MAX_CATALOG_BYTES;

/// Where the public models.dev catalogue is served.
pub const DEFAULT_URL: &str = "https://models.dev/api.json";

/// How old the cache may be before a refresh fetches the catalogue again.
pub const REFRESH_INTERVAL: Duration = Duration::from_hours(24);

/// One download is bounded by this.
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);

/// Downloads the catalogue from `url` ([`DEFAULT_URL`] when `None`): a plain GET, nothing about the person is sent.
///
/// # Errors
///
/// [`Error::Fetch`] if the request fails, the answer is not a success or is larger than 64 MiB;
/// [`Error::Parse`] or [`Error::TooSmall`] if it is not a catalogue.
pub async fn fetch(client: &EgressClient, url: Option<&str>) -> Result<Catalog> {
    let url = url.unwrap_or(DEFAULT_URL);
    let mut response = client
        .get(url)
        .header(ACCEPT, HeaderValue::from_static("application/json"))
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .map_err(|error| Error::Fetch(error.to_string()))?;
    if !response.status().is_success() {
        return Err(Error::Fetch(response.status().to_string()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| Error::Fetch(error.to_string()))?
    {
        if (body.len() + chunk.len()) as u64 > MAX_CATALOG_BYTES {
            return Err(Error::Fetch("the catalogue is larger than 64 MiB".to_owned()));
        }
        body.extend_from_slice(&chunk);
    }
    Catalog::from_models_dev(&body, url)
}

/// Fetches the catalogue from `url` and keeps it in `cache_dir` for [`Catalog::load`].
///
/// # Errors
///
/// Those of [`fetch`], and [`Error::Keep`] if the cache cannot be written.
pub async fn refresh(client: &EgressClient, url: Option<&str>, cache_dir: &Path) -> Result<()> {
    fetch(client, url).await?.keep(cache_dir)
}

/// [`refresh`], when the cache is missing or older than [`REFRESH_INTERVAL`]. Returns whether it fetched.
///
/// # Errors
///
/// Those of [`refresh`].
pub async fn refresh_if_stale(client: &EgressClient, url: Option<&str>, cache_dir: &Path) -> Result<bool> {
    if cache_age(cache_dir).is_some_and(|age| age < REFRESH_INTERVAL) {
        return Ok(false);
    }
    refresh(client, url, cache_dir).await?;
    Ok(true)
}
