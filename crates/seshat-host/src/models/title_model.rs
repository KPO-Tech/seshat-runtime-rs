//! Naming sessions with a small model on this machine (16.0).
//!
//! Three models made for this one job (they were trained to turn a first message into a title), each a few hundred
//! megabytes, run by their own `llama-server` on the processor, so they work on a small machine and leave the graphics
//! card to the chat. The server starts on the first title it is asked
//! for and stays up; it is stopped when the host goes, or when its model is deleted or changed.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use serde::Serialize;
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_core_types::{Error, ErrorKind};

use crate::host::Host;
use crate::models::downloads::{DownloadInfo, DownloadState};
use crate::models::llama_server::LlamaProcess;
use crate::models::providers::Selection;
use crate::models::server_process::ServerProcess;

const ENABLED: &str = "titles_enabled";
const MODEL: &str = "titles_model";
const CHAT_FALLBACK: &str = "titles_chat_fallback";

/// The port of the titles server: next to llama.cpp's own (8080), never on it.
const PORT: u16 = 8099;

/// How long a first title may wait for the model to load.
/// A title is short: three to five words say what a session is about.
const MAX_WORDS: usize = 5;

const LOAD_WAIT: Duration = Duration::from_secs(90);

/// A model that can name sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TitleModel {
    /// Its id.
    pub id: &'static str,
    /// A name to show.
    pub name: &'static str,
    /// The Hugging Face repository.
    pub repo: &'static str,
    /// The quantisation downloaded.
    pub quantisation: &'static str,
    /// The file it is in.
    pub file: &'static str,
    /// Its size in bytes.
    pub size: u64,
    /// How the message is put to the model.
    #[serde(skip)]
    pub style: Style,
}

/// How a title model wants the first message: each was trained on its own format, and a different one makes it ramble.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// The message alone, as the user turn.
    Message,
    /// `Generate a short chat title.`, the message, `Title:`.
    Labelled,
}

/// The three models offered, the smallest first. Measured on 2026-11-16 against general small models (Gemma 3 270M,
/// LFM2 350M, Qwen3 0.6B), which gave worse titles even with examples.
pub const TITLE_MODELS: [TitleModel; 3] = [
    TitleModel {
        id: "chat-titles-230m",
        name: "Chat Titles 230M",
        repo: "OleFranz/Chat-Titles-230M-GGUF",
        quantisation: "Q8_0",
        file: "Chat-Titles-230M-q8_0.gguf",
        size: 246_598_016,
        style: Style::Message,
    },
    TitleModel {
        id: "bananamind-350m",
        name: "BananaMind Title 350M",
        repo: "mradermacher/BananaMind-Title-1.0-GGUF",
        quantisation: "Q4_K_M",
        file: "BananaMind-Title-1.0.Q4_K_M.gguf",
        size: 229_311_776,
        style: Style::Labelled,
    },
    TitleModel {
        id: "little-titles-0.8b",
        name: "Little Titles 0.8B",
        repo: "acon96/Little-Titles-GGUF",
        quantisation: "Q4_K_M",
        file: "Little-Titles-Q4_K_M.gguf",
        size: 672_323_072,
        style: Style::Message,
    },
];

/// One model of the page: what it is, and whether it is there.
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
pub struct TitleModelStatus {
    /// The model.
    #[serde(flatten)]
    pub model: TitleModel,
    /// Whether the file is on disk.
    pub downloaded: bool,
    /// Its download, while it runs or when it failed.
    pub download: Option<DownloadInfo>,
}

/// What the Titles page shows.
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
#[allow(clippy::struct_excessive_bools)]
pub struct TitlesStatus {
    /// Whether sessions are named with a model.
    pub enabled: bool,
    /// The model chosen.
    pub model: String,
    /// The three models.
    pub models: Vec<TitleModelStatus>,
    /// Whether, with no local model, the chat's own model names the session (a short extra call; on in the programs unless turned off).
    pub chat_fallback: bool,
    /// Whether `llama-server` is installed: it runs the model.
    pub engine_installed: bool,
    /// Whether the titles server runs.
    pub running: bool,
    /// Why the last title could not be made.
    pub error: Option<String>,
}

