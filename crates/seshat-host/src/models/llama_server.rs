//! Starting `llama-server` on a downloaded model, and stopping it (15.4).
//!
//! The server is a child process of the host, started on a port on this machine only. It is set up as the `llamacpp`
//! provider, so the model is then used like any other. It does not outlive the host: when the host is dropped, the process
//! is stopped, and an abrupt end of the host ends it too ([`ServerProcess`]).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use seshat_core_egress::EgressClient;
use seshat_core_types::{Error, ErrorKind};
use seshat_model_local::LocalEngine;
use seshat_model_local::huggingface::{Fit, fit};
use seshat_model_local::llamacpp::LlamaCppEngine;

use crate::host::Host;
use crate::models::providers::{ProviderConfig, ProviderKind};
use crate::models::server_process::ServerProcess;

/// The setting that holds the path of `llama-server` when it is not on the PATH.
const SERVER_PATH: &str = "llama_server_path";

/// The setting that holds the model the server ran last, so it can be started again.
const LAST_MODEL: &str = "llama_last_model";

/// The setting that says whether the server starts with the host (on unless turned off).
const AUTOSTART: &str = "llama_autostart";

/// The port the server listens on unless told otherwise.
pub(crate) const DEFAULT_PORT: u16 = 8080;

/// How much of the model must fit a card for all its layers to be put there.
const FULL_OFFLOAD: Fit = Fit::Fits;

/// What the server is doing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
#[allow(clippy::struct_excessive_bools)] // a snapshot for a page: each flag is its own fact
pub struct LlamaServerStatus {
    /// Whether a server process is running.
    pub running: bool,
    /// Whether it answers: loading a big model takes a while after the process starts.
    pub ready: bool,
    /// The model file it serves.
    pub model: Option<PathBuf>,
    /// The name the model has for the chat (the file name).
    pub model_id: Option<String>,
    /// The port it listens on.
    pub port: u16,
    /// Why it stopped, or could not start.
    pub error: Option<String>,
    /// Where its output is written.
    pub log: Option<PathBuf>,
    /// Whether `llama-server` is installed (a program that exists).
    pub installed: bool,
    /// The model it ran last, when that file is still there: what a restart starts.
    pub last_model: Option<PathBuf>,
    /// Whether it starts with the host.
    pub autostart: bool,
    /// The model files in the models folder: what can be run.
    pub models: Vec<ModelFile>,
}

/// A model file (GGUF) the server can run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ModelFile {
    /// The file name.
    pub name: String,
    /// Where it is.
    pub path: PathBuf,
    /// Its size in bytes.
    pub size: u64,
}

/// The GGUF files under `dir` (a few levels deep): not the vision projectors, and one file per split model.
fn scan_models(dir: &Path, depth: usize, out: &mut Vec<ModelFile>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if depth > 0 {
                scan_models(&path, depth - 1, out);
            }
            continue;
        }
        let lower = name.to_lowercase();
        let shard = lower.contains("-of-") && !lower.contains("-00001-of-");
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gguf")) && !lower.contains("mmproj") && !shard {
            let size = entry.metadata().map_or(0, |m| m.len());
            out.push(ModelFile { name, path, size });
        }
    }
}

/// The `llama-server` program in the folders it is usually put in.
fn usual_places() -> Vec<PathBuf> {
    let exe = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    let mut places: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        places.extend(std::env::split_paths(&path));
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(home) = home {
        for sub in [
            "llama.cpp/build/bin",
            "llama.cpp/build/bin/Release",
            "llama.cpp",
            ".local/bin",
        ] {
            places.push(home.join(sub));
        }
    }
    for fixed in ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"] {
        places.push(PathBuf::from(fixed));
    }
    places.into_iter().map(|p| p.join(exe)).collect()
}

/// The server process; dropping it stops it.
#[derive(Debug)]
pub(crate) struct LlamaProcess {
    pub(crate) child: ServerProcess,
    model: PathBuf,
    port: u16,
}

impl LlamaProcess {
    pub(crate) fn new(child: ServerProcess, model: PathBuf, port: u16) -> Self {
        Self { child, model, port }
    }
}

/// The process of a host, if any.
#[derive(Debug, Default)]
pub(crate) struct LlamaState {
    process: Mutex<Option<LlamaProcess>>,
    last_error: Mutex<Option<String>>,
}

