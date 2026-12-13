//! Profiles: what an isolated place is made from, kept as data (E4).
//!
//! A profile names the kinds of place it may run on, an image pinned by its digest, the network, the limits and the
//! folders it mounts. It is checked when it is loaded, so a role that names one never starts a place from a wrong one: an
//! image that is not pinned, from a registry nobody allowed, a mount of a protected place, a network list that is not
//! one, are refused with the reason.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::class::BackendKind;
use crate::error::{EnvError, Result};
use crate::mount::ProtectedPlaces;
use crate::spec::{EnvOwner, EnvSpec, Mount, NetworkPolicy, Persistence, Resources, Volume, volume_name_ok};

/// The most a profile's id may hold.
const ID_MAX: usize = 40;

/// A place made from data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvProfile {
    /// Its id: lowercase letters, digits and `-`.
    pub id: String,
    /// What it is called.
    pub title: String,
    /// What it is for.
    #[serde(default)]
    pub description: String,
    /// Which kinds of place may run it, in the order they are tried. Never the host or the confined place.
    pub backends: Vec<BackendKind>,
    /// The image, pinned by its digest (`registry/name@sha256:...`). Empty until the host has an image of its own for it.
    #[serde(default)]
    pub image: Option<String>,
    /// The network.
    #[serde(default)]
    pub network: NetworkPolicy,
    /// The limits.
    #[serde(default)]
    pub resources: Resources,
    /// Folders of the host it shows inside, besides the workspace.
    #[serde(default)]
    pub mounts: Vec<Mount>,
    /// Named volumes it keeps (a cache of packages, a build folder), that outlive its environments.
    #[serde(default)]
    pub volumes: Vec<Volume>,
    /// How long it lives.
    #[serde(default)]
    pub persistence: Persistence,
    /// Stopped after this many seconds idle.
    #[serde(default)]
    pub ttl_secs: Option<u64>,
}

/// The image of the bundled `minimal` profile: Alpine Linux 3.22 (a shell and the usual tools of `BusyBox`), the multi-platform
/// index of that tag, pinned by its digest.
pub(crate) const MINIMAL_IMAGE: &str =
    "docker.io/library/alpine@sha256:49340b346798875b5592e5d420241f2f9cfba5f47e62ebb1446a1b34734e898f";

/// The image of the bundled `development` profile: Debian 12 with git, curl and the compilers (`buildpack-deps`), pinned by
/// the digest of its multi-platform index. No language toolchain: a project that needs one names an image of its own.
pub(crate) const DEVELOPMENT_IMAGE: &str =
    "docker.io/library/buildpack-deps@sha256:a6dc188ea7bceef80df11e8a750580c5cc9f4a9a05fa343365b26d8b48109eb3";

/// What a host allows its profiles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfilePolicy {
    /// The registries an image may come from. Empty: no image is allowed yet.
    pub allowed_registries: Vec<String>,
}

fn refused(profile: &str, why: impl std::fmt::Display) -> EnvError {
    EnvError::InvalidSpec(format!("the profile `{profile}`: {why}"))
}

/// The registry an image comes from: what is before the first `/` when it names a host, else Docker Hub.
fn registry_of(image: &str) -> &str {
    match image.split_once('/') {
        Some((first, _)) if first.contains('.') || first.contains(':') || first == "localhost" => first,
        _ => "docker.io",
    }
}

