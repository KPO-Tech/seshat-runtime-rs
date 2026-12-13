//! The gate for full access (phase 31, E8): a mode that asks about nothing is allowed only in a box that holds.

use crate::class::{Enforcement, IsolationClass, Level};
use crate::error::{EnvError, Result};
use crate::mount::ProtectedPlaces;
use crate::spec::EnvSpec;

/// Whether an environment may run with full access.
///
/// It reads what the place *reports* it applies (`enforcement`), never what a profile asked for: the class must be at least
/// a container, the host's files outside the mounts must be out of reach, and none of the mounts (the workspace included)
/// may be a protected place, whatever the class says. A refusal says why, and nothing is weakened to let it pass.
///
/// What leaves the box (a mount outside the profile, a change to the network list, a secret, an export) keeps its own card in
/// every mode: this gate is about where the commands run, not about those.
///
/// # Errors
/// [`EnvError::FullAccessRefused`] with the reason.
pub fn check_full_access(enforcement: &Enforcement, spec: &EnvSpec, protected: &ProtectedPlaces) -> Result<()> {
    if enforcement.class < IsolationClass::Container {
        return Err(EnvError::FullAccessRefused(format!(
            "this place is of class {:?}, and full access needs at least a container",
            enforcement.class
        )));
    }
    if enforcement.filesystem != Level::Enforced {
        return Err(EnvError::FullAccessRefused(
            "this place does not keep the host's files out of reach".to_owned(),
        ));
    }
    for mount in spec.all_mounts() {
        let host = mount.host.to_string_lossy();
        if let Some(reason) = protected.check(&host) {
            return Err(EnvError::FullAccessRefused(format!(
                "{host} is mounted and it cannot be: {reason}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use super::*;
    use crate::spec::{EnvOwner, Mount, NetworkPolicy, Persistence, Resources};

    fn spec(workspace: &str, extra: &[&str]) -> EnvSpec {
        let mount = |host: &str, guest: &str| Mount {
            host: PathBuf::from(host),
            guest: guest.to_owned(),
            writable: true,
        };
        EnvSpec {
            owner: EnvOwner {
                session: "s".into(),
                role: None,
                team: None,
            },
            profile: None,
            image: None,
            workspace: mount(workspace, "/workspace"),
            mounts: extra
                .iter()
                .enumerate()
                .map(|(i, host)| mount(host, &format!("/m{i}")))
                .collect(),
            volumes: Vec::new(),
            resources: Resources::default(),
            network: NetworkPolicy::Inherit,
            persistence: Persistence::Session,
            labels: BTreeMap::new(),
            ttl: None,
        }
    }

    fn reported(class: IsolationClass, filesystem: Level) -> Enforcement {
        Enforcement {
            class,
            filesystem,
            network: Level::Unsupported,
            pids: Level::Unsupported,
            memory: Level::Unsupported,
            cpu: Level::Unsupported,
            disk: Level::Unsupported,
            reasons: Vec::new(),
        }
    }

    #[test]
    fn only_a_class_of_container_or_more_passes() {
        let (spec, protected) = (spec("/work/app", &[]), ProtectedPlaces::new());
        for class in [IsolationClass::Host, IsolationClass::Confined] {
            let refused = check_full_access(&reported(class, Level::Enforced), &spec, &protected).unwrap_err();
            assert!(matches!(refused, EnvError::FullAccessRefused(_)), "{class:?}");
        }
        for class in [
            IsolationClass::Container,
            IsolationClass::MicroVm,
            IsolationClass::Remote,
        ] {
            assert!(
                check_full_access(&reported(class, Level::Enforced), &spec, &protected).is_ok(),
                "{class:?}"
            );
        }
    }

    #[test]
    fn a_place_that_does_not_report_its_files_kept_out_is_refused() {
        let spec = spec("/work/app", &[]);
        for level in [Level::Unsupported, Level::Advisory] {
            assert!(
                check_full_access(
                    &reported(IsolationClass::Container, level),
                    &spec,
                    &ProtectedPlaces::new()
                )
                .is_err(),
                "{level:?}"
            );
        }
    }

    #[test]
    fn a_protected_place_mounted_anywhere_refuses_it() {
        let protected = ProtectedPlaces::new().with_place("/data/seshat");
        let box_ = reported(IsolationClass::Container, Level::Enforced);
        for (workspace, extra) in [
            ("/data/seshat", vec![]),
            ("/work/app", vec!["/home/me/.ssh"]),
            ("/work/app", vec!["/data/seshat/teams"]),
            ("/var/run/docker.sock", vec![]),
        ] {
            let refused = check_full_access(&box_, &self::spec(workspace, &extra), &protected).unwrap_err();
            assert!(
                refused.to_string().contains("cannot be"),
                "{workspace} {extra:?}: {refused}"
            );
        }
        assert!(check_full_access(&box_, &self::spec("/work/app", &["/work/data"]), &protected).is_ok());
    }
}
