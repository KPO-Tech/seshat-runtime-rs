//! `seshat-rs chat`: a conversation, one run per line typed, kept in a session store between runs.

use std::io::BufRead;
use std::sync::{Arc, Mutex};

use seshat_agent_loop::session::{SessionId, SessionStore};
use seshat_core_human::Human;
use seshat_core_types::Message;
use seshat_model_api::{CancellationToken, Model};

use seshat_agent_memory::Extractor;

use crate::prepare::Memory;
use crate::{Exit, Input, LineHuman, Options, Prepared, Sink, build_agent, lock, show};

/// What Ctrl-C stops: the answer in progress. Each turn takes a fresh token, so a Ctrl-C at the prompt stops
/// nothing, and the chat goes on after one.
#[derive(Clone, Debug, Default)]
pub struct Interrupt(Arc<Mutex<CancellationToken>>);

impl Interrupt {
    /// A new interrupt.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stops the answer in progress, if any.
    pub fn fire(&self) {
        lock(&self.0).cancel();
    }

    /// The token of the next turn.
    pub(crate) fn fresh(&self) -> CancellationToken {
        let token = CancellationToken::new();
        *lock(&self.0) = token.clone();
        token
    }
}

/// The session to work in: `options.resume` (an id, or `last`), or a new one.
async fn session(options: &Options, store: &dyn SessionStore) -> seshat_core_types::Result<SessionId> {
    match options.resume.as_deref() {
        Some("last") => store.list().await?.pop().map(|summary| summary.id).ok_or_else(|| {
            seshat_core_types::Error::new(
                seshat_core_types::ErrorKind::InvalidInput,
                "there is no conversation to resume",
            )
        }),
        Some(id) => {
            let id = SessionId::new(id);
            match store.load(&id).await? {
                Some(_) => Ok(id),
                None => Err(seshat_core_types::Error::new(
                    seshat_core_types::ErrorKind::InvalidInput,
                    format!("there is no conversation `{id}`"),
                )),
            }
        }
        None => Ok(store.create(crate::session_metadata(options)).await?.id),
    }
}

/// Runs a conversation: a line after `> `, its answer, again, until `/exit` or the end of `input`. With `ask`, the
/// changes are asked on the same input; without, they are denied (unless `--auto`).
#[allow(clippy::too_many_arguments)] // The process's pieces, each injected so tests can drive the loop.
pub async fn chat(
    options: &Options,
    model: Arc<dyn Model>,
    prepared: Prepared,
    input: Box<dyn BufRead + Send>,
    ask: bool,
    store: Arc<dyn SessionStore>,
    out: Sink,
    err: Sink,
    interrupt: Interrupt,
) -> Exit {
    let input: Input = Arc::new(Mutex::new(input));
    let human = ask.then(|| Arc::new(LineHuman::new(Arc::clone(&input), Arc::clone(&err))) as Arc<dyn Human>);
    let memory = prepared.memory.clone();
    // Built at the first line, so memory can recall what that line asks about.
    let mut waiting = Some((prepared, human));
    let mut agent = None;
    let id = match session(options, store.as_ref()).await {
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
        if let Some((mut prepared, human)) = waiting.take() {
            prepared.recall(&line, &err).await;
            match build_agent(options, Arc::clone(&model), prepared, None, human, true) {
                Ok(built) => agent = Some(built),
                Err(error) => {
                    let _ = writeln!(lock(&err), "seshat-rs: {}", error.message());
                    return Exit::Failed;
                }
            }
        }
        let Some(agent) = agent.as_ref() else { break };
        let stream = agent.stream_in(Arc::clone(&store), id.clone(), Message::user(line), interrupt.fresh());
        if show(stream, &out, &err).await == Exit::Failed {
            let _ = writeln!(lock(&err), "(the conversation goes on)");
        }
    }
    let _ = writeln!(lock(&err));
    if let Some(memory) = memory
        && agent.is_some()
    {
        remember(&memory, model, store.as_ref(), &id, &err).await;
    }
    Exit::Finished
}

/// Reads the finished conversation and keeps what is worth remembering; says on `err` what was kept.
async fn remember(memory: &Memory, model: Arc<dyn Model>, store: &dyn SessionStore, id: &SessionId, err: &Sink) {
    let messages = match store.load(id).await {
        Ok(Some(session)) => session.messages,
        Ok(None) => return,
        Err(error) => {
            let _ = writeln!(lock(err), "[memory: {}]", error.message());
            return;
        }
    };
    let extractor = Extractor::new(model);
    match extractor
        .extract(
            memory.store.as_ref(),
            &memory.scope(),
            &messages,
            Some(id.as_str()),
            CancellationToken::new(),
        )
        .await
    {
        Ok(kept) if kept.is_empty() => {}
        Ok(kept) => {
            let contents: Vec<&str> = kept.iter().map(|memory| memory.content.as_str()).collect();
            let _ = writeln!(lock(err), "[memory: kept {}]", contents.join("; "));
        }
        Err(error) => {
            let _ = writeln!(lock(err), "[memory: {}]", error.message());
        }
    }
}
