//! The Playwright engine (18.25): a browser the agent drives through Microsoft's Playwright MCP server, set up by the host in one step.
//!
//! Nothing is embedded in the program. The install puts, in `<data>/engines/playwright/`, what is missing of: a Node.js (the person's
//! own when there is one on the `PATH`, else the current LTS from nodejs.org, checked against its SHA-256), the `@playwright/mcp`
//! package at a pinned version, and a browser (the person's Chrome or Edge when there is one, else Chromium by Playwright's own
//! installer). Then it adds the server to the MCP servers as `playwright` (its tools are `mcp__playwright__browser_*`) and starts it.
//! Removing the folder and the entry takes it all away.
//!
//! The built-in browser tools stay: they are found with `tool_search` when the Playwright server is not there or fails.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use seshat_core_egress::{EgressClient, SendError};
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::CancellationToken;
use seshat_model_download::{DownloadRequest, Downloader, Progress};
use tokio::process::Command;

use crate::extensions::mcp::{McpServerConfig, McpTransport};
use crate::host::Host;
use crate::models::downloads::DownloadState;

/// The id of the MCP server: its tools are `mcp__playwright__<tool>`.
pub const PLAYWRIGHT_SERVER: &str = "playwright";

/// The variable the server reads the address of the browser to drive from, in place of its `--cdp-endpoint` argument.
pub(crate) const ENDPOINT_VARIABLE: &str = "PLAYWRIGHT_MCP_CDP_ENDPOINT";

/// Where the engine's package and Node.js are, in the host's data folder.
fn engine_folder(data_dir: &Path) -> PathBuf {
    data_dir.join("engines").join("playwright")
}

/// The profile of the browser the server starts: what is signed in there stays.
fn browser_profile(data_dir: &Path) -> PathBuf {
    data_dir.join("browser").join("profile")
}

/// Where the server writes what it captures, in the host's data folder: the file tools of a turn read it.
pub(crate) fn browser_files(data_dir: &Path) -> PathBuf {
    data_dir.join("browser").join("files")
}

/// The most the server keeps there, in bytes: past it, it removes its oldest files.
pub(crate) const FILES_AT_MOST: u64 = 200 * 1024 * 1024;

/// Which browser the server drives, said when it starts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Driven {
    /// The one the app holds, at an address of the app's run (23.8f).
    App(String),
    /// One it starts itself, over a pipe, listening on no port (23.8h).
    Own {
        /// The browser's program; Playwright's own choice without one.
        executable: Option<PathBuf>,
        /// Its lasting profile.
        profile: PathBuf,
        /// Whether its window is shown.
        headed: bool,
    },
}

/// The browser the server started with `args` drives, when it is the host's own engine: with the app's browser the app's,
/// else one of its own. `None` for a server the person set up themselves, run as it is written.
pub(crate) fn driven(
    args: &[String],
    app_browser: Option<&str>,
    settings: &crate::store::settings::SettingsStore,
    data_dir: &Path,
) -> Option<Driven> {
    if let Some(address) = app_browser {
        return Some(Driven::App(address.to_owned()));
    }
    let program = Path::new(args.first()?);
    program.starts_with(engine_folder(data_dir)).then(|| {
        let chosen: PlaywrightSettings = settings.get(SETTING).ok().flatten().unwrap_or_default();
        Driven::Own {
            executable: shared_browser(),
            profile: browser_profile(data_dir),
            headed: chosen.headed,
        }
    })
}

/// The server's arguments: those recorded, less an address to attach to (recorded by an earlier version), and for a
/// browser it starts itself those that say which, on which profile, and whether shown.
pub(crate) fn arguments(recorded: &[String], driven: &Driven) -> Vec<String> {
    let mut args = without_endpoint(recorded);
    let Driven::Own {
        executable,
        profile,
        headed,
    } = driven
    else {
        return args;
    };
    args.extend(["--user-data-dir".to_owned(), profile.to_string_lossy().into_owned()]);
    if let Some(executable) = executable {
        args.extend([
            "--executable-path".to_owned(),
            executable.to_string_lossy().into_owned(),
        ]);
    }
    if !headed {
        args.push("--headless".to_owned());
    }
    args
}

