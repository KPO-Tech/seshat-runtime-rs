//! The command line on the host (step 14.7f): a run or a chat is a turn of `seshat-host`.
//!
//! The command line keeps its flags, its variables and its configuration file; here they become the host's settings
//! (MCP servers, skills folders, search providers, memory, sandbox) and a [`TurnRequest`] (the permission rules, the
//! turn limit, the context budget). The host keeps the conversation, builds the tools and the system prompt, and
//! streams the events this module prints as the command line always did.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use seshat_agent_loop::session::{MemoryStore as MemorySessions, SessionId, SessionStore};
use seshat_agent_memory::Memories;
use seshat_core_human::{Answer, ApprovalAsk, Decision};
use seshat_core_types::ErrorKind;
use seshat_host::{
    Host, McpServerConfig, McpTransport, MemorySettings, NewSession, SandboxSettings, SearchKind, SearchProviderConfig,
    Secrets, Selection, TurnEvent, TurnHandle, TurnRequest,
};
use seshat_model_api::{CancellationToken, Model};

use crate::config::{SandboxLevel, SandboxProfile};
use crate::{Answers, Exit, Input, Interrupt, LineHuman, Options, Sink, egress, lock, policy, shown};

/// Secrets kept for the life of the process only.
#[derive(Default)]
struct MemorySecrets(Mutex<std::collections::HashMap<String, String>>);

impl Secrets for MemorySecrets {
    fn get(&self, name: &str) -> seshat_core_types::Result<Option<String>> {
        Ok(lock(&self.0).get(name).cloned())
    }

    fn set(&self, name: &str, value: &str) -> seshat_core_types::Result<()> {
        lock(&self.0).insert(name.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, name: &str) -> seshat_core_types::Result<bool> {
        Ok(lock(&self.0).remove(name).is_some())
    }
}

/// The host a run or a chat works on: the command line's own folder, `store` for its conversations, the configuration
/// applied to the host's settings, the MCP servers started.
async fn open(
    options: &Options,
    data_dir: PathBuf,
    store: Arc<dyn SessionStore>,
    memory: Option<Arc<dyn Memories>>,
    err: &Sink,
    cancel: &CancellationToken,
) -> Result<Host, String> {
    let mut host = Host::open_with(data_dir, store)
        .map_err(|error| error.message().to_owned())?
        .with_egress(egress(options))
        .with_detected_browser()
        .with_detected_pnpm()
        // The keys come from the environment and the file for this run: they are never written to disk.
        .with_secrets(Arc::new(MemorySecrets::default()));
    if let Some(memory) = memory {
        host = host.with_memory_store(memory);
    }
    apply(&host, options).map_err(|error| error.message().to_owned())?;
    host.sandbox_apply()
        .await
        .map_err(|error| format!("the sandbox: {}", error.message()))?;
    for status in host
        .mcp_reload(cancel)
        .await
        .map_err(|error| error.message().to_owned())?
    {
        if let Some(problem) = status.error {
            let _ = writeln!(lock(err), "[mcp `{}` left out: {problem}]", status.id);
        }
    }
    Ok(host)
}

/// The host a terminal client works on: the command line's options applied to the host's settings, `store` for its
/// conversations, and its memory tools when `memory` is given.
///
/// # Errors
///
/// The host cannot be opened, or its settings cannot be applied (an MCP server, the sandbox).
pub async fn open_host(
    options: &Options,
    store: Arc<dyn SessionStore>,
    memory: Option<Arc<dyn Memories>>,
) -> Result<Host, String> {
    let data_dir = options
        .sessions_file
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let err: Sink = Arc::new(Mutex::new(std::io::stderr()));
    open(options, data_dir, store, memory, &err, &CancellationToken::new()).await
}

/// Makes the host's settings say what the options and the configuration file say, so a run does what its file asks.
fn apply(host: &Host, options: &Options) -> seshat_core_types::Result<()> {
    let config = &options.config;

    let wanted: Vec<String> = config.mcp.iter().map(|s| clean_id(&s.name)).collect();
    for existing in host.mcp().list()? {
        if !wanted.contains(&existing.id) {
            host.mcp().remove(&existing.id)?;
        }
    }
    for server in &config.mcp {
        let id = clean_id(&server.name);
        let transport = match (&server.url, &server.command) {
            (Some(url), _) => McpTransport::Http { url: url.clone() },
            (None, command) => McpTransport::Stdio {
                command: command.clone().unwrap_or_default(),
                args: server.args.clone(),
            },
        };
        let mut record = McpServerConfig::new(id.clone(), transport);
        record.timeout_secs = server.timeout_secs;
        host.mcp().upsert(record)?;
        let values = if server.url.is_some() {
            &server.headers
        } else {
            &server.env
        };
        host.mcp().set_values(&id, values)?;
    }

    let folders = config.skills.as_ref().map(|s| s.folders.clone()).unwrap_or_default();
    host.skills().set_folders(&folders)?;

    let kinds: Vec<SearchKind> = options.search.iter().map(|s| search_kind(s.kind)).collect();
    for status in host.web_search().list()? {
        if !kinds.contains(&status.config.kind) {
            host.web_search().remove(status.config.kind)?;
        }
    }
    for setting in &options.search {
        let kind = search_kind(setting.kind);
        let mut record = SearchProviderConfig::new(kind);
        if kind == SearchKind::Searxng {
            record.base_url = Some(setting.value.clone());
        }
        host.web_search().upsert(record)?;
        if kind != SearchKind::Searxng {
            host.web_search().set_key(kind, &setting.value)?;
        }
    }
    host.web_search().reorder(&kinds)?;

    let memory = match config.memory.as_ref().filter(|m| m.enabled) {
        Some(m) => MemorySettings {
            max_chars: m
                .max_chars
                .filter(|c| *c > 0)
                .unwrap_or(MemorySettings::default().max_chars),
            ..MemorySettings::on()
        },
        None => MemorySettings::default(),
    };
    host.set_memory_settings(&memory)?;

    let mut sandbox = SandboxSettings::default();
    if let Some(wanted) = &config.sandbox {
        sandbox.enabled = true;
        sandbox.program = Some(wanted.program.clone());
        sandbox.require_full = wanted.require == SandboxLevel::Full;
        sandbox.allow_network = wanted.allow_network;
        sandbox.deny_read.clone_from(&wanted.deny_read);
        if wanted.profile == SandboxProfile::Project {
            sandbox.capability_sid = Some(wanted.capability_sid.clone().unwrap_or_default());
        }
    }
    host.set_sandbox_settings(&sandbox)
}

fn search_kind(kind: crate::config::SearchKind) -> SearchKind {
    match kind {
        crate::config::SearchKind::Brave => SearchKind::Brave,
        crate::config::SearchKind::Searxng => SearchKind::Searxng,
        _ => SearchKind::Tavily,
    }
}

fn clean_id(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "server".to_owned()
    } else {
        cleaned
    }
}

