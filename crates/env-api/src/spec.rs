//! What an environment is asked to be, as data, and the check that a place can really be it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::class::{Capabilities, IsolationClass, Level, NetworkSupport};
use crate::error::{EnvError, Result};
use crate::mount::ProtectedPlaces;

/// Who an environment is for, to be found again and cleaned up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvOwner {
    /// The session it serves.
    pub session: String,
    /// The role, when a role's session.
    #[serde(default)]
    pub role: Option<String>,
    /// The team, when a role's session.
    #[serde(default)]
    pub team: Option<String>,
}

/// What a command may reach on the network.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "hosts")]
pub enum NetworkPolicy {
    /// The host's network, as it is.
    #[default]
    Inherit,
    /// None.
    Deny,
    /// The listed hosts only.
    AllowHosts(Vec<String>),
}

/// Limits on what runs inside. A limit that is set must be enforced by the place, or the environment is refused.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resources {
    /// Cpu, in thousandths of a core.
    #[serde(default)]
    pub cpu_millis: Option<u32>,
    /// Memory, in MiB.
    #[serde(default)]
    pub memory_mb: Option<u64>,
    /// Processes.
    #[serde(default)]
    pub pids: Option<u32>,
    /// Disk, in MiB.
    #[serde(default)]
    pub disk_mb: Option<u64>,
}

/// A folder of the host made visible inside.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mount {
    /// The folder on the host.
    pub host: PathBuf,
    /// Where it appears inside, an absolute path with `/`.
    pub guest: String,
    /// Whether what runs inside may write to it.
    pub writable: bool,
}

/// A named volume: a place the box keeps for itself, that outlives the environment and is found again by its name (a cache of
/// packages, a build folder). Nothing of the host is in it. It is the only way something survives from one session to the
/// next, and a place that has volumes says so in its [`Capabilities`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Volume {
    /// Its name: lowercase letters, digits and `-` (see [`volume_name_ok`]).
    pub name: String,
    /// Where it appears inside, an absolute path with `/`.
    pub guest: String,
    /// Whether what runs inside may write to it.
    pub writable: bool,
}

/// Whether `name` can name a volume: lowercase letters, digits and `-`, at most forty, not starting or ending with `-`.
#[must_use]
pub fn volume_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// How long an environment lives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Persistence {
    /// Gone when its session's turn ends.
    Ephemeral,
    /// Kept with its session.
    #[default]
    Session,
    /// Kept with its session, and given a volume of the project's own, which later sessions of the project find again (see
    /// [`PROJECT_VOLUME_GUEST`]). The box itself is never shared between sessions: only what the volume holds is.
    Project,
}

/// Where the volume of a [`Persistence::Project`] environment appears inside.
pub const PROJECT_VOLUME_GUEST: &str = "/project";

/// The name of the volume of the project whose folder is `workspace`: the same folder, the same volume, whatever the session.
#[must_use]
pub fn project_volume_name(workspace: &std::path::Path) -> String {
    let hash = workspace
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("project-{hash:016x}")
}

/// The whole description of an environment.
///
/// The workspace is mounted (the agent's folder, on the host, shared inside) so that the file tools keep working on the host
/// path; it is the first of the mounts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvSpec {
    /// Who it is for.
    pub owner: EnvOwner,
    /// The profile it was made from, when there is one.
    #[serde(default)]
    pub profile: Option<String>,
    /// The image it starts from, where the place has images.
    #[serde(default)]
    pub image: Option<String>,
    /// The agent's folder.
    pub workspace: Mount,
    /// Other folders made visible.
    #[serde(default)]
    pub mounts: Vec<Mount>,
    /// Named volumes kept apart from the host, that survive the environment.
    #[serde(default)]
    pub volumes: Vec<Volume>,
    /// Limits.
    #[serde(default)]
    pub resources: Resources,
    /// The network.
    #[serde(default)]
    pub network: NetworkPolicy,
    /// How long it lives.
    #[serde(default)]
    pub persistence: Persistence,
    /// Free labels, to find leftovers.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Stopped after this long idle.
    #[serde(default)]
    pub ttl: Option<Duration>,
}

impl EnvSpec {
    /// Every mount, the workspace first.
    pub fn all_mounts(&self) -> impl Iterator<Item = &Mount> {
        std::iter::once(&self.workspace).chain(&self.mounts)
    }

