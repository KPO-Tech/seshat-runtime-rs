//! What the screen shows, and the rules that turn the engine's events into it.
//!
//! Nothing here knows a terminal: [`Screen`] is fed with [`EngineEvent`]s and keys, and [`crate::view`] draws it. That is
//! what lets a conversation be tested without a terminal.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use seshat_agent_loop::Stop;
use seshat_host::TurnEvent;

/// What the engine tells the screen.
#[derive(Debug)]
pub enum EngineEvent {
    /// The turn is running.
    Started,
    /// One event of the turn.
    Turn(TurnEvent),
    /// The turn's stream closed.
    Closed,
    /// The turn could not start.
    Failed(String),
}

/// What a tool call answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallResult {
    /// The first lines of what it said (the whole output is not kept).
    pub text: String,
    /// Whether it failed.
    pub is_error: bool,
}

/// One piece of the conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// What the person wrote.
    You(String),
    /// The answer, as Markdown, appended as it streams.
    Answer(String),
    /// The model's reasoning, folded to one line.
    Thinking(String),
    /// A tool call, with what it answered.
    Call {
        /// The call's id, which its result is found by.
        id: String,
        /// The tool.
        name: String,
        /// Its arguments, on one short line.
        input: String,
        /// What it answered, once it did.
        result: Option<CallResult>,
    },
    /// A line about the run rather than the conversation (a retry, a shortening, a refusal).
    Note(String),
    /// The end of a turn.
    Turn(String),
}

/// What the client is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Nothing runs.
    Idle,
    /// A turn runs.
    Running,
    /// A turn is being stopped.
    Cancelling,
}

/// What the command line resolved, for the sidebar: the provider, the model, what approves a call, the session, and the
/// limits of one turn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    /// The provider the turns go to (`zai`, `openrouter`).
    pub provider: String,
    /// The model, without its provider.
    pub model: String,
    /// What happens to a call no rule matches, as the policy's mode says it (`auto`, `read only`, `ask before a write`).
    pub approvals: String,
    /// The session the conversation is kept in.
    pub session: String,
    /// The most model calls per turn.
    pub max_turns: u32,
    /// The context budget, in tokens.
    pub budget: u64,
}

/// What this run is and what the host set up for it, as the settings panel's pages list it: the provider and the model
/// its turns go to, each MCP server with what became of it, each skill it offers, and what its web search, its browser
/// and its sandbox are set to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    /// The providers page: the provider and the model this run resolved, where its requests go, where its key comes
    /// from, and what the catalogue says of the model.
    pub providers: Vec<(String, String)>,
    /// One entry per MCP server: its name, then what the host says of it (its tools, why it did not start, or `off`).
    pub mcp: Vec<(String, String)>,
    /// One entry per skill: its name, then whether it is on, where it comes from, and what it is for.
    pub skills: Vec<(String, String)>,
    /// What web search is set to: whether it may search, what a search falls back to, and each provider with whether a
    /// turn would use it.
    pub web: Vec<(String, String)>,
    /// What the agent's browser is set to: where it runs, what its pages load, where its downloads go.
    pub browser: Vec<(String, String)>,
    /// What the sandbox is set to: whether shells are confined, what it refuses, and what it keeps unreadable.
    pub environment: Vec<(String, String)>,
}

/// A page of the settings panel: what the hub lists, and what one row opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// Every key the client answers to.
    Commands,
    /// Where the turns go: the provider and the model of this run.
    Providers,
    /// Web search: whether it runs, and which service answers.
    Web,
    /// The browser the agent drives, its network and its downloads.
    Browser,
    /// The MCP servers this run started.
    Mcp,
    /// The skills this run offers.
    Skills,
    /// The sandbox, the network it allows, and what it keeps unreadable.
    Environment,
}

/// The hub's sections, in order, with the line under each name: what opening it shows.
pub(crate) const SECTIONS: [(Section, &str, &str); 7] = [
    (Section::Commands, "commands", "every key this client answers to"),
    (
        Section::Providers,
        "providers",
        "the provider and the model this run's turns go to",
    ),
    (
        Section::Web,
        "web config",
        "whether the model may search the web, and which service answers",
    ),
    (
        Section::Browser,
        "browser",
        "the browser the agent drives, its network and its downloads",
    ),
    (
        Section::Mcp,
        "mcp servers",
        "the servers this run started, and what each one offers",
    ),
    (
        Section::Skills,
        "skills",
        "what this run offers, and where each one comes from",
    ),
    (
        Section::Environment,
        "environment",
        "the sandbox, the network it allows and what it keeps unreadable",
    ),
];

/// The settings panel (`Ctrl+P`): the hub of sections and its search, or the section it has open. Read-only until the
/// settings overlay of 19.4 can change the run, so it says what the command line resolved and nothing it made up.
#[derive(Debug, Default)]
pub struct Panel {
    query: String,
    selected: usize,
    section: Option<Section>,
}

