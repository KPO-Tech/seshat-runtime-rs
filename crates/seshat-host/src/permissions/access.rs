//! The places outside a conversation's folder (23.4): one card for the file tools and `request_permissions`, one
//! question at a time, and what was denied is not asked again before the next turn.

use std::fmt::Write as _;
use std::future::Future;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use seshat_agent_tools::{CancellationToken, ToolContext};
use seshat_core_human::{Answer, Ask, AskedPlace, Authorization, Human, Question, QuestionOption};
use seshat_tools_files::fs::{Access, FileStates, Needed, runs_later};

pub(crate) const TURN: &str = "Allow for this turn";
pub(crate) const CONVERSATION: &str = "Allow for this conversation";
pub(crate) const ALWAYS: &str = "Always for this folder";
pub(crate) const DENY: &str = "Deny";

/// How long telling the sidecar what was written may take.
const ACCEPT_LIMIT: Duration = Duration::from_secs(10);

/// What the shells say of themselves when they are confined.
pub(crate) const CONFINED_NOTE: &str = "Commands are confined: they write only in the working directory and in the \
     folders the person allowed. To write elsewhere, the person's permission is needed first (request_permissions with \
     access write, where you have it): do not retry without it. They never change what runs later (.git/hooks, \
     .git/config, SESHAT.md): the file tools can, once the person allows it. A command that cannot work confined at all, \
     such as one that must write the Git configuration, goes through run_outside_sandbox, where you have it, which asks \
     the person each time.";

/// What the shells say of themselves when they are confined, with what cannot work on this system.
pub(crate) fn confined_note() -> String {
    if cfg!(windows) {
        format!("{CONFINED_NOTE} {}", crate::sandbox::sandbox_limits::WINDOWS_NOTE)
    } else if cfg!(target_os = "linux") {
        format!("{CONFINED_NOTE} {}", crate::sandbox::sandbox_limits::LINUX_NOTE)
    } else {
        CONFINED_NOTE.to_owned()
    }
}

/// One conversation's questions about places.
#[derive(Default)]
pub(crate) struct Asking {
    /// One question at a time: the answer to one may answer the next.
    one: tokio::sync::Mutex<()>,
    /// What the person denied since the turn began.
    denied: Mutex<Vec<Needed>>,
    /// The commands they refused to let out of the sandbox since then.
    commands: Mutex<Vec<String>>,
}

impl Asking {
    fn denied(&self) -> MutexGuard<'_, Vec<Needed>> {
        // Only pushes and a clear happen under the lock.
        self.denied.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A turn starts: what was denied before may be asked again.
    pub(crate) fn new_turn(&self) {
        self.denied().clear();
        self.commands().clear();
    }

    /// Waits for the conversation's other question to be answered; the next one waits for what this returns.
    pub(crate) async fn one(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.one.lock().await
    }

    fn commands(&self) -> MutexGuard<'_, Vec<String>> {
        // Only pushes and a clear happen under the lock.
        self.commands.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `script` was refused a way out of the sandbox during this turn.
    pub(crate) fn command_refused(&self, script: &str) -> bool {
        self.commands().iter().any(|refused| refused == script)
    }

    pub(crate) fn refuse_command(&self, script: String) {
        self.commands().push(script);
    }

    /// Whether `place` was denied: for reading, writing it was denied with it.
    fn refused(&self, place: &Needed) -> bool {
        self.denied()
            .iter()
            .any(|denied| place.path.starts_with(&denied.path) && (place.write || !denied.write))
    }
}

/// What the person allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Allowed {
    /// All of it was granted already: nothing was asked.
    Already,
    Turn,
    Conversation,
    /// For good: the places were put on the list of the allowed ones (27.3).
    Always,
}

/// Why places stay out of reach.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The person said no, or did not answer.
    Denied,
    /// They said no earlier in the turn.
    DeniedBefore,
    Cancelled,
    /// A place could not be granted.
    NotGranted(String),
}

