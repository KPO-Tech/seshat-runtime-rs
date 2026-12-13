//! Diagnostics from language servers (feature `lsp`, 14.10g3a): after `write_file` or `edit_file`, the errors the
//! project's language server finds in the file (rust-analyzer, gopls, Pyright, TypeScript...), and a `diagnostics`
//! tool. Written from the Language Server Protocol's specification.
//!
//! A server is started on the first file of its kind, in the project's root, through an [`ExecutorStart`]: a sandbox
//! session of its own each when the host runs one, since a live server holds its session. It lives across calls
//! and turns, and stops when the last clone of [`LanguageServers`] goes.

mod rpc;
mod server;

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use self::server::Server;
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
use seshat_tools_files::fs::AfterWrite;
use seshat_tools_files::paths::resolve;
use seshat_tools_process::jobs::ExecutorStart;

/// How long the first check on a server just started waits for its diagnostics (it loads the project first).
const FIRST_WAIT: Duration = Duration::from_secs(30);
/// How long a later check waits.
const WAIT: Duration = Duration::from_secs(10);
/// The most diagnostics an answer lists; the rest are counted.
const LISTED: usize = 20;

/// The tool these servers offer, for an app to defer behind `tool_search` as it does git's.
pub const LSP_TOOLS: &[&str] = &["diagnostics"];

/// A language server the host knows how to start.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ServerSpec {
    /// Its name, as the model is told (`rust-analyzer`).
    pub name: String,
    /// The `languageId` of its documents (`rust`, `typescript`...).
    pub language_id: String,
    /// A `languageId` for one extension (lower case, without the dot) over `language_id`: TypeScript's server reads
    /// the kind of script from it (`typescriptreact` for `tsx`, `javascript` for `js`...).
    pub languages: Vec<(String, String)>,
    /// The file extensions it takes, without the dot, in lower case.
    pub extensions: Vec<String>,
    /// Files whose folder is a project's root (`Cargo.toml`): the nearest one above a file, else the working
    /// directory.
    pub markers: Vec<String>,
    /// Its command, argv already resolved (on Windows an npm shim runs as `cmd /d /c <shim> ...`).
    pub command: Vec<String>,
    /// Its `initializationOptions`.
    pub initialization: Option<Value>,
    /// Variables set for it, over those it inherits (a toolchain to use, a folder that exists).
    pub env: Vec<(String, String)>,
}

impl ServerSpec {
    /// A server: its name, the `languageId` of its documents, its extensions, its root markers, its command.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        language_id: impl Into<String>,
        extensions: &[&str],
        markers: &[&str],
        command: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            language_id: language_id.into(),
            extensions: extensions.iter().map(|ext| ext.to_ascii_lowercase()).collect(),
            markers: markers.iter().map(|marker| (*marker).to_owned()).collect(),
            command,
            languages: Vec::new(),
            initialization: None,
            env: Vec::new(),
        }
    }

    /// Sets `name` to `value` for it.
    #[must_use]
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    /// Gives the files of `extension` the `languageId` `id`, over the spec's own.
    #[must_use]
    pub fn language(mut self, extension: &str, id: impl Into<String>) -> Self {
        self.languages.push((extension.to_ascii_lowercase(), id.into()));
        self
    }

    /// The `languageId` of `path`.
    pub(crate) fn language_of(&self, path: &Path) -> &str {
        let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or_default();
        self.languages
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(extension))
            .map_or(self.language_id.as_str(), |(_, id)| id.as_str())
    }

    /// Its `initializationOptions`.
    #[must_use]
    pub fn initialization(mut self, options: Value) -> Self {
        self.initialization = Some(options);
        self
    }

    fn takes(&self, path: &Path) -> bool {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| self.extensions.iter().any(|known| known.eq_ignore_ascii_case(ext)))
    }
}

/// One diagnostic of a file, lines and columns from 1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Diagnostic {
    /// Its line.
    pub line: u64,
    /// Its column.
    pub column: u64,
    /// `error`, `warning`, `information` or `hint`.
    pub severity: &'static str,
    /// Its code, when the server gives one (`E0308`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// What found it, when the server says (`rustc`, `Pyright`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// What it says.
    pub message: String,
}

impl Diagnostic {
    fn read(value: &Value) -> Self {
        let start = &value["range"]["start"];
        Self {
            line: start["line"].as_u64().unwrap_or(0) + 1,
            column: start["character"].as_u64().unwrap_or(0) + 1,
            severity: match value["severity"].as_u64() {
                Some(2) => "warning",
                Some(3) => "information",
                Some(4) => "hint",
                _ => "error",
            },
            code: match &value["code"] {
                Value::String(code) => Some(code.clone()),
                Value::Number(code) => Some(code.to_string()),
                _ => None,
            },
            source: value["source"].as_str().map(str::to_owned),
            message: value["message"].as_str().unwrap_or_default().trim().to_owned(),
        }
    }
}