/// The project the options' directory is, registered once (the folder a conversation works in).
///
/// # Errors
///
/// The project cannot be registered.
pub fn project_of(host: &Host, options: &Options) -> seshat_core_types::Result<String> {
    let name = options.dir.file_name().and_then(|n| n.to_str()).unwrap_or("project");
    Ok(host.projects().add(name, &options.dir)?.id)
}

fn selection(options: &Options) -> Selection {
    Selection::new(format!("{:?}", options.provider).to_lowercase(), options.model.clone())
}

/// One turn: `text` in `session` (a new one when `None`), printed as it streams. Returns how it ended and the session.
#[allow(clippy::too_many_arguments)]
async fn turn(
    host: &Host,
    options: &Options,
    model: Arc<dyn Model>,
    text: String,
    session: Option<SessionId>,
    human: Option<&LineHuman>,
    out: &Sink,
    err: &Sink,
    cancel: &CancellationToken,
) -> (Exit, Option<SessionId>) {
    let mut request = TurnRequest::new(text)
        .with_model(model)
        .with_selection(selection(options))
        .with_policy(policy(options))
        .with_max_turns(options.max_turns)
        .with_context_budget(options.context);
    match session {
        Some(id) => request = request.in_session(id),
        None => match project_of(host, options) {
            Ok(project) => request = request.in_project(project),
            Err(error) => {
                let _ = writeln!(lock(err), "seshat-rs: {}", error.message());
                return (Exit::Failed, None);
            }
        },
    }
    match host.start_turn(request).await {
        Ok(handle) => {
            let id = handle.session.clone();
            (show(host, handle, human, out, err, cancel).await, Some(id))
        }
        Err(error) => {
            let _ = writeln!(lock(err), "seshat-rs: {}", error.message());
            (Exit::Failed, None)
        }
    }
}