impl Host {
    fn llama_binary(&self) -> String {
        self.settings
            .get::<String>(SERVER_PATH)
            .ok()
            .flatten()
            .filter(|p| !p.trim().is_empty())
            // The build the app installed, else one it finds where llama.cpp is usually put.
            .or_else(|| {
                std::fs::read_to_string(self.engines_dir().join("current"))
                    .ok()
                    .map(|p| p.trim().to_owned())
                    .filter(|p| !p.is_empty() && std::path::Path::new(p).is_file())
            })
            .or_else(|| self.find_llama_server().map(|p| p.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "llama-server".to_owned())
    }

    /// A `llama-server` that exists: a build of ours (the newest when the marker is missing), then the usual places.
    fn find_llama_server(&self) -> Option<PathBuf> {
        let exe = if cfg!(windows) {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        let mut ours: Vec<PathBuf> = std::fs::read_dir(self.engines_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path().join(exe))
            .filter(|p| p.is_file())
            .collect();
        ours.sort();
        ours.pop().or_else(|| usual_places().into_iter().find(|p| p.is_file()))
    }

    /// Whether a `llama-server` is there to run.
    pub(crate) fn llama_installed(&self) -> bool {
        let binary = self.llama_binary();
        Path::new(&binary).is_file()
    }

    /// The models to offer for the `llamacpp` provider: every GGUF file of the models folder, named by its file, so a model
    /// that is downloaded can be chosen before the server runs it (it is started when a chat asks for it).
    #[must_use]
    pub fn llama_model_entries(&self) -> Vec<crate::models::ModelEntry> {
        self.llama_models()
            .into_iter()
            .map(|file| {
                let context = seshat_model_local::gguf::read_summary(&file.path)
                    .and_then(|s| s.context_length)
                    .and_then(|c| u32::try_from(c).ok());
                crate::models::ModelEntry {
                    id: file.name.clone(),
                    name: file.name,
                    context_window: context,
                    reasoning: false,
                    vision: false,
                    deprecated: false,
                    source: crate::models::ModelSource::Live,
                }
            })
            .collect()
    }

    /// Makes sure a chat on the `llamacpp` provider has a server that runs the model it asked for: the one this host runs
    /// already, or one started on the file (a file name, or the path the server reported). A model that is not in the models
    /// folder, or a server this host did not start but that answers, is left as it is. Waits until the model has loaded.
    ///
    /// # Errors
    /// The server cannot start, stops while loading, or takes more than three minutes.
    pub async fn ensure_llama_model(&self, model: &str) -> seshat_core_types::Result<()> {
        let name = Path::new(model)
            .file_name()
            .map_or_else(|| model.to_owned(), |n| n.to_string_lossy().into_owned());
        let Some(file) = self.llama_models().into_iter().find(|m| m.name == name) else {
            return Ok(());
        };
        let status = self.llama_server_status().await;
        let runs_it = status.running && status.model_id.as_deref() == Some(name.as_str());
        if !runs_it {
            if !status.running && self.llama_port_answers(status.port).await {
                // Something this host did not start serves on the port: it is not ours to replace.
                return Ok(());
            }
            // A server of ours that runs another model is moved to this one on the port it has.
            self.start_llama_server(&file.path, status.running.then_some(status.port), None)
                .await?;
        }
        let started = std::time::Instant::now();
        loop {
            let status = self.llama_server_status().await;
            if status.ready {
                return Ok(());
            }
            if !status.running {
                return Err(Error::new(
                    ErrorKind::Unavailable,
                    status
                        .error
                        .unwrap_or_else(|| "llama-server stopped while loading the model".to_owned()),
                ));
            }
            if started.elapsed() > Duration::from_mins(3) {
                return Err(Error::new(ErrorKind::Unavailable, "the model took too long to load"));
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }

    /// Whether a llama.cpp server answers on `port` of this machine.
    async fn llama_port_answers(&self, port: u16) -> bool {
        match EgressClient::new(self.egress(), Duration::from_millis(700)) {
            Ok(client) => LlamaCppEngine::new(client, format!("http://127.0.0.1:{port}"))
                .detect()
                .await
                .is_ok(),
            Err(_) => false,
        }
    }

    /// The model files in the models folder.
    #[must_use]
    pub fn llama_models(&self) -> Vec<ModelFile> {
        let mut found = Vec::new();
        scan_models(&self.models_dir(), 4, &mut found);
        found.sort_by_key(|m| m.name.to_lowercase());
        found
    }

    /// Sets the path of `llama-server`; an empty one goes back to finding it on the PATH.
    ///
    /// # Errors
    /// The settings cannot be written.
    pub fn set_llama_server_path(&self, path: &str) -> seshat_core_types::Result<()> {
        if path.trim().is_empty() {
            self.settings.remove(SERVER_PATH)?;
            Ok(())
        } else {
            self.settings.set(SERVER_PATH, &path.trim().to_owned())
        }
    }

    /// The path `llama-server` is started from.
    #[must_use]
    pub fn llama_server_path(&self) -> String {
        self.llama_binary()
    }

    fn llama_log(&self) -> PathBuf {
        self.data_dir.join("logs").join("llama-server.log")
    }

    /// Starts `llama-server` on `model`, stopping the one that runs. All the layers go to the graphics card when the
    /// model fits its free memory. The server is set up as the `llamacpp` provider on its port.
    ///
    /// # Errors
    /// The file is not there, `llama-server` is not found (the message says how to point to it), or it cannot start.
    pub async fn start_llama_server(
        &self,
        model: &Path,
        port: Option<u16>,
        context: Option<u32>,
    ) -> seshat_core_types::Result<LlamaServerStatus> {
        let size = std::fs::metadata(model)
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "the model file is not there"))?
            .len();
        self.stop_llama_server();
        let port = port.unwrap_or(DEFAULT_PORT);
        let vram = self.gpus().await.iter().filter_map(|g| g.vram_free).max();
        let mut args: Vec<String> = vec![
            "-m".into(),
            model.to_string_lossy().into_owned(),
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            port.to_string(),
            // The chat template of the model, so that tool calls work.
            "--jinja".into(),
        ];
        if let Some(context) = context {
            args.extend(["-c".to_owned(), context.to_string()]);
        }
        if vram.is_some_and(|v| fit(size, v) == FULL_OFFLOAD) {
            args.extend(["-ngl".to_owned(), "99".to_owned()]);
        }
        let log_path = self.llama_log();
        if let Some(folder) = log_path.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|e| crate::util::storage("the log folder could not be created".to_owned(), e))?;
        }
        let log =
            File::create(&log_path).map_err(|e| crate::util::storage("the log could not be created".to_owned(), e))?;
        let log_err = log
            .try_clone()
            .map_err(|e| crate::util::storage("the log could not be created".to_owned(), e))?;
        let binary = self.llama_binary();
        // Guarded: a host killed outright must not leave a model server holding the memory.
        let mut command = tokio::process::Command::from(seshat_tools_process::process::guarded(&binary));
        command.args(&args).stdin(Stdio::null()).stdout(log).stderr(log_err);
        let child = ServerProcess::spawn(command).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::new(
                    ErrorKind::InvalidInput,
                    format!(
                        "`{binary}` was not found: install llama.cpp and put llama-server on the PATH, or set its path"
                    ),
                )
            } else {
                Error::new(ErrorKind::Unavailable, format!("`{binary}` could not be started: {e}"))
            }
        })?;
        *self.llama.process.lock().unwrap_or_else(PoisonError::into_inner) = Some(LlamaProcess {
            child,
            model: model.to_owned(),
            port,
        });
        *self.llama.last_error.lock().unwrap_or_else(PoisonError::into_inner) = None;
        // The model is remembered: a restart, and the start with the host, run it again.
        let _ = self.settings.set(LAST_MODEL, &model.to_string_lossy().into_owned());
        // The address follows the server; whether it is offered in the chat stays the person's choice (off at first).
        let mut provider = ProviderConfig::new(
            "llamacpp",
            "llama.cpp",
            ProviderKind::OpenAi,
            format!("http://127.0.0.1:{port}/v1"),
        );
        provider.enabled = self
            .providers()
            .list()
            .unwrap_or_default()
            .iter()
            .find(|p| p.id == "llamacpp")
            .is_some_and(|p| p.enabled);
        self.providers().upsert(provider)?;
        Ok(self.llama_server_status().await)
    }

    /// The model the server ran last, when its file is still there.
    #[must_use]
    pub fn llama_last_model(&self) -> Option<PathBuf> {
        self.settings
            .get::<String>(LAST_MODEL)
            .ok()
            .flatten()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
    }

    /// Whether the server starts with the host: on unless it was turned off.
    #[must_use]
    pub fn llama_autostart(&self) -> bool {
        self.settings.get::<bool>(AUTOSTART).ok().flatten().unwrap_or(true)
    }

    /// Turns the start with the host on or off.
    ///
    /// # Errors
    /// The settings cannot be written.
    pub fn set_llama_autostart(&self, enabled: bool) -> seshat_core_types::Result<()> {
        self.settings.set(AUTOSTART, &enabled)
    }

    /// Starts the server again on the model it ran last (or runs now), stopping the one that runs.
    ///
    /// # Errors
    /// There is no model to start, or the server cannot start (see `start_llama_server`).
    pub async fn restart_llama_server(&self) -> seshat_core_types::Result<LlamaServerStatus> {
        let running = self
            .llama
            .process
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|p| p.model.clone());
        let model = running.or_else(|| self.llama_last_model()).ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidInput,
                "there is no model to start: run a downloaded one first",
            )
        })?;
        self.start_llama_server(&model, None, None).await
    }

    /// Starts the server with the host, when `llama-server` is installed, the model it ran last is still there and the start
    /// was not turned off. Nothing is said when it cannot: the page shows the state.
    pub async fn autostart_llama_server(&self) {
        if self.llama_autostart()
            && self.llama_last_model().is_some()
            && self.llama_installed()
            && self
                .llama
                .process
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_none()
        {
            let _ = self.restart_llama_server().await;
        }
    }

    /// Stops the server; `false` when none was running.
    pub fn stop_llama_server(&self) -> bool {
        self.llama
            .process
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .is_some()
    }

    /// What the server is doing now: whether the process is still there, and whether it answers.
    pub async fn llama_server_status(&self) -> LlamaServerStatus {
        let (model, port) = {
            let mut guard = self.llama.process.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(process) = guard.as_mut()
                && let Ok(Some(status)) = process.child.try_wait()
            {
                *self.llama.last_error.lock().unwrap_or_else(PoisonError::into_inner) = Some(format!(
                    "llama-server stopped ({status}){}",
                    log_tail(&self.llama_log())
                ));
                *guard = None;
            }
            guard
                .as_ref()
                .map_or((None, DEFAULT_PORT), |p| (Some(p.model.clone()), p.port))
        };
        let ready = match (&model, EgressClient::new(self.egress(), Duration::from_secs(2))) {
            (Some(_), Ok(client)) => LlamaCppEngine::new(client, format!("http://127.0.0.1:{port}"))
                .detect()
                .await
                .is_ok(),
            _ => false,
        };
        LlamaServerStatus {
            running: model.is_some(),
            ready,
            model_id: model
                .as_ref()
                .and_then(|m| m.file_name())
                .map(|n| n.to_string_lossy().into_owned()),
            model,
            port,
            error: self
                .llama
                .last_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            log: Some(self.llama_log()),
            installed: self.llama_installed(),
            models: self.llama_models(),
            last_model: self.llama_last_model(),
            autostart: self.llama_autostart(),
        }
    }
}

