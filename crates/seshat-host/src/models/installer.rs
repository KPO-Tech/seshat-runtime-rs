//! Installing llama.cpp in one step (15.5): pick the build for this machine, download it, unpack it, check it runs and set
//! it up as the `llama-server` the host starts.
//!
//! The build goes to `<data>/engines/llama.cpp/<tag>-<build>/`, nothing is installed system-wide, and removing that folder
//! removes it. The files come from the project's GitHub releases, are checked against the SHA-256 GitHub gives, and are
//! unpacked without ever leaving their folder.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use seshat_core_egress::EgressClient;
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::CancellationToken;
use seshat_model_download::{DownloadRequest, Downloader, Progress};
use seshat_model_local::install::{self, Choice, Platform, RELEASES_URL};

use crate::host::Host;
use crate::models::downloads::DownloadState;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the program may take to say its version.
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// A build on offer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct InstallOption {
    /// `cuda`, `vulkan`, `cpu` or `metal`.
    pub id: String,
    /// The CUDA version of a CUDA build.
    pub detail: Option<String>,
    /// What there is to download, in bytes.
    pub size: u64,
    /// Whether it is the one to take on this machine.
    pub recommended: bool,
}

/// What can be installed here, and what is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct InstallPlan {
    /// The release that would be installed.
    pub tag: String,
    /// The builds that suit this machine.
    pub options: Vec<InstallOption>,
    /// The `llama-server` the host starts now, when it is a file that exists.
    pub installed: Option<PathBuf>,
}

/// How an install is going.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct InstallStatus {
    /// `Running`, `Done`, `Failed` or `Cancelled`; `None` before any install.
    pub state: Option<DownloadState>,
    /// `downloading`, `unpacking`, `checking` or `done`.
    pub step: String,
    /// The build being installed.
    pub choice: Option<String>,
    /// The release being installed.
    pub tag: Option<String>,
    /// Bytes downloaded, over all the files.
    pub downloaded: u64,
    /// Bytes to download.
    pub total: u64,
    /// Why it failed.
    pub error: Option<String>,
    /// The program, once installed.
    pub path: Option<PathBuf>,
}

impl InstallStatus {
    fn idle() -> Self {
        Self {
            state: None,
            step: String::new(),
            choice: None,
            tag: None,
            downloaded: 0,
            total: 0,
            error: None,
            path: None,
        }
    }
}

/// The install of a host: its status, and the means to cancel it.
#[derive(Debug)]
pub(crate) struct Installs {
    status: Mutex<InstallStatus>,
    cancel: Mutex<Option<CancellationToken>>,
}