/// `args` without the address of a browser, in either of its forms.
fn without_endpoint(args: &[String]) -> Vec<String> {
    let mut kept = Vec::with_capacity(args.len());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--cdp-endpoint" {
            args.next();
        } else if !arg.starts_with("--cdp-endpoint=") {
            kept.push(arg.clone());
        }
    }
    kept
}

/// The origins the Playwright server refuses to request (`--blocked-origins`): the metadata services of the clouds.
const BLOCKED_ORIGINS: &str = "http://169.254.169.254;https://169.254.169.254;http://metadata.google.internal;https://metadata.google.internal;http://100.100.100.200;http://[fd00:ec2::254]";
/// The version of the package that was tried (18.23); a newer one is taken on purpose, not by chance.
const PACKAGE_VERSION: &str = "0.0.86";
/// The oldest Node.js the package runs on.
const MIN_NODE_MAJOR: u32 = 18;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const INDEX_URL: &str = "https://nodejs.org/dist/index.json";
const SETTING: &str = "playwright";
/// Whether the person has answered the offer made when the app opens (installed, declined, or removed it): it is made once.
const OFFER_SETTING: &str = "playwright_offer_answered";
const NPM_TIME: Duration = Duration::from_mins(5);
const BROWSER_TIME: Duration = Duration::from_mins(15);

/// The person's choices about the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PlaywrightSettings {
    /// Whether the server is started (and so offered to the agent).
    pub enabled: bool,
    /// Whether the browser window is shown (default: it is, so the person sees the agent work and can step in).
    pub headed: bool,
}

impl Default for PlaywrightSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            headed: true,
        }
    }
}

/// The Node.js the engine runs on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct NodeInfo {
    /// Its program.
    pub path: PathBuf,
    /// Its version, such as `v22.11.0`.
    pub version: String,
    /// Whether the host downloaded it (else it is the person's).
    pub managed: bool,
}

/// How the install is going.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PlaywrightInstall {
    /// `Running`, `Done`, `Failed` or `Cancelled`; `None` before any install.
    pub state: Option<DownloadState>,
    /// `node`, `package`, `browser`, `starting` or `done`.
    pub step: String,
    /// Bytes downloaded of the current file, when there is one.
    pub downloaded: u64,
    /// Its size.
    pub total: u64,
    /// Why it failed.
    pub error: Option<String>,
}

impl PlaywrightInstall {
    fn idle() -> Self {
        Self {
            state: None,
            step: String::new(),
            downloaded: 0,
            total: 0,
            error: None,
        }
    }
}

/// What the engine is, now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PlaywrightStatus {
    /// The Node.js found, if any.
    pub node: Option<NodeInfo>,
    /// The version of the installed package, if it is.
    pub package: Option<String>,
    /// The browser the server drives: the person's Chrome or Edge, or Playwright's Chromium.
    pub browser: Option<PathBuf>,
    /// Whether the MCP server is set up and enabled.
    pub ready: bool,
    /// The folder of the browser's profile: what is signed in there stays, and the agent uses it.
    pub profile: PathBuf,
    /// The person's choices.
    pub settings: PlaywrightSettings,
    /// The install, running or last run.
    pub install: PlaywrightInstall,
    /// Whether the app should offer to install it: not installed, and the person has not answered yet.
    pub offer: bool,
}

/// The install state of a host.
#[derive(Debug)]
pub(crate) struct Engine {
    install: Mutex<PlaywrightInstall>,
    cancel: Mutex<Option<CancellationToken>>,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            install: Mutex::new(PlaywrightInstall::idle()),
            cancel: Mutex::new(None),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    fn update(&self, change: impl FnOnce(&mut PlaywrightInstall)) {
        change(&mut lock(&self.install));
    }
}