/// The titles server of a host.
#[derive(Debug, Default)]
pub(crate) struct TitlesState {
    process: tokio::sync::Mutex<Option<(LlamaProcess, String)>>,
    last_error: std::sync::Mutex<Option<String>>,
    /// The providers that answered a title with a rate limit: they are not asked again while the host runs.
    slow_providers: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

impl TitlesState {
    fn set_error(&self, error: Option<String>) {
        *self
            .last_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = error;
    }
}

/// Everything one title needs, owned, so that it can be made after the turn started.
pub(crate) struct TitleJob {
    state: Arc<TitlesState>,
    binary: String,
    model: TitleModel,
    file: PathBuf,
    egress: Arc<EgressPolicy>,
    log: PathBuf,
}

impl Host {
    /// Whether sessions are named with a model (on unless turned off; with no model downloaded it does nothing).
    #[must_use]
    pub fn titles_enabled(&self) -> bool {
        self.settings.get::<bool>(ENABLED).ok().flatten().unwrap_or(true)
    }

    /// Whether, when no local title model is there, the chat's own model names the session: one short call after the first
    /// message, to the provider the person already chose for the chat. Off in the library until a program turns it on (a
    /// host driven by a scripted model has a fixed number of calls): see [`Host::chat_titles_by_default`].
    #[must_use]
    pub fn titles_chat_fallback(&self) -> bool {
        self.settings.get::<bool>(CHAT_FALLBACK).ok().flatten().unwrap_or(false)
    }

    /// Turns the chat model's naming on unless the person already chose either way: what a program that serves real people
    /// calls once at its start.
    ///
    /// # Errors
    /// The setting cannot be read or written.
    pub fn chat_titles_by_default(&self) -> seshat_core_types::Result<()> {
        if self.settings.get::<bool>(CHAT_FALLBACK)?.is_none() {
            self.settings.set(CHAT_FALLBACK, &true)?;
        }
        Ok(())
    }

    /// Turns the chat model's naming on or off.
    ///
    /// # Errors
    /// The setting cannot be written.
    pub fn set_titles_chat_fallback(&self, enabled: bool) -> seshat_core_types::Result<()> {
        self.settings.set(CHAT_FALLBACK, &enabled)
    }

    /// The model chosen to name sessions.
    #[must_use]
    pub fn titles_model(&self) -> TitleModel {
        let id = self.settings.get::<String>(MODEL).ok().flatten();
        TITLE_MODELS
            .iter()
            .find(|m| Some(m.id) == id.as_deref())
            .copied()
            .unwrap_or(TITLE_MODELS[0])
    }

