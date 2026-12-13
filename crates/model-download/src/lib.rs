//! Resumable downloads of big files (model weights), through [`seshat_core_egress::EgressClient`].
//!
//! A download writes `<dest>.part` and renames it to `<dest>` only when it is complete and, when a checksum was given,
//! verified. Stopping it (a cancel, a dropped [`Download`], a lost connection) keeps the `.part` file: the next download
//! of the same file asks the server for the rest (`Range`) and goes on from there. A server that ignores `Range`
//! restarts the file.
//!
//! ```no_run
//! use std::sync::Arc;
//! use std::time::Duration;
//! use futures_util::StreamExt;
//! use seshat_model_download::{DownloadRequest, Downloader, Progress};
//! use seshat_core_egress::{EgressClient, EgressPolicy};
//!
//! # async fn run() -> seshat_core_types::Result<()> {
//! let client = EgressClient::new(Arc::new(EgressPolicy::default()), Duration::from_secs(10))?;
//! let downloader = Downloader::new(client);
//! let request = DownloadRequest::new("https://example.com/model.gguf", "models/model.gguf");
//! let mut download = downloader.start(request);
//! while let Some(step) = download.next().await {
//!     if let Progress::Done { path, .. } = step? {
//!         println!("saved {}", path.display());
//!     }
//! }
//! # Ok(())
//! # }
//! ```

use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures_core::Stream;
use reqwest::header::{AUTHORIZATION, HeaderValue, RANGE};
use seshat_core_egress::{EgressClient, SendError};
use seshat_core_types::{Error, ErrorKind};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// The longest silence on a connection before the download fails (it can be resumed).
const IDLE_TIMEOUT: Duration = Duration::from_mins(1);

/// Progress is reported at most this often.
const REPORT_EVERY: Duration = Duration::from_millis(250);

/// What to download and where to put it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DownloadRequest {
    /// The address of the file.
    pub url: String,
    /// Where the finished file goes. Its folder is created.
    pub dest: PathBuf,
    /// The expected SHA-256 of the file, in hexadecimal. A file that differs is deleted and the download fails.
    pub sha256: Option<String>,
    /// A bearer token, for a gated or private file.
    pub bearer: Option<String>,
}

impl DownloadRequest {
    /// A download of `url` to `dest`, with no checksum and no token.
    #[must_use]
    pub fn new(url: impl Into<String>, dest: impl Into<PathBuf>) -> Self {
        Self {
            url: url.into(),
            dest: dest.into(),
            sha256: None,
            bearer: None,
        }
    }

    /// Verifies the file against this SHA-256 (hexadecimal) before it is kept.
    #[must_use]
    pub fn with_sha256(mut self, sha256: impl Into<String>) -> Self {
        self.sha256 = Some(sha256.into());
        self
    }

    /// Sends this token as `Authorization: Bearer`.
    #[must_use]
    pub fn with_bearer(mut self, token: impl Into<String>) -> Self {
        self.bearer = Some(token.into());
        self
    }
}

/// One step of a download.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Progress {
    /// The server answered. `resumed_from` bytes were already there.
    Started {
        /// The size of the whole file, when the server says.
        total: Option<u64>,
        /// How much of it was already on disk.
        resumed_from: u64,
    },
    /// Bytes are arriving.
    Bytes {
        /// All the bytes on disk now, the resumed part included.
        downloaded: u64,
        /// The size of the whole file, when known.
        total: Option<u64>,
    },
    /// All the bytes are there; the checksum is being computed.
    Verifying,
    /// The file is complete and in place.
    Done {
        /// Where it is.
        path: PathBuf,
        /// Its size in bytes.
        size: u64,
        /// Whether it matched the checksum that was asked for (`false` when none was).
        verified: bool,
    },
}

/// A download in progress: a stream of [`Progress`] that ends after `Done`, or with an error. Dropping it stops the
/// download and keeps the partial file.
#[derive(Debug)]
pub struct Download {
    steps: mpsc::Receiver<seshat_core_types::Result<Progress>>,
    cancel: CancellationToken,
}