impl Host {
    fn playwright_dir(&self) -> PathBuf {
        engine_folder(&self.data_dir)
    }

    /// The person's choices about the engine.
    #[must_use]
    pub fn playwright_settings(&self) -> PlaywrightSettings {
        self.settings.get(SETTING).ok().flatten().unwrap_or_default()
    }

    fn playwright_offer_answered(&self) -> bool {
        self.settings.get::<bool>(OFFER_SETTING).ok().flatten().unwrap_or(false)
    }

    /// The person answered the offer (said no, or installed it, or removed it): the app does not offer again.
    ///
    /// # Errors
    /// The settings cannot be written.
    pub async fn answer_playwright_offer(&self) -> seshat_core_types::Result<PlaywrightStatus> {
        self.settings.set(OFFER_SETTING, &true)?;
        Ok(self.playwright_status().await)
    }

    /// Keeps the person's choices and sets the MCP server up again with them.
    ///
    /// # Errors
    /// The settings cannot be written.
    pub async fn set_playwright_settings(
        &self,
        settings: PlaywrightSettings,
    ) -> seshat_core_types::Result<PlaywrightStatus> {
        self.settings.set(SETTING, &settings)?;
        // The server starts again, and its browser with it, shown or hidden as chosen.
        if let Some(cli) = Some(package_cli(&self.playwright_dir())).filter(|cli| cli.is_file())
            && let Some(node) = self.playwright_node().await
        {
            self.register_playwright(&node.path, &cli, settings).await?;
        }
        Ok(self.playwright_status().await)
    }

    /// Where the engine stands.
    pub async fn playwright_status(&self) -> PlaywrightStatus {
        let dir = self.playwright_dir();
        let settings = self.playwright_settings();
        let package = installed_package(&dir);
        let registered = self
            .mcp()
            .get(PLAYWRIGHT_SERVER)
            .ok()
            .flatten()
            .is_some_and(|server| server.enabled);
        PlaywrightStatus {
            node: self.playwright_node().await,
            browser: shared_browser(),
            ready: package.is_some() && registered && settings.enabled,
            profile: browser_profile(&self.data_dir),
            offer: package.is_none() && !self.playwright_offer_answered(),
            package,
            settings,
            install: lock(&self.playwright.install).clone(),
        }
    }

    /// The Node.js to use: the one the host downloaded, else the person's.
    async fn playwright_node(&self) -> Option<NodeInfo> {
        if let Some(path) = managed_node(&self.playwright_dir()) {
            let version = node_version(&path).await?;
            return Some(NodeInfo {
                path,
                version,
                managed: true,
            });
        }
        let path = which_node()?;
        let version = node_version(&path).await?;
        let major = version.trim_start_matches('v').split('.').next()?.parse::<u32>().ok()?;
        (major >= MIN_NODE_MAJOR).then_some(NodeInfo {
            path,
            version,
            managed: false,
        })
    }

    /// Cancels the install that runs; `false` when none does.
    #[must_use]
    pub fn cancel_playwright_install(&self) -> bool {
        lock(&self.playwright.cancel).as_ref().is_some_and(|token| {
            token.cancel();
            true
        })
    }