    /// Turns the naming on or off, and/or picks the model.
    ///
    /// # Errors
    /// The model is not one of the three, or the settings cannot be written.
    pub async fn set_titles(&self, enabled: Option<bool>, model: Option<&str>) -> seshat_core_types::Result<()> {
        if let Some(id) = model {
            if !TITLE_MODELS.iter().any(|m| m.id == id) {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    format!("`{id}` is not a title model"),
                ));
            }
            self.settings.set(MODEL, &id.to_owned())?;
            // The server runs one model: the next title starts it on the new one.
            self.titles.process.lock().await.take();
        }
        if let Some(enabled) = enabled {
            self.settings.set(ENABLED, &enabled)?;
            if !enabled {
                self.titles.process.lock().await.take();
            }
        }
        Ok(())
    }

    fn title_file(&self, model: &TitleModel) -> Option<PathBuf> {
        self.llama_models()
            .into_iter()
            .find(|m| m.name == model.file)
            .map(|m| m.path)
    }

    /// The page's state: the three models, what is downloaded, whether the engine is there.
    pub async fn titles_status(&self) -> TitlesStatus {
        let downloads = self.downloads();
        let models = TITLE_MODELS
            .iter()
            .map(|model| TitleModelStatus {
                model: *model,
                downloaded: self.title_file(model).is_some(),
                download: downloads
                    .iter()
                    .rev()
                    .find(|d| d.repo == model.repo && d.state != DownloadState::Done)
                    .cloned(),
            })
            .collect();
        TitlesStatus {
            enabled: self.titles_enabled(),
            model: self.titles_model().id.to_owned(),
            models,
            chat_fallback: self.titles_chat_fallback(),
            engine_installed: self.llama_installed(),
            running: self.titles.process.lock().await.is_some(),
            error: self
                .titles
                .last_error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        }
    }

    /// Starts downloading a title model.
    ///
    /// # Errors
    /// The id is unknown, or the download cannot start.
    pub async fn download_title_model(&self, id: &str) -> seshat_core_types::Result<DownloadInfo> {
        let model = TITLE_MODELS
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, format!("`{id}` is not a title model")))?;
        self.start_model_download(model.repo, model.quantisation, false).await
    }

    /// Deletes a downloaded title model (and stops the server when it runs on it).
    ///
    /// # Errors
    /// The id is unknown, or the file cannot be removed.
    pub async fn delete_title_model(&self, id: &str) -> seshat_core_types::Result<bool> {
        let model = TITLE_MODELS
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, format!("`{id}` is not a title model")))?;
        let mut guard = self.titles.process.lock().await;
        if guard.as_ref().is_some_and(|(_, running)| running == model.id) {
            guard.take();
        }
        drop(guard);
        let Some(file) = self.title_file(model) else {
            return Ok(false);
        };
        std::fs::remove_file(&file)
            .map_err(|e| crate::util::storage("the model could not be deleted".to_owned(), e))?;
        Ok(true)
    }

    /// Names the session a moment after its first words made a title: with the small local model when it is there, else (unless
    /// turned off) with the chat's own model, once and briefly. Only if nobody renamed the session since.
    pub(crate) async fn refine_title(
        &self,
        session: &seshat_agent_loop::session::SessionId,
        text: &str,
        current: String,
        events: &tokio::sync::mpsc::UnboundedSender<crate::turn::TurnEvent>,
        chat: (&Arc<dyn seshat_model_api::Model>, Option<&Selection>),
    ) {
        if !self.titles_enabled() {
            return;
        }
        let job = self.title_job();
        if job.is_none() && !(self.titles_chat_fallback() && self.chat_titles_allowed(chat.1)) {
            return;
        }
        let (titles, provider) = (
            Arc::clone(&self.titles),
            chat.1.map(|selection| selection.provider.clone()).unwrap_or_default(),
        );
        let (sessions, events, session, text) =
            (self.sessions.clone(), events.clone(), session.clone(), text.to_owned());
        // Without a local model the title comes from a model of the chat's provider, the lightest one: it runs beside the turn and
        // costs next to nothing. The chat's own model is the answer when the provider has no small one.
        let chat_model = match job {
            Some(_) => Arc::clone(chat.0),
            None => self
                .small_chat_model(chat.1)
                .await
                .unwrap_or_else(|| Arc::clone(chat.0)),
        };
        tokio::spawn(async move {
            let better = match job {
                Some(job) => job.run(&text).await.ok(),
                None => match crate::turn::titles::chat_title(&chat_model, &text).await {
                    crate::turn::titles::ChatTitle::Title(title) => Some(title),
                    crate::turn::titles::ChatTitle::Nothing => None,
                    crate::turn::titles::ChatTitle::Limited => {
                        // This provider cannot take a second call beside the turn: no more titles from it.
                        titles
                            .slow_providers
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .insert(provider);
                        None
                    }
                },
            };
            if let Some(better) = better
                && let Ok(Some(meta)) = sessions.meta(&session).await
                && meta.title.as_deref() == Some(current.as_str())
                && sessions.rename(&session, &better).await.is_ok()
            {
                let _ = events.send(crate::turn::TurnEvent::Titled { title: better });
            }
        });
    }

    /// The lightest model of the provider the chat uses, for a hosted provider whose catalogue settles one: `None` for a local
    /// provider (a second model would have to load), when the chat's model already is the small one, or when it cannot be built.
    async fn small_chat_model(&self, chat: Option<&Selection>) -> Option<Arc<dyn seshat_model_api::Model>> {
        let chat = chat?;
        if matches!(chat.provider.as_str(), "llamacpp" | "ollama") {
            return None;
        }
        let catalog = self.catalog.as_deref()?;
        let small = catalog.small_model(&chat.provider, &seshat_model_catalog::ModelPolicy::runtime())?;
        if small.id == chat.model {
            return None;
        }
        let selection = Selection::new(chat.provider.clone(), small.id.clone());
        self.model(&selection, self.egress(), Some(catalog)).await.ok()
    }

    /// Whether the chat's own model may be asked for a title beside the turn: not on a provider known to allow little parallelism, nor one
    /// that already answered a title with a rate limit.
    fn chat_titles_allowed(&self, chat: Option<&Selection>) -> bool {
        let Some(selection) = chat else {
            return true;
        };
        !crate::turn::titles::limits_parallelism(&selection.provider, &selection.model)
            && !self
                .titles
                .slow_providers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(&selection.provider)
    }

    /// A title job for `text`, when naming is on and the chosen model and the engine are there.
    pub(crate) fn title_job(&self) -> Option<TitleJob> {
        if !self.titles_enabled() || !self.llama_installed() {
            return None;
        }
        let model = self.titles_model();
        let file = self.title_file(&model)?;
        Some(TitleJob {
            state: Arc::clone(&self.titles),
            binary: self.llama_server_path(),
            model,
            file,
            egress: self.egress(),
            log: self.data_dir.join("logs").join("titles-server.log"),
        })
    }

    /// Names a text now, to try the model (an error says why it did not work).
    ///
    /// # Errors
    /// There is no model or engine, the server does not start, or it answers nothing usable.
    pub async fn try_title(&self, text: &str) -> seshat_core_types::Result<String> {
        let job = self.title_job().ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidInput,
                "download a title model and install llama.cpp first",
            )
        })?;
        job.run(text).await
    }
}