impl Default for Installs {
    fn default() -> Self {
        Self {
            status: Mutex::new(InstallStatus::idle()),
            cancel: Mutex::new(None),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Installs {
    fn update(&self, change: impl FnOnce(&mut InstallStatus)) {
        change(&mut lock(&self.status));
    }
}

fn version_pair(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

impl Host {
    async fn platform(&self) -> Platform {
        let gpus = self.gpus().await;
        // An NVIDIA card is the one that decides the build; any other card means Vulkan.
        let card = gpus.iter().find(|g| g.vendor == "nvidia").or_else(|| gpus.first());
        let mut platform = Platform::current();
        platform.gpu_vendor = card.map(|g| g.vendor.to_owned()).filter(|v| v != "unknown");
        platform.cuda = card.and_then(|g| g.cuda.as_deref()).and_then(version_pair);
        platform.compute = card.and_then(|g| g.compute.as_deref()).and_then(version_pair);
        platform
    }

    /// Where the builds are installed; `current` in it names the one in use.
    pub(crate) fn engines_dir(&self) -> PathBuf {
        self.data_dir.join("engines").join("llama.cpp")
    }

    /// What can be installed on this machine: the builds that suit it, the one to take, and what is installed.
    ///
    /// # Errors
    /// GitHub cannot be reached or has no build for this machine.
    pub async fn llama_install_plan(&self) -> seshat_core_types::Result<InstallPlan> {
        let client = EgressClient::new(self.egress(), CONNECT_TIMEOUT)?;
        let platform = self.platform().await;
        let release = install::latest_release(&client, RELEASES_URL, &platform).await?;
        let options: Vec<InstallOption> = install::choices(&release, &platform)
            .into_iter()
            .map(|c| InstallOption {
                id: c.id.to_owned(),
                detail: c.detail.clone(),
                size: c.size(),
                recommended: c.recommended,
            })
            .collect();
        if options.is_empty() {
            return Err(Error::new(
                ErrorKind::Unavailable,
                "llama.cpp has no ready-made build for this system: build it from source and set its path",
            ));
        }
        let configured = PathBuf::from(self.llama_server_path());
        Ok(InstallPlan {
            tag: release.tag,
            options,
            installed: configured.is_file().then_some(configured),
        })
    }

    /// How the install is going.
    #[must_use]
    pub fn llama_install_status(&self) -> InstallStatus {
        lock(&self.installs.status).clone()
    }

    /// Cancels the install that runs; `false` when none does. What was downloaded stays, and a new install resumes it.
    #[must_use]
    pub fn cancel_llama_install(&self) -> bool {
        lock(&self.installs.cancel).as_ref().is_some_and(|token| {
            token.cancel();
            true
        })
    }

    /// Installs the build `choice` (an id of the plan) in the background; `llama-server` is then set up and ready to start.
    ///
    /// # Errors
    /// An install is already running, GitHub cannot be reached, or the build is not on offer here.
    pub async fn install_llama_cpp(&self, choice: &str) -> seshat_core_types::Result<InstallStatus> {
        if lock(&self.installs.status).state == Some(DownloadState::Running) {
            return Err(Error::new(ErrorKind::InvalidInput, "an install is already running"));
        }
        let client = EgressClient::new(self.egress(), CONNECT_TIMEOUT)?;
        let platform = self.platform().await;
        let release = install::latest_release(&client, RELEASES_URL, &platform).await?;
        let picked: Choice = install::choices(&release, &platform)
            .into_iter()
            .find(|c| c.id == choice)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::InvalidInput,
                    format!("the `{choice}` build is not on offer on this machine"),
                )
            })?;
        let total = picked.size();
        if let Some(free) = self.machine().disk_free
            && free < total.saturating_mul(2)
        {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!(
                    "not enough room on the disk: about {} bytes are needed, {free} are free",
                    total.saturating_mul(2)
                ),
            ));
        }
        let cancel = CancellationToken::new();
        *lock(&self.installs.cancel) = Some(cancel.clone());
        self.installs.update(|s| {
            *s = InstallStatus {
                state: Some(DownloadState::Running),
                step: "downloading".to_owned(),
                choice: Some(picked.id.to_owned()),
                tag: Some(release.tag.clone()),
                total,
                ..InstallStatus::idle()
            };
        });

        let downloader = Downloader::new(client);
        let installs = Arc::clone(&self.installs);
        let engines = self.engines_dir();
        let tag = release.tag;
        tokio::spawn(async move {
            let outcome = run_install(&downloader, &picked, &engines, &tag, &installs, &cancel).await;
            lock(&installs.cancel).take();
            match outcome {
                Ok(server) => {
                    // The build in use is remembered in a file next to the builds: it survives a restart.
                    let saved = std::fs::write(engines.join("current"), server.to_string_lossy().as_bytes());
                    installs.update(|s| match saved {
                        Ok(()) => {
                            s.state = Some(DownloadState::Done);
                            "done".clone_into(&mut s.step);
                            s.downloaded = s.total;
                            s.path = Some(server);
                        }
                        Err(error) => {
                            s.state = Some(DownloadState::Failed);
                            s.error = Some(format!("the install could not be remembered: {error}"));
                        }
                    });
                }
                Err(error) if error.kind() == ErrorKind::Cancelled => {
                    installs.update(|s| s.state = Some(DownloadState::Cancelled));
                }
                Err(error) => installs.update(|s| {
                    s.state = Some(DownloadState::Failed);
                    s.error = Some(error.to_string());
                }),
            }
        });
        Ok(self.llama_install_status())
    }
}