    /// Installs what is missing in the background (see the module) and sets the MCP server up.
    ///
    /// # Errors
    /// An install is already running.
    pub async fn install_playwright(self: &Arc<Self>) -> seshat_core_types::Result<PlaywrightStatus> {
        if lock(&self.playwright.install).state == Some(DownloadState::Running) {
            return Err(Error::new(ErrorKind::InvalidInput, "an install is already running"));
        }
        self.settings.set(OFFER_SETTING, &true)?;
        let cancel = CancellationToken::new();
        *lock(&self.playwright.cancel) = Some(cancel.clone());
        // The first step is the download of a Node.js only when there is none to use: the card says what is really happening.
        let first = if self.playwright_node().await.is_some() {
            "package"
        } else {
            "node"
        };
        self.playwright.update(|s| {
            *s = PlaywrightInstall {
                state: Some(DownloadState::Running),
                step: first.to_owned(),
                ..PlaywrightInstall::idle()
            };
        });
        let host = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = host.run_playwright_install(&cancel).await;
            lock(&host.playwright.cancel).take();
            match outcome {
                Ok(()) => host.playwright.update(|s| {
                    s.state = Some(DownloadState::Done);
                    "done".clone_into(&mut s.step);
                }),
                Err(error) if error.kind() == ErrorKind::Cancelled => {
                    host.playwright.update(|s| s.state = Some(DownloadState::Cancelled));
                }
                Err(error) => host.playwright.update(|s| {
                    s.state = Some(DownloadState::Failed);
                    s.error = Some(error.to_string());
                }),
            }
        });
        Ok(self.playwright_status().await)
    }

    async fn run_playwright_install(&self, cancel: &CancellationToken) -> seshat_core_types::Result<()> {
        let dir = self.playwright_dir();
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| Error::new(ErrorKind::Unavailable, "the engine folder cannot be created").with_source(e))?;
        // 1. Node.js.
        let node = match self.playwright_node().await {
            Some(node) => node.path,
            None => self.download_node(&dir, cancel).await?,
        };
        // 2. The package.
        self.playwright.update(|s| "package".clone_into(&mut s.step));
        let cli = match Some(package_cli(&dir)).filter(|cli| cli.is_file()) {
            Some(cli) if installed_package(&dir).as_deref() == Some(PACKAGE_VERSION) => cli,
            _ => {
                npm_install(&node, &dir).await?;
                Some(package_cli(&dir)).filter(|cli| cli.is_file()).ok_or_else(|| {
                    Error::new(
                        ErrorKind::Provider,
                        "the package was installed but has no program to start",
                    )
                })?
            }
        };
        // 3. A browser.
        if shared_browser().is_none() {
            self.playwright.update(|s| "browser".clone_into(&mut s.step));
            run_checked(
                &node,
                &[playwright_core_cli(&dir), "install".into(), "chromium".into()],
                &dir,
                BROWSER_TIME,
            )
            .await?;
        }
        if cancel.is_cancelled() {
            return Err(Error::cancelled());
        }
        // 4. The server.
        self.playwright.update(|s| "starting".clone_into(&mut s.step));
        self.register_playwright(&node, &cli, self.playwright_settings())
            .await?;
        Ok(())
    }

    /// Adds (or updates) the MCP server `playwright` and starts the servers again.
    async fn register_playwright(
        &self,
        node: &Path,
        cli: &Path,
        settings: PlaywrightSettings,
    ) -> seshat_core_types::Result<()> {
        // Which browser it drives, the app's or one it starts, is given when the server starts, not recorded.
        let args = vec![
            cli.to_string_lossy().into_owned(),
            // The cloud metadata services hand out a machine's credentials to whoever asks from inside it: a page the agent opens must
            // never reach them. (The server matches whole origins, not ranges: the private networks are not covered by this.)
            "--blocked-origins".to_owned(),
            BLOCKED_ORIGINS.to_owned(),
            "--block-service-workers".to_owned(),
        ];
        let mut server = McpServerConfig::new(
            PLAYWRIGHT_SERVER,
            McpTransport::Stdio {
                command: node.to_string_lossy().into_owned(),
                args,
            },
        );
        server.display_name = Some("Playwright browser".to_owned());
        server.enabled = settings.enabled;
        server.timeout_secs = Some(120);
        self.mcp().upsert(server)?;
        self.mcp_reload(&CancellationToken::new()).await?;
        Ok(())
    }

    /// Removes the engine: the MCP server, and the folder with the Node.js and the package it downloaded.
    ///
    /// # Errors
    /// The folder cannot be removed.
    pub async fn remove_playwright(&self) -> seshat_core_types::Result<PlaywrightStatus> {
        self.settings.set(OFFER_SETTING, &true)?;
        // The server stops, and the browser it started with it: both are over before their files are removed.
        let _ = self.mcp().remove(PLAYWRIGHT_SERVER)?;
        self.mcp_hub.end(PLAYWRIGHT_SERVER).await;
        self.mcp_reload(&CancellationToken::new()).await?;
        let dir = self.playwright_dir();
        if dir.exists() {
            tokio::fs::remove_dir_all(&dir).await.map_err(|e| {
                Error::new(ErrorKind::Unavailable, "the engine folder cannot be removed").with_source(e)
            })?;
        }
        self.playwright.update(|s| *s = PlaywrightInstall::idle());
        Ok(self.playwright_status().await)
    }

    /// Downloads the current LTS Node.js into the engine folder and returns its program.
    async fn download_node(&self, dir: &Path, cancel: &CancellationToken) -> seshat_core_types::Result<PathBuf> {
        let client = EgressClient::new(self.egress(), CONNECT_TIMEOUT)?;
        let index = fetch_text(&client, INDEX_URL).await?;
        let version = lts_version(&index)
            .ok_or_else(|| Error::new(ErrorKind::Provider, "nodejs.org lists no long-term-support release"))?;
        let (platform, ext) = node_platform().ok_or_else(|| {
            Error::new(
                ErrorKind::Unavailable,
                "there is no ready-made Node.js for this system: install Node.js and try again",
            )
        })?;
        let name = format!("node-{version}-{platform}.{ext}");
        let sums = fetch_text(&client, &format!("https://nodejs.org/dist/{version}/SHASUMS256.txt")).await?;
        let sha = sums
            .lines()
            .find_map(|line| line.strip_suffix(name.as_str()).map(|hash| hash.trim().to_owned()))
            .ok_or_else(|| Error::new(ErrorKind::Provider, "nodejs.org gives no checksum for this download"))?;
        let archive = dir.join("_downloads").join(&name);
        let request =
            DownloadRequest::new(format!("https://nodejs.org/dist/{version}/{name}"), &archive).with_sha256(&sha);
        let mut download = Downloader::new(client).start(request);
        loop {
            tokio::select! {
                () = cancel.cancelled() => {
                    download.cancel();
                    return Err(Error::cancelled());
                }
                step = download.next() => match step {
                    None => break,
                    Some(Err(error)) => return Err(error),
                    Some(Ok(Progress::Bytes { downloaded, total, .. })) => self.playwright.update(|s| {
                        s.downloaded = downloaded;
                        s.total = total.unwrap_or(0);
                    }),
                    Some(Ok(_)) => {}
                },
            }
        }
        let target = dir.join("node");
        let archive_for_unpack = archive.clone();
        let unpack_into = target.clone();
        tokio::task::spawn_blocking(move || {
            let _ = std::fs::remove_dir_all(&unpack_into);
            seshat_model_local::install::extract(&archive_for_unpack, &unpack_into)
        })
        .await
        .map_err(|e| Error::new(ErrorKind::Unavailable, "unpacking stopped").with_source(e))??;
        let _ = tokio::fs::remove_dir_all(dir.join("_downloads")).await;
        managed_node(dir).ok_or_else(|| Error::new(ErrorKind::Provider, "the Node.js download has no node program"))
    }
}