impl TitleJob {
    /// The title of `text`; the reason is kept for the page when it cannot be made.
    pub(crate) async fn run(&self, text: &str) -> seshat_core_types::Result<String> {
        let outcome = self.make(text).await;
        self.state
            .set_error(outcome.as_ref().err().map(|e| e.message().to_owned()));
        outcome
    }

    async fn make(&self, text: &str) -> seshat_core_types::Result<String> {
        self.ensure_server().await?;
        let client = EgressClient::new(Arc::clone(&self.egress), Duration::from_secs(2))?;
        let body = json!({
            "messages": [{"role": "user", "content": ask(self.model.style, text)}],
            "max_tokens": 16,
            "temperature": 0.2,
            "stream": false,
            "stop": ["
        "],
        });
        let response = client
            .post(&format!("http://127.0.0.1:{PORT}/v1/chat/completions"))
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .body(body.to_string())
            .timeout(Duration::from_mins(1))
            .send()
            .await
            .map_err(|e| unavailable(&format!("the title model did not answer: {e}")))?;
        let text = response
            .text()
            .await
            .map_err(|e| unavailable(&format!("the title model did not answer: {e}")))?;
        let value: Value = serde_json::from_str(&text).map_err(|_| unavailable("the title model answered nonsense"))?;
        let raw = value["choices"][0]["message"]["content"].as_str().unwrap_or_default();
        clean_title(raw).ok_or_else(|| unavailable("the title model gave no title"))
    }

    /// Starts the server on the model when it does not run on it, and waits until it answers.
    async fn ensure_server(&self) -> seshat_core_types::Result<()> {
        {
            let mut guard = self.state.process.lock().await;
            let running = guard
                .as_mut()
                .is_some_and(|(p, id)| id == self.model.id && p.child.try_wait().ok().flatten().is_none());
            if !running {
                guard.take();
                *guard = Some((self.spawn()?, self.model.id.to_owned()));
            }
        }
        let client = EgressClient::new(Arc::clone(&self.egress), Duration::from_secs(2))?;
        let started = std::time::Instant::now();
        loop {
            let up = client
                .get(&format!("http://127.0.0.1:{PORT}/health"))
                .timeout(Duration::from_secs(2))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success());
            if up {
                return Ok(());
            }
            let dead = {
                let mut guard = self.state.process.lock().await;
                guard
                    .as_mut()
                    .is_none_or(|(p, _)| p.child.try_wait().ok().flatten().is_some())
            };
            if dead {
                self.state.process.lock().await.take();
                return Err(unavailable("the title server stopped: see logs/titles-server.log"));
            }
            if started.elapsed() > LOAD_WAIT {
                return Err(unavailable("the title model took too long to load"));
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    fn spawn(&self) -> seshat_core_types::Result<LlamaProcess> {
        if let Some(folder) = self.log.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|e| crate::util::storage("the log folder could not be created".to_owned(), e))?;
        }
        let log = std::fs::File::create(&self.log)
            .map_err(|e| crate::util::storage("the log could not be created".to_owned(), e))?;
        let log_err = log
            .try_clone()
            .map_err(|e| crate::util::storage("the log could not be created".to_owned(), e))?;
        let mut command = tokio::process::Command::new(&self.binary);
        // Processor only (`-ngl 0`): the card stays free for the chat. A small context is enough for a first message.
        command
            .args(["-m"])
            .arg(&self.file)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &PORT.to_string(),
                "-c",
                "2048",
                "-ngl",
                "0",
                "--jinja",
            ])
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log_err);
        let child = ServerProcess::spawn(command)
            .map_err(|e| unavailable(&format!("`{}` could not be started: {e}", self.binary)))?;
        Ok(LlamaProcess::new(child, self.file.clone(), PORT))
    }
}

