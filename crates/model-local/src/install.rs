//! Installing llama.cpp from its GitHub releases (15.5): which release, which build for this machine, and unpacking it.
//!
//! llama.cpp publishes prebuilt binaries for every commit (`b12428`): CPU, Vulkan, CUDA, Metal (macOS)... This module reads the
//! release list, offers the builds that suit a machine (recommending one), and unpacks an archive without ever writing outside
//! its folder. Downloading is [`seshat_model_download`]'s job; the host puts the two together.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use reqwest::header::{ACCEPT, HeaderValue, USER_AGENT};
use serde::Deserialize;
use seshat_core_egress::{EgressClient, SendError};
use seshat_core_types::{Error, ErrorKind};

/// The releases of llama.cpp, newest first.
pub const RELEASES_URL: &str = "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=5";

/// One file of a release.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReleaseAsset {
    /// Its file name.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// Where to download it.
    pub url: String,
    /// Its SHA-256, in hexadecimal, when GitHub gives it.
    pub sha256: Option<String>,
}

/// A release and its files.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Release {
    /// Its tag (`b12428`).
    pub tag: String,
    /// Its files.
    pub assets: Vec<ReleaseAsset>,
}

/// What a machine is, as far as choosing a build goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Platform {
    /// `windows`, `linux` or `macos`.
    pub os: String,
    /// `x86_64` or `aarch64`.
    pub arch: String,
    /// The graphics card's maker (`nvidia`, `amd`, `intel`), when there is one.
    pub gpu_vendor: Option<String>,
    /// The newest CUDA the NVIDIA driver supports, as `(major, minor)`.
    pub cuda: Option<(u32, u32)>,
    /// The NVIDIA card's compute capability, as `(major, minor)`: CUDA 13 no longer builds for the oldest cards.
    pub compute: Option<(u32, u32)>,
}

impl Platform {
    /// This machine's operating system and architecture, with no card known.
    #[must_use]
    pub fn current() -> Self {
        Self {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            ..Self::default()
        }
    }
}

/// A build that can be installed: one archive, or two for CUDA (the program and the CUDA runtime it needs).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Choice {
    /// `cuda`, `vulkan`, `cpu` or `metal`.
    pub id: &'static str,
    /// The CUDA version of a CUDA build (`13.5`).
    pub detail: Option<String>,
    /// Its files, the program first.
    pub assets: Vec<ReleaseAsset>,
    /// Whether it is the one to take on this machine.
    pub recommended: bool,
}

impl Choice {
    /// The size to download, in bytes.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.assets.iter().map(|a| a.size).sum()
    }
}

#[derive(Deserialize)]
struct WireRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<WireAsset>,
}

#[derive(Deserialize)]
struct WireAsset {
    name: String,
    #[serde(default)]
    size: u64,
    browser_download_url: String,
    digest: Option<String>,
}

fn parse_releases(body: &[u8]) -> seshat_core_types::Result<Vec<Release>> {
    let wire: Vec<WireRelease> = serde_json::from_slice(body)
        .map_err(|e| Error::new(ErrorKind::Provider, "GitHub answered something unexpected").with_source(e))?;
    Ok(wire
        .into_iter()
        .filter(|r| !r.draft)
        .map(|r| Release {
            tag: r.tag_name,
            assets: r
                .assets
                .into_iter()
                .map(|a| ReleaseAsset {
                    sha256: a
                        .digest
                        .as_deref()
                        .and_then(|d| d.strip_prefix("sha256:"))
                        .map(str::to_owned),
                    name: a.name,
                    size: a.size,
                    url: a.browser_download_url,
                })
                .collect(),
        })
        .collect())
}

/// The newest release that has a build for `platform`. A release is listed before all its files are uploaded (the runtime
/// libraries come first), and some tags carry only a note: those are passed over for the one before.
///
/// # Errors
/// GitHub cannot be reached, answers something unexpected, or no release has a build for this system.
pub async fn latest_release(
    client: &EgressClient,
    url: &str,
    platform: &Platform,
) -> seshat_core_types::Result<Release> {
    let response = client
        .get(url)
        .header(USER_AGENT, HeaderValue::from_static("seshat"))
        .header(ACCEPT, HeaderValue::from_static("application/vnd.github+json"))
        .send()
        .await
        .map_err(|e| match e {
            SendError::Denied(error) => error,
            other => Error::new(ErrorKind::Unavailable, "GitHub could not be reached").with_source(other),
        })?;
    if !response.status().is_success() {
        return Err(Error::new(
            ErrorKind::Provider,
            format!("GitHub answered {} to the list of releases", response.status()),
        ));
    }
    let body = response
        .bytes()
        .await
        .map_err(|e| Error::new(ErrorKind::Unavailable, "GitHub's answer was cut").with_source(e))?;
    pick_release(parse_releases(&body)?, platform)
        .ok_or_else(|| Error::new(ErrorKind::Provider, "no llama.cpp release has a build for this system"))
}