async fn fetch_text(client: &EgressClient, url: &str) -> seshat_core_types::Result<String> {
    let response = client.get(url).send().await.map_err(|e| match e {
        SendError::Denied(error) => error,
        other => Error::new(ErrorKind::Unavailable, "nodejs.org could not be reached").with_source(other),
    })?;
    if !response.status().is_success() {
        return Err(Error::new(
            ErrorKind::Provider,
            format!("nodejs.org answered {} for {url}", response.status()),
        ));
    }
    response
        .text()
        .await
        .map_err(|e| Error::new(ErrorKind::Unavailable, "nodejs.org's answer was cut").with_source(e))
}

/// The newest long-term-support version of the `index.json` of nodejs.org (newest first), such as `v22.11.0`.
fn lts_version(index: &str) -> Option<String> {
    let releases: Vec<serde_json::Value> = serde_json::from_str(index).ok()?;
    releases
        .iter()
        .find(|release| release.get("lts").is_some_and(serde_json::Value::is_string))
        .and_then(|release| release.get("version")?.as_str().map(str::to_owned))
}

/// The platform part and the archive kind of a Node.js download for this system.
fn node_platform() -> Option<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some(("win-x64", "zip")),
        ("windows", "aarch64") => Some(("win-arm64", "zip")),
        ("linux", "x86_64") => Some(("linux-x64", "tar.gz")),
        ("linux", "aarch64") => Some(("linux-arm64", "tar.gz")),
        ("macos", "aarch64") => Some(("darwin-arm64", "tar.gz")),
        ("macos", "x86_64") => Some(("darwin-x64", "tar.gz")),
        _ => None,
    }
}

