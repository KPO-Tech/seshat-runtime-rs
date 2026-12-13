//! The `DevTools` connection: commands and their answers by id, events by the page (session) they belong to.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::sync::{Notify, broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

/// The longest a `DevTools` command may wait for its answer. The calls that bound themselves more tightly do so on top.
const CALL_LIMIT: std::time::Duration = std::time::Duration::from_mins(1);

/// The commands a page with a dialog open still takes: the answer to the dialog, and the acknowledgement of a screencast frame.
const ANSWERS_A_DIALOG: [&str; 2] = ["Page.handleJavaScriptDialog", "Page.screencastFrameAck"];

/// The most events of one page waiting to be handled; past that the page is given up.
const EVENTS: usize = 1024;

/// The largest message read from the browser's pipe (a screenshot is a few megabytes): past it the browser is given
/// up, as a connection that cannot be read.
const MESSAGE: u64 = 64 * 1024 * 1024;

/// A `DevTools` connection: commands and their answers by id, events by the session (page) they belong to. Cheap to
/// clone.
#[derive(Clone)]
pub(crate) struct Cdp {
    shared: Arc<Shared>,
}

/// A JavaScript dialog (`alert`, `confirm`, `prompt`, or the one a page asks before it is left) that a page has open. Until it is
/// answered the page is stuck: every command to it waits, a click that opened it included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dialog {
    /// `alert`, `confirm`, `prompt` or `beforeunload`.
    pub(crate) kind: String,
    /// What it says.
    pub(crate) message: String,
    /// The text a `prompt` starts with.
    pub(crate) default: String,
}

impl Dialog {
    /// What a command that cannot run because of it says, for the model.
    pub(crate) fn blocks(&self) -> String {
        format!(
            "a {} dialog is open on the page and says: \"{}\". Answer it with browser_dialog (accept or dismiss) before anything else: \
             the page does nothing until then",
            self.kind, self.message
        )
    }
}

type Answer = oneshot::Sender<Result<Value, String>>;
type Events = mpsc::Sender<(String, Value)>;

struct Shared {
    out: mpsc::Sender<String>,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, Answer>>,
    sessions: Mutex<HashMap<String, Events>>,
    /// The dialog each page has open, if any, and what wakes the calls waiting on one.
    dialogs: Mutex<HashMap<String, Dialog>>,
    dialog_changed: Notify,
    /// The browser's own events (no page's), such as downloads; a listener that falls behind loses the oldest.
    browser: broadcast::Sender<(String, Value)>,
    /// The connection is to the app's own browser (14.10d2), whose tabs the person sees and whose size is theirs.
    app: std::sync::atomic::AtomicBool,
}

impl Shared {
    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Answer>> {
        self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Events>> {
        self.sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn dialogs(&self) -> std::sync::MutexGuard<'_, HashMap<String, Dialog>> {
        self.dialogs.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Shared {
    /// What a connection shares, and the commands waiting to be written to the browser.
    fn new() -> (Arc<Self>, mpsc::Receiver<String>) {
        let (out, queue) = mpsc::channel::<String>(256);
        let shared = Arc::new(Self {
            out,
            next: AtomicU64::new(1),
            pending: Mutex::default(),
            sessions: Mutex::default(),
            dialogs: Mutex::default(),
            dialog_changed: Notify::new(),
            browser: broadcast::channel(256).0,
            app: std::sync::atomic::AtomicBool::new(false),
        });
        (shared, queue)
    }

    /// The browser is gone: every waiting call ends, every page's events end.
    fn gone(&self) {
        self.pending().clear();
        self.sessions().clear();
        self.dialogs().clear();
        self.dialog_changed.notify_waiters();
    }
}

impl Cdp {
    /// Over the two pipes of `--remote-debugging-pipe`, `answers` from the browser and `commands` to it: each message
    /// ends with a zero byte. Nothing listens on a port, so no other program reaches the browser (23.8h).
    pub(crate) fn over_pipes(
        answers: impl AsyncRead + Send + Unpin + 'static,
        commands: impl AsyncWrite + Send + Unpin + 'static,
    ) -> Self {
        let (shared, mut queue) = Shared::new();
        // Ends the writer once nothing more can be read: its queue closes, and the connection says it is closed.
        let (ended, mut reading_ended) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let mut commands = commands;
            loop {
                let mut text = tokio::select! {
                    next = queue.recv() => match next {
                        Some(text) => text,
                        None => break,
                    },
                    _ = &mut reading_ended => break,
                };
                text.push('\0');
                if commands.write_all(text.as_bytes()).await.is_err() || commands.flush().await.is_err() {
                    break;
                }
            }
        });
        let reader = Arc::downgrade(&shared);
        tokio::spawn(async move {
            let mut answers = BufReader::new(answers);
            let mut message = Vec::new();
            loop {
                message.clear();
                let read = (&mut answers).take(MESSAGE).read_until(0, &mut message).await;
                // The end of the pipe, a message cut off by it, or one past the limit.
                if !matches!(read, Ok(1..)) || message.pop() != Some(0) {
                    break;
                }
                let Ok(value) = serde_json::from_slice::<Value>(&message) else {
                    continue;
                };
                let Some(shared) = reader.upgrade() else { return };
                dispatch(&shared, &value);
            }
            drop(ended);
            if let Some(shared) = reader.upgrade() {
                shared.gone();
            }
        });
        Self { shared }
    }

    /// Over the `DevTools` port of a browser that listens on one.
    pub(crate) async fn connect(address: &str) -> Result<Self, String> {
        let (socket, _) = tokio_tungstenite::connect_async(address)
            .await
            .map_err(|error| format!("the browser's DevTools port could not be reached: {error}"))?;
        let (mut sink, mut stream) = socket.split();
        let (shared, mut queue) = Shared::new();
        tokio::spawn(async move {
            while let Some(text) = queue.recv().await {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        let reader = Arc::downgrade(&shared);
        tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                let Message::Text(text) = message else { continue };
                let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                    continue;
                };
                let Some(shared) = reader.upgrade() else { return };
                dispatch(&shared, &value);
            }
            if let Some(shared) = reader.upgrade() {
                shared.gone();
            }
        });
        Ok(Self { shared })
    }