/// The first of `releases` (newest first) that offers a build for `platform`.
fn pick_release(releases: Vec<Release>, platform: &Platform) -> Option<Release> {
    releases.into_iter().find(|r| !choices(r, platform).is_empty())
}

/// `(major, minor)` of `13.5`.
fn version_of(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// The assets of `release` that end in `suffix` and start with `prefix`.
#[cfg(test)]
fn find<'a>(release: &'a Release, prefix: &str, suffix: &str) -> Option<&'a ReleaseAsset> {
    release
        .assets
        .iter()
        .find(|a| a.name.starts_with(prefix) && a.name.ends_with(suffix))
}

fn simple(id: &'static str, release: &Release, middle: &str, ext: &str) -> Option<Choice> {
    let name = format!("llama-{}-bin-{middle}.{ext}", release.tag);
    let asset = release.assets.iter().find(|a| a.name == name)?;
    Some(Choice {
        id,
        detail: None,
        assets: vec![asset.clone()],
        recommended: false,
    })
}

/// The CUDA build to take: the newest one that is not newer than what the driver supports (a build made with a newer CUDA
/// than the driver's cannot run: its code cannot be compiled for the card), and not CUDA 13 for a card older than compute
/// capability 7.5, which it dropped.
fn cuda_choice(release: &Release, platform: &Platform, os_part: &str, ext: &str, arch: &str) -> Option<Choice> {
    let driver = platform.cuda?;
    let old_card = platform.compute.is_some_and(|c| c < (7, 5));
    let program_prefix = format!("llama-{}-bin-{os_part}-cuda-", release.tag);
    let mut best: Option<((u32, u32), String)> = None;
    for asset in &release.assets {
        let Some(rest) = asset.name.strip_prefix(&program_prefix) else {
            continue;
        };
        let Some(version) = rest.strip_suffix(&format!("-{arch}.{ext}")) else {
            continue;
        };
        let Some(parsed) = version_of(version) else { continue };
        if parsed > driver || (old_card && parsed.0 >= 13) {
            continue;
        }
        if best.as_ref().is_none_or(|(b, _)| parsed > *b) {
            best = Some((parsed, version.to_owned()));
        }
    }
    let (_, version) = best?;
    let program = release
        .assets
        .iter()
        .find(|a| a.name == format!("{program_prefix}{version}-{arch}.{ext}"))?;
    // The CUDA runtime comes in its own archive, named with or without the tag.
    let runtime = [
        format!("cudart-llama-bin-{os_part}-cuda-{version}-{arch}.{ext}"),
        format!("cudart-llama-{}-bin-{os_part}-cuda-{version}-{arch}.{ext}", release.tag),
    ]
    .iter()
    .find_map(|name| release.assets.iter().find(|a| &a.name == name))?;
    Some(Choice {
        id: "cuda",
        detail: Some(version),
        assets: vec![program.clone(), runtime.clone()],
        recommended: false,
    })
}

