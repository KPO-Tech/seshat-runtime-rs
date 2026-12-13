//! The loop: the terminal, the keys, and the bridge to the host.
//!
//! The host stays on the runtime's threads; this thread owns the terminal and never awaits. A turn is a task that reads
//! its events and sends them here through a channel, so a redraw only happens when something arrived or a key was pressed.

use std::io::IsTerminal as _;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use seshat_core_human::{Answer, Decision};
use seshat_host::{Host, McpTransport, Selection, TurnEvent, TurnRequest};
use seshat_model_api::Model;

use crate::Options;
use crate::report::{Buffer, Taken};
use crate::state::{EngineEvent, Run, Screen, Setup, Status, tokens};
use crate::term::Terminal;

/// Runs the client on the terminal of this thread, until the person leaves.
///
/// # Errors
/// The terminal cannot be taken, drawn on, or read.
pub fn run(handle: tokio::runtime::Handle, options: &Options) -> std::io::Result<()> {
    // The keyboard is the whole client: a pipe on standard input would leave a screen that looks alive and answers
    // nothing, so it is said instead.
    if !std::io::stdin().is_terminal() {
        return Err(std::io::Error::other(
            "standard input is not a terminal, so nothing can be typed: run this in a terminal",
        ));
    }
    let mut terminal = Terminal::start()?;
    let (sender, events) = mpsc::channel();
    let engine = Engine {
        handle,
        host: std::sync::Arc::clone(&options.host),
        model: std::sync::Arc::clone(&options.model_client),
        selection: Selection::new(options.provider.clone(), options.model.clone()),
        policy: options.policy.clone(),
        max_turns: options.max_turns,
        context_budget: options.context_budget,
        session: options.session.clone(),
        sender,
    };
    let label = format!("{}:{}", options.provider, options.model);
    let mut screen = Screen::new(options.folder.clone(), label);
    screen.set_confined(options.confined);
    screen.set_run(Run {
        provider: options.provider.clone(),
        model: options.model.clone(),
        approvals: match options.policy.mode() {
            seshat_agent_loop::permissions::Mode::Auto => "auto".to_owned(),
            seshat_agent_loop::permissions::Mode::ReadOnly => "read only".to_owned(),
            _ => "ask before a write".to_owned(),
        },
        session: options.session.to_string(),
        max_turns: options.max_turns,
        budget: options.context_budget,
    });
    screen.set_setup(setup(options));
    let mut interrupts: u8 = 0;
    let mut reports = Buffer::default();
    let mut dirty = true;
    loop {
        // A report arrives in one burst: characters that stopped arriving are typing after all.
        if let Some(text) = reports.stale(Instant::now()) {
            screen.type_text(&text);
            dirty = true;
        }
        if dirty {
            terminal.draw(&screen)?;
            dirty = false;
        }
        if event::poll(Duration::from_millis(16))? {
            match event::read()? {
                // A held key repeats, and a terminal that reports releases sends them too: only the release is
                // skipped, so a press is never lost.
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    // While the settings panel is open the composer takes nothing: a report in flight is dropped with
                    // the rest of what would have been typed.
                    let typing = !screen.panel_open();
                    if let Some(character) = plain(&key).filter(|_| typing) {
                        match reports.push(character, Instant::now()) {
                            Taken::Waiting | Taken::Ignored => {}
                            Taken::Typed(text) => screen.type_text(&text),
                            Taken::Newline => screen.newline(),
                        }
                    } else {
                        // Any other key ends a burst: what it held was not a report.
                        if let Some(text) = reports.take().filter(|_| typing) {
                            screen.type_text(&text);
                        }
                        if keys(&key, &engine, &mut screen, &mut interrupts) {
                            break;
                        }
                    }
                    dirty = true;
                }
                Event::Paste(text) => {
                    if let Some(typed) = reports.take() {
                        screen.type_text(&typed);
                    }
                    if screen.panel_open() {
                        screen.panel_type(&text);
                    } else {
                        screen.type_text(&text);
                    }
                    dirty = true;
                }
                Event::Resize(..) => dirty = true,
                _ => {}
            }
        }
        while let Ok(event) = events.try_recv() {
            applied(event, &engine.host, &mut screen);
            dirty = true;
        }
        if screen.wants_quit() {
            break;
        }
    }
    Ok(())
}