fn unavailable(message: &str) -> Error {
    Error::new(ErrorKind::Unavailable, message.to_owned())
}

/// The first message as the model wants it (cut: a title needs the start, and a long message only slows it).
fn ask(style: Style, text: &str) -> String {
    let message: String = text.chars().take(1000).collect();
    match style {
        Style::Message => message,
        Style::Labelled => format!("Generate a short chat title.\nMessage: {message}\nTitle:"),
    }
}

/// What the model said, as a title: the first line, with no `<think>` block, quotes, label or closing punctuation, and
/// at most five words. `None` when nothing is left.
pub(crate) fn clean_title(raw: &str) -> Option<String> {
    let mut text = raw.to_owned();
    while let (Some(start), Some(end)) = (text.find("<think>"), text.find("</think>")) {
        if end < start {
            break;
        }
        text.replace_range(start..end + "</think>".len(), "");
    }
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line
        .strip_prefix("Title:")
        .or_else(|| line.strip_prefix("title:"))
        .unwrap_or(line)
        .trim();
    let line = line.trim_matches(|c: char| matches!(c, '"' | '\'' | '*' | '`' | '#' | '«' | '»' | '“' | '”' | ' '));
    let line = line.trim_end_matches(|c: char| ['.', '!', ',', ';', ':'].contains(&c));
    let words: Vec<&str> = line.split_whitespace().take(MAX_WORDS).collect();
    if words.is_empty() {
        return None;
    }
    let mut title = words.join(" ");
    if title.chars().count() > 60 {
        title = title.chars().take(59).collect::<String>().trim_end().to_owned() + "…";
    }
    let mut chars = title.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use super::clean_title;

    #[test]
    fn a_title_is_cleaned_of_what_small_models_add() {
        assert_eq!(
            clean_title("\"Planning a trip to Rome.\"\n").as_deref(),
            Some("Planning a trip to Rome")
        );
        assert_eq!(
            clean_title("<think>\nhmm\n</think>\n\nTitle: **Rust lifetimes**").as_deref(),
            Some("Rust lifetimes")
        );
        assert_eq!(clean_title("un voyage à Rome").as_deref(), Some("Un voyage à Rome"));
        assert_eq!(clean_title("  \n ").as_deref(), None);
        let long = clean_title("one two three four five six seven eight nine ten").unwrap();
        assert_eq!(long, "One two three four five");
    }
}