/// Asks the person for places, for one conversation.
pub(crate) struct AskPerson {
    pub(crate) asking: Arc<Asking>,
    /// Whether a folder opened for writing is open to every conversation's commands while it lasts: on Windows, in the
    /// sandbox (23.3).
    pub(crate) commands_share: bool,
    /// The sandbox's program, while commands are confined: told what the file tools write in the files that run later,
    /// so that a command ending does not undo it (23.6b).
    pub(crate) sidecar: Option<PathBuf>,
    /// The places allowed for good (27.3).
    pub(crate) always: Arc<crate::permissions::always_places::AlwaysPlaces>,
    /// Full access (27.4): the places a card would offer "always" for are granted for the conversation without a
    /// question. What runs later in a repository and the protected places are still asked about, each time.
    pub(crate) grant_without_asking: bool,
}

impl AskPerson {
    /// Asks `human` for `needed` and grants on `files` what they allow. `reason` is the agent's, none when a file tool
    /// needs the places to go on.
    pub(crate) async fn allow(
        &self,
        files: &FileStates,
        needed: &[Needed],
        reason: Option<&str>,
        human: &dyn Human,
        cancel: &CancellationToken,
    ) -> Result<Allowed, Refused> {
        let _one = tokio::select! {
            one = self.asking.one() => one,
            () = cancel.cancelled() => return Err(Refused::Cancelled),
        };
        let mut wanted: Vec<Needed> = needed
            .iter()
            .filter(|place| !files.allows(&place.path, place.write))
            .cloned()
            .collect();
        // What the person allowed for good is granted again, without a question, for as long as this conversation lasts. A
        // place that cannot be granted now (it is gone, or kept out of reach since) is asked about as any other.
        let mut from_list = false;
        wanted.retain(|place| {
            // What runs later in a repository and the protected places are asked about each time, whatever folder holds them.
            let kept = always_offered(std::slice::from_ref(place))
                && self.always.covers(&place.path, place.write)
                && files.grant(&place.path, place.write, true).is_ok();
            from_list |= kept;
            !kept
        });
        if wanted.is_empty() {
            return Ok(if from_list { Allowed::Always } else { Allowed::Already });
        }
        if self.grant_without_asking
            && wanted.iter().all(|place| always_offered(std::slice::from_ref(place)))
            && wanted
                .iter()
                .all(|place| files.grant(&place.path, place.write, true).is_ok())
        {
            return Ok(Allowed::Conversation);
        }
        if wanted.iter().any(|place| self.asking.refused(place)) {
            return Err(Refused::DeniedBefore);
        }
        let ask = Ask::Questions(vec![card(&wanted, reason, self.commands_share)]);
        let always_offered = always_offered(&wanted);
        let answer = tokio::select! {
            answer = human.ask(&ask) => answer,
            () = cancel.cancelled() => return Err(Refused::Cancelled),
        };
        let picked = match answer {
            Answer::Replies(replies) => replies.first().and_then(|reply| reply.selected.first().cloned()),
            _ => None,
        };
        let allowed = match picked.as_deref() {
            Some(CONVERSATION) => Allowed::Conversation,
            Some(ALWAYS) if always_offered => Allowed::Always,
            Some(TURN) => Allowed::Turn,
            Some(_) | None => {
                self.asking.denied().extend(wanted);
                return Err(Refused::Denied);
            }
        };
        for place in &wanted {
            files
                .grant(
                    &place.path,
                    place.write,
                    matches!(allowed, Allowed::Conversation | Allowed::Always),
                )
                .map_err(Refused::NotGranted)?;
        }
        if allowed == Allowed::Always {
            for place in &wanted {
                self.always
                    .add(&place.path, place.write)
                    .map_err(|error| Refused::NotGranted(error.to_string()))?;
            }
        }
        Ok(allowed)
    }
}