/// Prints a turn as it streams: the answer on `out`, the tools, denials and a closing line on `err`. A request for the
/// person goes to `human`, or is refused when no one is there.
async fn show(
    host: &Host,
    mut handle: TurnHandle,
    human: Option<&LineHuman>,
    out: &Sink,
    err: &Sink,
    cancel: &CancellationToken,
) -> Exit {
    let started = Instant::now();
    let mut exit = Exit::Failed;
    let mut interrupted = false;
    loop {
        let event = tokio::select! {
            () = cancel.cancelled(), if !interrupted => {
                interrupted = true;
                host.interrupt(&handle.session);
                continue;
            }
            event = handle.events.recv() => event,
        };
        let Some(event) = event else { break };
        match event {
            TurnEvent::Text { text } => {
                let mut out = lock(out);
                let _ = out.write_all(text.as_bytes());
                let _ = out.flush();
            }
            TurnEvent::ToolCall { name, input, .. } => {
                let _ = writeln!(lock(err), "\n-> {name} {}", shown(&input.to_string()));
            }
            TurnEvent::ToolResult { text, is_error, .. } => {
                let first = text.lines().next().unwrap_or("");
                let more = if text.lines().nth(1).is_some() { " [...]" } else { "" };
                let failed = if is_error { "error: " } else { "" };
                let _ = writeln!(lock(err), "<- {failed}{}{more}", shown(first));
            }
            TurnEvent::Denied { name, reason, .. } => {
                let _ = writeln!(lock(err), "<- {name} denied: {reason}");
            }
            TurnEvent::ApprovalRequested {
                request_id,
                tool_use_id,
                tool,
                input,
                reason,
                each,
            } => {
                let answer = match human {
                    Some(human) => {
                        let ask = ApprovalAsk::new(tool_use_id, tool, input, reason);
                        let ask = if each { ask.asked_each() } else { ask };
                        tokio::select! {
                            answer = human.approve(&ask) => answer,
                            () = cancel.cancelled() => {
                                interrupted = true;
                                host.interrupt(&handle.session);
                                Answer::Cancelled
                            }
                        }
                    }
                    None => Answer::Decision(Decision::deny(format!("{reason}; no one is there to approve it"))),
                };
                host.answer(&request_id, answer);
            }
            TurnEvent::QuestionAsked { request_id, questions } => {
                let answer = match human {
                    Some(human) => human.questions(&questions).await,
                    None => Answer::Cancelled,
                };
                host.answer(&request_id, answer);
            }
            TurnEvent::Finished {
                stop,
                turns,
                usage,
                error,
                ..
            } => {
                let _ = writeln!(lock(out));
                let _ = writeln!(
                    lock(err),
                    "[{stop:?} after {turns} model calls, {} tokens in, {} out, {:.1} s{}]",
                    usage.total_input_tokens(),
                    usage.output_tokens,
                    started.elapsed().as_secs_f64(),
                    error.map(|error| format!(": {error}")).unwrap_or_default()
                );
                exit = Exit::of(stop);
            }
            TurnEvent::Failed { message } => {
                let _ = writeln!(lock(err), "\nseshat-rs: {message}");
                exit = Exit::Failed;
            }
            _ => {}
        }
    }
    exit
}

/// Runs `options` with `model` on the host (one turn, nothing kept): the answer on `out`, the rest on `err`.
pub async fn run_hosted(
    options: &Options,
    model: Arc<dyn Model>,
    answers: Answers,
    out: Sink,
    err: Sink,
    cancel: CancellationToken,
) -> Exit {
    // A run keeps nothing: its host works in a folder of its own that is removed at the end.
    let scratch = std::env::temp_dir().join(format!("seshat-rs-run-{}-{}", std::process::id(), seshat_nanos()));
    let store: Arc<dyn SessionStore> = Arc::new(MemorySessions::new());
    let host = match open(options, scratch.clone(), store, None, &err, &cancel).await {
        Ok(host) => host,
        Err(problem) => {
            let _ = std::fs::remove_dir_all(&scratch);
            let _ = writeln!(lock(&err), "seshat-rs: {problem}");
            return Exit::Failed;
        }
    };
    let human = match answers {
        Answers::Ask(input) => Some(LineHuman::new(Arc::new(Mutex::new(input)), Arc::clone(&err))),
        Answers::Nobody => None,
    };
    let (exit, _) = turn(
        &host,
        options,
        model,
        options.prompt.clone(),
        None,
        human.as_ref(),
        &out,
        &err,
        &cancel,
    )
    .await;
    close(&host).await;
    drop(host);
    let _ = std::fs::remove_dir_all(&scratch);
    exit
}