/// What this run is, and what the host set up for it, as the panel's pages list it.
fn setup(options: &Options) -> Setup {
    Setup {
        providers: provider_rows(options),
        mcp: mcp_rows(&options.host),
        skills: skill_rows(&options.host),
        web: web_rows(&options.host),
        browser: browser_rows(&options.host),
        environment: environment_rows(&options.host),
    }
}

/// The providers page: the provider and the model this run resolved, where its requests go, where its key comes from,
/// then what the catalogue says of the model. Nothing here is a guess: a thing the client does not know says so.
fn provider_rows(options: &Options) -> Vec<(String, String)> {
    let provider = options.provider.as_str();
    let mut rows = vec![
        ("provider".to_owned(), format!("{provider} · {}", protocol(provider))),
        ("model".to_owned(), model_row(options)),
        ("endpoint".to_owned(), endpoint_row(options)),
        ("key".to_owned(), key_row(options)),
    ];
    rows.extend(catalog_rows(options));
    // The page reads the run, so it says where the run was chosen instead of looking like a picker that does nothing.
    rows.push((String::new(), String::new()));
    rows.push((
        String::new(),
        "the command line chose this provider and this model;".to_owned(),
    ));
    rows.push((
        String::new(),
        "this page only reads it: changing it is not possible yet.".to_owned(),
    ));
    rows
}

/// How this run's provider is called, in the words its protocol has: the page says what will answer, not just a name.
fn protocol(provider: &str) -> &'static str {
    match provider {
        "openai" => "an OpenAI-compatible endpoint",
        "anthropic" => "the Anthropic messages API",
        "chatgpt" => "a ChatGPT account's sign-in",
        "ollama" => "a local Ollama server",
        "scripted" => "answers from a script, no network",
        _ => "a provider this client does not know",
    }
}

/// The model of this run; a provider that answers from a script has none to name.
fn model_row(options: &Options) -> String {
    if !options.model.is_empty() {
        return options.model.clone();
    }
    if options.provider == "scripted" {
        "none: this provider answers from its script".to_owned()
    } else {
        "none: the command line resolved no model".to_owned()
    }
}

/// Where the requests go; a scripted run sends none.
fn endpoint_row(options: &Options) -> String {
    if options.provider == "scripted" {
        "none: no request leaves the machine".to_owned()
    } else {
        options.base_url.clone()
    }
}

/// Where the key comes from: the variable that held it, never the key; and what needs none, said as it needs it.
fn key_row(options: &Options) -> String {
    match options.provider.as_str() {
        "scripted" => "not needed: nothing leaves the machine".to_owned(),
        "ollama" => "not needed: the model runs here".to_owned(),
        "chatgpt" => "not needed: the account's sign-in is used".to_owned(),
        _ => match &options.key {
            Some(name) => format!("from {name}"),
            None => "none found, and this provider needs one".to_owned(),
        },
    }
}

/// What the catalogue says of this run's model: its window, its price, and which catalogue the facts were read from.
fn catalog_rows(options: &Options) -> Vec<(String, String)> {
    let Some(catalog) = options.catalog.as_deref() else {
        return vec![(
            "catalogue".to_owned(),
            "none loaded, so no window and no price are known".to_owned(),
        )];
    };
    // A `ChatGPT` account is called with the catalogue's `openai` models: it lists none of its own.
    let id = if options.provider == "chatgpt" {
        "openai"
    } else {
        options.provider.as_str()
    };
    // A provider that answers from a script has no model to look up, and its model row already says so.
    let known = if options.model.is_empty() {
        None
    } else {
        catalog.model(id, &options.model)
    };
    let mut rows = match known {
        Some(model) => vec![
            ("window".to_owned(), window_row(model)),
            ("price".to_owned(), price_row(&model.cost)),
        ],
        None if !options.model.is_empty() => vec![(
            String::new(),
            format!("the catalogue has no `{}` `{}`", id, options.model),
        )],
        None => Vec::new(),
    };
    rows.push((
        "catalogue".to_owned(),
        format!("{}, {} providers", catalog.source(), catalog.providers().count()),
    ));
    rows
}