/// The last lines of the server's log that say something, as ` : line | line`, to tell a person why it stopped.
fn log_tail(log: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(log) else {
        return String::new();
    };
    let mut lines: Vec<&str> = text
        .lines()
        .rev()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(2)
        .collect();
    lines.reverse();
    if lines.is_empty() {
        String::new()
    } else {
        format!(": {}", lines.join(" | "))
    }
}

#[cfg(test)]
mod tests {
    use super::{ModelFile, scan_models};

    #[test]
    fn the_scan_finds_models_not_projectors_nor_later_shards() {
        let dir = std::env::temp_dir().join(format!("seshat-scan-{}", std::process::id()));
        let sub = dir.join("repo");
        std::fs::create_dir_all(&sub).unwrap();
        for name in [
            "a-Q4_K_M.gguf",
            "mmproj-a.gguf",
            "big-00001-of-00002.gguf",
            "big-00002-of-00002.gguf",
            "notes.txt",
        ] {
            std::fs::write(sub.join(name), b"x").unwrap();
        }
        let mut found: Vec<ModelFile> = Vec::new();
        scan_models(&dir, 4, &mut found);
        let mut names: Vec<_> = found.iter().map(|m| m.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["a-Q4_K_M.gguf", "big-00001-of-00002.gguf"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