/// The `node` the host downloaded: the folder under `node/` holds one folder named after the archive.
fn managed_node(dir: &Path) -> Option<PathBuf> {
    let root = std::fs::read_dir(dir.join("node"))
        .ok()?
        .flatten()
        .find(|e| e.path().is_dir())?
        .path();
    [root.join("node.exe"), root.join("bin").join("node")]
        .into_iter()
        .find(|p| p.is_file())
}

fn which_node() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["node.exe"] } else { &["node"] };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

async fn node_version(node: &Path) -> Option<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(10),
        Command::new(node).arg("--version").kill_on_drop(true).output(),
    )
    .await
    .ok()?
    .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The program of the Playwright MCP package, once installed.
fn package_cli(dir: &Path) -> PathBuf {
    dir.join("node_modules").join("@playwright").join("mcp").join("cli.js")
}

fn playwright_core_cli(dir: &Path) -> std::ffi::OsString {
    dir.join("node_modules")
        .join("playwright-core")
        .join("cli.js")
        .into_os_string()
}

fn installed_package(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(
        dir.join("node_modules")
            .join("@playwright")
            .join("mcp")
            .join("package.json"),
    )
    .ok()?;
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()?
        .get("version")?
        .as_str()
        .map(str::to_owned)
}

/// The browser the shared window runs: the person's Chrome or Edge, else the Chromium Playwright's own installer put in its cache.
fn shared_browser() -> Option<PathBuf> {
    system_browser().or_else(playwright_chromium)
}

/// The Chromium of Playwright's cache (`PLAYWRIGHT_BROWSERS_PATH`, else the folder of the system), the newest build.
fn playwright_chromium() -> Option<PathBuf> {
    let root = std::env::var_os("PLAYWRIGHT_BROWSERS_PATH")
        .map(PathBuf::from)
        .or_else(|| {
            if cfg!(windows) {
                std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("ms-playwright"))
            } else if cfg!(target_os = "macos") {
                std::env::var_os("HOME")
                    .map(|dir| PathBuf::from(dir).join("Library").join("Caches").join("ms-playwright"))
            } else {
                std::env::var_os("HOME").map(|dir| PathBuf::from(dir).join(".cache").join("ms-playwright"))
            }
        })?;
    let mut builds: Vec<PathBuf> = std::fs::read_dir(&root)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("chromium-"))
        })
        .collect();
    builds.sort();
    builds.into_iter().rev().find_map(|build| {
        [
            build.join("chrome-win64").join("chrome.exe"),
            build.join("chrome-win").join("chrome.exe"),
            build.join("chrome-linux64").join("chrome"),
            build.join("chrome-linux").join("chrome"),
            build
                .join("chrome-mac")
                .join("Chromium.app")
                .join("Contents")
                .join("MacOS")
                .join("Chromium"),
        ]
        .into_iter()
        .find(|candidate| candidate.is_file())
    })
}

/// The person's Chrome or Edge, which Playwright can drive: no browser to download.
fn system_browser() -> Option<PathBuf> {
    seshat_web_browser::Browser::detect().map(|browser| browser.executable().to_path_buf())
}

