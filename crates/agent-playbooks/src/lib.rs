//! The playbooks of a team (phase 29, step 29.6a).
//!
//! A **playbook** is the part of a team's work that should be fixed and resumable: an order of steps, each a turn of one role or a
//! gate where the person decides, run on `agent-graph` so that it stops at a gate, survives the process ending, and goes on from
//! where it was. The team itself is not a graph (its agents decide who talks to whom); a playbook is one thing it may follow.
//!
//! This crate holds what does not need the host:
//!
//! - the **definition** ([`Playbook`], [`Step`]) and its checks, so that what the host compiles to a graph is sound;
//! - the **state** a run carries ([`RunState`]), which is JSON because checkpoints hold it as JSON;
//! - [`FileCheckpoints`], a checkpoint store on disk (the graph's own is in memory and goes with the process);
//! - the [`Journal`] of effects: a step that must not be done twice (it commits, pushes, opens a pull request) records that it
//!   began and that it ended, so a run resumed after a crash never repeats one, and one cut in the middle is told apart from one
//!   that never began.
//!
//! The host runs the steps (a role's turn, the person's answer at a gate) in `seshat-host`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use seshat_agent_graph::checkpoint::{Checkpoint, CheckpointFuture, CheckpointStore};

/// What a step is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StepKind {
    /// A turn of a role of the team, told what to do.
    Role {
        /// The role's id.
        role: String,
        /// What it is asked to do in this step.
        instruction: String,
        /// The step has effects that must not be repeated: it is done once for a round, and a run found cut in the middle of it
        /// stops for the person instead of doing it again.
        #[serde(default)]
        once: bool,
    },
    /// The run stops until the person answers: approve to go on, or send it back with a reason.
    Gate {
        /// What the person is asked.
        question: String,
        /// The step to go back to when the person sends it back; `None` ends the run.
        #[serde(default)]
        back_to: Option<String>,
        /// How many times it may be sent back; past it the run ends without success.
        #[serde(default = "two")]
        rounds: u32,
    },
}

fn two() -> u32 {
    2
}

/// One step of a playbook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// Its id in the playbook: lower case letters, digits, `-` and `_`.
    pub id: String,
    /// What it is.
    #[serde(flatten)]
    pub kind: StepKind,
}

/// A playbook: steps in order, the last going to the end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playbook {
    /// Its id: lower case letters, digits, `-` and `_`.
    pub id: String,
    /// What the person calls it.
    pub name: String,
    /// What it is for.
    #[serde(default)]
    pub description: String,
    /// The steps, in order.
    pub steps: Vec<Step>,
}

/// The limits on a playbook.
pub const MAX_STEPS: usize = 20;
/// The longest instruction or question.
pub const MAX_TEXT: usize = 2_000;
/// The most rounds a gate may send a run back.
pub const MAX_ROUNDS: u32 = 5;

/// Why a playbook or a store call was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlaybookError {
    /// A name that is not a short plain one.
    #[error("`{0}` is not a plain name")]
    Name(String),
    /// A playbook needs a name and steps.
    #[error("{0}")]
    Invalid(String),
    /// No such playbook.
    #[error("there is no playbook `{0}`")]
    Unknown(String),
    /// The file failed.
    #[error("the playbooks' file failed: {0}")]
    Io(String),
}

fn plain(name: &str) -> Result<(), PlaybookError> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(PlaybookError::Name(name.to_owned()))
    }
}

fn io(error: &impl std::fmt::Display) -> PlaybookError {
    PlaybookError::Io(error.to_string())
}

