//! Whether the sandbox can work in a project's folder, and the repair of one whose rights are another account's
//! (23.1). The sidecar looks and acts; the host names the folder by its project, never by a path the page gives, and
//! keeps the record of what was repaired, so that it can be undone.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::host::Host;
use crate::sandbox::sandbox_prepare::{Sidecar, Use};
use crate::util::invalid;

/// How long looking at a folder or undoing a repair may take.
const LOOK_LIMIT: Duration = Duration::from_mins(1);
/// How long a repair may take: the person answers Windows' prompt, then the rights reach everything the folder holds.
const REPAIR_LIMIT: Duration = Duration::from_mins(10);

/// What a folder lets the sandbox do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FolderState {
    /// Commands can be confined to it.
    Ready,
    /// The person's account may not change its rights: a repair can give that back.
    NeedsRepair,
    /// Nothing will make it work (it is gone, is no folder, or is too wide).
    Refused,
}

/// A project's folder, as the sandbox sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SandboxFolder {
    /// What it lets the sandbox do.
    pub state: FolderState,
    /// Why it is not ready; empty when it is.
    pub reason: String,
    /// Whether the app repaired it, which it can then undo.
    pub repaired: bool,
    /// Whether it is being prepared, and commands in it wait (23.2).
    pub preparing: bool,
}

/// What came of a repair.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderRepair {
    /// The folder can be used.
    Repaired(SandboxFolder),
    /// The person refused the administrator prompt: nothing changed.
    Declined,
}

/// The state and the reason in the answer of `seshat-sandboxd check`.
fn read_state(answer: &Value) -> seshat_core_types::Result<(FolderState, String)> {
    let state = match answer["state"].as_str() {
        Some("ready") => FolderState::Ready,
        Some("needs_repair") => FolderState::NeedsRepair,
        Some("refused") => FolderState::Refused,
        _ => return Err(invalid("the sandbox program gave an answer this version does not read")),
    };
    Ok((state, answer["reason"].as_str().unwrap_or_default().to_owned()))
}

/// The same folder, however it is written: its parts, so that a separator at the end is no difference, nor on Windows
/// the kind of separator or the case of letters.
fn same_folder(a: &Path, b: &Path) -> bool {
    if !cfg!(windows) {
        return a == b;
    }
    let parts = |path: &Path| -> Vec<String> {
        path.components()
            .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    parts(a) == parts(b)
}

/// Runs `program <verb> <folder>` and reads the line of JSON it answers.
pub(crate) async fn ask(
    program: &Path,
    verb: &str,
    folder: &Path,
    limit: Duration,
) -> seshat_core_types::Result<Value> {
    ask_with(program, verb, folder, &[], limit).await
}

/// As [`ask`], with what `release` is told besides: the folders to leave, and whether the entry goes.
pub(crate) async fn ask_with(
    program: &Path,
    verb: &str,
    folder: &Path,
    more: &[PathBuf],
    limit: Duration,
) -> seshat_core_types::Result<Value> {
    let mut command = tokio::process::Command::new(program);
    command
        .arg(verb)
        .arg(folder)
        .args(more)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    // No console window flashing up on Windows.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| invalid(format!("the sandbox did not finish `{verb}` in time")))?
        .map_err(|e| invalid(format!("the sandbox program could not run: {e}")))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.lines().rev().find(|line| !line.trim().is_empty());
        return Err(invalid(format!(
            "the sandbox could not `{verb}` this folder: {}",
            said.map_or("it gave no reason", |line| line
                .trim()
                .trim_start_matches("seshat-sandboxd: "))
        )));
    }
    serde_json::from_slice(&output.stdout).map_err(|_| {
        invalid(format!(
            "the sandbox program is too old to `{verb}` a folder: build or update it"
        ))
    })
}

impl Host {
    /// The sidecar to ask, when the sandbox is on.
    fn folder_program(&self) -> seshat_core_types::Result<Option<PathBuf>> {
        let settings = self.sandbox_settings()?;
        Ok(settings.program.filter(|_| settings.enabled))
    }

    /// The sidecar at `program`, as what prepares folders.
    fn folders(&self, program: PathBuf) -> seshat_core_types::Result<Arc<Sidecar>> {
        Ok(Arc::new(Sidecar {
            program,
            capability_sid: self.sandbox_settings()?.capability_sid,
        }))
    }

    fn project_folder(&self, project: &str) -> seshat_core_types::Result<PathBuf> {
        let found = self.projects.get(project)?;
        found
            .map(|project| project.path)
            .ok_or_else(|| invalid(format!("there is no project `{project}`")))
    }

    async fn look(&self, program: &Path, folder: &Path) -> seshat_core_types::Result<SandboxFolder> {
        let (state, reason) = read_state(&ask(program, "check", folder, LOOK_LIMIT).await?)?;
        let repaired = self
            .sandbox_settings()?
            .repaired
            .iter()
            .any(|done| same_folder(done, folder));
        Ok(SandboxFolder {
            state,
            reason,
            repaired,
            preparing: self.preparations.preparing(folder),
        })
    }

