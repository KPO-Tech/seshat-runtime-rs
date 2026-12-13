//! One running language server: started through an executor as a command with an input channel, spoken to in
//! JSON-RPC, its diagnostics kept as they are published.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::ServerSpec;
use super::rpc::{Reader, file_uri, frame, uri_key};
use seshat_tools_process::process::{
    DEFAULT_INHERITED_ENV, Executor, InputChannel, InputSender, OutputSink, ProcessCommand, Stream,
};

/// How long a server may live: a session's length, then it is started again when needed.
const LIFETIME: Duration = Duration::from_hours(12);
/// How long `initialize` may take.
const INITIALIZE: Duration = Duration::from_mins(1);
/// How long after a refused request for diagnostics it is asked again.
const PULL_AGAIN: Duration = Duration::from_millis(200);
/// How long a server whose `initialize` failed is given to report why it ended.
const ENDED_REASON: Duration = Duration::from_secs(2);
/// What a language server's toolchain reads besides a command's usual variables: where Go, Cargo, rustup, Node and
/// Python keep their caches and their packages (on Windows Go's cache is under `LOCALAPPDATA`: without it gopls loads
/// no package). In a sandbox, the sidecar points the cache folders at its own.
const TOOLCHAIN_ENV: &[&str] = &[
    "LOCALAPPDATA",
    "TEMP",
    "TMP",
    "APPDATA",
    "PROGRAMDATA",
    "XDG_CACHE_HOME",
    "GOPATH",
    "GOROOT",
    "GOCACHE",
    "GOMODCACHE",
    "GOFLAGS",
    "GOPROXY",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "RUSTUP_TOOLCHAIN",
    "NODE_PATH",
    "VIRTUAL_ENV",
    "PYTHONPATH",
];

/// How long after the last `publishDiagnostics` of a file its diagnostics are taken as settled.
const QUIET: Duration = Duration::from_millis(500);

/// What was last published for one file.
#[derive(Debug, Default)]
struct Published {
    /// How many times it was published: a change is a new count.
    count: u64,
    uri: String,
    diagnostics: Vec<Value>,
}

/// A running server.
pub(crate) struct Server {
    pub(crate) name: String,
    /// The spec it was started from, for the `languageId` of each file.
    spec: ServerSpec,
    input: InputSender,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    next_id: AtomicU64,
    published: Mutex<HashMap<String, Published>>,
    /// Versions of the documents opened, by key.
    opened: Mutex<HashMap<String, i64>>,
    changed: Notify,
    alive: AtomicBool,
    stop: CancellationToken,
    /// Whether the server asked for `didSave` (14.10g4), and with the text: rust-analyzer publishes nothing for a
    /// change, only for an opening and a save.
    save: std::sync::OnceLock<Save>,
    /// The work it reports (14.10g7): what is in flight, and how many ended.
    work: Mutex<Work>,
    /// Whether it is asked for diagnostics (`diagnosticProvider`, 14.10g8) rather than waited for: TypeScript 7
    /// publishes none.
    pull: std::sync::OnceLock<bool>,
}

/// The work-done progress a server reports: rust-analyzer announces each load and each `cargo check`, and publishes
/// in bursts while they run.
#[derive(Debug, Default)]
struct Work {
    /// The tokens begun and not yet ended.
    open: std::collections::HashSet<String>,
    /// How many works ended.
    ended: u64,
}

/// What the server asked about saves, in its `textDocumentSync`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Save {
    No,
    Yes,
    WithText,
}