impl Playbook {
    /// Checks the playbook: plain ids, no repeated step id, a bounded number of steps and size of text, a gate's `back_to` naming
    /// an earlier step.
    ///
    /// # Errors
    /// What is wrong with it.
    pub fn check(&self) -> Result<(), PlaybookError> {
        plain(&self.id)?;
        if self.name.trim().is_empty() {
            return Err(PlaybookError::Invalid("a playbook needs a name".to_owned()));
        }
        if self.steps.is_empty() || self.steps.len() > MAX_STEPS {
            return Err(PlaybookError::Invalid(format!(
                "a playbook has between 1 and {MAX_STEPS} steps"
            )));
        }
        for (at, step) in self.steps.iter().enumerate() {
            plain(&step.id)?;
            if self.steps[..at].iter().any(|before| before.id == step.id) {
                return Err(PlaybookError::Invalid(format!("the step `{}` appears twice", step.id)));
            }
            match &step.kind {
                StepKind::Role { role, instruction, .. } => {
                    plain(role)?;
                    text(&step.id, instruction)?;
                }
                StepKind::Gate {
                    question,
                    back_to,
                    rounds,
                } => {
                    text(&step.id, question)?;
                    if *rounds == 0 || *rounds > MAX_ROUNDS {
                        return Err(PlaybookError::Invalid(format!(
                            "the gate `{}` may send back between 1 and {MAX_ROUNDS} times",
                            step.id
                        )));
                    }
                    if let Some(back) = back_to
                        && !self.steps[..at].iter().any(|before| &before.id == back)
                    {
                        return Err(PlaybookError::Invalid(format!(
                            "the gate `{}` goes back to `{back}`, which is not an earlier step",
                            step.id
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// The step `id`.
    #[must_use]
    pub fn step(&self, id: &str) -> Option<&Step> {
        self.steps.iter().find(|step| step.id == id)
    }

    /// The roles the playbook uses, each once.
    #[must_use]
    pub fn roles(&self) -> Vec<&str> {
        let mut roles: Vec<&str> = Vec::new();
        for step in &self.steps {
            if let StepKind::Role { role, .. } = &step.kind
                && !roles.contains(&role.as_str())
            {
                roles.push(role);
            }
        }
        roles
    }
}

fn text(step: &str, text: &str) -> Result<(), PlaybookError> {
    let len = text.trim().chars().count();
    if len == 0 || len > MAX_TEXT {
        return Err(PlaybookError::Invalid(format!(
            "the text of the step `{step}` holds between 1 and {MAX_TEXT} characters"
        )));
    }
    Ok(())
}

/// What one step produced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    /// The step.
    pub step: String,
    /// Which time it ran (1 the first time, more when a gate sent the run back).
    pub round: u32,
    /// What it said or decided.
    pub text: String,
}

/// How a run ended, when it did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Ending {
    /// Every step ran and every gate approved.
    Done,
    /// It stopped without success, with why.
    Failed {
        /// Why.
        why: String,
    },
}

/// What a run carries from step to step. JSON, because a checkpoint holds it so.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunState {
    /// What the run was asked to do.
    pub request: String,
    /// What the steps produced, in order.
    pub outputs: Vec<Output>,
    /// How many times each gate sent the run back: `(gate, times)`.
    pub sent_back: Vec<(String, u32)>,
    /// How many times each step has run: `(step, times)`.
    pub ran: Vec<(String, u32)>,
    /// The person's reason when a gate sent the run back: given to the step it goes back to.
    pub feedback: Option<String>,
    /// Where the run goes after a gate: the step to go back to, or [`ENDS`]; empty to go on.
    pub route: String,
    /// How it ended.
    pub ending: Option<Ending>,
}

/// The route that ends the run, as the graph's own end.
pub const ENDS: &str = "__end__";

impl RunState {
    /// A run asked to do `request`.
    #[must_use]
    pub fn new(request: impl Into<String>) -> Self {
        Self {
            request: request.into(),
            ..Self::default()
        }
    }

    /// How many times `step` has run.
    #[must_use]
    pub fn times(&self, step: &str) -> u32 {
        self.ran.iter().find(|(id, _)| id == step).map_or(0, |(_, n)| *n)
    }

    /// Counts a run of `step`; returns which time it is.
    pub fn count(&mut self, step: &str) -> u32 {
        bump(&mut self.ran, step)
    }

    /// How many times `gate` sent the run back.
    #[must_use]
    pub fn sent_back_by(&self, gate: &str) -> u32 {
        self.sent_back.iter().find(|(id, _)| id == gate).map_or(0, |(_, n)| *n)
    }

    /// Counts that `gate` sent the run back; returns how many times it has.
    pub fn send_back(&mut self, gate: &str) -> u32 {
        bump(&mut self.sent_back, gate)
    }

    /// What the steps said so far, each marked with who said it, for the next step to read as data.
    #[must_use]
    pub fn history(&self) -> String {
        self.outputs
            .iter()
            .map(|o| format!("- step `{}` (round {}) produced: {}", o.step, o.round, o.text))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn bump(list: &mut Vec<(String, u32)>, key: &str) -> u32 {
    if let Some((_, n)) = list.iter_mut().find(|(id, _)| id == key) {
        *n += 1;
        return *n;
    }
    list.push((key.to_owned(), 1));
    1
}

/// The playbooks of the teams, a file for each.
pub struct Playbooks {
    dir: PathBuf,
}

impl Playbooks {
    /// Playbooks kept in `dir`, a folder for each team.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn folder(&self, team: &str) -> Result<PathBuf, PlaybookError> {
        plain(team)?;
        Ok(self.dir.join(team))
    }

    /// Keeps the playbook for the team, replacing one of the same id.
    ///
    /// # Errors
    /// The playbook is refused (see [`Playbook::check`]), or the file fails.
    pub fn put(&self, team: &str, playbook: &Playbook) -> Result<(), PlaybookError> {
        playbook.check()?;
        let folder = self.folder(team)?;
        fs::create_dir_all(&folder).map_err(|e| io(&e))?;
        let text = serde_json::to_string_pretty(playbook).map_err(|e| io(&e))?;
        write_atomic(&folder.join(format!("{}.json", playbook.id)), text.as_bytes())
    }

    /// The playbook `id` of the team.
    ///
    /// # Errors
    /// There is none, or the file fails.
    pub fn get(&self, team: &str, id: &str) -> Result<Playbook, PlaybookError> {
        plain(id)?;
        let path = self.folder(team)?.join(format!("{id}.json"));
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| io(&e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(PlaybookError::Unknown(id.to_owned())),
            Err(e) => Err(io(&e)),
        }
    }

    /// The team's playbooks, by id.
    ///
    /// # Errors
    /// The folder cannot be read.
    pub fn list(&self, team: &str) -> Result<Vec<Playbook>, PlaybookError> {
        let folder = self.folder(team)?;
        let Ok(entries) = fs::read_dir(&folder) else {
            return Ok(Vec::new());
        };
        let mut all: Vec<Playbook> = entries
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| fs::read_to_string(e.path()).ok())
            .filter_map(|text| serde_json::from_str(&text).ok())
            .collect();
        all.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(all)
    }

    /// Removes the playbook; `false` when there was none.
    ///
    /// # Errors
    /// The file fails.
    pub fn remove(&self, team: &str, id: &str) -> Result<bool, PlaybookError> {
        plain(id)?;
        match fs::remove_file(self.folder(team)?.join(format!("{id}.json"))) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io(&e)),
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), PlaybookError> {
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, bytes).map_err(|e| io(&e))?;
    fs::rename(&temp, path).map_err(|e| io(&e))
}

/// Checkpoints on disk, a file for each thread: what lets a run go on after the process ended.
pub struct FileCheckpoints {
    dir: PathBuf,
    held: Mutex<()>,
}

impl FileCheckpoints {
    /// Checkpoints kept in `dir`.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            held: Mutex::new(()),
        }
    }

    fn file(&self, thread: &str) -> Result<PathBuf, seshat_core_types::Error> {
        plain(thread)
            .map_err(|e| seshat_core_types::Error::new(seshat_core_types::ErrorKind::InvalidInput, e.to_string()))?;
        Ok(self.dir.join(format!("{thread}.json")))
    }
}

fn failure(error: &impl std::fmt::Display) -> seshat_core_types::Error {
    seshat_core_types::Error::new(seshat_core_types::ErrorKind::Storage, error.to_string())
}

impl CheckpointStore for FileCheckpoints {
    fn save<'a>(&'a self, thread: &'a str, checkpoint: &'a Checkpoint) -> CheckpointFuture<'a, ()> {
        let done = (|| {
            let file = self.file(thread)?;
            let _held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            fs::create_dir_all(&self.dir).map_err(|e| failure(&e))?;
            let text = serde_json::to_string(checkpoint).map_err(|e| failure(&e))?;
            write_atomic(&file, text.as_bytes()).map_err(|e| failure(&e))
        })();
        Box::pin(std::future::ready(done))
    }

