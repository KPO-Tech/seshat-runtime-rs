//! `request_permissions` (18.21, 23.4): the agent asks the person for places outside the working directory, to read or to
//! write, for the turn or for the conversation. What the person grants is what the file tools reach and the folders
//! commands may write (`FileStates`). A folder the sandbox keeps unreadable cannot be granted.

use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_human::Human;
use seshat_core_types::ToolSpec;
use seshat_tools_files::fs::{FileStates, Needed};

use crate::permissions::access::{Allowed, AskPerson, Refused, shown};

/// The tool's name. It asks the person itself: no approval comes before its card (24.3).
pub(crate) const REQUEST_PERMISSIONS: &str = "request_permissions";

/// The most places one request names.
const MAX_PATHS: usize = 10;

/// Arguments of `request_permissions`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RequestPermissionsArgs {
    /// The folders or files outside the working directory that are needed (absolute paths, one to ten).
    pub paths: Vec<String>,
    /// `read` (default) or `write`.
    #[serde(default)]
    pub access: Option<String>,
    /// Why, in a sentence the person can judge: what for, and what will be done there.
    pub reason: String,
}

struct RequestPermissions {
    spec: ToolSpec,
    files: FileStates,
    access: Arc<AskPerson>,
}

/// The tool, granting what the person allows to `files`.
pub(crate) fn tool(files: FileStates, access: Arc<AskPerson>) -> Arc<dyn Tool> {
    Arc::new(RequestPermissions {
        spec: ToolSpec::new(
            REQUEST_PERMISSIONS,
            "Ask the person for folders or files outside the working directory, to read or to read and write. A file tool asks on its own when it needs one; use this before a command that writes outside the working directory (commands write only in granted folders, never in a file granted alone), or to ask for several places at once. Name the exact places and say why. If it is denied, do not ask again: find another way or say what cannot be done.",
            json!({
                "type": "object",
                "properties": {
                    "paths": {"type": "array", "items": {"type": "string"}, "description": "The folders or files outside the working directory that are needed (absolute paths, one to ten)."},
                    "access": {"type": "string", "enum": ["read", "write"], "description": "`read` (default) or `write`."},
                    "reason": {"type": "string", "description": "Why, in a sentence the person can judge: what for, and what will be done there."}
                },
                "required": ["paths", "reason"],
                "additionalProperties": false
            }),
        ),
        files,
        access,
    })
}

impl Tool for RequestPermissions {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            match serde_json::from_value::<RequestPermissionsArgs>(input) {
                Ok(args) => self.run(args, ctx).await,
                Err(error) => ToolOutput::error(format!("the arguments are not valid: {error}")),
            }
        })
    }
}