impl Download {
    /// Stops the download; the partial file stays, and the stream ends with a cancelled error.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

impl Stream for Download {
    type Item = seshat_core_types::Result<Progress>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.steps.poll_recv(cx)
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Starts downloads over one egress client.
#[derive(Clone, Debug)]
pub struct Downloader {
    client: EgressClient,
}

impl Downloader {
    /// A downloader that sends every request, and follows every redirect, through `client`.
    #[must_use]
    pub fn new(client: EgressClient) -> Self {
        Self { client }
    }

    /// Starts `request`. It must be called inside a Tokio runtime.
    #[must_use]
    pub fn start(&self, request: DownloadRequest) -> Download {
        let (tx, steps) = mpsc::channel(32);
        let cancel = CancellationToken::new();
        let client = self.client.clone();
        let token = cancel.clone();
        tokio::spawn(async move {
            if let Err(error) = run(&client, &request, &tx, &token).await {
                let _ = tx.send(Err(error)).await;
            }
        });
        Download { steps, cancel }
    }
}

/// `<dest>.part`.
#[must_use]
pub fn part_path(dest: &Path) -> PathBuf {
    let mut name: OsString = dest.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

fn io_error(what: &str, error: std::io::Error) -> Error {
    Error::new(ErrorKind::Unavailable, format!("{what}: {error}")).with_source(error)
}

/// `bytes a-b/total` to `total`.
fn content_range_total(value: &str) -> Option<u64> {
    value.rsplit('/').next()?.trim().parse().ok()
}

type Steps = mpsc::Sender<seshat_core_types::Result<Progress>>;

async fn run(
    client: &EgressClient,
    request: &DownloadRequest,
    tx: &Steps,
    cancel: &CancellationToken,
) -> seshat_core_types::Result<()> {
    if let Some(folder) = request.dest.parent() {
        tokio::fs::create_dir_all(folder)
            .await
            .map_err(|e| io_error("the download folder cannot be created", e))?;
    }
    let part = part_path(&request.dest);
    let on_disk = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
    let response = connect(client, request, on_disk, cancel).await?;
    let status = response.status().as_u16();
    let (mut have, total) = match status {
        206 => (
            on_disk,
            response
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .and_then(content_range_total),
        ),
        // The server ignored `Range`: start the file again.
        200 => (0, response.content_length()),
        // The part already holds the whole file (or more than it): the checksum below says which.
        416 => (on_disk, Some(on_disk)),
        401 | 403 => {
            return Err(Error::new(
                ErrorKind::Auth,
                format!("the server refused access ({status})"),
            ));
        }
        404 => return Err(Error::new(ErrorKind::InvalidInput, "the file is not there (404)")),
        other => return Err(Error::new(ErrorKind::Provider, format!("the server answered {other}"))),
    };
    let _ = tx
        .send(Ok(Progress::Started {
            total,
            resumed_from: have,
        }))
        .await;
    if status != 416 {
        have = copy_body(response, &part, have, total, tx, cancel).await?;
    }
    let _ = tx
        .send(Ok(Progress::Bytes {
            downloaded: have,
            total: Some(have),
        }))
        .await;
    let verified = verify(request, &part, tx).await?;

    // Windows does not rename over a file.
    let _ = tokio::fs::remove_file(&request.dest).await;
    tokio::fs::rename(&part, &request.dest)
        .await
        .map_err(|e| io_error("the finished file cannot be put in place", e))?;
    let _ = tx
        .send(Ok(Progress::Done {
            path: request.dest.clone(),
            size: have,
            verified,
        }))
        .await;
    Ok(())
}

/// Sends the request, asking for the rest of the file when part of it is on disk.
async fn connect(
    client: &EgressClient,
    request: &DownloadRequest,
    on_disk: u64,
    cancel: &CancellationToken,
) -> seshat_core_types::Result<reqwest::Response> {
    let mut http = client.get(&request.url);
    if on_disk > 0 {
        http = http.header(RANGE, header(&format!("bytes={on_disk}-"))?);
    }
    if let Some(token) = &request.bearer {
        let mut value = header(&format!("Bearer {token}"))?;
        value.set_sensitive(true);
        http = http.header(AUTHORIZATION, value);
    }
    tokio::select! {
        () = cancel.cancelled() => Err(Error::cancelled()),
        sent = http.send() => sent.map_err(|error| match error {
            SendError::Denied(error) => error,
            other => Error::new(ErrorKind::Unavailable, "the server could not be reached").with_source(other),
        }),
    }
}

/// Writes the body to the partial file, from byte `have` on, and returns how many bytes the file holds.
async fn copy_body(
    mut response: reqwest::Response,
    part: &Path,
    mut have: u64,
    total: Option<u64>,
    tx: &Steps,
    cancel: &CancellationToken,
) -> seshat_core_types::Result<u64> {
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(have == 0)
        .append(have > 0)
        .open(part)
        .await
        .map_err(|e| io_error("the partial file cannot be opened", e))?;
    let mut last_report = Instant::now();
    loop {
        let chunk = tokio::select! {
            () = cancel.cancelled() => return Err(Error::cancelled()),
            next = tokio::time::timeout(IDLE_TIMEOUT, response.chunk()) => match next {
                Err(_) => return Err(Error::new(
                    ErrorKind::Unavailable,
                    "the connection went silent: the download can be resumed",
                )),
                Ok(Err(error)) => return Err(Error::new(
                    ErrorKind::Unavailable,
                    "the connection was cut: the download can be resumed",
                ).with_source(error)),
                Ok(Ok(chunk)) => chunk,
            },
        };
        let Some(chunk) = chunk else { break };
        file.write_all(&chunk)
            .await
            .map_err(|e| io_error("the file cannot be written", e))?;
        have += chunk.len() as u64;
        if last_report.elapsed() >= REPORT_EVERY {
            last_report = Instant::now();
            let _ = tx
                .send(Ok(Progress::Bytes {
                    downloaded: have,
                    total,
                }))
                .await;
        }
    }
    file.flush()
        .await
        .map_err(|e| io_error("the file cannot be written", e))?;
    file.sync_all()
        .await
        .map_err(|e| io_error("the file cannot be written", e))?;
    if let Some(expected) = total
        && have != expected
    {
        return Err(Error::new(
            ErrorKind::Unavailable,
            format!("the download stopped at {have} of {expected} bytes: it can be resumed"),
        ));
    }
    Ok(have)
}

/// Checks the partial file against the checksum of the request, if it has one. A file that differs is deleted.
async fn verify(request: &DownloadRequest, part: &Path, tx: &Steps) -> seshat_core_types::Result<bool> {
    let Some(expected) = &request.sha256 else {
        return Ok(false);
    };
    let _ = tx.send(Ok(Progress::Verifying)).await;
    let actual = sha256_of(part).await?;
    if actual.eq_ignore_ascii_case(expected.trim()) {
        return Ok(true);
    }
    let _ = tokio::fs::remove_file(part).await;
    Err(Error::new(
        ErrorKind::Provider,
        "the downloaded file does not match its checksum: it was deleted",
    ))
}

fn header(value: &str) -> seshat_core_types::Result<HeaderValue> {
    HeaderValue::from_str(value).map_err(|_| {
        Error::new(
            ErrorKind::InvalidInput,
            "a header value has a character a header cannot hold",
        )
    })
}

/// The SHA-256 of a file, in lowercase hexadecimal.
///
/// # Errors
/// The file cannot be read.
pub async fn sha256_of(path: &Path) -> seshat_core_types::Result<String> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| io_error("the file cannot be read", e))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file
            .read(&mut buffer)
            .await
            .map_err(|e| io_error("the file cannot be read", e))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().fold(String::with_capacity(64), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    }))
}
