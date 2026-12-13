//! The graphics cards of this machine and their memory, for the question "does this model fit?" (15.4).
//!
//! NVIDIA cards are read with `nvidia-smi` (name, total and free memory). On Windows, other cards are listed by name only
//! (their memory is not reliable there: the system reports at most 4 GiB for any card). Apple silicon shares the main
//! memory, so it is not listed: the RAM figures already are its memory. On Linux, AMD and Intel cards are read from
//! `/sys/class/drm` (their name from `lspci` when it is there). A machine with no such tool shows no card.

use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Serialize;

use crate::host::Host;

/// A graphics card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Gpu {
    /// Its name.
    pub name: String,
    /// Who makes it (`nvidia`, `amd`, `intel`, or `unknown`).
    pub vendor: &'static str,
    /// Its memory in bytes, when it can be read.
    pub vram_total: Option<u64>,
    /// The memory that is free now, when it can be read.
    pub vram_free: Option<u64>,
    /// The driver version, when it can be read.
    pub driver: Option<String>,
    /// The compute capability (`7.5`), which says what the card can run.
    pub compute: Option<String>,
    /// The newest CUDA the driver supports (`13.0`): it decides which build of an engine can be used.
    pub cuda: Option<String>,
}

const MIB: u64 = 1024 * 1024;

/// How long a tool may take before its answer is dropped.
const TOOL_TIMEOUT: Duration = Duration::from_secs(5);

fn vendor_of(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("quadro") || lower.contains("rtx") {
        "nvidia"
    } else if lower.contains("amd") || lower.contains("radeon") {
        "amd"
    } else if lower.contains("intel") {
        "intel"
    } else {
        "unknown"
    }
}

/// `name, total MiB, free MiB, driver, compute capability` lines of `nvidia-smi --format=csv,noheader,nounits`. The two
/// last columns are optional: an old driver does not know `compute_cap`.
fn parse_nvidia(output: &str) -> Vec<Gpu> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(',').map(str::trim).collect();
            // The name may hold a comma: the numbers are counted from the right.
            let numeric = |at: usize| fields.get(at).and_then(|f| f.parse::<u64>().ok());
            let (name_end, total, free, driver, compute) = if fields.len() >= 5 && numeric(fields.len() - 4).is_some() {
                let n = fields.len();
                (
                    n - 4,
                    numeric(n - 4)?,
                    numeric(n - 3)?,
                    Some(fields[n - 2]),
                    Some(fields[n - 1]),
                )
            } else if fields.len() >= 4 && numeric(fields.len() - 3).is_some() {
                let n = fields.len();
                (n - 3, numeric(n - 3)?, numeric(n - 2)?, Some(fields[n - 1]), None)
            } else {
                let n = fields.len();
                if n < 3 {
                    return None;
                }
                (n - 2, numeric(n - 2)?, numeric(n - 1)?, None, None)
            };
            let name = fields[..name_end].join(", ");
            let known = |text: Option<&str>| text.filter(|t| !t.is_empty() && !t.starts_with('[')).map(str::to_owned);
            (!name.is_empty()).then(|| Gpu {
                name,
                vendor: "nvidia",
                vram_total: Some(total * MIB),
                vram_free: Some(free * MIB),
                driver: known(driver),
                compute: known(compute),
                cuda: None,
            })
        })
        .collect()
}

/// `CUDA Version: 13.0` in the header of a plain `nvidia-smi`.
fn parse_cuda(output: &str) -> Option<String> {
    let rest = output.split("CUDA Version:").nth(1)?;
    let version: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    (!version.is_empty()).then_some(version)
}

/// One card name per line.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_names(output: &str) -> Vec<Gpu> {
    output
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| Gpu {
            name: name.to_owned(),
            vendor: vendor_of(name),
            vram_total: None,
            vram_free: None,
            driver: None,
            compute: None,
            cuda: None,
        })
        .collect()
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    // No console window flashing up on Windows.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn detect() -> Vec<Gpu> {
    // `compute_cap` first; a driver that does not know it makes the whole query fail, so the shorter one is the fallback.
    for query in [
        "--query-gpu=name,memory.total,memory.free,driver_version,compute_cap",
        "--query-gpu=name,memory.total,memory.free,driver_version",
    ] {
        if let Some(mut found) = run("nvidia-smi", &[query, "--format=csv,noheader,nounits"])
            .map(|out| parse_nvidia(&out))
            .filter(|found| !found.is_empty())
        {
            let cuda = run("nvidia-smi", &[]).and_then(|out| parse_cuda(&out));
            for gpu in &mut found {
                gpu.cuda.clone_from(&cuda);
            }
            return found;
        }
    }
    other_cards()
}

