//! Putting the micro-VM program in place: a pinned release of Microsandbox, downloaded through the host's own egress client
//! (so the host's network policy applies), checked against a SHA-256 written here, and installed in a folder of the host.
//!
//! Pinned on purpose: the program runs with the user's rights and boots machines, so nothing is fetched that this code has
//! not named, and a file that differs from its checksum is deleted. Only the platforms tried are listed (Windows and Linux, both
//! `x86_64`); for any other the person installs `msb` themselves and the place finds it on the `PATH`.

use std::path::{Path, PathBuf};
#[cfg(test)]
use std::time::Duration;

use futures_util::StreamExt as _;
use seshat_env_api::EnvError;
use seshat_model_download::{DownloadRequest, Downloader, Progress};

/// The release these checksums belong to.
pub const VERSION: &str = "v0.8.4";

const BASE: &str = "https://github.com/superradcompany/microsandbox/releases/download";

/// One file of a release: where it comes from, what it must hash to, and the name it has once installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Artifact {
    /// The name of the asset in the release.
    pub asset: &'static str,
    /// Its SHA-256, in hexadecimal.
    pub sha256: &'static str,
    /// Where it is installed, under the install folder (the program looks for its library by this place and name).
    pub installed_as: &'static str,
}

/// The files of the release for a platform (`std::env::consts::OS` and `ARCH`), or `None` when it was not tried.
#[must_use]
pub fn artifacts_for(os: &str, arch: &str) -> Option<&'static [Artifact]> {
    match (os, arch) {
        ("windows", "x86_64") => Some(&[
            Artifact {
                asset: "msb-windows-x86_64.exe",
                sha256: "63fbe0c09ca0b0594c0b01872b436cf470f547741ac4dac41cd337be5fd8f6ca",
                installed_as: "msb.exe",
            },
            Artifact {
                asset: "libkrunfw-windows-x86_64.dll",
                sha256: "04eac3fee2fb6ad851a0f2555f4aeffc3e0b89bca472a9ada60773edf0051426",
                installed_as: "libkrunfw.dll",
            },
        ]),
        // The layout of the official installer: the program in `bin`, its library in `lib` beside it.
        ("linux", "x86_64") => Some(&[
            Artifact {
                asset: "msb-linux-x86_64",
                sha256: "bf62cd2341690ae109d95f43dc1e7fffc5c2848710e28c40556e51d9e97b430a",
                installed_as: "bin/msb",
            },
            Artifact {
                asset: "libkrunfw-linux-x86_64.so",
                sha256: "2b7ac057570c7b83ea418ddb88e5b6f1767427c3bf341837cc47123fdc83e161",
                installed_as: "lib/libkrunfw.so.5.6.1",
            },
        ]),
        _ => None,
    }
}

/// The program as it is once installed in `dir` for `os`.
#[must_use]
pub fn program_in(dir: &Path, os: &str) -> PathBuf {
    match os {
        "windows" => dir.join("msb.exe"),
        _ => dir.join("bin").join("msb"),
    }
}

/// The program in `dir` when it is there, whole: the program and every file it needs.
#[must_use]
pub fn installed(dir: &Path, os: &str, arch: &str) -> Option<PathBuf> {
    let files = artifacts_for(os, arch)?;
    files
        .iter()
        .all(|file| dir.join(file.installed_as).is_file())
        .then(|| program_in(dir, os))
}

/// Downloads the release for this platform into `dir` and returns the program. A file already there with the right
/// checksum is not fetched again.
///
/// # Errors
/// [`EnvError::Unsupported`] when the platform was not tried, [`EnvError::Unavailable`] when a download fails or a file does
/// not match its checksum (it is deleted, and nothing is installed).
pub async fn install(dir: &Path, downloader: &Downloader, os: &str, arch: &str) -> Result<PathBuf, EnvError> {
    let files = artifacts_for(os, arch).ok_or_else(|| EnvError::Unsupported {
        operation: "install the micro-VM program",
        backend: format!("{os}-{arch}"),
    })?;
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|error| EnvError::Unavailable(format!("cannot make {}: {error}", dir.display())))?;
    for file in files {
        let dest = dir.join(file.installed_as);
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| EnvError::Unavailable(format!("cannot make {}: {error}", parent.display())))?;
        }
        if let Ok(have) = seshat_model_download::sha256_of(&dest).await
            && have == file.sha256
        {
            continue;
        }
        let request = DownloadRequest::new(format!("{BASE}/{VERSION}/{}", file.asset), &dest).with_sha256(file.sha256);
        let mut download = downloader.start(request);
        while let Some(step) = download.next().await {
            if let Progress::Done { verified: false, .. } =
                step.map_err(|error| EnvError::Unavailable(format!("downloading {}: {error}", file.asset)))?
            {
                return Err(EnvError::Unavailable(format!("{} was not checked", file.asset)));
            }
        }
        make_executable(&dest);
    }
    Ok(program_in(dir, os))
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
}

#[cfg(not(unix))]
fn make_executable(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_platforms_that_were_tried_are_listed_and_each_file_has_a_checksum() {
        let files = artifacts_for("windows", "x86_64").unwrap();
        assert_eq!(files.len(), 2);
        for file in files {
            assert_eq!(file.sha256.len(), 64);
            assert!(file.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
        }
        let linux = artifacts_for("linux", "x86_64").unwrap();
        assert_eq!(linux[0].installed_as, "bin/msb");
        assert!(linux[1].installed_as.starts_with("lib/libkrunfw.so."));
        assert!(artifacts_for("macos", "aarch64").is_none());
        assert!(artifacts_for("windows", "aarch64").is_none());
    }

    #[test]
    fn a_folder_with_only_part_of_the_files_is_not_an_install() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(installed(dir.path(), "windows", "x86_64"), None);
        std::fs::write(dir.path().join("msb.exe"), b"x").unwrap();
        assert_eq!(
            installed(dir.path(), "windows", "x86_64"),
            None,
            "the library is missing"
        );
        std::fs::write(dir.path().join("libkrunfw.dll"), b"x").unwrap();
        assert_eq!(
            installed(dir.path(), "windows", "x86_64"),
            Some(dir.path().join("msb.exe"))
        );
        // The Linux layout puts the program and its library in two folders.
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::fs::create_dir_all(dir.path().join("lib")).unwrap();
        std::fs::write(dir.path().join("bin").join("msb"), b"x").unwrap();
        assert_eq!(installed(dir.path(), "linux", "x86_64"), None, "the library is missing");
        std::fs::write(dir.path().join("lib").join("libkrunfw.so.5.6.1"), b"x").unwrap();
        assert_eq!(
            installed(dir.path(), "linux", "x86_64"),
            Some(dir.path().join("bin").join("msb"))
        );
    }

    #[tokio::test]
    async fn a_platform_that_was_not_tried_is_refused_before_anything_is_downloaded() {
        let policy = std::sync::Arc::new(seshat_core_egress::EgressPolicy::allow_all());
        let client = seshat_core_egress::EgressClient::new(policy, Duration::from_secs(1)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let error = install(dir.path(), &Downloader::new(client), "plan9", "mips")
            .await
            .unwrap_err();
        assert!(matches!(error, EnvError::Unsupported { .. }));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