/// A file's diagnostics, as one server gave them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Checked {
    /// The server.
    pub server: String,
    /// Its diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Whether they settled; `false` when the wait ran out (a server still loading) or the server stopped.
    pub complete: bool,
}

impl Checked {
    /// What the model is told: the errors (at most 20, then a count), how many warnings, or that the file is clean.
    #[must_use]
    pub fn summary(&self, shown: &str) -> String {
        let errors: Vec<&Diagnostic> = self.diagnostics.iter().filter(|d| d.severity == "error").collect();
        let warnings = self.diagnostics.iter().filter(|d| d.severity == "warning").count();
        let mut text = if errors.is_empty() {
            format!("{}: no error in `{shown}`", self.server)
        } else {
            format!(
                "{}: {} error{} in `{shown}`",
                self.server,
                errors.len(),
                if errors.len() == 1 { "" } else { "s" }
            )
        };
        if warnings > 0 {
            let _ = write!(text, ", {warnings} warning{}", if warnings == 1 { "" } else { "s" });
        }
        text.push('.');
        for diagnostic in errors.iter().take(LISTED) {
            let code = diagnostic
                .code
                .as_deref()
                .map(|code| format!(" [{code}]"))
                .unwrap_or_default();
            let _ = write!(
                text,
                "\n- {}:{}{code} {}",
                diagnostic.line, diagnostic.column, diagnostic.message
            );
        }
        if errors.len() > LISTED {
            let _ = write!(text, "\n- and {} more", errors.len() - LISTED);
        }
        if !self.complete {
            text.push_str(
                "\n(The server had not settled: these may be incomplete; call diagnostics again in a moment.)",
            );
        }
        text
    }
}

/// A server for one spec and root: running, or why it could not start.
enum Entry {
    Running(Arc<Server>),
    Failed(String),
}

struct Inner {
    specs: Vec<ServerSpec>,
    start: ExecutorStart,
    servers: tokio::sync::Mutex<HashMap<(String, PathBuf), Entry>>,
    /// The servers whose failure the model was already told about after an edit.
    told: Mutex<HashSet<String>>,
    stop: CancellationToken,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// The language servers of a host: started when needed, kept across calls. Cloning shares them.
#[derive(Clone)]
pub struct LanguageServers {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for LanguageServers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanguageServers")
            .field(
                "specs",
                &self.inner.specs.iter().map(|spec| &spec.name).collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

/// The nearest folder above `path` (up to `working_dir`) holding one of `markers`; else `working_dir`.
fn root_of(working_dir: &Path, path: &Path, markers: &[String]) -> PathBuf {
    let mut folder = path.parent();
    while let Some(current) = folder {
        if !current.starts_with(working_dir) {
            break;
        }
        if markers.iter().any(|marker| current.join(marker).exists()) {
            return current.to_path_buf();
        }
        if current == working_dir {
            break;
        }
        folder = current.parent();
    }
    working_dir.to_path_buf()
}

impl LanguageServers {
    /// Servers of `specs`, each started through `start` when its first file comes.
    #[must_use]
    pub fn new(specs: Vec<ServerSpec>, start: ExecutorStart) -> Self {
        Self {
            inner: Arc::new(Inner {
                specs,
                start,
                servers: tokio::sync::Mutex::new(HashMap::new()),
                told: Mutex::new(HashSet::new()),
                stop: CancellationToken::new(),
            }),
        }
    }

    /// The server for `path`, started if it is not running. `None` when no spec takes the file; the bool says it was
    /// just started.
    async fn server_for(&self, working_dir: &Path, path: &Path) -> Option<Result<(Arc<Server>, bool), String>> {
        let spec = self.inner.specs.iter().find(|spec| spec.takes(path))?;
        let root = root_of(working_dir, path, &spec.markers);
        let key = (spec.name.clone(), root.clone());
        let mut servers = self.inner.servers.lock().await;
        match servers.get(&key) {
            Some(Entry::Running(server)) if server.is_alive() => return Some(Ok((Arc::clone(server), false))),
            Some(Entry::Failed(why)) => return Some(Err(why.clone())),
            _ => {}
        }
        let started = match (self.inner.start)().await {
            Ok(executor) => Server::start(spec, &root, executor, self.inner.stop.child_token()).await,
            Err(error) => Err(format!("{} could not start: {}", spec.name, error.message())),
        };
        Some(match started {
            Ok(server) => {
                servers.insert(key, Entry::Running(Arc::clone(&server)));
                Ok((server, true))
            }
            Err(why) => {
                servers.insert(key, Entry::Failed(why.clone()));
                Err(why)
            }
        })
    }

    /// The diagnostics of `path` (absolute, under `working_dir`) once it holds `text`: `None` when no server takes the
    /// file.
    ///
    /// # Errors
    ///
    /// The server could not start (it is not installed, or it failed), with why.
    pub async fn check(&self, working_dir: &Path, path: &Path, text: &str) -> Option<Result<Checked, String>> {
        let (server, fresh) = match self.server_for(working_dir, path).await? {
            Ok(found) => found,
            Err(why) => return Some(Err(why)),
        };
        let (diagnostics, complete) = server.check(path, text, if fresh { FIRST_WAIT } else { WAIT }).await;
        Some(Ok(Checked {
            server: server.name.clone(),
            diagnostics: diagnostics.iter().map(Diagnostic::read).collect(),
            complete,
        }))
    }

    /// The hook `write_file` and `edit_file` call: the written file's errors, or nothing for a file no server takes.
    #[must_use]
    pub fn after_write(&self) -> Arc<dyn AfterWrite> {
        Arc::new(self.clone())
    }

    /// The `diagnostics` tool.
    #[must_use]
    pub fn tool(&self) -> Diagnostics {
        Diagnostics(self.clone())
    }

    /// Every diagnostic the running servers have reported, by file.
    async fn all(&self) -> Vec<(String, PathBuf, Vec<Diagnostic>)> {
        let servers = self.inner.servers.lock().await;
        let mut all = Vec::new();
        for entry in servers.values() {
            if let Entry::Running(server) = entry {
                for (path, diagnostics) in server.all() {
                    all.push((
                        server.name.clone(),
                        path,
                        diagnostics.iter().map(Diagnostic::read).collect(),
                    ));
                }
            }
        }
        all.sort_by(|a, b| a.1.cmp(&b.1));
        all
    }
}

/// `path` as the model sees it: relative to `working_dir`, with `/`.
fn shown(working_dir: &Path, path: &Path) -> String {
    // A canonical folder on Windows is verbatim (`\\?\C:\...`), a path read back from a URI is not.
    let plain = |path: &Path| {
        let text = path.to_string_lossy();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
    };
    let (working_dir, path) = (plain(working_dir), plain(path));
    path.strip_prefix(&working_dir)
        .unwrap_or(&path)
        .to_string_lossy()
        .replace('\\', "/")
}

impl AfterWrite for LanguageServers {
    fn written<'a>(
        &'a self,
        working_dir: &'a Path,
        path: &'a Path,
        text: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<String>> + Send + 'a>> {
        Box::pin(async move {
            match self.check(working_dir, path, text).await? {
                Ok(checked) => Some(checked.summary(&shown(working_dir, path))),
                // A server that cannot start is said once, not after every edit.
                Err(why) => {
                    let first = self
                        .inner
                        .told
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(why.clone());
                    first.then(|| format!("No diagnostics for this file: {why}"))
                }
            }
        })
    }
}

/// Arguments of `diagnostics`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticsArgs {
    /// A file of the working directory. Without it, every file the language servers have reported on.
    #[serde(default)]
    pub path: Option<String>,
}

/// The `diagnostics` tool: a file's errors and warnings from its language server.
#[derive(Clone, Debug)]
pub struct Diagnostics(LanguageServers);

impl TypedTool for Diagnostics {
    type Args = DiagnosticsArgs;