    fn load<'a>(&'a self, thread: &'a str) -> CheckpointFuture<'a, Option<Checkpoint>> {
        let found = (|| {
            let file = self.file(thread)?;
            let _held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            match fs::read_to_string(file) {
                Ok(text) => serde_json::from_str(&text).map(Some).map_err(|e| failure(&e)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(failure(&e)),
            }
        })();
        Box::pin(std::future::ready(found))
    }

    fn delete<'a>(&'a self, thread: &'a str) -> CheckpointFuture<'a, bool> {
        let removed = (|| {
            let file = self.file(thread)?;
            let _held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            match fs::remove_file(file) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(failure(&e)),
            }
        })();
        Box::pin(std::future::ready(removed))
    }
}

/// What the journal knows of an effect when a step asks to begin it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Begin {
    /// Never begun: the step may do it. It is recorded as begun.
    Fresh,
    /// Begun and ended: do not do it again; this is what it left.
    Done(String),
    /// Begun and not ended: the process ended in the middle. Whether it took effect is not known, so it is not repeated.
    Uncertain,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Line {
    Begin { key: String, at: u64 },
    End { key: String, detail: String, at: u64 },
}

/// The journal of a run's effects, one file of lines that are only added.
pub struct Journal {
    file: PathBuf,
    held: Mutex<()>,
}

