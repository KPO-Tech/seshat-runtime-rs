//! The seam to the program that runs micro-VMs. The place talks to [`Vmm`]; [`crate::MsbCli`] is the one that drives the
//! `msb` program, and tests use a fake.

use std::future::Future;
use std::pin::Pin;

/// A refusal or a failure of the program that runs micro-VMs, in its own words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct VmError(pub String);

/// The future a [`Vmm`] returns.
pub type VmFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, VmError>> + Send + 'a>>;

/// What the program says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VmmInfo {
    /// Its version, as it printed it.
    pub version: String,
}

/// Everything a micro-VM is made of. The place builds it from an `EnvSpec`; the program turns it into its own arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VmSpec {
    /// Its name, unique on this machine.
    pub name: String,
    /// The image it boots.
    pub image: String,
    /// Virtual cpus (whole ones: a micro-VM does not share a fraction).
    pub cpus: Option<u8>,
    /// Memory, in MiB.
    pub memory_mb: Option<u64>,
    /// Host folders shared in: host path, guest path, writable.
    pub shared: Vec<(String, String, bool)>,
    /// Named volumes mounted: volume name, guest path, writable.
    pub volumes: Vec<(String, String, bool)>,
    /// Labels, to find what a crash left behind.
    pub labels: Vec<(String, String)>,
    /// No traffic leaves the machine.
    pub no_network: bool,
    /// Only these destinations are reachable (rules of the program, see [`crate::allow_rules`]); empty means no list.
    pub allow: Vec<String>,
    /// The user the commands run as.
    pub user: Option<String>,
}

/// The program that runs micro-VMs. Creating one boots it; `start` boots it again after a `stop`.
pub trait Vmm: Send + Sync {
    /// Whether the program is there and answers.
    fn probe(&self) -> VmFuture<'_, VmmInfo>;
    /// Makes the micro-VM and boots it.
    fn create<'a>(&'a self, spec: &'a VmSpec) -> VmFuture<'a, ()>;
    /// Boots one that was stopped.
    fn start<'a>(&'a self, name: &'a str) -> VmFuture<'a, ()>;
    /// Stops it; its disk stays.
    fn stop<'a>(&'a self, name: &'a str) -> VmFuture<'a, ()>;
    /// Removes it, with its disk.
    fn remove<'a>(&'a self, name: &'a str) -> VmFuture<'a, ()>;
    /// The names of the micro-VMs that carry `label` (`key=value`).
    fn list_by_label<'a>(&'a self, label: &'a str) -> VmFuture<'a, Vec<String>>;
}