/// The model's window, and the answer limit when the catalogue gives a real one.
fn window_row(model: &seshat_model_catalog::Model) -> String {
    if model.context_window == 0 {
        return "the catalogue gives no window".to_owned();
    }
    let out = model
        .output_limit()
        .map(|out| format!(", {} out", tokens(u64::from(out))))
        .unwrap_or_default();
    format!("{} tokens{out}", tokens(u64::from(model.context_window)))
}

/// The model's price, in dollars per million tokens, as far as the catalogue prices it.
fn price_row(cost: &seshat_model_catalog::Cost) -> String {
    match (cost.input > 0.0, cost.output > 0.0) {
        (true, true) => format!("${:.2} in, ${:.2} out per 1M", cost.input, cost.output),
        (true, false) => format!("${:.2} in per 1M", cost.input),
        (false, true) => format!("${:.2} out per 1M", cost.output),
        (false, false) => "the catalogue does not price it".to_owned(),
    }
}

/// The line that says what could not be read, so a page never draws an empty list in place of the truth.
fn unread(what: &str, error: &seshat_core_types::Error) -> Vec<(String, String)> {
    vec![(String::new(), format!("{what} could not be read: {}", error.message()))]
}

/// Each MCP server with what became of it (its tools, why it did not start, or `off`) and how it is reached.
fn mcp_rows(host: &Host) -> Vec<(String, String)> {
    let statuses = host.mcp_status();
    let mut mcp = Vec::new();
    for record in host.mcp().list().unwrap_or_default() {
        let how = match &record.transport {
            McpTransport::Http { url } => url.clone(),
            McpTransport::Stdio { command, .. } => command.clone(),
            _ => String::new(),
        };
        let state = if record.enabled {
            match statuses.iter().find(|status| status.id == record.id) {
                Some(status) if status.ok => format!("{} tools", status.tools),
                Some(status) => format!("failed: {}", status.error.clone().unwrap_or_default()),
                None => "not started".to_owned(),
            }
        } else {
            "off".to_owned()
        };
        let value = if how.is_empty() {
            state
        } else {
            format!("{state} · {how}")
        };
        mcp.push((record.id, value));
    }
    mcp
}

/// Each skill with whether it is on, where it comes from and what it is for.
fn skill_rows(host: &Host) -> Vec<(String, String)> {
    let mut skills = Vec::new();
    if let Ok((found, _problems)) = host.skills().list() {
        for skill in found {
            let state = if skill.enabled { "on" } else { "off" };
            skills.push((
                skill.name,
                format!("{state} · {} · {}", skill.source, skill.description),
            ));
        }
    }
    skills
}

/// Whether web search may run, what a search falls back to, and each provider with whether a turn would use it.
fn web_rows(host: &Host) -> Vec<(String, String)> {
    let search = host.web_search();
    let prefs = match search.prefs() {
        Ok(prefs) => prefs,
        Err(error) => return unread("web search", &error),
    };
    let on_off = |flag: bool| if flag { "on" } else { "off" }.to_owned();
    let mut rows = vec![
        ("search".to_owned(), on_off(prefs.enabled)),
        ("env fallback".to_owned(), on_off(prefs.allow_env_fallback)),
        (
            "per day".to_owned(),
            match prefs.max_queries_per_day {
                0 => "no limit".to_owned(),
                limit => format!("{limit} searches"),
            },
        ),
    ];
    match search.list() {
        Ok(statuses) => {
            for status in statuses {
                // `usable` is what a turn's `web_search` will really use; a provider that is on but lacks its key or
                // address says so rather than looking ready.
                let state = if status.usable {
                    "used"
                } else if status.config.enabled {
                    "on, not ready"
                } else {
                    "off"
                };
                let value = if status.from_env {
                    format!("{state} · from the environment")
                } else {
                    state.to_owned()
                };
                rows.push((status.config.kind.word().to_owned(), value));
            }
        }
        Err(error) => rows.extend(unread("the search providers", &error)),
    }
    rows
}