/// The builds that suit `platform`, the one to take marked: CUDA for an NVIDIA card whose driver allows it, else Vulkan for
/// any other card, else the processor build. On a Mac the one build uses the graphics chip (Metal).
#[must_use]
pub fn choices(release: &Release, platform: &Platform) -> Vec<Choice> {
    let x64 = platform.arch == "x86_64";
    let arm = platform.arch == "aarch64";
    let mut found: Vec<Choice> = Vec::new();
    match (platform.os.as_str(), x64, arm) {
        ("windows", true, _) => {
            found.extend(cuda_choice(release, platform, "win", "zip", "x64"));
            found.extend(simple("vulkan", release, "win-vulkan-x64", "zip"));
            found.extend(simple("cpu", release, "win-cpu-x64", "zip"));
        }
        ("windows", _, true) => {
            found.extend(simple("vulkan", release, "win-vulkan-arm64", "zip"));
            found.extend(simple("cpu", release, "win-cpu-arm64", "zip"));
        }
        ("linux", true, _) => {
            found.extend(cuda_choice(release, platform, "ubuntu", "tar.gz", "x64"));
            found.extend(simple("vulkan", release, "ubuntu-vulkan-x64", "tar.gz"));
            found.extend(simple("cpu", release, "ubuntu-x64", "tar.gz"));
        }
        ("linux", _, true) => {
            found.extend(simple("vulkan", release, "ubuntu-vulkan-arm64", "tar.gz"));
            found.extend(simple("cpu", release, "ubuntu-arm64", "tar.gz"));
        }
        ("macos", _, true) => found.extend(simple("metal", release, "macos-arm64", "tar.gz")),
        ("macos", true, _) => found.extend(simple("metal", release, "macos-x64", "tar.gz")),
        _ => {}
    }
    let first_with_gpu = match platform.gpu_vendor.as_deref() {
        Some("nvidia") => ["cuda", "vulkan", "cpu"]
            .iter()
            .find_map(|id| found.iter().position(|c| c.id == *id)),
        Some(_) => ["vulkan", "cpu"]
            .iter()
            .find_map(|id| found.iter().position(|c| c.id == *id)),
        None => ["cpu", "metal", "vulkan"]
            .iter()
            .find_map(|id| found.iter().position(|c| c.id == *id)),
    };
    if let Some(at) = first_with_gpu.or(if found.is_empty() { None } else { Some(0) }) {
        found[at].recommended = true;
    }
    found
}

/// Unpacks `archive` (`.zip` or `.tar.gz`) into `dest`. Nothing is written outside `dest`: a path that climbs out of it is an
/// error. This blocks: call it from a blocking task.
///
/// # Errors
/// The archive cannot be read or holds a path that leaves `dest`.
#[allow(clippy::case_sensitive_file_extension_comparisons)] // the name is lowercased just below
pub fn extract(archive: &Path, dest: &Path) -> seshat_core_types::Result<()> {
    let name = archive
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    fs::create_dir_all(dest).map_err(|e| io_error("the install folder cannot be created", &e))?;
    if name.ends_with(".zip") {
        extract_zip(archive, dest)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        extract_tar(archive, dest)
    } else {
        Err(Error::new(
            ErrorKind::InvalidInput,
            format!("`{name}` is not an archive this can unpack"),
        ))
    }
}

fn io_error(what: &str, error: &io::Error) -> Error {
    Error::new(ErrorKind::Unavailable, format!("{what}: {error}"))
}

fn extract_zip(archive: &Path, dest: &Path) -> seshat_core_types::Result<()> {
    let file = fs::File::open(archive).map_err(|e| io_error("the archive cannot be opened", &e))?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| Error::new(ErrorKind::Provider, "the archive is not a valid zip").with_source(e))?;
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|e| Error::new(ErrorKind::Provider, "the archive is damaged").with_source(e))?;
        // `enclosed_name` is `None` for a path that leaves the folder (`..`, an absolute path).
        let Some(relative) = entry.enclosed_name() else {
            let name = entry.name().map(std::borrow::Cow::into_owned).unwrap_or_default();
            return Err(Error::new(
                ErrorKind::Denied,
                format!("the archive holds a path that leaves its folder: `{name}`"),
            ));
        };
        // A link is left out (14.21a): written as a file it would hold its target's path, and as a link it could lead
        // out of the folder.
        if entry.is_symlink() {
            continue;
        }
        let target = dest.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|e| io_error("a folder cannot be created", &e))?;
            continue;
        }
        if let Some(folder) = target.parent() {
            fs::create_dir_all(folder).map_err(|e| io_error("a folder cannot be created", &e))?;
        }
        let mut out = fs::File::create(&target).map_err(|e| io_error("a file cannot be written", &e))?;
        io::copy(&mut entry, &mut out).map_err(|e| io_error("a file cannot be written", &e))?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            // Only the read, write and run bits (14.21a): a setuid, setgid or sticky bit from an archive is dropped
            // (RUSTSEC-2026-0367).
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o777));
        }
    }
    Ok(())
}