impl Journal {
    /// The journal of the run kept in `file`.
    #[must_use]
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self {
            file: file.into(),
            held: Mutex::new(()),
        }
    }

    fn lines(&self) -> Result<Vec<Line>, PlaybookError> {
        match fs::read_to_string(&self.file) {
            Ok(text) => Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(io(&e)),
        }
    }

    fn add(&self, line: &Line) -> Result<(), PlaybookError> {
        use std::io::Write as _;
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent).map_err(|e| io(&e))?;
        }
        let mut text = serde_json::to_string(line).map_err(|e| io(&e))?;
        text.push('\n');
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| io(&e))
    }

    /// Asks to begin the effect `key` (the step and the round, for instance). Only [`Begin::Fresh`] lets the step go on, and the
    /// journal then keeps that it began.
    ///
    /// # Errors
    /// The file fails.
    pub fn begin(&self, key: &str, at: u64) -> Result<Begin, PlaybookError> {
        let _held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let lines = self.lines()?;
        let mut state = Begin::Fresh;
        for line in &lines {
            match line {
                Line::Begin { key: k, .. } if k == key => state = Begin::Uncertain,
                Line::End { key: k, detail, .. } if k == key => state = Begin::Done(detail.clone()),
                _ => {}
            }
        }
        if state == Begin::Fresh {
            self.add(&Line::Begin {
                key: key.to_owned(),
                at,
            })?;
        }
        Ok(state)
    }

    /// Keeps that the effect `key` ended, and what it left.
    ///
    /// # Errors
    /// The file fails.
    pub fn end(&self, key: &str, detail: &str, at: u64) -> Result<(), PlaybookError> {
        let _held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        self.add(&Line::End {
            key: key.to_owned(),
            detail: detail.to_owned(),
            at,
        })
    }

    /// The effect `key` is set aside for the person's decision: forgotten, so that the next [`Journal::begin`] finds it fresh.
    /// Only a person's answer to an uncertain step calls this.
    ///
    /// # Errors
    /// The file fails.
    pub fn forget(&self, key: &str) -> Result<(), PlaybookError> {
        let _held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let kept: Vec<String> = self
            .lines()?
            .into_iter()
            .filter(|line| match line {
                Line::Begin { key: k, .. } | Line::End { key: k, .. } => k != key,
            })
            .filter_map(|line| serde_json::to_string(&line).ok())
            .collect();
        let mut text = kept.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        write_atomic(&self.file, text.as_bytes())
    }
}