/// Closes what the host started, before the program goes: its browsers, whose temporary profile is then removed, and
/// its MCP servers. A browser writes its cookies down as it closes: closed, not killed with the program.
async fn close(host: &Host) {
    tokio::join!(host.close_browsers(), host.close_mcp_servers());
}

/// A number that differs from one run to the next, for a folder name.
fn seshat_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// The session a chat works in: `options.resume` (an id, or `last`: the one used most recently), or a new one.
async fn session_of(host: &Host, options: &Options) -> seshat_core_types::Result<SessionId> {
    match options.resume.as_deref() {
        Some("last") => host
            .sessions()
            .list(None)
            .await?
            .into_iter()
            .next()
            .map(|info| info.id)
            .ok_or_else(|| {
                seshat_core_types::Error::new(ErrorKind::InvalidInput, "there is no conversation to resume")
            }),
        Some(id) => {
            let id = SessionId::new(id);
            match host.sessions().meta(&id).await? {
                Some(_) => Ok(id),
                None => Err(seshat_core_types::Error::new(
                    ErrorKind::InvalidInput,
                    format!("there is no conversation `{id}`"),
                )),
            }
        }
        None => {
            let new = NewSession {
                project: Some(project_of(host, options)?),
                ..NewSession::default()
            };
            Ok(host.sessions().create(new).await?.id)
        }
    }
}

/// Runs a conversation on the host: a line after `> `, its answer, again, until `/exit` or the end of `input`. With
/// `ask`, changes are asked on the same input; without, they are refused (unless the rules or `--auto` allow them).
#[allow(clippy::too_many_arguments)] // The process's pieces, each injected so tests can drive the loop.
pub async fn chat_hosted(
    options: &Options,
    model: Arc<dyn Model>,
    input: Box<dyn BufRead + Send>,
    ask: bool,
    store: Arc<dyn SessionStore>,
    memory: Option<Arc<dyn Memories>>,
    out: Sink,
    err: Sink,
    interrupt: Interrupt,
) -> Exit {
    let input: Input = Arc::new(Mutex::new(input));
    // A chat keeps its conversations (and the host's own files, rewritten from the configuration at each start) beside
    // its sessions file.
    let data_dir = options
        .sessions_file
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let host = match open(options, data_dir, store, memory, &err, &CancellationToken::new()).await {
        Ok(host) => host,
        Err(problem) => {
            let _ = writeln!(lock(&err), "seshat-rs: {problem}");
            return Exit::Failed;
        }
    };
    let human = ask.then(|| LineHuman::new(Arc::clone(&input), Arc::clone(&err)));
    let id = match session_of(&host, options).await {
        Ok(id) => id,
        Err(error) => {
            let _ = writeln!(lock(&err), "seshat-rs: {}", error.message());
            return Exit::Failed;
        }
    };
    let _ = writeln!(
        lock(&err),
        "Conversation {id} (resume it with `seshat-rs chat --resume {id}`). /exit or end of input leaves; Ctrl-C stops an answer."
    );
    let mut asked = false;
    loop {
        let _ = write!(lock(&err), "> ");
        let _ = lock(&err).flush();
        let reader = Arc::clone(&input);
        // The read blocks: on its own thread, so the runtime keeps serving.
        let line = tokio::task::spawn_blocking(move || {
            let mut line = String::new();
            match lock(&reader).read_line(&mut line) {
                Ok(0) | Err(_) => None,
                Ok(_) => Some(line.trim().to_owned()),
            }
        })
        .await
        .ok()
        .flatten();
        let Some(line) = line else { break };
        if line == "/exit" {
            break;
        }
        if line.is_empty() {
            continue;
        }
        asked = true;
        let (exit, _) = turn(
            &host,
            options,
            Arc::clone(&model),
            line,
            Some(id.clone()),
            human.as_ref(),
            &out,
            &err,
            &interrupt.fresh(),
        )
        .await;
        if exit == Exit::Failed {
            let _ = writeln!(lock(&err), "(the conversation goes on)");
        }
    }
    let _ = writeln!(lock(&err));
    if asked && host.memory_settings().is_ok_and(|m| m.enabled) {
        match host.remember(&id, model).await {
            Ok(kept) if kept.is_empty() => {}
            Ok(kept) => {
                let _ = writeln!(lock(&err), "[memory: kept {}]", kept.join("; "));
            }
            Err(error) => {
                let _ = writeln!(lock(&err), "[memory: {}]", error.message());
            }
        }
    }
    close(&host).await;
    Exit::Finished
}