/// The cards `nvidia-smi` does not list: AMD and Intel ones, from the kernel on Linux.
#[cfg(target_os = "linux")]
fn other_cards() -> Vec<Gpu> {
    read_drm(std::path::Path::new("/sys/class/drm"))
        .into_iter()
        .map(DrmCard::into_gpu)
        .collect()
}

/// The cards `nvidia-smi` does not list: by name, from the system.
#[cfg(windows)]
fn other_cards() -> Vec<Gpu> {
    run(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name",
        ],
    )
    .map(|out| parse_names(&out))
    .unwrap_or_default()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn other_cards() -> Vec<Gpu> {
    Vec::new()
}

/// A graphics card as the kernel lists it (`/sys/class/drm/cardN/device`).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
struct DrmCard {
    /// The PCI vendor, as the kernel writes it (`0x1002`).
    vendor: String,
    /// The PCI device (`0x744c`).
    device: String,
    /// The PCI address (`0000:03:00.0`), which `lspci` takes.
    slot: Option<String>,
    /// The kernel driver (`amdgpu`, `i915`, `xe`, `nouveau`).
    driver: Option<String>,
    /// Dedicated memory in bytes and the part used (only `amdgpu` says).
    vram_total: Option<u64>,
    vram_used: Option<u64>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl DrmCard {
    fn vendor_name(&self) -> &'static str {
        match self.vendor.as_str() {
            "0x1002" => "amd",
            "0x8086" => "intel",
            "0x10de" => "nvidia",
            _ => "unknown",
        }
    }

    fn into_gpu(self) -> Gpu {
        let vendor = self.vendor_name();
        let named = self
            .slot
            .as_deref()
            .and_then(|slot| run("lspci", &["-mm", "-s", slot]))
            .and_then(|out| parse_lspci(&out));
        let name = named.unwrap_or_else(|| {
            let maker = match vendor {
                "amd" => "AMD",
                "intel" => "Intel",
                "nvidia" => "NVIDIA",
                _ => "Unknown",
            };
            format!("{maker} graphics ({})", self.device)
        });
        Gpu {
            name,
            vendor,
            vram_total: self.vram_total,
            vram_free: self
                .vram_total
                .zip(self.vram_used)
                .map(|(total, used)| total.saturating_sub(used)),
            driver: self.driver,
            compute: None,
            cuda: None,
        }
    }
}

/// The device name of `lspci -mm` output: `00 "VGA compatible controller" "AMD" "Navi 33 [Radeon RX 7600]" ...`, given as
/// the vendor and the device.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_lspci(output: &str) -> Option<String> {
    let line = output.lines().next()?;
    let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
    let (vendor, device) = (quoted.get(1)?, quoted.get(2)?);
    let vendor = vendor
        .split(" [")
        .next()
        .unwrap_or(vendor)
        .trim_end_matches(" Corporation")
        .trim();
    // `Navi 33 [Radeon RX 7600]`: the name inside the brackets is the one on the box.
    let device = device
        .split_once('[')
        .and_then(|(_, rest)| rest.split_once(']'))
        .map_or(*device, |(name, _)| name);
    Some(format!("{vendor} {device}"))
}

/// The cards under `drm`, each once (`card0`, not its connectors `card0-DP-1`).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn read_drm(drm: &std::path::Path) -> Vec<DrmCard> {
    let text = |path: std::path::PathBuf| std::fs::read_to_string(path).ok().map(|text| text.trim().to_owned());
    let Ok(entries) = std::fs::read_dir(drm) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            name.strip_prefix("card")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|name| {
            let device = drm.join(&name).join("device");
            let vendor = text(device.join("vendor"))?;
            let driver = std::fs::read_link(device.join("driver"))
                .ok()
                .and_then(|link| link.file_name().map(|n| n.to_string_lossy().into_owned()));
            let slot = text(device.join("uevent")).and_then(|uevent| {
                uevent
                    .lines()
                    .find_map(|line| line.strip_prefix("PCI_SLOT_NAME=").map(str::to_owned))
            });
            Some(DrmCard {
                vendor,
                device: text(device.join("device")).unwrap_or_default(),
                slot,
                driver,
                vram_total: text(device.join("mem_info_vram_total")).and_then(|t| t.parse().ok()),
                vram_used: text(device.join("mem_info_vram_used")).and_then(|t| t.parse().ok()),
            })
        })
        .collect()
}

impl Host {
    /// The graphics cards of this machine. Reading them runs a system tool, so it is done off the async threads and given
    /// a few seconds at most; a machine where nothing answers has none.
    pub async fn gpus(&self) -> Vec<Gpu> {
        let task = tokio::task::spawn_blocking(detect);
        tokio::time::timeout(TOOL_TIMEOUT, task)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_cuda, parse_lspci, parse_names, parse_nvidia, read_drm};