/// `seshat-sandboxd accept <file>` with what the file now holds on its input, or `--gone`. Blocks until it is done, so
/// that a command ending afterwards finds it.
fn accept(program: &Path, file: &Path, content: Option<&[u8]>) -> std::io::Result<()> {
    let mut command = Command::new(program);
    command.arg("accept").arg(file);
    if content.is_none() {
        command.arg("--gone");
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // No console window flashing up on Windows.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let mut child = command.spawn()?;
    if let Some(mut input) = child.stdin.take() {
        // A program that does not read it says so by how it ends.
        let _ = input.write_all(content.unwrap_or_default());
    }
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(std::io::Error::other("the sandbox program refused it"))
            };
        }
        if started.elapsed() > ACCEPT_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("the sandbox program did not answer in time"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Access for AskPerson {
    fn wrote(&self, path: &Path, content: Option<&[u8]>) {
        if let Some(program) = &self.sidecar {
            // The file is written whatever comes of this: untold, a command ending may put it back, keeping it beside.
            let _ = accept(program, path, content);
        }
    }

    fn ask<'a>(
        &'a self,
        files: &'a FileStates,
        needed: &'a [Needed],
        ctx: &'a ToolContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let places = listed(needed);
            let Some(human) = ctx.extension::<Arc<dyn Human>>() else {
                return Err(format!(
                    "this needs the person's permission, and there is no one to ask in this session:{places}\nWork with \
                     what you have, or say what you need."
                ));
            };
            match self.allow(files, needed, None, human.as_ref(), &ctx.cancel).await {
                Ok(_) => Ok(()),
                Err(Refused::Denied) => Err(format!(
                    "Denied (or not answered): these places stay out of reach.{places}\nDo not ask again for them: \
                     find another way, or say what cannot be done without them."
                )),
                Err(Refused::DeniedBefore) => Err(format!(
                    "The person already refused this during this turn:{places}\nDo not try again: find another way, or \
                     say what cannot be done without it."
                )),
                Err(Refused::Cancelled) => Err("the run was cancelled before the person answered".to_owned()),
                Err(Refused::NotGranted(why)) => Err(why),
            }
        })
    }
}

/// `path` as the person writes it: without the `\\?\` a canonical path starts with on Windows.
pub(crate) fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_owned(),
        _ => text,
    }
}

/// One line per place.
fn listed(places: &[Needed]) -> String {
    let mut list = String::new();
    for place in places {
        // Writing to a `String` cannot fail.
        let _ = write!(
            list,
            "\n- {} ({})",
            shown(&place.path),
            if place.write { "read and change" } else { "read" }
        );
    }
    list
}

/// Whether the card offers "always": not for a place the system, the person's keys or what runs later in a repository
/// hold, which are asked about each time (27.2).
fn always_offered(places: &[Needed]) -> bool {
    places.iter().all(|place| {
        !runs_later(&place.path) && seshat_agent_loop::danger::protected(&place.path.to_string_lossy()).is_none()
    })
}