impl Panel {
    /// The section the panel has open, or `None` while it shows the hub.
    #[must_use]
    pub fn section(&self) -> Option<Section> {
        self.section
    }

    /// What the hub's search box holds.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Which of the kept sections the cursor is on.
    #[must_use]
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The sections `query` keeps, as indexes into `SECTIONS`, in the hub's order.
    #[must_use]
    pub fn kept(&self) -> Vec<usize> {
        let needle = self.query.to_lowercase();
        SECTIONS
            .iter()
            .enumerate()
            .filter(|(_, (_, name, description))| {
                needle.is_empty()
                    || name.to_lowercase().contains(&needle)
                    || description.to_lowercase().contains(&needle)
            })
            .map(|(index, _)| index)
            .collect()
    }
}

/// How full the context is, as the host last said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fill {
    used: u64,
    window: u64,
    estimated: bool,
}

/// The arguments of a call, and what it answered, cut to what a line holds.
const SHOWN_INPUT: usize = 120;
const SHOWN_RESULT: usize = 200;
const SHOWN_REASON: usize = 200;

/// What the screen shows.
#[derive(Debug)]
pub struct Screen {
    folder: String,
    model: String,
    confined: bool,
    blocks: Vec<Block>,
    input: String,
    status: Status,
    note: Option<String>,
    fill: Option<Fill>,
    started: Option<Instant>,
    run: Option<Run>,
    setup: Setup,
    panel: Option<Panel>,
    quit: bool,
}