    fn name(&self) -> &'static str {
        LSP_TOOLS[0]
    }

    fn read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Errors and warnings of a source file from the project's language server (rust-analyzer, gopls, Pyright, \
         TypeScript...), without building: give `path`. Without it, every file the servers have reported on. \
         write_file and edit_file already add the edited file's errors to their answer."
    }

    async fn run(&self, args: DiagnosticsArgs, ctx: &ToolContext) -> ToolOutput {
        let Some(path) = args.path.filter(|path| !path.trim().is_empty()) else {
            let all = self.0.all().await;
            if all.is_empty() {
                return ToolOutput::text("No language server has reported on a file yet: give `path`.");
            }
            let root = std::fs::canonicalize(ctx.working_dir()).unwrap_or_else(|_| ctx.working_dir().to_path_buf());
            let text = all
                .into_iter()
                .map(|(server, path, diagnostics)| {
                    Checked {
                        server,
                        diagnostics,
                        complete: true,
                    }
                    .summary(&shown(&root, &path))
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            return ToolOutput::text(text);
        };
        let target = match resolve(ctx.working_dir(), &path) {
            Ok(target) => target,
            Err(message) => return ToolOutput::error(message),
        };
        let file = target.path.clone();
        let read = tokio::task::spawn_blocking(move || std::fs::read_to_string(file)).await;
        let text = match read {
            Ok(Ok(text)) => text,
            Ok(Err(error)) => return ToolOutput::error(format!("`{}` could not be read: {error}", target.shown())),
            Err(_) => return ToolOutput::error("the file could not be read"),
        };
        match self.0.check(&target.root, &target.path, &text).await {
            None => ToolOutput::text(format!("No language server takes `{}`.", target.shown())),
            Some(Ok(checked)) => ToolOutput::text(checked.summary(&target.shown())),
            Some(Err(why)) => ToolOutput::error(why),
        }
    }
}
