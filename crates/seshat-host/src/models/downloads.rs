//! Model downloads from Hugging Face (15.3b): search, the variants of a repository with whether each fits this machine,
//! and downloads that run in the background and can be listed, followed and cancelled.
//!
//! The progress of a download is read by asking for the list again: a page polls it, which keeps the transport simple
//! and survives a page that reloads.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use seshat_core_egress::EgressClient;
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::CancellationToken;
use seshat_model_download::{Download, Downloader, Progress};
use seshat_model_local::huggingface::{Fit, HubClient, Repo, Variant};
use sysinfo::{Disks, System};

use crate::host::Host;

/// The setting that holds the folder the models are downloaded to.
const MODELS_DIR: &str = "models_dir";

/// The secret that holds the Hugging Face access token.
pub(crate) const HUB_TOKEN: &str = "huggingface";

/// Free space to leave on the disk after a download, so it is not filled to the last byte.
const DISK_MARGIN: u64 = 1024 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// What a download is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DownloadState {
    /// Bytes are arriving or being checked.
    Running,
    /// All the files are in place.
    Done,
    /// It stopped on an error; starting it again resumes it.
    Failed,
    /// It was cancelled; starting it again resumes it.
    Cancelled,
}

/// One download, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct DownloadInfo {
    /// Its id.
    pub id: String,
    /// The repository (`owner/name`).
    pub repo: String,
    /// The quantisation, when the name tells.
    pub quantisation: Option<String>,
    /// What it is doing.
    pub state: DownloadState,
    /// Bytes on disk, over all its files.
    pub downloaded: u64,
    /// The size of all its files.
    pub total: u64,
    /// The file being fetched now.
    pub file: String,
    /// Why it failed.
    pub error: Option<String>,
    /// Where the model to give the engine is, once done (the first part of a split file).
    pub path: Option<PathBuf>,
    /// How many files the model is in: only a single file can be imported into Ollama.
    pub parts: usize,
    /// The SHA-256 of the first file, when the Hub gave it.
    pub sha256: Option<String>,
}

/// The downloads of a host: their state, and the means to cancel them.
#[derive(Debug, Default)]
pub(crate) struct Downloads {
    items: Mutex<Vec<DownloadInfo>>,
    pub(crate) cancels: Mutex<HashMap<String, CancellationToken>>,
    imports: Mutex<Vec<ImportInfo>>,
    pub(crate) pulls: Mutex<Vec<crate::models::ollama_models::PullInfo>>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Downloads {
    fn update(&self, id: &str, change: impl FnOnce(&mut DownloadInfo)) {
        if let Some(item) = lock(&self.items).iter_mut().find(|i| i.id == id) {
            change(item);
        }
    }
}

/// The memory and the disk of this machine, for the question "does it fit?".
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Machine {
    /// All the RAM, in bytes.
    pub ram_total: u64,
    /// The RAM that is free now.
    pub ram_available: u64,
    /// The free space of the disk the models go to, when it was found.
    pub disk_free: Option<u64>,
    /// The processor's name.
    pub cpu_name: String,
    /// Its physical cores, when the system says.
    pub cpu_cores: Option<usize>,
    /// Its threads (logical processors).
    pub cpu_threads: usize,
}

/// A variant of a repository, and whether it fits the free RAM. The graphics card's memory is not read: a model that is
/// too big for the RAM may still run on a card, and the answer is only about the processor.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct VariantFit {
    /// The variant.
    pub variant: Variant,
    /// Whether it fits the free RAM.
    pub fit: Fit,
    /// Whether it fits the free memory of the best graphics card, when one can be read.
    pub gpu_fit: Option<Fit>,
}