impl Screen {
    /// An empty screen for `folder`, with `model` shown in the header.
    #[must_use]
    pub fn new(folder: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            folder: folder.into(),
            model: model.into(),
            confined: true,
            blocks: Vec::new(),
            input: String::new(),
            status: Status::Idle,
            note: None,
            fill: None,
            started: None,
            run: None,
            setup: Setup::default(),
            panel: None,
            quit: false,
        }
    }

    /// The conversation.
    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// What the person has typed but not sent.
    #[must_use]
    pub fn input(&self) -> &str {
        &self.input
    }

    /// What the client is doing.
    #[must_use]
    pub fn status(&self) -> Status {
        self.status
    }

    /// The line about the run (a refusal, a failure), if there is one.
    #[must_use]
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// The folder the agent works in.
    #[must_use]
    pub fn folder(&self) -> &str {
        &self.folder
    }

    /// The model, as the header shows it.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Whether a sandbox confines the commands of this session.
    #[must_use]
    pub fn confined(&self) -> bool {
        self.confined
    }

    /// Says whether the commands are confined, as the host's settings say it.
    pub fn set_confined(&mut self, confined: bool) {
        self.confined = confined;
    }

    /// The rules, the session and the limits of this run, as the settings panel lists them.
    #[must_use]
    pub fn run(&self) -> Option<&Run> {
        self.run.as_ref()
    }

    /// Gives the settings panel what the command line resolved.
    pub fn set_run(&mut self, run: Run) {
        self.run = Some(run);
    }

    /// The MCP servers and the skills the host set up for this run.
    #[must_use]
    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    /// Gives the settings panel what the host set up for this run.
    pub fn set_setup(&mut self, setup: Setup) {
        self.setup = setup;
    }

    /// The settings panel, while it is open.
    #[must_use]
    pub fn panel(&self) -> Option<&Panel> {
        self.panel.as_ref()
    }

    /// Whether the settings panel is open (`Ctrl+P`).
    #[must_use]
    pub fn panel_open(&self) -> bool {
        self.panel.is_some()
    }

    /// Opens the settings panel on its hub, with an empty search.
    pub fn open_panel(&mut self) {
        self.panel = Some(Panel::default());
    }

    /// Closes the settings panel (`Ctrl+P` again, or `Esc` from the hub).
    pub fn close_panel(&mut self) {
        self.panel = None;
    }

    /// `Ctrl+P`: the panel opens, or closes when it already is.
    pub fn toggle_panel(&mut self) {
        if self.panel.is_some() {
            self.panel = None;
        } else {
            self.panel = Some(Panel::default());
        }
    }

    /// Types into the hub's search box; a section that is open takes nothing.
    pub fn panel_type(&mut self, text: &str) {
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.section.is_none()) else {
            return;
        };
        panel
            .query
            .extend(text.chars().filter(|character| !character.is_control()));
        panel.selected = 0;
    }

    /// Cuts the last character of the hub's search.
    pub fn panel_backspace(&mut self) {
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.section.is_none()) else {
            return;
        };
        panel.query.pop();
        panel.selected = 0;
    }

    /// Moves the cursor down a section, back to the first after the last.
    pub fn panel_next(&mut self) {
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.section.is_none()) else {
            return;
        };
        let kept = panel.kept().len();
        if kept > 0 {
            panel.selected = (panel.selected + 1) % kept;
        }
    }

    /// Moves the cursor up a section, on to the last before the first.
    pub fn panel_previous(&mut self) {
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.section.is_none()) else {
            return;
        };
        let kept = panel.kept().len();
        if kept > 0 {
            panel.selected = (panel.selected + kept - 1) % kept;
        }
    }

    /// `Enter` on the hub opens the section under the cursor.
    pub fn panel_enter(&mut self) {
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.section.is_none()) else {
            return;
        };
        let kept = panel.kept();
        if let Some(index) = kept.get(panel.selected) {
            panel.section = Some(SECTIONS[*index].0);
        }
    }

    /// `Esc`: a section goes back to the hub, the hub closes the panel.
    pub fn panel_back(&mut self) {
        match self.panel.as_mut() {
            Some(panel) if panel.section.is_some() => panel.section = None,
            Some(_) => self.panel = None,
            None => {}
        }
    }

    /// What the header says about the sandbox: `not confined` when nothing confines the commands, as the Go client says
    /// it, since a host that claims otherwise misleads.
    #[must_use]
    pub fn chip(&self) -> &'static str {
        if self.confined { "confined" } else { "not confined" }
    }

    /// Whether the client should close.
    #[must_use]
    pub fn wants_quit(&self) -> bool {
        self.quit
    }

    /// The state of the turn, as the header says it.
    #[must_use]
    pub fn state_label(&self) -> String {
        match self.status {
            Status::Idle => "ready".to_owned(),
            Status::Running => match self.started.map(|at| at.elapsed()) {
                Some(elapsed) => format!("working {}", duration_label(elapsed)),
                None => "working".to_owned(),
            },
            Status::Cancelling => "stopping".to_owned(),
        }
    }

    /// How full the context is, as the status line says it.
    #[must_use]
    pub fn context_label(&self) -> Option<String> {
        self.context_share().map(|share| format!("context {share}"))
    }

    /// How full the context is, without its name: `~12.3k/100.0k, 12%`, or nothing when it was never measured.
    #[must_use]
    pub fn context_share(&self) -> Option<String> {
        let fill = self.fill?;
        let percent = fill.used.saturating_mul(100).checked_div(fill.window).unwrap_or(0);
        let estimate = if fill.estimated { "~" } else { "" };
        Some(format!(
            "{estimate}{}/{}, {percent}%",
            tokens(fill.used),
            tokens(fill.window)
        ))
    }

    /// The last tool call, if any (what the view folds).
    #[must_use]
    pub fn last_call(&self) -> Option<&Block> {
        self.blocks
            .iter()
            .rev()
            .find(|block| matches!(block, Block::Call { .. }))
    }

    /// Adds what the person typed.
    pub fn type_text(&mut self, text: &str) {
        self.input.push_str(text);
    }

    /// Removes the last character of the input.
    pub fn backspace(&mut self) {
        self.input.pop();
    }

    /// A new line in the input (`Shift+Enter`, `Alt+Enter` or `Ctrl+Enter`, as the terminal reports them).
    pub fn newline(&mut self) {
        self.input.push('\n');
    }

    /// Empties the input (`Esc` while nothing runs).
    pub fn clear_input(&mut self) {
        self.input.clear();
    }

    /// Sends the input, if there is something to send and nothing runs. Returns the message to give the engine.
    pub fn submit(&mut self) -> Option<String> {
        if self.status != Status::Idle {
            self.note = Some("a turn is already running: Esc stops it".to_owned());
            return None;
        }
        let text = self.input.trim().to_owned();
        if text.is_empty() {
            return None;
        }
        self.input.clear();
        self.note = None;
        self.blocks.push(Block::You(text.clone()));
        self.status = Status::Running;
        self.started = Some(Instant::now());
        Some(text)
    }

    /// Asks the turn to stop (`Esc`).
    pub fn cancelling(&mut self) {
        if self.status == Status::Running {
            self.status = Status::Cancelling;
        }
    }

    /// Asks the client to close.
    pub fn quit(&mut self) {
        self.quit = true;
    }

    /// Says something about the run, beside the conversation.
    pub fn tell(&mut self, text: impl Into<String>) {
        self.note = Some(text.into());
    }

    /// Applies one thing the engine said.
    pub fn apply(&mut self, event: EngineEvent) {
        match event {
            EngineEvent::Started => {
                self.status = Status::Running;
                self.started.get_or_insert_with(Instant::now);
            }
            EngineEvent::Closed => self.idle(),
            EngineEvent::Failed(message) => {
                self.note = Some(message);
                self.idle();
            }
            EngineEvent::Turn(event) => self.apply_turn(event),
        }
    }

    fn idle(&mut self) {
        self.status = Status::Idle;
        self.started = None;
    }

    #[allow(clippy::too_many_lines)] // One arm per event kind, each a line or two: clearer in one place.
    fn apply_turn(&mut self, event: TurnEvent) {
        match event {
            TurnEvent::Text { text } => self.append_answer(&text),
            TurnEvent::Thinking { text } => {
                if let Some(Block::Thinking(held)) = self.blocks.last_mut() {
                    held.push_str(&text);
                } else {
                    self.blocks.push(Block::Thinking(text));
                }
            }
            TurnEvent::ToolCall { id, name, input, .. } => self.blocks.push(Block::Call {
                id: id.to_string(),
                name,
                input: one_line(&input.to_string(), SHOWN_INPUT),
                result: None,
            }),
            TurnEvent::ToolResult { id, text, is_error, .. } => {
                let id = id.to_string();
                if let Some(Block::Call { result, .. }) = self
                    .blocks
                    .iter_mut()
                    .rev()
                    .find(|block| matches!(block, Block::Call { id: held, .. } if *held == id))
                {
                    *result = Some(CallResult {
                        text: first_lines(&text, SHOWN_RESULT),
                        is_error,
                    });
                }
            }
            TurnEvent::Denied { name, reason, .. } => {
                self.note = Some(format!("{name} refused: {}", one_line(&reason, SHOWN_REASON)));
            }
            TurnEvent::Retrying {
                attempt,
                wait_secs,
                reason,
                ..
            } => {
                self.note = Some(format!(
                    "retrying ({attempt}, in {wait_secs} s): {}",
                    one_line(&reason, SHOWN_REASON)
                ));
            }
            TurnEvent::FellBack { model, reason, .. } => {
                self.note = Some(format!("now on {model}: {}", one_line(&reason, SHOWN_REASON)));
            }
            TurnEvent::Compacted {
                trimmed,
                summarized,
                tokens_before,
                tokens_after,
                ..
            } => {
                self.blocks.push(Block::Note(format!(
                    "the conversation was shortened: {summarized} messages summarized, {trimmed} results cut, {} → {} tokens",
                    tokens(tokens_before),
                    tokens(tokens_after)
                )));
            }
            TurnEvent::ContextUsed {
                used,
                estimated,
                window,
                ..
            } => {
                self.fill = Some(Fill {
                    used,
                    window,
                    estimated,
                });
            }
            TurnEvent::Finished {
                stop,
                turns,
                usage,
                cost,
                error,
                ..
            } => {
                let mut line = format!(
                    "{} · {turns} model calls · {} in / {} out",
                    stop_label(stop),
                    tokens(usage.total_input_tokens()),
                    tokens(usage.output_tokens)
                );
                if let Some(cost) = cost {
                    let _ = write!(line, " · {cost}");
                }
                if let Some(error) = error {
                    let _ = write!(line, " · {error}");
                }
                self.blocks.push(Block::Turn(line));
                self.idle();
            }
            TurnEvent::Failed { message } => {
                self.note = Some(message);
                self.idle();
            }
            // What the screen does not draw yet, on purpose: 19.3 answers an approval or a question before it reaches
            // the screen, and a turn's title, tasks, plan, sub-agents and memory arrive in 19.4 and 19.5. A new event
            // from the host must not break the client, so the rest is ignored too.
            _ => {}
        }
    }

    fn append_answer(&mut self, text: &str) {
        if let Some(Block::Answer(held)) = self.blocks.last_mut() {
            held.push_str(text);
        } else {
            self.blocks.push(Block::Answer(text.to_owned()));
        }
    }
}