fn extract_tar(archive: &Path, dest: &Path) -> seshat_core_types::Result<()> {
    let file = fs::File::open(archive).map_err(|e| io_error("the archive cannot be opened", &e))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    tar.set_preserve_permissions(true);
    // `unpack` refuses entries that would land outside `dest`.
    tar.unpack(dest)
        .map_err(|e| Error::new(ErrorKind::Provider, format!("the archive could not be unpacked: {e}")))
}

/// The program (`llama-server`, or `llama-server.exe`) inside an unpacked build: at the root on Windows, in a folder
/// named after the release elsewhere.
#[must_use]
pub fn find_server(root: &Path) -> Option<PathBuf> {
    let wanted = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.file_name().is_some_and(|n| n == wanted) {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::{Platform, Release, ReleaseAsset, choices, extract, find, find_server, pick_release, version_of};

    fn asset(name: &str, size: u64) -> ReleaseAsset {
        ReleaseAsset {
            name: name.to_owned(),
            size,
            url: format!("https://example.com/{name}"),
            sha256: None,
        }
    }

    fn release() -> Release {
        Release {
            tag: "b12428".to_owned(),
            assets: [
                ("cudart-llama-bin-win-cuda-12.4-x64.zip", 391),
                ("cudart-llama-bin-win-cuda-13.5-x64.zip", 426),
                ("llama-b12428-bin-win-cuda-12.4-x64.zip", 320),
                ("llama-b12428-bin-win-cuda-13.5-x64.zip", 203),
                ("llama-b12428-bin-win-vulkan-x64.zip", 38),
                ("llama-b12428-bin-win-cpu-x64.zip", 25),
                ("llama-b12428-bin-macos-arm64.tar.gz", 17),
                ("llama-b12428-bin-ubuntu-x64.tar.gz", 23),
            ]
            .iter()
            .map(|(n, s)| asset(n, *s))
            .collect(),
        }
    }

    fn windows(vendor: Option<&str>, cuda: Option<(u32, u32)>, compute: Option<(u32, u32)>) -> Platform {
        let mut p = Platform::current();
        p.os = "windows".into();
        p.arch = "x86_64".into();
        p.gpu_vendor = vendor.map(str::to_owned);
        p.cuda = cuda;
        p.compute = compute;
        p
    }

    #[test]
    fn versions_are_read() {
        assert_eq!(version_of("13.5"), Some((13, 5)));
        assert_eq!(version_of("x"), None);
        assert!(find(&release(), "llama-", "vulkan-x64.zip").is_some());
    }

    #[test]
    fn a_release_still_being_uploaded_is_passed_over_for_the_one_before() {
        // Only the runtime libraries are there yet, as when GitHub lists a tag before its files are all in.
        let partial = Release {
            tag: "b12441".to_owned(),
            assets: vec![
                asset("cudart-llama-bin-win-cuda-12.4-x64.zip", 391),
                asset("cudart-llama-bin-win-cuda-13.5-x64.zip", 426),
            ],
        };
        let note = Release {
            tag: "v1.0.0".to_owned(),
            assets: vec![asset("notes.txt", 1)],
        };
        let platform = windows(Some("nvidia"), Some((13, 6)), Some((7, 5)));
        let picked = pick_release(vec![partial, note, release()], &platform).unwrap();
        assert_eq!(picked.tag, "b12428");
        assert!(pick_release(Vec::new(), &platform).is_none());
    }

    #[test]
    fn an_nvidia_card_gets_cuda_with_its_runtime_and_a_driver_that_allows_it() {
        let found = choices(&release(), &windows(Some("nvidia"), Some((13, 6)), Some((7, 5))));
        let ids: Vec<_> = found.iter().map(|c| c.id).collect();
        assert_eq!(ids, ["cuda", "vulkan", "cpu"]);
        let cuda = &found[0];
        assert!(cuda.recommended && !found[1].recommended);
        assert_eq!(cuda.detail.as_deref(), Some("13.5"));
        assert_eq!(
            cuda.assets.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            [
                "llama-b12428-bin-win-cuda-13.5-x64.zip",
                "cudart-llama-bin-win-cuda-13.5-x64.zip"
            ]
        );
        assert_eq!(cuda.size(), 203 + 426);
    }

    #[test]
    fn an_old_driver_or_card_gets_cuda_12_and_none_gets_vulkan() {
        let old_driver = choices(&release(), &windows(Some("nvidia"), Some((12, 6)), Some((8, 6))));
        assert_eq!(old_driver[0].detail.as_deref(), Some("12.4"));
        // Driver 13.0 (a real GTX 1650 Ti): the 13.5 build does not run on it, 12.4 does.
        let thirteen = choices(&release(), &windows(Some("nvidia"), Some((13, 0)), Some((7, 5))));
        assert_eq!(thirteen[0].detail.as_deref(), Some("12.4"));
        let old_card = choices(&release(), &windows(Some("nvidia"), Some((13, 0)), Some((6, 1))));
        assert_eq!(old_card[0].detail.as_deref(), Some("12.4"));
        let too_old = choices(&release(), &windows(Some("nvidia"), Some((11, 8)), None));
        assert_eq!(too_old.iter().map(|c| c.id).collect::<Vec<_>>(), ["vulkan", "cpu"]);
        assert!(too_old[0].recommended);
    }

    #[test]
    fn other_cards_get_vulkan_and_no_card_gets_the_processor_build() {
        let amd = choices(&release(), &windows(Some("amd"), None, None));
        assert_eq!(amd.iter().find(|c| c.recommended).map(|c| c.id), Some("vulkan"));
        let none = choices(&release(), &windows(None, None, None));
        assert_eq!(none.iter().find(|c| c.recommended).map(|c| c.id), Some("cpu"));
    }

    #[test]
    fn a_mac_has_the_one_build_and_an_unknown_system_none() {
        let mut mac = Platform::current();
        mac.os = "macos".into();
        mac.arch = "aarch64".into();
        let found = choices(&release(), &mac);
        assert_eq!((found.len(), found[0].id, found[0].recommended), (1, "metal", true));
        let mut other = Platform::current();
        other.os = "freebsd".into();
        assert!(choices(&release(), &other).is_empty());
    }

    fn zip_with(path: &std::path::Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn a_zip_is_unpacked_and_the_server_found() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("build.zip");
        zip_with(&archive, &[("llama-server.exe", b"exe"), ("sub/ggml.dll", b"dll")]);
        let out = dir.path().join("out");
        extract(&archive, &out).unwrap();
        assert_eq!(std::fs::read(out.join("sub/ggml.dll")).unwrap(), b"dll");
        if cfg!(windows) {
            assert_eq!(find_server(&out), Some(out.join("llama-server.exe")));
        }
    }

    #[test]
    fn a_zip_that_climbs_out_of_its_folder_is_refused_and_writes_nothing_outside() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("evil.zip");
        zip_with(&archive, &[("../evil.txt", b"x"), ("ok.txt", b"y")]);
        let out = dir.path().join("out");
        let error = extract(&archive, &out).unwrap_err();
        assert_eq!(error.kind(), seshat_core_types::ErrorKind::Denied);
        assert!(!dir.path().join("evil.txt").exists());
    }

    #[test]
    fn a_zip_link_is_left_out_and_a_setuid_bit_is_dropped() {
        // 14.21a: zip 2.6 kept what an archive said (RUSTSEC-2026-0367, -0368); the extraction now leaves links out
        // and keeps only the read, write and run bits.
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("build.zip");
        {
            let file = std::fs::File::create(&archive).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let setuid = zip::write::SimpleFileOptions::default().unix_permissions(0o4755);
            zip.start_file("llama-server", setuid).unwrap();
            zip.write_all(b"exe").unwrap();
            zip.add_symlink("escape", "../../outside", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.finish().unwrap();
        }
        let out = dir.path().join("out");
        extract(&archive, &out).unwrap();
        assert_eq!(std::fs::read(out.join("llama-server")).unwrap(), b"exe");
        assert!(
            out.join("escape").symlink_metadata().is_err(),
            "the link entry is not written, as a link or as a file"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(out.join("llama-server"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o7777, 0o755, "the setuid bit is dropped");
        }
    }

    #[test]
    fn a_tarball_is_unpacked_with_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("build.tar.gz");
        {
            let file = std::fs::File::create(&archive).unwrap();
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            let mut builder = tar::Builder::new(encoder);
            let data = b"binary";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "llama-b1/llama-server", &data[..])
                .unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let out = dir.path().join("out");
        extract(&archive, &out).unwrap();
        assert_eq!(std::fs::read(out.join("llama-b1/llama-server")).unwrap(), b"binary");
        if !cfg!(windows) {
            assert_eq!(find_server(&out), Some(out.join("llama-b1/llama-server")));
        }
    }
}