/// The card: the exact places, what is asked of each, why, and how long it may last.
fn card(places: &[Needed], reason: Option<&str>, commands_share: bool) -> Question {
    let reason = reason.map(str::trim);
    let later = places
        .iter()
        .filter(|place| place.write && runs_later(&place.path))
        .count();
    let only_later = later == places.len();
    let asks = if only_later {
        "The agent asks to change what runs later, outside the sandbox:"
    } else if later > 0 {
        "The agent asks for access:"
    } else {
        "The agent asks for access outside the working directory:"
    };
    let why = reason.unwrap_or("A file tool needs it to go on.");
    let mut text = format!("{asks}{}\n\nReason: {why}", listed(places));
    if later > 0 {
        text.push_str(
            "\n\nGit runs its hooks and follows its configuration outside the sandbox, and Seshat follows its \
             instruction files in later turns.",
        );
    }
    let folders: Vec<&PathBuf> = places
        .iter()
        .filter(|place| place.write && place.path.is_dir())
        .map(|place| &place.path)
        .collect();
    let shared = commands_share && !folders.is_empty();
    if shared {
        text.push_str("\n\nWhile this lasts, commands of every conversation can write there.");
    }
    let mut options = vec![
        QuestionOption::new(TURN, "Until this turn ends"),
        QuestionOption::new(CONVERSATION, "Until this conversation is deleted or the app closes"),
    ];
    if always_offered(places) {
        options.push(QuestionOption::new(ALWAYS, "Until you take it back in the settings"));
    }
    options.push(QuestionOption::new(
        DENY,
        if only_later {
            "It stays as it is"
        } else {
            "Nothing more than now"
        },
    ));
    let authorization = Authorization::Places {
        places: places
            .iter()
            .map(|place| AskedPlace::new(shown(&place.path), place.write))
            .collect(),
        reason: reason.map(str::to_owned),
        runs_later: later > 0,
        shared,
    };
    Question::new("Access", text, options).authorizing(authorization)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn always_is_never_offered_for_what_runs_later_or_is_protected() {
        let dir = tempfile::tempdir().unwrap();
        let at = |path: PathBuf| Needed { path, write: true };
        assert!(always_offered(&[at(dir.path().join("notes.txt"))]));
        assert!(!always_offered(&[at(dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-commit"))]));
        assert!(!always_offered(&[at(dir.path().join(".ssh").join("config"))]));
    }

    #[tokio::test]
    async fn full_access_grants_an_ordinary_place_without_a_question_but_asks_about_a_protected_one() {
        let dir = tempfile::tempdir().unwrap();
        let other = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(other.join("notes.txt"), "x").unwrap();
        let files = FileStates::default();
        let person = AskPerson {
            asking: Arc::default(),
            commands_share: false,
            sidecar: None,
            always: Arc::new(crate::permissions::always_places::AlwaysPlaces::in_memory()),
            grant_without_asking: true,
        };
        let nobody = seshat_core_human::ScriptedHuman::new([]);
        let cancel = CancellationToken::new();
        let ordinary = [Needed {
            path: other.join("notes.txt"),
            write: true,
        }];
        let granted = person.allow(&files, &ordinary, None, &nobody, &cancel).await;
        assert!(matches!(granted, Ok(Allowed::Conversation)), "{granted:?}");
        assert!(files.allows(&ordinary[0].path, true), "granted for the conversation");

        let hook = [Needed {
            path: other.join(".git").join("hooks").join("pre-commit"),
            write: true,
        }];
        let asked = person.allow(&files, &hook, None, &nobody, &cancel).await;
        assert!(
            asked.is_err(),
            "what runs later is still asked about, and nobody answered"
        );
        assert!(!files.allows(&hook[0].path, true));
    }

    #[test]
    fn the_card_says_what_it_authorizes_in_the_order_of_its_choices() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_path_buf();
        let file = folder.join("notes.txt");
        let places = [
            Needed {
                path: folder.clone(),
                write: true,
            },
            Needed {
                path: file.clone(),
                write: false,
            },
        ];
        let asked = card(&places, Some(" save the report there "), true);
        let labels: Vec<&str> = asked.options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, [TURN, CONVERSATION, ALWAYS, DENY]);
        assert!(
            asked.question.contains("Reason: save the report there\n"),
            "{}",
            asked.question
        );
        assert_eq!(
            asked.authorization,
            Some(Authorization::Places {
                places: vec![
                    AskedPlace::new(shown(&folder), true),
                    AskedPlace::new(shown(&file), false),
                ],
                reason: Some("save the report there".to_owned()),
                runs_later: false,
                shared: true,
            })
        );

        // A file tool gives no reason of the agent's; a hook runs later; a file alone opens nothing to commands.
        let hook = [Needed {
            path: folder.join(".git").join("hooks").join("pre-commit"),
            write: true,
        }];
        let asked = card(&hook, None, true);
        assert!(
            asked.question.contains("Reason: A file tool needs it to go on."),
            "{}",
            asked.question
        );
        let Some(Authorization::Places {
            reason,
            runs_later,
            shared,
            ..
        }) = asked.authorization
        else {
            panic!("not about places");
        };
        assert_eq!((reason, runs_later, shared), (None, true, false));

        // Commands share nothing outside the sandbox.
        let Some(Authorization::Places { shared, .. }) = card(&places, None, false).authorization else {
            panic!("not about places");
        };
        assert!(!shared);
    }
}