async fn run_install(
    downloader: &Downloader,
    picked: &Choice,
    engines: &std::path::Path,
    tag: &str,
    installs: &Installs,
    cancel: &CancellationToken,
) -> seshat_core_types::Result<PathBuf> {
    let downloads = engines.join("_downloads");
    let target = engines.join(format!("{tag}-{}", picked.id));
    let mut before = 0u64;
    let mut archives = Vec::new();
    for asset in &picked.assets {
        let dest = downloads.join(&asset.name);
        let mut request = DownloadRequest::new(&asset.url, &dest);
        if let Some(sha) = &asset.sha256 {
            request = request.with_sha256(sha);
        }
        let mut download = downloader.start(request);
        let mut size = 0u64;
        loop {
            tokio::select! {
                () = cancel.cancelled() => {
                    download.cancel();
                    return Err(Error::cancelled());
                }
                step = download.next() => match step {
                    None => break,
                    Some(Err(error)) => return Err(error),
                    Some(Ok(Progress::Bytes { downloaded, .. })) => {
                        installs.update(|s| s.downloaded = before + downloaded);
                    }
                    Some(Ok(Progress::Done { size: done, .. })) => size = done,
                    Some(Ok(_)) => {}
                },
            }
        }
        before += size;
        archives.push(dest);
    }

    installs.update(|s| "unpacking".clone_into(&mut s.step));
    let unpack_into = target.clone();
    let unpacked = tokio::task::spawn_blocking(move || {
        // A half-unpacked earlier try must not leave stray files behind.
        let _ = std::fs::remove_dir_all(&unpack_into);
        for archive in &archives {
            install::extract(archive, &unpack_into)?;
        }
        install::find_server(&unpack_into)
            .ok_or_else(|| Error::new(ErrorKind::Provider, "the build has no llama-server program"))
    })
    .await
    .map_err(|e| Error::new(ErrorKind::Unavailable, "unpacking stopped").with_source(e))??;

    installs.update(|s| "checking".clone_into(&mut s.step));
    check_runs(&unpacked).await?;

    // Only the build in use stays: the archives and the older builds go.
    let _ = tokio::fs::remove_dir_all(&downloads).await;
    if let Ok(mut older) = tokio::fs::read_dir(engines).await {
        while let Ok(Some(entry)) = older.next_entry().await {
            if entry.path() != target && entry.path().is_dir() {
                let _ = tokio::fs::remove_dir_all(entry.path()).await;
            }
        }
    }
    Ok(unpacked)
}

/// Runs `llama-server --list-devices`, which loads the compute backends: a missing library shows here and not at the first
/// start. It cannot tell whether a model will run on the card; a failure of that kind shows at the first start, with the log.
async fn check_runs(server: &std::path::Path) -> seshat_core_types::Result<()> {
    let server = server.to_owned();
    let task = tokio::task::spawn_blocking(move || {
        let mut command = Command::new(&server);
        command.arg("--list-devices").stdin(Stdio::null());
        if let Some(folder) = server.parent() {
            command.current_dir(folder);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        command.output()
    });
    let output = tokio::time::timeout(CHECK_TIMEOUT, task)
        .await
        .map_err(|_| {
            Error::new(
                ErrorKind::Unavailable,
                "llama-server did not answer when asked for its version",
            )
        })?
        .map_err(|e| Error::new(ErrorKind::Unavailable, "the check stopped").with_source(e))?
        .map_err(|e| Error::new(ErrorKind::Unavailable, format!("llama-server cannot be run: {e}")))?;
    if output.status.success() {
        Ok(())
    } else {
        let text = String::from_utf8_lossy(&output.stderr);
        let last = text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("it exited with an error");
        Err(Error::new(
            ErrorKind::Provider,
            format!("llama-server does not run on this machine: {last}"),
        ))
    }
}