/// The free space of the disk that holds `path` (or its nearest existing parent).
fn disk_free(path: &std::path::Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.exists())?;
    let resolved = std::fs::canonicalize(existing).ok()?;
    let text = resolved.to_string_lossy();
    // Windows gives `\\?\C:\...` where the disks say `C:\`.
    let wanted = text.strip_prefix(r"\\?\").unwrap_or(&text).to_lowercase();
    Disks::new_with_refreshed_list()
        .ok()?
        .iter()
        .filter(|disk| wanted.starts_with(&disk.mount_point().to_string_lossy().to_lowercase()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}

impl Host {
    /// Reads the Hub at `url` (a mirror, or a test server) instead of huggingface.co.
    #[must_use]
    pub fn with_hub_url(mut self, url: impl Into<String>) -> Self {
        self.hub_url = url.into();
        self
    }

    /// The folder the models are downloaded to: the `models_dir` setting, else `models` in the data folder.
    #[must_use]
    pub fn models_dir(&self) -> PathBuf {
        self.settings
            .get::<String>(MODELS_DIR)
            .ok()
            .flatten()
            .filter(|dir| !dir.trim().is_empty())
            .map_or_else(|| self.data_dir.join("models"), PathBuf::from)
    }

    /// Sets the folder the models are downloaded to; an empty one goes back to the default.
    ///
    /// # Errors
    /// The settings cannot be written.
    pub fn set_models_dir(&self, dir: &str) -> seshat_core_types::Result<()> {
        if dir.trim().is_empty() {
            self.settings.remove(MODELS_DIR)?;
            Ok(())
        } else {
            self.settings.set(MODELS_DIR, &dir.trim().to_owned())
        }
    }

    /// Keeps the Hugging Face access token (it opens gated models); an empty one forgets it.
    ///
    /// # Errors
    /// The secrets cannot be written.
    pub fn set_hub_token(&self, token: &str) -> seshat_core_types::Result<()> {
        if token.trim().is_empty() {
            self.secrets.delete(HUB_TOKEN)?;
            Ok(())
        } else {
            self.secrets.set(HUB_TOKEN, token.trim())
        }
    }

    /// The memory and the disk of this machine.
    #[must_use]
    pub fn machine(&self) -> Machine {
        let (ram_total, ram_available, cpu_name, cpu_threads) =
            System::new().map_or((0, 0, String::new(), 0), |mut system| {
                system.refresh_memory();
                system.refresh_cpu_all();
                let name = system
                    .cpus()
                    .first()
                    .map(|c| c.brand().trim().to_owned())
                    .unwrap_or_default();
                (
                    system.total_memory(),
                    system.available_memory(),
                    name,
                    system.cpus().len(),
                )
            });
        Machine {
            ram_total,
            ram_available,
            disk_free: disk_free(&self.models_dir()),
            cpu_name,
            cpu_cores: System::physical_core_count().ok(),
            cpu_threads,
        }
    }

    fn hub(&self) -> seshat_core_types::Result<HubClient> {
        let client = EgressClient::new(self.egress(), CONNECT_TIMEOUT)?;
        let mut hub = HubClient::new(client, &self.hub_url);
        if let Some(token) = self.secrets.get(HUB_TOKEN)? {
            hub = hub.with_token(token);
        }
        Ok(hub)
    }

    /// Searches Hugging Face for repositories of GGUF models.
    ///
    /// # Errors
    /// The Hub cannot be reached or answers something unexpected.
    pub async fn search_models(&self, query: &str, limit: usize) -> seshat_core_types::Result<Vec<Repo>> {
        self.hub()?.search(query, limit).await
    }

    /// The models of a repository by quantisation, each with whether it fits the free RAM.
    ///
    /// # Errors
    /// The repository does not exist, is gated (give a token), or the Hub cannot be reached.
    pub async fn model_variants(&self, repo: &str) -> seshat_core_types::Result<Vec<VariantFit>> {
        let variants = self.hub()?.variants(repo).await?;
        let available = self.machine().ram_available;
        // The best card's free memory: a model runs on one card, or is split between the card and the RAM.
        let vram = self.gpus().await.iter().filter_map(|g| g.vram_free).max();
        Ok(variants
            .into_iter()
            .map(|variant| VariantFit {
                fit: variant.fit(available),
                gpu_fit: vram.map(|v| variant.fit(v)),
                variant,
            })
            .collect())
    }

    /// The downloads, oldest first.
    #[must_use]
    pub fn downloads(&self) -> Vec<DownloadInfo> {
        lock(&self.downloads.items).clone()
    }

    /// Cancels a download; `false` when there is none running with this id. Its partial files stay, so starting it again
    /// goes on from where it was.
    #[must_use]
    pub fn cancel_download(&self, id: &str) -> bool {
        lock(&self.downloads.cancels).get(id).is_some_and(|token| {
            token.cancel();
            true
        })
    }

    /// Starts downloading the files of `repo` in `quantisation` (or its vision projector when `projector`), in the
    /// background. A download of the same files that already runs is returned as it is.
    ///
    /// # Errors
    /// The repository or the quantisation is not found, the Hub refuses (gated: give a token), or the disk does not
    /// have the room.
    pub async fn start_model_download(
        &self,
        repo: &str,
        quantisation: &str,
        projector: bool,
    ) -> seshat_core_types::Result<DownloadInfo> {
        let invalid = |message: String| Error::new(ErrorKind::InvalidInput, message);
        if repo.split('/').count() != 2
            || repo
                .split('/')
                .any(|part| part.trim().is_empty() || part.contains(".."))
        {
            return Err(invalid("the repository must be `owner/name`".to_owned()));
        }
        let hub = self.hub()?;
        let variants = hub.variants(repo).await?;
        let variant = variants
            .into_iter()
            .find(|v| {
                v.projector == projector
                    && v.quantisation
                        .as_deref()
                        .is_some_and(|q| q.eq_ignore_ascii_case(quantisation.trim()))
            })
            .ok_or_else(|| invalid(format!("`{repo}` has no {quantisation} file")))?;

        if let Some(running) = lock(&self.downloads.items)
            .iter()
            .find(|i| i.repo == repo && i.state == DownloadState::Running && i.quantisation == variant.quantisation)
        {
            return Ok(running.clone());
        }
        let dir = self.models_dir();
        let needed = variant.size();
        if let Some(free) = disk_free(&dir)
            && free < needed.saturating_add(DISK_MARGIN)
        {
            return Err(invalid(format!(
                "not enough room on the disk: {needed} bytes needed, {free} free"
            )));
        }

        let requests = hub.requests(&variant, &dir);
        let entry = requests.first().map(|r| r.dest.clone());
        let id = format!("dl-{}", lock(&self.downloads.items).len() + 1);
        let info = DownloadInfo {
            id: id.clone(),
            repo: repo.to_owned(),
            quantisation: variant.quantisation.clone(),
            state: DownloadState::Running,
            downloaded: 0,
            total: needed,
            file: variant.entry_file().map(|f| f.path.clone()).unwrap_or_default(),
            error: None,
            path: None,
            parts: variant.files.len(),
            sha256: variant.entry_file().and_then(|f| f.sha256.clone()),
        };
        lock(&self.downloads.items).push(info.clone());
        let cancel = CancellationToken::new();
        lock(&self.downloads.cancels).insert(id.clone(), cancel.clone());

        let downloader = Downloader::new(EgressClient::new(self.egress(), CONNECT_TIMEOUT)?);
        let registry = Arc::clone(&self.downloads);
        tokio::spawn(async move {
            let outcome = run_all(&downloader, requests, &registry, &id, &cancel).await;
            lock(&registry.cancels).remove(&id);
            registry.update(&id, |item| match outcome {
                Ok(()) => {
                    item.state = DownloadState::Done;
                    item.downloaded = item.total;
                    item.path = entry;
                }
                Err(error) if error.kind() == ErrorKind::Cancelled => item.state = DownloadState::Cancelled,
                Err(error) => {
                    item.state = DownloadState::Failed;
                    item.error = Some(error.to_string());
                }
            });
        });
        Ok(info)
    }
}

/// What an import of a downloaded model into Ollama is doing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ImportInfo {
    /// The id of the download it imports.
    pub id: String,
    /// The name the model gets in Ollama.
    pub name: String,
    /// What it is doing.
    pub state: DownloadState,
    /// The last thing Ollama said (`parsing GGUF`, `writing manifest`...).
    pub status: String,
    /// Why it failed.
    pub error: Option<String>,
}

/// A name Ollama accepts for a model of `repo` in `quantisation`: lowercase, `name:tag`.
pub(crate) fn ollama_name(repo: &str, quantisation: Option<&str>) -> String {
    let base: String = repo
        .rsplit('/')
        .next()
        .unwrap_or(repo)
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let base = base.trim_end_matches("-gguf").to_owned();
    format!(
        "{base}:{}",
        quantisation.map_or_else(|| "latest".to_owned(), str::to_lowercase)
    )
}

impl Host {
    /// The imports into Ollama, oldest first.
    #[must_use]
    pub fn imports(&self) -> Vec<ImportInfo> {
        lock(&self.downloads.imports).clone()
    }

    /// Imports a finished download into Ollama as a model of its own, in the background (the file is uploaded to Ollama,
    /// which keeps its own copy). Returns the name the model will have.
    ///
    /// # Errors
    /// The download is not finished or is in several files, or Ollama cannot be reached with a client.
    pub fn import_into_ollama(&self, id: &str) -> seshat_core_types::Result<ImportInfo> {
        let invalid = |message: &str| Error::new(ErrorKind::InvalidInput, message);
        let download = self
            .downloads()
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| invalid("no such download"))?;
        let (DownloadState::Done, Some(path)) = (download.state, download.path.clone()) else {
            return Err(invalid("the download is not finished"));
        };
        if download.parts > 1 {
            return Err(invalid("Ollama imports a single file: this model is in several parts"));
        }
        if let Some(running) = lock(&self.downloads.imports)
            .iter()
            .find(|i| i.id == id && i.state == DownloadState::Running)
        {
            return Ok(running.clone());
        }
        let name = ollama_name(&download.repo, download.quantisation.as_deref());
        let info = ImportInfo {
            id: id.to_owned(),
            name: name.clone(),
            state: DownloadState::Running,
            status: "starting".to_owned(),
            error: None,
        };
        lock(&self.downloads.imports).push(info.clone());

        let ollama_url = self
            .providers()
            .get("ollama")?
            .map_or_else(|| seshat_model_local::ollama::DEFAULT_URL.to_owned(), |p| p.base_url);
        let engine = seshat_model_local::ollama::OllamaEngine::new(
            EgressClient::new(self.egress(), CONNECT_TIMEOUT)?,
            ollama_url,
        );
        let registry = Arc::clone(&self.downloads);
        let id = id.to_owned();
        tokio::spawn(async move {
            let outcome = run_import(&engine, &name, &path, download.sha256, &registry, &id).await;
            if let Some(item) = lock(&registry.imports).iter_mut().rev().find(|i| i.id == id) {
                match outcome {
                    Ok(()) => item.state = DownloadState::Done,
                    Err(error) => {
                        item.state = DownloadState::Failed;
                        item.error = Some(error.to_string());
                    }
                }
            }
        });
        Ok(info)
    }
}