/// Where the agent's browser runs, what its pages load, where its downloads go, and whether it can run here.
fn browser_rows(host: &Host) -> Vec<(String, String)> {
    let settings = host.browser_settings();
    let prefs = match settings.prefs() {
        Ok(prefs) => prefs,
        Err(error) => return unread("the browser", &error),
    };
    let mut rows = vec![
        ("browser".to_owned(), prefs.choice),
        ("network".to_owned(), prefs.network),
        ("address bar".to_owned(), prefs.search),
        (
            "internal".to_owned(),
            if settings.internal_available() {
                "ready"
            } else {
                "not found"
            }
            .to_owned(),
        ),
    ];
    // Last, since it is the one value whose end is the part that matters.
    rows.push((
        "downloads".to_owned(),
        settings.downloads_folder().display().to_string(),
    ));
    rows
}

/// Whether the shells are confined, how well, what the sandbox keeps unreadable, and what this platform can do.
fn environment_rows(host: &Host) -> Vec<(String, String)> {
    let settings = match host.sandbox_settings() {
        Ok(settings) => settings,
        Err(error) => return unread("the sandbox settings", &error),
    };
    let on_off = |flag: bool| if flag { "on" } else { "off" }.to_owned();
    vec![
        ("sandbox".to_owned(), on_off(settings.enabled)),
        (
            "running".to_owned(),
            if host.sandbox_running() {
                "confined".to_owned()
            } else if settings.enabled {
                "asked for, not started".to_owned()
            } else {
                "not asked for".to_owned()
            },
        ),
        (
            "requires".to_owned(),
            if settings.require_full {
                "full confinement".to_owned()
            } else {
                "whatever it can give".to_owned()
            },
        ),
        (
            "network".to_owned(),
            if settings.allow_network { "allowed" } else { "denied" }.to_owned(),
        ),
        ("unreadable".to_owned(), format!("{} folders", settings.deny_read.len())),
        (
            "program".to_owned(),
            settings
                .program
                .as_ref()
                .map_or_else(|| "not set".to_owned(), |program| program.display().to_string()),
        ),
        (
            "platform".to_owned(),
            if seshat_host::sandbox_supported() {
                "a sandbox here"
            } else {
                "no sandbox here yet"
            }
            .to_owned(),
        ),
    ]
}

/// The character a key types, when no modifier that changes it is held: a report names a key, so it is never one.
fn plain(key: &KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(character) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
            Some(character)
        }
        _ => None,
    }
}