impl Save {
    /// From the `capabilities` of the answer to `initialize`: `textDocumentSync` as an object whose `save` is `true` or
    /// an object (`includeText`); a number (the kind of sync alone) asks for no save.
    fn of(capabilities: &Value) -> Self {
        match &capabilities["textDocumentSync"]["save"] {
            Value::Object(options) if options.get("includeText") == Some(&Value::Bool(true)) => Self::WithText,
            Value::Bool(true) | Value::Object(_) => Self::Yes,
            _ => Self::No,
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Server {
    /// Starts `spec`'s command in `root` through `executor`, and initializes it. `stop` ends it.
    pub(crate) async fn start(
        spec: &ServerSpec,
        root: &Path,
        executor: Arc<dyn Executor>,
        stop: CancellationToken,
    ) -> Result<Arc<Self>, String> {
        let Some((program, args)) = spec.command.split_first() else {
            return Err(format!("{} has no command", spec.name));
        };
        let root = &super::rpc::plain(root);
        let (input, channel) = InputChannel::new(64);
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let mut command = ProcessCommand::new(program, root)
            .args(args)
            .inherit_env(DEFAULT_INHERITED_ENV.iter().chain(TOOLCHAIN_ENV).copied())
            .input_channel(channel)
            .on_output(OutputSink::new(move |stream, bytes| {
                if stream == Stream::Stdout {
                    let _ = out_tx.send(bytes.to_vec());
                }
            }))
            .timeout(LIFETIME)
            .output_limit(16 * 1024);
        for (name, value) in &spec.env {
            command = command.env(name, value);
        }
        let server = Arc::new(Self {
            name: spec.name.clone(),
            spec: spec.clone(),
            input,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            published: Mutex::new(HashMap::new()),
            opened: Mutex::new(HashMap::new()),
            changed: Notify::new(),
            alive: AtomicBool::new(true),
            stop: stop.clone(),
            save: std::sync::OnceLock::new(),
            work: Mutex::new(Work::default()),
            pull: std::sync::OnceLock::new(),
        });
        let (ended_tx, mut ended_rx) = oneshot::channel::<String>();
        {
            let weak = Arc::downgrade(&server);
            tokio::spawn(async move {
                let result = executor.execute(&command, &stop).await;
                let why = match &result {
                    Ok(output) => format!("it ended ({:?}): {}", output.outcome, output.stderr.trim()),
                    Err(error) => format!("it could not run: {}", error.message()),
                };
                if let Some(server) = weak.upgrade() {
                    server.ended();
                }
                let _ = ended_tx.send(why);
            });
        }
        {
            let weak = Arc::downgrade(&server);
            tokio::spawn(async move {
                let mut reader = Reader::default();
                while let Some(bytes) = out_rx.recv().await {
                    let Some(server) = weak.upgrade() else { return };
                    for message in reader.push(&bytes) {
                        server.handle(message).await;
                    }
                }
            });
        }
        let params = json!({
            "processId": null,
            "rootUri": file_uri(root),
            "workspaceFolders": [{"uri": file_uri(root), "name": root.file_name().map(|name| name.to_string_lossy()).unwrap_or_default()}],
            "capabilities": {
                "textDocument": {
                    "synchronization": {"dynamicRegistration": false, "didSave": true},
                    "publishDiagnostics": {"relatedInformation": false, "versionSupport": true}
                },
                "workspace": {"configuration": true, "workspaceFolders": true},
                "window": {"workDoneProgress": true}
            },
            "initializationOptions": spec.initialization.clone().unwrap_or(Value::Null),
        });
        tokio::select! {
            answer = server.request("initialize", params, INITIALIZE) => {
                match answer {
                    Ok(result) => {
                        let _ = server.save.set(Save::of(&result["capabilities"]));
                        let provider = &result["capabilities"]["diagnosticProvider"];
                        let _ = server.pull.set(provider.is_object() || provider == &Value::Bool(true));
                    }
                    Err(error) => {
                        // A process that ended at once closes its input before its end is reported: wait a moment
                        // for the reason (its own error, its stderr) rather than saying only that the input closed.
                        let why = tokio::time::timeout(ENDED_REASON, &mut ended_rx).await.ok().and_then(Result::ok);
                        return Err(format!("{} did not start: {}", spec.name, why.unwrap_or(error)));
                    }
                }
            }
            why = &mut ended_rx => {
                return Err(format!("{} did not start: {}", spec.name, why.unwrap_or_default()));
            }
        }
        server.notify("initialized", json!({})).await;
        Ok(server)
    }

    /// The process ended: nothing more will come.
    fn ended(&self) {
        self.alive.store(false, Ordering::SeqCst);
        lock(&self.pending).clear();
        self.changed.notify_waiters();
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    async fn send(&self, message: &Value) -> bool {
        self.input.send(frame(message)).await.is_ok()
    }

    async fn notify(&self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await;
    }

    async fn request(&self, method: &str, params: Value, within: Duration) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (answer_tx, answer_rx) = oneshot::channel();
        lock(&self.pending).insert(id, answer_tx);
        if !self
            .send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await
        {
            return Err("its input is closed".to_owned());
        }
        let answer = tokio::time::timeout(within, answer_rx)
            .await
            .map_err(|_| format!("no answer to `{method}` within {} s", within.as_secs()))?
            .map_err(|_| "it stopped".to_owned())?;
        match answer.get("error") {
            Some(error) => Err(error["message"].as_str().unwrap_or("an error").to_owned()),
            None => Ok(answer["result"].clone()),
        }
    }

    /// A message from the server: an answer to one of ours, a request (answered at once, so it never waits on us),
    /// or a notification (only diagnostics are kept).
    async fn handle(&self, message: Value) {
        let method = message["method"].as_str();
        match (method, message.get("id")) {
            (None, Some(id)) => {
                if let Some(answer) = id.as_u64().and_then(|id| lock(&self.pending).remove(&id)) {
                    let _ = answer.send(message);
                }
            }
            (Some(method), Some(id)) => {
                let result = if method == "workspace/configuration" {
                    let items = message["params"]["items"].as_array().map_or(0, Vec::len);
                    Value::Array(vec![Value::Null; items])
                } else {
                    Value::Null
                };
                self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result})).await;
            }
            (Some("textDocument/publishDiagnostics"), None) => {
                let params = &message["params"];
                let uri = params["uri"].as_str().unwrap_or_default().to_owned();
                let diagnostics = params["diagnostics"].as_array().cloned().unwrap_or_default();
                {
                    let mut published = lock(&self.published);
                    let entry = published.entry(uri_key(&uri)).or_default();
                    entry.count += 1;
                    entry.uri = uri;
                    entry.diagnostics = diagnostics;
                }
                self.changed.notify_waiters();
            }
            (Some("$/progress"), None) => {
                let params = &message["params"];
                let token = params["token"].to_string();
                {
                    let mut work = lock(&self.work);
                    match params["value"]["kind"].as_str() {
                        Some("begin") => {
                            work.open.insert(token);
                        }
                        Some("end") => {
                            work.open.remove(&token);
                            work.ended += 1;
                        }
                        _ => return,
                    }
                }
                self.changed.notify_waiters();
            }
            _ => {}
        }
    }