    /// What the sandbox can do in the folder of `project`; `None` when commands do not run in a sandbox.
    ///
    /// # Errors
    /// There is no such project, or the sidecar cannot be asked.
    pub async fn sandbox_folder(&self, project: &str) -> seshat_core_types::Result<Option<SandboxFolder>> {
        let folder = self.project_folder(project)?;
        match self.folder_program()? {
            Some(program) => self.look(&program, &folder).await.map(Some),
            None => Ok(None),
        }
    }

    /// Starts preparing the folder of `project`, so that its commands do not wait for it, and answers the folder as
    /// it is meanwhile; `None` when commands do not run in a sandbox.
    ///
    /// # Errors
    /// There is no such project, or the sidecar cannot be asked.
    pub async fn sandbox_prepare_project(&self, project: &str) -> seshat_core_types::Result<Option<SandboxFolder>> {
        let folder = self.project_folder(project)?;
        let Some(program) = self.folder_program()? else {
            return Ok(None);
        };
        // The channel is for commands, which wait on their own; the preparation goes on without a listener.
        drop(
            self.preparations
                .start(self.folders(program.clone())?, &folder, Use::Work),
        );
        self.look(&program, &folder).await.map(Some)
    }

    /// Repairs the folder of `project` when it needs it, which asks the person through Windows' administrator prompt,
    /// and keeps the record of it.
    ///
    /// # Errors
    /// The sandbox is off, there is no such project, nothing can repair the folder, or the repair did not work.
    pub async fn sandbox_repair(&self, project: &str) -> seshat_core_types::Result<FolderRepair> {
        let folder = self.project_folder(project)?;
        let Some(program) = self.folder_program()? else {
            return Err(invalid(
                "commands do not run in a sandbox here: there is nothing to repair",
            ));
        };
        let before = self.look(&program, &folder).await?;
        match before.state {
            FolderState::Ready => return Ok(FolderRepair::Repaired(before)),
            FolderState::Refused => return Err(invalid(format!("this folder cannot be repaired: {}", before.reason))),
            FolderState::NeedsRepair => {}
        }
        let answer = ask(&program, "repair", &folder, REPAIR_LIMIT).await?;
        match answer["state"].as_str() {
            Some("declined") => return Ok(FolderRepair::Declined),
            Some("repaired") => {}
            _ => return Err(invalid("the sandbox program gave an answer this version does not read")),
        }
        // Read again: the person may have changed the settings while the prompt waited.
        let mut settings = self.sandbox_settings()?;
        if !settings.repaired.iter().any(|done| same_folder(done, &folder)) {
            settings.repaired.push(folder.clone());
            self.set_sandbox_settings(&settings)?;
        }
        // Prepared at once, so that the first command after a repair does not wait for it.
        drop(
            self.preparations
                .start(self.folders(program.clone())?, &folder, Use::Work),
        );
        self.look(&program, &folder).await.map(FolderRepair::Repaired)
    }

    /// Takes back the repair of the folder of `project`. Only a folder this app repaired: anywhere else, the entry it
    /// would remove is one the person has for another reason.
    ///
    /// # Errors
    /// The folder was not repaired here, or its rights could not be put back.
    pub async fn sandbox_unrepair(&self, project: &str) -> seshat_core_types::Result<()> {
        let folder = self.project_folder(project)?;
        let mut settings = self.sandbox_settings()?;
        if !settings.repaired.iter().any(|done| same_folder(done, &folder)) {
            return Err(invalid("this folder was not repaired here"));
        }
        let Some(program) = settings.program.clone() else {
            return Err(invalid(
                "the sandbox program is not set: it is needed to undo the repair",
            ));
        };
        ask(&program, "unrepair", &folder, LOOK_LIMIT).await?;
        settings.repaired.retain(|done| !same_folder(done, &folder));
        self.set_sandbox_settings(&settings)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{FolderState, read_state, same_folder};

    #[test]
    fn the_sidecars_answer_is_read_and_an_unknown_one_refused() {
        assert_eq!(
            read_state(&json!({"state": "ready"})).unwrap(),
            (FolderState::Ready, String::new())
        );
        assert_eq!(
            read_state(&json!({"state": "needs_repair", "reason": "another account owns it"})).unwrap(),
            (FolderState::NeedsRepair, "another account owns it".to_owned())
        );
        assert_eq!(
            read_state(&json!({"state": "refused", "reason": "a drive"})).unwrap().0,
            FolderState::Refused
        );
        assert!(read_state(&json!({"state": "maybe"})).is_err());
        assert!(read_state(&json!({})).is_err());
    }

    #[test]
    fn a_folder_is_known_again_however_windows_writes_it() {
        assert!(same_folder(Path::new("/a/b"), Path::new("/a/b")));
        assert!(same_folder(Path::new("/a/b/"), Path::new("/a/b")));
        assert!(!same_folder(Path::new("/a/b"), Path::new("/a/bc")));
        for other in ["d:/work/app", r"D:\Work\App\"] {
            assert_eq!(
                same_folder(Path::new("D:/Work/App"), Path::new(other)),
                cfg!(windows),
                "{other}"
            );
        }
    }
}