    #[test]
    fn nvidia_smi_lines_are_read_even_with_a_comma_in_the_name() {
        let gpus = parse_nvidia(
            "NVIDIA GeForce RTX 4060 Laptop GPU, 8188, 7001, 576.02, 8.9\nNVIDIA A100, SXM4, 40960, 40000, 570.1, 8.0\n",
        );
        assert_eq!(gpus.len(), 2);
        assert_eq!(
            (gpus[0].driver.as_deref(), gpus[0].compute.as_deref()),
            (Some("576.02"), Some("8.9"))
        );
        let old = parse_nvidia("NVIDIA GeForce GTX 1650 Ti with Max-Q Design, 4096, 3935, 581.80\n");
        assert_eq!(
            (old[0].driver.as_deref(), old[0].compute.as_deref()),
            (Some("581.80"), None)
        );
        let bare = parse_nvidia("Some GPU, 1000, 900\n");
        assert_eq!(bare[0].vram_total, Some(1000 * 1024 * 1024));
        assert_eq!(gpus[0].name, "NVIDIA GeForce RTX 4060 Laptop GPU");
        assert_eq!(gpus[0].vram_total, Some(8188 * 1024 * 1024));
        assert_eq!(gpus[0].vram_free, Some(7001 * 1024 * 1024));
        assert_eq!(gpus[1].name, "NVIDIA A100, SXM4");
        assert!(parse_nvidia("garbage").is_empty());
    }

    #[test]
    fn the_cuda_version_is_read_from_the_header() {
        assert_eq!(
            parse_cuda("| NVIDIA-SMI 581.80   Driver Version: 581.80   CUDA Version: 13.0     |").as_deref(),
            Some("13.0")
        );
        assert_eq!(parse_cuda("no such field"), None);
    }

    #[test]
    fn names_get_a_vendor_and_no_memory() {
        let gpus = parse_names("AMD Radeon(TM) Graphics\r\nIntel(R) UHD Graphics\r\n\r\n");
        assert_eq!(gpus.iter().map(|g| g.vendor).collect::<Vec<_>>(), ["amd", "intel"]);
        assert!(gpus.iter().all(|g| g.vram_total.is_none()));
    }

    #[test]
    fn lspci_gives_the_name_on_the_box() {
        assert_eq!(
            parse_lspci("03:00.0 \"VGA compatible controller\" \"Advanced Micro Devices, Inc. [AMD/ATI]\" \"Navi 33 [Radeon RX 7600/7600 XT/7600M XT/7600S/7700S / PRO W7600]\" -rc0 -p00 \"Sapphire\" \"Pulse\"\n")
                .as_deref(),
            Some("Advanced Micro Devices, Inc. Radeon RX 7600/7600 XT/7600M XT/7600S/7700S / PRO W7600")
        );
        assert_eq!(
            parse_lspci("00:02.0 \"VGA compatible controller\" \"Intel Corporation\" \"Alder Lake-P GT2 [Iris Xe Graphics]\" -r0c\n")
                .as_deref(),
            Some("Intel Iris Xe Graphics")
        );
        assert_eq!(parse_lspci("garbage"), None);
    }

    #[test]
    fn the_kernel_lists_each_card_once_with_its_memory() {
        let dir = tempfile::tempdir().unwrap();
        let card = |name: &str, vendor: &str, files: &[(&str, &str)]| {
            let device = dir.path().join(name).join("device");
            std::fs::create_dir_all(&device).unwrap();
            std::fs::write(device.join("vendor"), format!("{vendor}\n")).unwrap();
            for (file, content) in files {
                std::fs::write(device.join(file), content).unwrap();
            }
        };
        card(
            "card0",
            "0x1002",
            &[
                ("device", "0x744c\n"),
                ("uevent", "DRIVER=amdgpu\nPCI_SLOT_NAME=0000:03:00.0\n"),
                ("mem_info_vram_total", "8573157376\n"),
                ("mem_info_vram_used", "573157376\n"),
            ],
        );
        card("card1", "0x8086", &[("device", "0xa7a0\n")]);
        // A connector of the first card, a file that is no card.
        std::fs::create_dir_all(dir.path().join("card0-DP-1")).unwrap();
        std::fs::write(dir.path().join("version"), "x").unwrap();

        let cards = read_drm(dir.path());
        assert_eq!(cards.len(), 2, "{cards:?}");
        assert_eq!(cards[0].vendor_name(), "amd");
        assert_eq!(cards[0].slot.as_deref(), Some("0000:03:00.0"));
        let gpu = cards.into_iter().next().unwrap().into_gpu();
        assert_eq!(
            (gpu.vendor, gpu.vram_total, gpu.vram_free),
            ("amd", Some(8_573_157_376), Some(8_000_000_000))
        );
        assert!(read_drm(&dir.path().join("missing")).is_empty());
    }
}