    /// Whether a place with these `capabilities` can be this, and whether the mounts are allowed. A policy the place cannot
    /// enforce is refused, never weakened.
    ///
    /// # Errors
    /// [`EnvError::Unavailable`] when the place cannot be used here, [`EnvError::InvalidSpec`] for a mount that is wrong in
    /// itself, [`EnvError::ProtectedMount`] for a protected place, [`EnvError::Unenforceable`] for a limit or a policy the
    /// place cannot apply.
    pub fn check(&self, capabilities: &Capabilities, protected: &ProtectedPlaces) -> Result<()> {
        if let Err(why) = &capabilities.available {
            return Err(EnvError::Unavailable(why.clone()));
        }
        if self.owner.session.trim().is_empty() {
            return Err(EnvError::InvalidSpec("the session is empty".to_owned()));
        }
        let mut guests: Vec<&str> = Vec::new();
        for mount in self.all_mounts() {
            let host = mount.host.to_string_lossy();
            if host.trim().is_empty() {
                return Err(EnvError::InvalidSpec("a mount has no host folder".to_owned()));
            }
            if !mount.guest.starts_with('/') || mount.guest.contains("..") {
                return Err(EnvError::InvalidSpec(format!(
                    "{} is not an absolute path inside",
                    mount.guest
                )));
            }
            if guests.contains(&mount.guest.as_str()) {
                return Err(EnvError::InvalidSpec(format!(
                    "{} is the target of two mounts",
                    mount.guest
                )));
            }
            guests.push(&mount.guest);
            // Only a place of its own shares folders *into* something: the host and the confined place mount nothing, and
            // what they may touch is the guard's to say (27.1), turn by turn.
            if capabilities.class >= IsolationClass::Container
                && let Some(reason) = protected.check(&host)
            {
                return Err(EnvError::ProtectedMount {
                    path: host.into_owned(),
                    reason,
                });
            }
        }
        if !capabilities.mounts && !self.mounts.is_empty() {
            return Err(unenforceable("mounts besides the workspace"));
        }
        for volume in &self.volumes {
            if !volume_name_ok(&volume.name) {
                return Err(EnvError::InvalidSpec(format!(
                    "`{}` is not a volume name (lowercase letters, digits and `-`)",
                    volume.name
                )));
            }
            if !volume.guest.starts_with('/') || volume.guest.contains("..") {
                return Err(EnvError::InvalidSpec(format!(
                    "{} is not an absolute path inside",
                    volume.guest
                )));
            }
            if guests.contains(&volume.guest.as_str()) {
                return Err(EnvError::InvalidSpec(format!(
                    "{} is the target of two mounts",
                    volume.guest
                )));
            }
            guests.push(&volume.guest);
        }
        if !self.volumes.is_empty() && !capabilities.volumes {
            return Err(unenforceable("named volumes"));
        }
        match &self.network {
            NetworkPolicy::Inherit => {}
            NetworkPolicy::Deny if capabilities.network >= NetworkSupport::OnOff => {}
            NetworkPolicy::AllowHosts(_) if capabilities.network >= NetworkSupport::AllowList => {}
            NetworkPolicy::Deny => return Err(unenforceable("a closed network")),
            NetworkPolicy::AllowHosts(_) => return Err(unenforceable("a list of allowed hosts")),
        }
        let resources = &self.resources;
        for (asked, level, name) in [
            (resources.cpu_millis.is_some(), capabilities.cpu, "a cpu limit"),
            (resources.memory_mb.is_some(), capabilities.memory, "a memory limit"),
            (resources.pids.is_some(), capabilities.pids, "a limit on processes"),
            (resources.disk_mb.is_some(), capabilities.disk, "a disk limit"),
        ] {
            if asked && level != Level::Enforced {
                return Err(unenforceable(name));
            }
        }
        Ok(())
    }
}

fn unenforceable(what: &str) -> EnvError {
    EnvError::Unenforceable { what: what.to_owned() }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{project_volume_name, volume_name_ok};

    #[test]
    fn a_project_volume_is_named_by_the_folder_and_is_a_valid_name() {
        let name = project_volume_name(Path::new("/work/app"));
        assert!(volume_name_ok(&name), "{name}");
        assert_eq!(name, project_volume_name(Path::new("/work/app")));
        assert_ne!(name, project_volume_name(Path::new("/work/other")));
    }
}