    /// How many works ended, and whether one is in flight.
    fn work(&self) -> (u64, bool) {
        let work = lock(&self.work);
        (work.ended, !work.open.is_empty())
    }

    fn count(&self, key: &str) -> u64 {
        lock(&self.published).get(key).map_or(0, |entry| entry.count)
    }

    /// Opens `path` with `text` (or sends the change), then waits for its diagnostics until they settle or `within`
    /// passes. The diagnostics, and whether they settled.
    pub(crate) async fn check(&self, path: &Path, text: &str, within: Duration) -> (Vec<Value>, bool) {
        let uri = file_uri(path);
        let key = uri_key(&uri);
        let before = (self.count(&key), self.work().0);
        let version = {
            let mut opened = lock(&self.opened);
            let version = opened.entry(key.clone()).or_insert(0);
            *version += 1;
            *version
        };
        if version == 1 {
            self.notify(
                "textDocument/didOpen",
                json!({"textDocument": {"uri": uri, "languageId": self.spec.language_of(path), "version": 1, "text": text}}),
            )
            .await;
        } else {
            self.notify(
                "textDocument/didChange",
                json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}),
            )
            .await;
        }
        // The file tools wrote the file, and the tool read it from the disk: it is saved.
        match self.save.get().copied().unwrap_or(Save::No) {
            Save::No => {}
            Save::Yes => {
                self.notify("textDocument/didSave", json!({"textDocument": {"uri": uri}}))
                    .await;
            }
            Save::WithText => {
                self.notify(
                    "textDocument/didSave",
                    json!({"textDocument": {"uri": uri}, "text": text}),
                )
                .await;
            }
        }
        if self.pull.get().copied().unwrap_or(false) {
            return self.pull(&key, &uri, within).await;
        }
        // Settled (14.10g7): something came since the change (a publication for the file, or the end of a work, which
        // without a publication means the diagnostics did not change), no work is in flight, and nothing came for a
        // moment. A server that reports no work is settled by the quiet alone.
        let deadline = Instant::now() + within;
        let mut seen = before;
        let mut last: Option<Instant> = None;
        let settled = loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let (ended, busy) = self.work();
            let now = (self.count(&key), ended);
            if now != seen {
                seen = now;
                last = Some(Instant::now());
            }
            if !self.is_alive() {
                break false;
            }
            let until = match last {
                Some(at) if !busy => (at + QUIET).min(deadline),
                _ => deadline,
            };
            if Instant::now() >= until {
                break !busy && last.is_some_and(|at| at + QUIET <= Instant::now());
            }
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep_until(until) => {}
            }
        };
        let diagnostics = lock(&self.published)
            .get(&key)
            .map(|entry| entry.diagnostics.clone())
            .unwrap_or_default();
        (diagnostics, settled)
    }

    /// Asks for the diagnostics of `uri` (14.10g8) until an answer comes or `within` passes; a refusal (a server busy
    /// says `ServerCancelled`) is asked again after a moment. A full report replaces what is held for the file.
    async fn pull(&self, key: &str, uri: &str, within: Duration) -> (Vec<Value>, bool) {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.is_alive() {
                return (self.held(key), false);
            }
            match self
                .request("textDocument/diagnostic", json!({"textDocument": {"uri": uri}}), left)
                .await
            {
                Ok(report) if report["kind"] == "full" => {
                    let items = report["items"].as_array().cloned().unwrap_or_default();
                    let mut published = lock(&self.published);
                    let entry = published.entry(key.to_owned()).or_default();
                    entry.count += 1;
                    uri.clone_into(&mut entry.uri);
                    entry.diagnostics.clone_from(&items);
                    return (items, true);
                }
                // `unchanged`: what is held still holds.
                Ok(_) => return (self.held(key), true),
                Err(_) => tokio::time::sleep(PULL_AGAIN.min(left)).await,
            }
        }
    }

    /// The diagnostics held for a file.
    fn held(&self, key: &str) -> Vec<Value> {
        lock(&self.published)
            .get(key)
            .map(|entry| entry.diagnostics.clone())
            .unwrap_or_default()
    }

    /// Every file it has published diagnostics for, with its path.
    pub(crate) fn all(&self) -> Vec<(PathBuf, Vec<Value>)> {
        lock(&self.published)
            .values()
            .filter_map(|entry| Some((super::rpc::uri_path(&entry.uri)?, entry.diagnostics.clone())))
            .collect()
    }
}