/// What one key does; `true` leaves.
fn keys(key: &KeyEvent, engine: &Engine, screen: &mut Screen, interrupts: &mut u8) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    // An open panel takes every key (and `Ctrl+C`, which still leaves): nothing behind it is sent or cleared by a key
    // meant for the panel. What is typed goes to its search box, the arrows walk its sections, `Enter` opens the one
    // under the cursor, and `Esc` goes back from a section and closes the hub.
    if screen.panel_open() && !(ctrl && matches!(key.code, KeyCode::Char('c'))) {
        match key.code {
            KeyCode::Char('p') if ctrl => screen.close_panel(),
            KeyCode::Esc => screen.panel_back(),
            KeyCode::Enter => screen.panel_enter(),
            KeyCode::Down | KeyCode::Tab => screen.panel_next(),
            KeyCode::Up | KeyCode::BackTab => screen.panel_previous(),
            KeyCode::Backspace => screen.panel_backspace(),
            KeyCode::Char(character) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                screen.panel_type(&character.to_string());
            }
            _ => {}
        }
        return false;
    }
    match key.code {
        // Enter breaks the line when the terminal reports a modifier with it: `Shift+Enter` where the terminal says so,
        // `Alt+Enter` (an escape before the return, which every terminal sends), `Ctrl+Enter` too. A terminal that
        // reports none of them sends a plain Enter, which sends the message.
        KeyCode::Enter
            if key
                .modifiers
                .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CONTROL) =>
        {
            screen.newline();
        }
        KeyCode::Enter => {
            if let Some(text) = screen.submit() {
                engine.send(text);
            }
        }
        KeyCode::Char('j') if ctrl => screen.newline(),
        KeyCode::Char('p') if ctrl => screen.toggle_panel(),
        KeyCode::Char('c') if ctrl => {
            *interrupts = interrupts.saturating_add(1);
            if *interrupts >= 2 {
                return true;
            }
            if screen.status() == Status::Running {
                engine.cancel();
                screen.cancelling();
                screen.tell("stopping · Ctrl+C again leaves");
            } else {
                return true;
            }
        }
        KeyCode::Char('d') if ctrl && screen.input().is_empty() => return true,
        KeyCode::Esc => {
            if screen.status() == Status::Running {
                engine.cancel();
                screen.cancelling();
            } else {
                screen.clear_input();
            }
        }
        KeyCode::Backspace => screen.backspace(),
        _ => {}
    }
    false
}

/// Passes one engine event to the screen, answering what 19.3 will ask: in 19.2 a change is refused rather than left
/// waiting forever.
fn applied(event: EngineEvent, host: &Host, screen: &mut Screen) {
    if let EngineEvent::Turn(TurnEvent::ApprovalRequested { request_id, reason, .. }) = &event {
        let why = format!("{reason} (the terminal client cannot ask yet: 19.3)");
        host.answer(request_id, Answer::Decision(Decision::deny(why.clone())));
        screen.tell(format!("a change was refused: {why}"));
        return;
    }
    if let EngineEvent::Turn(TurnEvent::QuestionAsked { request_id, .. }) = &event {
        host.answer(request_id, Answer::Cancelled);
        screen.tell("a question could not be asked here yet (19.3)");
        return;
    }
    screen.apply(event);
}

/// The bridge: starting a turn, stopping it, and what it says on the way.
struct Engine {
    handle: tokio::runtime::Handle,
    host: std::sync::Arc<Host>,
    model: std::sync::Arc<dyn Model>,
    selection: Selection,
    policy: seshat_agent_loop::permissions::Policy,
    max_turns: u32,
    context_budget: u64,
    session: seshat_agent_loop::session::SessionId,
    sender: Sender<EngineEvent>,
}

impl Engine {
    /// Starts a turn with `text` in the session, and sends its events back.
    fn send(&self, text: String) {
        let request = TurnRequest::new(text)
            .with_model(std::sync::Arc::clone(&self.model))
            .with_selection(self.selection.clone())
            .with_policy(self.policy.clone())
            .with_max_turns(self.max_turns)
            .with_context_budget(self.context_budget)
            .in_session(self.session.clone());
        let host = std::sync::Arc::clone(&self.host);
        let sender = self.sender.clone();
        self.handle.spawn(async move {
            match host.start_turn(request).await {
                Ok(mut turn) => {
                    let _ = sender.send(EngineEvent::Started);
                    while let Some(event) = turn.events.recv().await {
                        if sender.send(EngineEvent::Turn(event)).is_err() {
                            break;
                        }
                    }
                    let _ = sender.send(EngineEvent::Closed);
                }
                Err(error) => {
                    let _ = sender.send(EngineEvent::Failed(error.message().to_owned()));
                }
            }
        });
    }

    /// Asks the turn to stop; the host interrupts the session it runs in.
    fn cancel(&self) {
        self.host.interrupt(&self.session);
    }
}