/// Whether `image` ends with `@sha256:` and 64 lowercase hexadecimal digits.
fn pinned(image: &str) -> bool {
    image.rsplit_once("@sha256:").is_some_and(|(name, digest)| {
        !name.is_empty()
            && digest.len() == 64
            && digest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn host_name(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

impl EnvProfile {
    /// Whether this profile is well made, and allowed by the host.
    ///
    /// # Errors
    /// [`EnvError::InvalidSpec`] with the reason, or [`EnvError::ProtectedMount`] for a mount of a protected place.
    pub fn validate(&self, policy: &ProfilePolicy, protected: &ProtectedPlaces) -> Result<()> {
        let id = &self.id;
        if id.is_empty()
            || id.len() > ID_MAX
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(refused(id, "its id is lowercase letters, digits and `-`, up to 40"));
        }
        if self.title.trim().is_empty() || self.title.contains('\n') {
            return Err(refused(id, "it needs a title on one line"));
        }
        if self.backends.is_empty() {
            return Err(refused(id, "it names no kind of place"));
        }
        if let Some(kind) = self
            .backends
            .iter()
            .find(|kind| matches!(kind, BackendKind::Host | BackendKind::Confined))
        {
            return Err(refused(
                id,
                format!("a profile is for a place of its own, not the {kind} place"),
            ));
        }
        if let Some(image) = &self.image {
            if !pinned(image) {
                return Err(refused(
                    id,
                    format!("the image `{image}` is not pinned by a digest (`@sha256:` and 64 hex digits)"),
                ));
            }
            let registry = registry_of(image);
            if !policy.allowed_registries.iter().any(|allowed| allowed == registry) {
                return Err(refused(id, format!("the registry `{registry}` is not allowed")));
            }
        }
        for volume in &self.volumes {
            if !volume_name_ok(&volume.name) {
                return Err(refused(id, format!("`{}` is not a volume name", volume.name)));
            }
            if !volume.guest.starts_with('/') || volume.guest.contains("..") {
                return Err(refused(id, format!("{} is not an absolute path inside", volume.guest)));
            }
        }
        if let NetworkPolicy::AllowHosts(hosts) = &self.network
            && (hosts.is_empty() || !hosts.iter().all(|host| host_name(host)))
        {
            return Err(refused(
                id,
                "a list of allowed hosts needs host names, and at least one",
            ));
        }
        let resources = &self.resources;
        if resources.cpu_millis == Some(0)
            || resources.memory_mb == Some(0)
            || resources.pids == Some(0)
            || resources.disk_mb == Some(0)
        {
            return Err(refused(id, "a limit of zero is not a limit"));
        }
        let mut guests: Vec<&str> = Vec::new();
        for mount in &self.mounts {
            if !mount.guest.starts_with('/')
                || mount.guest.contains("..")
                || mount.guest == "/workspace"
                || guests.contains(&mount.guest.as_str())
            {
                return Err(refused(
                    id,
                    format!("{} is not a free absolute path inside", mount.guest),
                ));
            }
            guests.push(&mount.guest);
            let host = mount.host.to_string_lossy();
            if let Some(reason) = protected.check(&host) {
                return Err(EnvError::ProtectedMount {
                    path: host.into_owned(),
                    reason,
                });
            }
        }
        Ok(())
    }

    /// The specification of an environment of this profile for `owner`, working in `workspace`.
    ///
    /// # Errors
    /// The profile has no image yet.
    pub fn spec(&self, owner: EnvOwner, workspace: Mount) -> Result<EnvSpec> {
        if self.image.is_none() {
            return Err(refused(&self.id, "it has no image yet"));
        }
        Ok(EnvSpec {
            owner,
            profile: Some(self.id.clone()),
            image: self.image.clone(),
            workspace,
            mounts: self.mounts.clone(),
            volumes: self.volumes.clone(),
            resources: self.resources.clone(),
            network: self.network.clone(),
            persistence: self.persistence,
            labels: BTreeMap::new(),
            ttl: self.ttl_secs.map(Duration::from_secs),
        })
    }
}

/// The profiles a host has: the ones that come with it, and the ones the person wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileSet {
    profiles: BTreeMap<String, EnvProfile>,
}

impl ProfileSet {
    /// The two profiles that come with the host: `minimal` (no network) and `development` (the package registries). Each
    /// has a public image, pinned by its digest, until the host has images of its own; the container place is tried first,
    /// the micro-VM place is the one a machine without Docker (a Windows one) gets.
    #[must_use]
    pub fn bundled() -> Self {
        let hosts = [
            "crates.io",
            "index.crates.io",
            "static.crates.io",
            "registry.npmjs.org",
            "pypi.org",
            "files.pythonhosted.org",
            "github.com",
        ];
        let minimal = EnvProfile {
            id: "minimal".into(),
            title: "Minimal".into(),
            description: "A small place with no network, for reading and running what the project already holds."
                .into(),
            backends: vec![BackendKind::Docker, BackendKind::MicroVm],
            image: Some(MINIMAL_IMAGE.to_owned()),
            network: NetworkPolicy::Deny,
            resources: Resources {
                cpu_millis: Some(1000),
                memory_mb: Some(512),
                // No limit on processes: a micro-VM cannot enforce one, and the profile must hold in both places.
                pids: None,
                disk_mb: None,
            },
            mounts: Vec::new(),
            volumes: Vec::new(),
            persistence: Persistence::Session,
            ttl_secs: Some(1800),
        };
        let development = EnvProfile {
            id: "development".into(),
            title: "Development".into(),
            description: "A place to build and test a project, with the network limited to the package registries."
                .into(),
            backends: vec![BackendKind::Docker, BackendKind::MicroVm],
            image: Some(DEVELOPMENT_IMAGE.to_owned()),
            network: NetworkPolicy::AllowHosts(hosts.iter().map(|host| (*host).to_owned()).collect()),
            resources: Resources {
                cpu_millis: Some(2000),
                memory_mb: Some(2048),
                pids: None,
                disk_mb: None,
            },
            mounts: Vec::new(),
            volumes: Vec::new(),
            // Builds and caches are worth keeping from one session to the next: the project's volume holds them.
            persistence: Persistence::Project,
            ttl_secs: Some(3600),
        };
        Self {
            profiles: BTreeMap::from([(minimal.id.clone(), minimal), (development.id.clone(), development)]),
        }
    }

    /// The bundled profiles, and those of the `*.json` files of `dir` (a missing folder holds none). A file holds one
    /// profile whose id is the file's name; one with a bundled id replaces it. A file that is not valid is left out and
    /// named in the second value, with why, so that one bad file does not stop the others.
    #[must_use]
    pub fn load(dir: &Path, policy: &ProfilePolicy, protected: &ProtectedPlaces) -> (Self, Vec<String>) {
        let mut set = Self::bundled();
        let mut problems = Vec::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return (set, problems);
        };
        let mut files: Vec<_> = entries
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .collect();
        files.sort();
        for path in files
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let profile = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| serde_json::from_str::<EnvProfile>(&text).map_err(|e| e.to_string()))
                .and_then(|profile| {
                    if path.file_stem().is_some_and(|stem| *stem == *profile.id) {
                        profile
                            .validate(policy, protected)
                            .map(|()| profile)
                            .map_err(|e| e.to_string())
                    } else {
                        Err(format!("its id `{}` is not the file's name", profile.id))
                    }
                });
            match profile {
                Ok(profile) => {
                    set.profiles.insert(profile.id.clone(), profile);
                }
                Err(why) => problems.push(format!("{name}: {why}")),
            }
        }
        (set, problems)
    }

    /// The profile with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&EnvProfile> {
        self.profiles.get(id)
    }

    /// The profiles, by id.
    pub fn list(&self) -> impl Iterator<Item = &EnvProfile> {
        self.profiles.values()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{EnvProfile, ProfilePolicy, ProfileSet, pinned};
    use crate::class::BackendKind;
    use crate::error::EnvError;
    use crate::mount::ProtectedPlaces;
    use crate::spec::{EnvOwner, Mount, NetworkPolicy};

    const DIGEST: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn policy() -> ProfilePolicy {
        ProfilePolicy {
            allowed_registries: vec!["ghcr.io".into()],
        }
    }

    fn profile() -> EnvProfile {
        EnvProfile {
            image: Some(format!("ghcr.io/seshat/dev@{DIGEST}")),
            ..ProfileSet::bundled().get("development").unwrap().clone()
        }
    }

    fn check(profile: &EnvProfile) -> Result<(), EnvError> {
        profile.validate(&policy(), &ProtectedPlaces::new())
    }

    #[test]
    fn the_bundled_profiles_are_valid_and_each_has_a_pinned_public_image() {
        let set = ProfileSet::bundled();
        assert_eq!(
            set.list().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["development", "minimal"]
        );
        for profile in set.list() {
            let hub = ProfilePolicy {
                allowed_registries: vec!["docker.io".into()],
            };
            profile.validate(&hub, &ProtectedPlaces::new()).unwrap();
            assert!(profile.image.as_deref().is_some_and(pinned), "{}", profile.id);
            assert_eq!(profile.backends, [BackendKind::Docker, BackendKind::MicroVm]);
            let owner = EnvOwner {
                session: "s".into(),
                role: None,
                team: None,
            };
            let workspace = Mount {
                host: PathBuf::from("/work"),
                guest: "/workspace".into(),
                writable: true,
            };
            let spec = profile.spec(owner, workspace).unwrap();
            assert_eq!(spec.profile.as_deref(), Some(profile.id.as_str()));
            assert_eq!(spec.image, profile.image);
        }
    }

    #[test]
    fn a_profile_with_an_image_makes_a_specification() {
        let owner = EnvOwner {
            session: "s".into(),
            role: Some("dev".into()),
            team: None,
        };
        let workspace = Mount {
            host: PathBuf::from("/work"),
            guest: "/workspace".into(),
            writable: true,
        };
        check(&profile()).unwrap();
        let spec = profile().spec(owner, workspace).unwrap();
        assert_eq!(spec.profile.as_deref(), Some("development"));
        assert!(spec.image.is_some_and(|image| image.ends_with(DIGEST)));
        assert_eq!(spec.ttl, Some(std::time::Duration::from_hours(1)));
    }

    #[test]
    fn an_image_that_is_not_pinned_or_not_allowed_is_rejected() {
        for image in [
            "ghcr.io/seshat/dev",
            "ghcr.io/seshat/dev:latest",
            "ghcr.io/seshat/dev@sha256:abc",
            &format!("ghcr.io/seshat/dev@sha256:{}", "G".repeat(64)),
        ] {
            let bad = EnvProfile {
                image: Some(image.to_owned()),
                ..profile()
            };
            assert!(check(&bad).is_err(), "{image}");
        }
        for image in [
            format!("evil.example/seshat/dev@{DIGEST}"),
            format!("seshat/dev@{DIGEST}"),
        ] {
            let bad = EnvProfile {
                image: Some(image.clone()),
                ..profile()
            };
            assert!(check(&bad).unwrap_err().to_string().contains("not allowed"), "{image}");
        }
        let none = ProfilePolicy::default();
        assert!(
            profile().validate(&none, &ProtectedPlaces::new()).is_err(),
            "no registry is allowed until the host names one"
        );
    }

    #[test]
    fn a_forbidden_mount_a_bad_network_or_a_wrong_place_is_rejected() {
        let mut mounted = profile();
        mounted.mounts.push(Mount {
            host: PathBuf::from("/home/ada/.ssh"),
            guest: "/keys".into(),
            writable: false,
        });
        assert!(matches!(check(&mounted), Err(EnvError::ProtectedMount { .. })));
        let mut ok = profile();
        ok.mounts.push(Mount {
            host: PathBuf::from("/home/ada/cache"),
            guest: "/cache".into(),
            writable: true,
        });
        check(&ok).unwrap();
        ok.mounts.push(Mount {
            host: PathBuf::from("/home/ada/other"),
            guest: "/workspace".into(),
            writable: true,
        });
        assert!(check(&ok).is_err(), "the workspace is not a mount to give twice");
        for hosts in [vec![], vec!["not a host".to_owned()], vec!["-bad.com".to_owned()]] {
            let bad = EnvProfile {
                network: NetworkPolicy::AllowHosts(hosts),
                ..profile()
            };
            assert!(check(&bad).is_err());
        }
        for kind in [BackendKind::Host, BackendKind::Confined] {
            assert!(
                check(&EnvProfile {
                    backends: vec![kind],
                    ..profile()
                })
                .is_err()
            );
        }
        assert!(
            check(&EnvProfile {
                backends: Vec::new(),
                ..profile()
            })
            .is_err()
        );
        assert!(
            check(&EnvProfile {
                id: "Dev Box".into(),
                ..profile()
            })
            .is_err()
        );
        let mut zero = profile();
        zero.resources.memory_mb = Some(0);
        assert!(check(&zero).is_err());
    }

    #[test]
    fn a_profile_survives_json_and_a_folder_of_them_is_loaded_with_its_faults_named() {
        let dir = tempfile::tempdir().unwrap();
        let good = profile();
        std::fs::write(
            dir.path().join("development.json"),
            serde_json::to_string(&good).unwrap(),
        )
        .unwrap();
        let mut other = good.clone();
        other.id = "research".into();
        other.title = "Research".into();
        std::fs::write(
            dir.path().join("research.json"),
            serde_json::to_string_pretty(&other).unwrap(),
        )
        .unwrap();
        let mut unpinned = good.clone();
        unpinned.id = "loose".into();
        unpinned.image = Some("ghcr.io/seshat/dev:latest".into());
        std::fs::write(dir.path().join("loose.json"), serde_json::to_string(&unpinned).unwrap()).unwrap();
        std::fs::write(dir.path().join("broken.json"), "{ not json").unwrap();
        std::fs::write(
            dir.path().join("wrongname.json"),
            serde_json::to_string(&other).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.path().join("notes.txt"), "ignored").unwrap();

        let (set, problems) = ProfileSet::load(dir.path(), &policy(), &ProtectedPlaces::new());
        assert_eq!(
            set.list().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["development", "minimal", "research"]
        );
        assert_eq!(
            set.get("development"),
            Some(&good),
            "a file replaces the bundled profile of its id"
        );
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with("loose.json") && p.contains("not pinned"))
        );
        assert!(problems.iter().any(|p| p.starts_with("broken.json")));
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with("wrongname.json") && p.contains("file's name"))
        );
        assert!(set.get("nothing").is_none());

        let (bare, none) = ProfileSet::load(&dir.path().join("missing"), &policy(), &ProtectedPlaces::new());
        assert_eq!(bare, ProfileSet::bundled());
        assert!(none.is_empty());
    }
}