/// The stop reason, as a line says it.
fn stop_label(stop: Stop) -> String {
    format!("{stop:?}").to_lowercase()
}

/// `text` on one line, at most `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let mut flat = String::with_capacity(text.len().min(max));
    for word in text.split_whitespace() {
        if flat.len() + word.len() + 1 > max {
            flat.push('…');
            break;
        }
        if !flat.is_empty() {
            flat.push(' ');
        }
        flat.push_str(word);
    }
    flat
}

/// The first lines of `text`, at most `max` characters.
fn first_lines(text: &str, max: usize) -> String {
    let mut kept = String::with_capacity(max.min(text.len()));
    for line in text.lines().take(4) {
        if kept.len() + line.len() + 1 > max {
            kept.push('…');
            break;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    kept.pop();
    kept
}

/// `count` tokens, as a person reads them: `980`, `12.3k`, `1.2M`.
pub(crate) fn tokens(count: u64) -> String {
    if count < 1_000 {
        return count.to_string();
    }
    if count < 1_000_000 {
        return format!("{}.{}k", count / 1_000, (count % 1_000) / 100);
    }
    format!("{}.{}M", count / 1_000_000, (count % 1_000_000) / 100_000)
}

/// `elapsed`, as a status line says it.
fn duration_label(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    }
}