impl RequestPermissions {
    async fn run(&self, args: RequestPermissionsArgs, ctx: &ToolContext) -> ToolOutput {
        let write = match args.access.as_deref().map_or("read", str::trim) {
            "read" | "" => false,
            "write" => true,
            other => return ToolOutput::error(format!("access `{other}`: use read or write")),
        };
        if args.reason.trim().is_empty() {
            return ToolOutput::error("`reason` is needed: the person decides on it");
        }
        if args.paths.is_empty() || args.paths.len() > MAX_PATHS {
            return ToolOutput::error(format!("name one to {MAX_PATHS} places in `paths`"));
        }
        let mut places: Vec<Needed> = Vec::with_capacity(args.paths.len());
        for given in &args.paths {
            let place = PathBuf::from(given.trim());
            if !place.is_absolute() {
                return ToolOutput::error(format!("`{given}` is not an absolute path: name the exact place"));
            }
            // Before the question: the person is not asked for what can never be granted.
            match self.files.grantable(&place) {
                Ok(path) => places.push(Needed { path, write }),
                Err(message) => return ToolOutput::error(format!("{message} (nothing was granted)")),
            }
        }
        let Some(human) = ctx.extension::<Arc<dyn Human>>() else {
            return ToolOutput::error(
                "there is no one to ask in this session: work inside the working directory, or say what you need",
            );
        };
        let allowed = self
            .access
            .allow(&self.files, &places, Some(&args.reason), human.as_ref(), &ctx.cancel)
            .await;
        let lasts = match allowed {
            Ok(Allowed::Turn) => "for this turn",
            Ok(Allowed::Conversation) => "for this conversation",
            Ok(Allowed::Always) => "for good (the person put it on their list of allowed places)",
            Ok(Allowed::Already) => "already",
            Err(Refused::Denied | Refused::DeniedBefore) => {
                return ToolOutput::text(
                    "Denied (or not answered): the places stay out of reach. Do not ask again for them: find another way, or say what cannot be done without them.",
                );
            }
            Err(Refused::Cancelled) => return ToolOutput::error("the run was cancelled before the person answered"),
            Err(Refused::NotGranted(message)) => {
                return ToolOutput::error(format!("{message} (nothing more was granted)"));
            }
        };
        let granted: Vec<String> = places.iter().map(|place| shown(&place.path)).collect();
        ToolOutput::text(format!(
            "Granted {} access {lasts}: {}. Use their absolute paths: the file tools reach these places now{}.",
            if write { "read and write" } else { "read" },
            granted.join(", "),
            if write {
                ", and commands can write in the folders among them"
            } else {
                ""
            }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::access::{CONVERSATION, DENY, TURN};
    use serde_json::json;
    use seshat_agent_tools::{CancellationToken, ToolRegistry};
    use seshat_core_human::Answer;
    use seshat_core_human::{Reply, ScriptedHuman};

    async fn ask(
        files: &FileStates,
        human: ScriptedHuman,
        input: serde_json::Value,
        work: &std::path::Path,
    ) -> ToolOutput {
        let mut registry = ToolRegistry::new();
        // A question of its own each time: what one test answer denied does not answer the next.
        let access = Arc::new(AskPerson {
            asking: Arc::default(),
            commands_share: false,
            sidecar: None,
            always: Arc::new(crate::permissions::always_places::AlwaysPlaces::in_memory()),
            grant_without_asking: false,
        });
        registry.register(tool(files.clone(), access)).unwrap();
        let human: Arc<dyn Human> = Arc::new(human);
        let ctx = ToolContext::new(work, CancellationToken::new()).with_extension(human);
        registry.call("request_permissions", input, &ctx).await
    }

    #[tokio::test]
    async fn the_person_decides_what_the_file_tools_reach_and_for_how_long() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let other = dir.path().join("other");
        std::fs::create_dir(&work).unwrap();
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join("notes.txt"), "outside\n").unwrap();
        let files = FileStates::default();
        let other_path = std::fs::canonicalize(&other).unwrap();
        let outside = other_path.join("notes.txt").display().to_string();

        // Before: outside the working directory.
        assert!(files.resolve(&work, &outside, false).is_err());

        // Denied: still out, and the answer says not to ask again.
        let denied = ask(
            &files,
            ScriptedHuman::new([Answer::Replies(vec![Reply::selected([DENY])])]),
            json!({"paths": [other_path.display().to_string()], "reason": "read the notes"}),
            &work,
        )
        .await;
        assert!(
            !denied.is_error && denied.text_content().contains("Denied"),
            "{}",
            denied.text_content()
        );
        assert!(files.resolve(&work, &outside, false).is_err());

        // Granted for the turn, reading: the read goes through, the write does not; the next turn starts without it.
        let granted = ask(
            &files,
            ScriptedHuman::new([Answer::Replies(vec![Reply::selected([TURN])])]),
            json!({"paths": [other_path.display().to_string()], "reason": "read the notes"}),
            &work,
        )
        .await;
        assert!(
            !granted.is_error && granted.text_content().contains("Granted read access for this turn:"),
            "{}",
            granted.text_content()
        );
        assert!(files.resolve(&work, &outside, false).is_ok());
        let refused = files.resolve(&work, &outside, true).unwrap_err();
        assert!(refused.contains("reading only"), "{refused}");
        files.end_turn();
        assert!(files.resolve(&work, &outside, false).is_err());

        // Granted for the session, writing: it lasts past a turn.
        let session = ask(
            &files,
            ScriptedHuman::new([Answer::Replies(vec![Reply::selected([CONVERSATION])])]),
            json!({"paths": [other_path.display().to_string()], "access": "write", "reason": "save the report there"}),
            &work,
        )
        .await;
        assert!(!session.is_error, "{}", session.text_content());
        files.end_turn();
        assert!(files.resolve(&work, &outside, true).is_ok());

        // A relative path, a missing one, a missing reason and nobody to ask are refused with the reason.
        for (input, expect) in [
            (json!({"paths": ["notes.txt"], "reason": "x"}), "not an absolute path"),
            (
                json!({"paths": [other.join("none").display().to_string()], "reason": "x"}),
                "does not exist",
            ),
            (
                json!({"paths": [other_path.display().to_string()], "reason": " "}),
                "`reason` is needed",
            ),
            (
                json!({"paths": [other_path.display().to_string()], "access": "delete", "reason": "x"}),
                "use read or write",
            ),
        ] {
            let refused = ask(&files, ScriptedHuman::new([]), input, &work).await;
            assert!(
                refused.is_error && refused.text_content().contains(expect),
                "{expect}: {}",
                refused.text_content()
            );
        }
    }

    #[tokio::test]
    async fn a_folder_kept_out_of_reach_cannot_be_granted() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret");
        std::fs::create_dir(&secret).unwrap();
        let files = FileStates::default().denying(vec![secret.clone()]);
        let human = ScriptedHuman::new([Answer::Replies(vec![Reply::selected([CONVERSATION])])]);
        let out = ask(
            &files,
            human,
            json!({"paths": [secret.display().to_string()], "reason": "look"}),
            dir.path(),
        )
        .await;
        assert!(
            out.is_error && out.text_content().contains("kept out of reach"),
            "{}",
            out.text_content()
        );
        assert!(files.granted().is_empty());
    }
}