/// `npm install @playwright/mcp@<pinned>` into `dir`, through the npm that comes with `node`.
async fn npm_install(node: &Path, dir: &Path) -> seshat_core_types::Result<()> {
    if !dir.join("package.json").is_file() {
        let _ = tokio::fs::write(
            dir.join("package.json"),
            b"{\"name\":\"seshat-playwright\",\"private\":true}",
        )
        .await;
    }
    let spec = format!("@playwright/mcp@{PACKAGE_VERSION}");
    let node_dir = node.parent().unwrap_or(Path::new("."));
    let npm_cli = [
        node_dir.join("node_modules").join("npm").join("bin").join("npm-cli.js"),
        node_dir
            .join("..")
            .join("lib")
            .join("node_modules")
            .join("npm")
            .join("bin")
            .join("npm-cli.js"),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file());
    if let Some(cli) = npm_cli {
        return run_checked(
            node,
            &[
                cli.into_os_string(),
                "install".into(),
                "--no-audit".into(),
                "--no-fund".into(),
                spec.into(),
            ],
            dir,
            NPM_TIME,
        )
        .await;
    }
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    run_checked(
        Path::new(npm),
        &["install".into(), "--no-audit".into(), "--no-fund".into(), spec.into()],
        dir,
        NPM_TIME,
    )
    .await
}

/// Runs `program` with `args` in `dir` and gives an error carrying the end of its output when it fails or takes too long.
async fn run_checked(
    program: &Path,
    args: &[std::ffi::OsString],
    dir: &Path,
    limit: Duration,
) -> seshat_core_types::Result<()> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .env("npm_config_update_notifier", "false");
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| {
            Error::new(
                ErrorKind::Unavailable,
                format!(
                    "`{}` took more than {} minutes",
                    program.display(),
                    limit.as_secs() / 60
                ),
            )
        })?
        .map_err(|e| {
            Error::new(
                ErrorKind::Unavailable,
                format!("`{}` could not be run", program.display()),
            )
            .with_source(e)
        })?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let tail: String = said
        .chars()
        .rev()
        .take(600)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Err(Error::new(
        ErrorKind::Provider,
        format!("`{}` failed: {}", program.display(), tail.trim()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lts_is_the_newest_release_with_a_name() {
        let index = r#"[{"version":"v25.1.0","lts":false},{"version":"v24.16.0","lts":"Krypton"},{"version":"v22.20.0","lts":"Jod"}]"#;
        assert_eq!(lts_version(index).as_deref(), Some("v24.16.0"));
        assert_eq!(lts_version("[]"), None);
        assert_eq!(lts_version("not json"), None);
    }

    #[test]
    fn a_managed_node_is_found_under_its_archive_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert!(managed_node(dir.path()).is_none());
        let root = dir.path().join("node").join("node-v24.16.0-win-x64");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("node.exe"), b"x").unwrap();
        assert_eq!(managed_node(dir.path()), Some(root.join("node.exe")));
        let unix = tempfile::tempdir().unwrap();
        let bin = unix.path().join("node").join("node-v24.16.0-linux-x64").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("node"), b"x").unwrap();
        assert_eq!(managed_node(unix.path()), Some(bin.join("node")));
    }

    #[test]
    fn the_installed_package_is_read_from_its_json() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(installed_package(dir.path()), None);
        let package = dir.path().join("node_modules").join("@playwright").join("mcp");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(
            package.join("package.json"),
            r#"{"name":"@playwright/mcp","version":"0.0.86"}"#,
        )
        .unwrap();
        assert_eq!(installed_package(dir.path()).as_deref(), Some("0.0.86"));
    }

    #[test]
    fn a_download_is_named_for_this_system_or_not_at_all() {
        if let Some((platform, ext)) = node_platform() {
            assert!(matches!(ext, "zip" | "tar.gz"), "{platform}");
        }
    }
}
