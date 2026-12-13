//! What a place is, what it can do on this machine, and what it really enforces.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A kind of place. The names are stable: they appear in settings and logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    /// The machine itself.
    Host,
    /// The sandbox of phase 23 (Landlock and seccomp, or a restricted token).
    Confined,
    /// A Docker or Podman container.
    Docker,
    /// A micro virtual machine.
    MicroVm,
    /// A machine run by someone else.
    Remote,
    /// A place made for tests.
    Mock,
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Host => "host",
            Self::Confined => "confined",
            Self::Docker => "docker",
            Self::MicroVm => "micro-vm",
            Self::Remote => "remote",
            Self::Mock => "mock",
        })
    }
}

/// How much of the machine a place shares with what runs in it, from most to least. They compare in that order: the
/// gate for full access asks for at least [`Container`](Self::Container).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationClass {
    /// Everything is shared.
    Host,
    /// The kernel, the processes and the local sockets are shared; reads and writes are limited.
    Confined,
    /// The kernel is shared; the rest is a view of its own.
    Container,
    /// A virtual machine: nothing is shared but chosen mounts.
    MicroVm,
    /// Nothing local.
    Remote,
}

/// How far a limit is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Not applied, and not claimed.
    #[default]
    Unsupported,
    /// Asked of what runs, not forced on it.
    Advisory,
    /// Forced by the place.
    Enforced,
}

/// How much of a network policy a place can apply, from least to most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkSupport {
    /// The network is whatever the host's is.
    #[default]
    None,
    /// All of it or none of it.
    OnOff,
    /// Only listed hosts.
    AllowList,
}

/// What a kind of place can do on this machine, probed once. Never what was asked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
// One yes/no per thing a place can do: a flag each is the honest shape, not a state machine.
#[allow(clippy::struct_excessive_bools)]
pub struct Capabilities {
    /// The isolation class it gives.
    pub class: IsolationClass,
    /// `Ok`, or why it cannot be used here (no daemon, no virtualization).
    pub available: std::result::Result<(), String>,
    /// The network policies it can apply.
    pub network: NetworkSupport,
    /// Whether it can make a folder of the host visible inside.
    pub mounts: bool,
    /// Whether it keeps named volumes that outlive an environment.
    pub volumes: bool,
    /// Whether the processes' count is limited.
    pub pids: Level,
    /// Whether memory is limited.
    pub memory: Level,
    /// Whether cpu time is limited.
    pub cpu: Level,
    /// Whether disk use is limited.
    pub disk: Level,
    /// Whether it can pause and resume.
    pub pause: bool,
    /// Whether it can keep a restore point.
    pub snapshot: bool,
    /// Why some of the above is weaker than it could be, to be shown to the person.
    pub reasons: Vec<String>,
}

impl Capabilities {
    /// The host: everything shared, nothing limited, always available.
    #[must_use]
    pub fn host() -> Self {
        Self {
            class: IsolationClass::Host,
            available: Ok(()),
            network: NetworkSupport::None,
            mounts: true,
            volumes: false,
            pids: Level::Unsupported,
            memory: Level::Unsupported,
            cpu: Level::Unsupported,
            disk: Level::Unsupported,
            pause: false,
            snapshot: false,
            reasons: Vec::new(),
        }
    }
}

/// What a running environment really applies, shown to the person as the sandbox's level is. The gate for full access reads
/// this, never the profile's request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enforcement {
    /// The isolation class.
    pub class: IsolationClass,
    /// Whether the host's files outside the mounts are out of reach.
    pub filesystem: Level,
    /// Whether the network policy is applied.
    pub network: Level,
    /// Processes.
    pub pids: Level,
    /// Memory.
    pub memory: Level,
    /// Cpu time.
    pub cpu: Level,
    /// Disk.
    pub disk: Level,
    /// Why anything is weaker than asked.
    pub reasons: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::{IsolationClass, Level, NetworkSupport};

    #[test]
    fn the_classes_compare_from_the_most_shared_to_the_least() {
        assert!(IsolationClass::Host < IsolationClass::Confined);
        assert!(IsolationClass::Confined < IsolationClass::Container);
        assert!(IsolationClass::Container < IsolationClass::MicroVm);
        assert!(IsolationClass::MicroVm < IsolationClass::Remote);
    }

    #[test]
    fn levels_and_support_compare_from_weakest() {
        assert!(Level::Unsupported < Level::Advisory && Level::Advisory < Level::Enforced);
        assert!(NetworkSupport::None < NetworkSupport::OnOff && NetworkSupport::OnOff < NetworkSupport::AllowList);
    }
}