async fn run_import(
    engine: &seshat_model_local::ollama::OllamaEngine,
    name: &str,
    path: &std::path::Path,
    sha256: Option<String>,
    registry: &Downloads,
    id: &str,
) -> seshat_core_types::Result<()> {
    let sha = match sha256 {
        Some(sha) => sha,
        None => seshat_model_download::sha256_of(path).await?,
    };
    let mut steps = engine.import(name, path, &sha, CancellationToken::new());
    while let Some(step) = steps.next().await {
        let status = step?.status;
        if let Some(item) = lock(&registry.imports).iter_mut().rev().find(|i| i.id == id) {
            item.status = status;
        }
    }
    Ok(())
}

/// Downloads the files one after the other, keeping the list up to date.
async fn run_all(
    downloader: &Downloader,
    requests: Vec<seshat_model_download::DownloadRequest>,
    registry: &Downloads,
    id: &str,
    cancel: &CancellationToken,
) -> seshat_core_types::Result<()> {
    let mut before = 0u64;
    for request in requests {
        let name = request
            .dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        registry.update(id, |item| item.file.clone_from(&name));
        let mut download: Download = downloader.start(request);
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
                        registry.update(id, |item| item.downloaded = before + downloaded);
                    }
                    Some(Ok(Progress::Started { resumed_from, .. })) => {
                        registry.update(id, |item| item.downloaded = before + resumed_from);
                    }
                    Some(Ok(Progress::Done { size: done, .. })) => size = done,
                    Some(Ok(_)) => {}
                },
            }
        }
        before += size;
    }
    Ok(())
}
