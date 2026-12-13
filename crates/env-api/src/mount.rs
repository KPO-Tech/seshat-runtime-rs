//! Places no environment may see, whatever a profile says.

/// Folders of keys and credentials, by name, wherever they are.
const KEY_FOLDERS: &[&str] = &[".ssh", ".gnupg", ".aws", ".kube", ".azure"];
/// Files of credentials, by name.
const KEY_FILES: &[&str] = &[".netrc", "_netrc", ".git-credentials"];
/// Sockets that give the root of the machine to whoever holds them.
const SOCKETS: &[&str] = &["docker.sock", "podman.sock", "containerd.sock", "docker_engine"];
/// System folders: the first folder of an absolute path.
const SYSTEM_ROOTS: &[&str] = &[
    "etc", "proc", "sys", "dev", "boot", "bin", "sbin", "lib", "lib32", "lib64", "usr", "run",
];
/// System folders on Windows, after the drive.
const WINDOWS_ROOTS: &[&str] = &["windows", "program files", "program files (x86)", "programdata"];

/// The places no mount may reach: the built-in ones, and the ones the host adds (its own data folder).
///
/// A mount is refused when it is one of them, is under one, or (for the folders the host adds) holds one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProtectedPlaces {
    added: Vec<String>,
}

fn normal(path: &str) -> String {
    let mut text = path.replace('\\', "/").to_lowercase();
    if let Some(rest) = text.strip_prefix("//?/") {
        text = rest.to_owned();
    }
    while text.len() > 1 && text.ends_with('/') {
        text.pop();
    }
    text
}

impl ProtectedPlaces {
    /// The built-in places only.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a folder or a file that stays out of every environment, with all it holds.
    #[must_use]
    pub fn with_place(mut self, path: &str) -> Self {
        let place = normal(path);
        if !place.is_empty() {
            self.added.push(place);
        }
        self
    }

    /// Why `path` may not be mounted, or `None`.
    #[must_use]
    pub fn check(&self, path: &str) -> Option<String> {
        let path = normal(path);
        if path.is_empty() || path == "/" {
            return Some("it is the whole file system".to_owned());
        }
        for place in &self.added {
            if path == *place || path.starts_with(&format!("{place}/")) {
                return Some(format!("it is under {place}, which the host keeps apart"));
            }
            if place.starts_with(&format!("{}/", path.trim_end_matches('/'))) {
                return Some(format!("it holds {place}, which the host keeps apart"));
            }
        }
        let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        if let Some(part) = parts.iter().find(|part| KEY_FOLDERS.contains(part)) {
            return Some(format!("{part} holds keys"));
        }
        if let Some(part) = parts.iter().find(|part| KEY_FILES.contains(part)) {
            return Some(format!("{part} holds credentials"));
        }
        if let Some(part) = parts.iter().find(|part| SOCKETS.contains(part)) {
            return Some(format!("{part} gives control of the machine"));
        }
        // `/var/run` is where the sockets usually are; the rest of `/var` is not a system folder here.
        if parts.first() == Some(&"var") && parts.get(1) == Some(&"run") {
            return Some("/var/run holds the system's sockets".to_owned());
        }
        if path.starts_with('/') && parts.first().is_some_and(|first| SYSTEM_ROOTS.contains(first)) {
            return Some(format!("/{} is a system folder", parts[0]));
        }
        let drive = path.as_bytes().get(1) == Some(&b':');
        if drive && parts.get(1).is_some_and(|first| WINDOWS_ROOTS.contains(first)) {
            return Some(format!("{} is a system folder", parts[1]));
        }
        if drive && parts.len() <= 1 {
            return Some("it is a whole drive".to_owned());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::ProtectedPlaces;

    #[test]
    fn keys_sockets_and_system_folders_are_refused() {
        let places = ProtectedPlaces::new();
        for path in [
            "/",
            "/home/ada/.ssh",
            "/home/ada/.ssh/id_ed25519",
            "C:\\Users\\Ada\\.aws",
            "/var/run/docker.sock",
            "/run/user/1000/podman/podman.sock",
            "//./pipe/docker_engine",
            "/etc",
            "/etc/passwd",
            "/proc/1",
            "C:\\Windows\\System32",
            "c:/program files/app",
            "C:\\",
            "/home/ada/.netrc",
        ] {
            assert!(places.check(path).is_some(), "{path} should be refused");
        }
    }

    #[test]
    fn a_project_folder_is_not() {
        let places = ProtectedPlaces::new();
        for path in [
            "/home/ada/code/app",
            "C:\\Users\\Ada\\code\\app",
            "/tmp/work",
            "/var/lib/projects/app",
            "/srv/app",
        ] {
            assert_eq!(places.check(path), None, "{path} should be allowed");
        }
    }

    #[test]
    fn a_place_the_host_adds_is_refused_above_and_below() {
        let places = ProtectedPlaces::new().with_place("/home/ada/.seshat-rs");
        assert!(places.check("/home/ada/.seshat-rs").is_some());
        assert!(places.check("/home/ada/.seshat-rs/data/teams.json").is_some());
        assert!(places.check("/home/ada").is_some(), "a folder that holds it");
        assert_eq!(places.check("/home/ada/.seshat-rs-other"), None);
        assert_eq!(places.check("/home/ada/code"), None);
    }
}