    /// Says this connection is to the app's browser (14.10d2).
    pub(crate) fn mark_app(&self) {
        self.shared.app.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether it is: its pages are not given a size of the engine's choosing.
    pub(crate) fn is_app(&self) -> bool {
        self.shared.app.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The browser's own events, from now on.
    pub(crate) fn browser_events(&self) -> broadcast::Receiver<(String, Value)> {
        self.shared.browser.subscribe()
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.shared.out.is_closed()
    }

    /// Sends a command, to the browser or to one page's `session`, and waits for its answer.
    pub(crate) async fn call(&self, method: &str, params: Value, session: Option<&str>) -> Result<Value, String> {
        // A page with a dialog open answers nothing but the answer to the dialog: a command would wait for the whole limit.
        let guarded = session.filter(|_| !ANSWERS_A_DIALOG.contains(&method));
        if let Some(dialog) = guarded.and_then(|session| self.dialog(session)) {
            return Err(dialog.blocks());
        }
        let id = self.shared.next.fetch_add(1, Ordering::Relaxed);
        let mut command = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            command["sessionId"] = json!(session);
        }
        let (answer, answered) = oneshot::channel();
        self.shared.pending().insert(id, answer);
        if self.shared.out.send(command.to_string()).await.is_err() {
            self.shared.pending().remove(&id);
            return Err("the browser is gone".to_owned());
        }
        // A command the browser never answers (a click that opens a window it then waits on, a page that is stuck) must not
        // hold its caller for ever: after the limit it is an error the caller can report, and its place is freed.
        // A command that opens a dialog (a click on a button that asks) is not answered either, until the dialog is: the call ends
        // when the dialog opens, saying so.
        let opened = async {
            loop {
                let changed = self.shared.dialog_changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if let Some(dialog) = guarded.and_then(|session| self.dialog(session)) {
                    return dialog;
                }
                changed.await;
            }
        };
        let answer = tokio::select! {
            waited = tokio::time::timeout(CALL_LIMIT, answered) => {
                let Ok(answer) = waited else {
                    self.shared.pending().remove(&id);
                    return Err(format!(
                        "the browser did not answer `{method}` within {} seconds",
                        CALL_LIMIT.as_secs()
                    ));
                };
                answer
            }
            dialog = opened => {
                self.shared.pending().remove(&id);
                return Err(dialog.blocks());
            }
        };
        answer
            .map_err(|_| "the browser is gone".to_owned())?
            .map_err(|problem| format!("the browser refused `{method}`: {problem}"))
    }

    /// The dialog the page of `session` has open, if it has one.
    pub(crate) fn dialog(&self, session: &str) -> Option<Dialog> {
        self.shared.dialogs().get(session).cloned()
    }

    /// The events of one page, until the [`Subscription`] is dropped.
    pub(crate) fn subscribe(&self, session: &str) -> Subscription {
        let (sender, events) = mpsc::channel(EVENTS);
        self.shared.sessions().insert(session.to_owned(), sender);
        Subscription {
            shared: Arc::clone(&self.shared),
            session: session.to_owned(),
            events,
        }
    }
}

fn dispatch(shared: &Shared, value: &Value) {
    if let Some(id) = value["id"].as_u64() {
        let answer = shared.pending().remove(&id);
        if let Some(answer) = answer {
            let result = match value.get("error") {
                Some(error) => Err(error["message"].as_str().unwrap_or("an error").to_owned()),
                None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = answer.send(result);
        }
        return;
    }
    let Some(method) = value["method"].as_str() else { return };
    if let Some(session) = value["sessionId"].as_str() {
        match method {
            "Page.javascriptDialogOpening" => {
                let params = &value["params"];
                shared.dialogs().insert(
                    session.to_owned(),
                    Dialog {
                        kind: params["type"].as_str().unwrap_or("alert").to_owned(),
                        message: params["message"].as_str().unwrap_or("").to_owned(),
                        default: params["defaultPrompt"].as_str().unwrap_or("").to_owned(),
                    },
                );
                shared.dialog_changed.notify_waiters();
            }
            "Page.javascriptDialogClosed" => {
                shared.dialogs().remove(session);
                shared.dialog_changed.notify_waiters();
            }
            _ => {}
        }
    }
    let Some(session) = value["sessionId"].as_str() else {
        let _ = shared
            .browser
            .send((method.to_owned(), value.get("params").cloned().unwrap_or(Value::Null)));
        return;
    };
    let mut sessions = shared.sessions();
    if let Some(events) = sessions.get(session) {
        let event = (method.to_owned(), value.get("params").cloned().unwrap_or(Value::Null));
        if events.try_send(event).is_err() {
            // Too many events waiting: the page is given up rather than the connection stalled.
            sessions.remove(session);
        }
    }
}

/// One page's events.
pub(crate) struct Subscription {
    shared: Arc<Shared>,
    session: String,
    events: mpsc::Receiver<(String, Value)>,
}

impl Subscription {
    pub(crate) async fn recv(&mut self) -> Option<(String, Value)> {
        self.events.recv().await
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.shared.sessions().remove(&self.session);
        self.shared.dialogs().remove(&self.session);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream, duplex};

    use super::Cdp;

    /// The next message the browser's end reads: what comes before a zero byte.
    async fn command(browser: &mut DuplexStream) -> serde_json::Value {
        let mut read = Vec::new();
        loop {
            let byte = browser.read_u8().await.unwrap();
            if byte == 0 {
                return serde_json::from_slice(&read).unwrap();
            }
            read.push(byte);
        }
    }

    #[tokio::test]
    async fn over_pipes_messages_end_with_a_zero_byte_and_may_come_in_pieces() {
        let (answers, mut said) = duplex(64);
        let (mut heard, commands) = duplex(64);
        let cdp = Cdp::over_pipes(answers, commands);
        let mut events = cdp.browser_events();
        let browser = tokio::spawn(async move {
            let first = command(&mut heard).await;
            assert_eq!(first["method"], "Browser.getVersion");
            // An event and the answer in one write, longer than the pipe holds, then cut anywhere.
            let long = "x".repeat(1000);
            let whole = format!(
                "{}\0{}\0",
                json!({"method": "Browser.downloadProgress", "params": {"guid": long}}),
                json!({"id": first["id"], "result": {"product": "Fake/1"}})
            );
            for piece in whole.as_bytes().chunks(7) {
                said.write_all(piece).await.unwrap();
            }
            // The second command is never answered: the browser goes.
            let _ = command(&mut heard).await;
        });
        let version = cdp.call("Browser.getVersion", json!({}), None).await.unwrap();
        assert_eq!(version["product"], "Fake/1");
        assert_eq!(events.recv().await.unwrap().0, "Browser.downloadProgress");
        assert!(!cdp.is_closed());
        let lost = cdp.call("Page.enable", json!({}), None).await.unwrap_err();
        assert!(lost.contains("gone"), "{lost}");
        browser.await.unwrap();
        for _ in 0..100 {
            if cdp.is_closed() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(cdp.is_closed(), "a browser that went is not kept");
    }
}
