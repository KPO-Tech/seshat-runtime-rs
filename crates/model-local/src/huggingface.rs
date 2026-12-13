//! Hugging Face as a source of local models (15.2): search repositories, list a repository's GGUF files by quantisation,
//! say whether one fits the memory, and build the downloads (run them with [`seshat_model_download`]).
//!
//! Only the Hub's read API is used: `GET /api/models` for the search and `GET /api/models/{repo}/tree/main` for the files,
//! whose LFS `oid` is the SHA-256 of the file, so a download is verified against what the Hub says. Every request goes
//! through the egress client.

use std::path::{Path, PathBuf};

use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderValue};
use serde::Deserialize;
use seshat_core_egress::{EgressClient, SendError};
use seshat_core_types::{Error, ErrorKind};
use seshat_model_download::DownloadRequest;

/// The Hub.
pub const HUB_URL: &str = "https://huggingface.co";

/// The longest answer read: a tree of a thousand files is far below it.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// What a quantised model needs beyond its weights (the context, the compute buffers), as a rough share of them and a
/// fixed part. The real figure depends on the context length asked for: this is for a first answer.
const OVERHEAD_SHARE: u64 = 10;
const OVERHEAD_FIXED: u64 = 512 * 1024 * 1024;

/// The quantisation names a GGUF file may carry, longest first so that `Q4_K_M` wins over `Q4_K`.
const QUANTISATIONS: &[&str] = &[
    "Q4_0_4_4", "Q4_0_4_8", "Q4_0_8_8", "Q2_K_XL", "Q3_K_XL", "Q4_K_XL", "Q5_K_XL", "Q6_K_XL", "Q8_K_XL", "Q2_K_L",
    "Q4_K_L", "Q5_K_L", "Q6_K_L", "Q8_0_L", "IQ2_XXS", "IQ3_XXS", "IQ1_S", "IQ1_M", "IQ2_XS", "IQ2_S", "IQ2_M",
    "IQ3_XS", "IQ3_S", "IQ3_M", "IQ4_XS", "IQ4_NL", "MXFP4", "Q3_K_S", "Q3_K_M", "Q3_K_L", "Q4_K_S", "Q4_K_M",
    "Q5_K_S", "Q5_K_M", "Q2_K_S", "TQ1_0", "TQ2_0", "BF16", "Q2_K", "Q3_K", "Q4_K", "Q5_K", "Q6_K", "Q4_0", "Q4_1",
    "Q5_0", "Q5_1", "Q8_0", "F16", "F32",
];

/// A repository found by a search.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Repo {
    /// `owner/name`.
    pub id: String,
    /// How many times it was downloaded.
    pub downloads: u64,
    /// How many likes it has.
    pub likes: u64,
    /// Whether the licence must be accepted on the Hub, and a token given, to download it.
    pub gated: bool,
}

/// One file of a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RepoFile {
    /// Its path in the repository.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, in hexadecimal, when the Hub gives it (it does for every LFS file).
    pub sha256: Option<String>,
}

/// One model of a repository in one quantisation: a file, or the parts of a split file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Variant {
    /// The repository.
    pub repo: String,
    /// The quantisation (`Q4_K_M`), when the name tells.
    pub quantisation: Option<String>,
    /// Whether this is the vision projector (`mmproj`) and not the weights of a model.
    pub projector: bool,
    /// Its files, the first part first.
    pub files: Vec<RepoFile>,
}

/// Whether a model fits the memory it would run in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Fit {
    /// The weights and a margin for the context fit.
    Fits,
    /// The weights fit, the margin does not: a short context only.
    Tight,
    /// The weights alone are more than the memory.
    TooBig,
}

impl Fit {
    /// A name for the verdict, for a page: `fits`, `tight` or `too_big`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fits => "fits",
            Self::Tight => "tight",
            Self::TooBig => "too_big",
        }
    }
}

impl Variant {
    /// The size of all its files, in bytes.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The file to hand to the engine (`llama-server -m`): the first part, which finds the others next to it.
    #[must_use]
    pub fn entry_file(&self) -> Option<&RepoFile> {
        self.files.first()
    }

    /// Whether it fits `available` bytes of memory (the graphics card's, or the RAM's when it runs on the processor).
    #[must_use]
    pub fn fit(&self, available: u64) -> Fit {
        fit(self.size(), available)
    }
}

/// Whether a model of `size` bytes fits `available` bytes of memory.
#[must_use]
pub fn fit(size: u64, available: u64) -> Fit {
    if size
        .saturating_add(size / OVERHEAD_SHARE)
        .saturating_add(OVERHEAD_FIXED)
        <= available
    {
        Fit::Fits
    } else if size <= available {
        Fit::Tight
    } else {
        Fit::TooBig
    }
}

/// The quantisation a GGUF path names, when it does. The file name and its folders are looked at: some repositories put
/// each quantisation in a folder.
#[must_use]
pub fn quantisation_of(path: &str) -> Option<String> {
    let upper = path.to_ascii_uppercase();
    let upper = upper.strip_suffix(".GGUF").unwrap_or(&upper);
    let bytes = upper.as_bytes();
    let boundary = |at: usize| at == 0 || at >= bytes.len() || matches!(bytes[at], b'-' | b'.' | b'_' | b'/');
    for name in QUANTISATIONS {
        let mut from = 0;
        while let Some(found) = upper[from..].find(name) {
            let start = from + found;
            let end = start + name.len();
            let before_ok = start == 0 || matches!(bytes[start - 1], b'-' | b'.' | b'_' | b'/');
            if before_ok && boundary(end) {
                return Some((*name).to_owned());
            }
            from = start + 1;
        }
    }
    None
}

/// `model-00001-of-00003` to its group key (the path without the part) and part number.
fn split_part(path: &str) -> Option<(String, u32)> {
    let stem = path.strip_suffix(".gguf")?;
    let (rest, total) = stem.rsplit_once("-of-")?;
    let (key, part) = rest.rsplit_once('-')?;
    (total.len() == 5 && part.len() == 5 && total.bytes().all(|b| b.is_ascii_digit()))
        .then(|| part.parse().ok())
        .flatten()
        .map(|part| (format!("{key}.gguf"), part))
}

#[derive(Deserialize)]
struct WireRepo {
    id: Option<String>,
    #[serde(rename = "modelId")]
    model_id: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    #[serde(default)]
    gated: serde_json::Value,
}

#[derive(Deserialize)]
struct WireEntry {
    #[serde(rename = "type")]
    kind: String,
    path: String,
    size: Option<u64>,
    lfs: Option<WireLfs>,
}

#[derive(Deserialize)]
struct WireLfs {
    oid: Option<String>,
    size: Option<u64>,
}

/// The Hugging Face Hub.
#[derive(Clone, Debug)]
pub struct HubClient {
    client: EgressClient,
    base: String,
    token: Option<String>,
}

impl HubClient {
    /// A client of the Hub at `base` ([`HUB_URL`], or another address in tests or behind a mirror).
    #[must_use]
    pub fn new(client: EgressClient, base: impl Into<String>) -> Self {
        Self {
            client,
            base: base.into().trim_end_matches('/').to_owned(),
            token: None,
        }
    }

    /// Sends this token (a Hub access token) with every request: it opens gated and private repositories.
    #[must_use]
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    async fn get(&self, path: &str) -> seshat_core_types::Result<Vec<u8>> {
        let mut request = self
            .client
            .get(&format!("{}{path}", self.base))
            .header(ACCEPT, HeaderValue::from_static("application/json"));
        if let Some(token) = &self.token {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
                Error::new(
                    ErrorKind::InvalidInput,
                    "the token has a character a header cannot hold",
                )
            })?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        let response = request.send().await.map_err(|error| match error {
            SendError::Denied(error) => error,
            other => Error::new(ErrorKind::Unavailable, "Hugging Face could not be reached").with_source(other),
        })?;
        let status = response.status();
        if !status.is_success() {
            let kind = match status.as_u16() {
                401 | 403 => ErrorKind::Auth,
                404 => ErrorKind::InvalidInput,
                _ => ErrorKind::Provider,
            };
            let message = match status.as_u16() {
                401 | 403 => {
                    "access refused: a gated repository needs its licence accepted on huggingface.co and a token"
                        .to_owned()
                }
                404 => "no such repository".to_owned(),
                other => format!("Hugging Face answered {other}"),
            };
            return Err(Error::new(kind, message));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| Error::new(ErrorKind::Unavailable, "the answer was cut").with_source(e))?;
        if bytes.len() > MAX_BODY {
            return Err(Error::new(ErrorKind::Provider, "the answer is too large"));
        }
        Ok(bytes.to_vec())
    }

    /// Repositories that hold GGUF files and match `query`, most downloaded first.
    ///
    /// # Errors
    /// The Hub cannot be reached or answers something unexpected.
    pub async fn search(&self, query: &str, limit: usize) -> seshat_core_types::Result<Vec<Repo>> {
        let query: String = query
            .trim()
            .chars()
            .flat_map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    vec![c]
                } else {
                    format!("%{:02X}", u32::from(c)).chars().collect()
                }
            })
            .collect();
        let bytes = self
            .get(&format!(
                "/api/models?search={query}&filter=gguf&sort=downloads&direction=-1&limit={limit}"
            ))
            .await?;
        let repos: Vec<WireRepo> = serde_json::from_slice(&bytes)
            .map_err(|e| Error::new(ErrorKind::Provider, "the search answered something unexpected").with_source(e))?;
        Ok(repos
            .into_iter()
            .filter_map(|r| {
                Some(Repo {
                    id: r.id.or(r.model_id)?,
                    downloads: r.downloads,
                    likes: r.likes,
                    gated: !matches!(r.gated, serde_json::Value::Null | serde_json::Value::Bool(false)),
                })
            })
            .collect())
    }

    /// The models of `repo` by quantisation: split files grouped, weights smallest first, projectors last.
    ///
    /// # Errors
    /// The repository does not exist (`InvalidInput`), is gated (`Auth`), or the Hub cannot be reached.
    pub async fn variants(&self, repo: &str) -> seshat_core_types::Result<Vec<Variant>> {
        let bytes = self
            .get(&format!("/api/models/{repo}/tree/main?recursive=true"))
            .await?;
        let entries: Vec<WireEntry> = serde_json::from_slice(&bytes).map_err(|e| {
            Error::new(ErrorKind::Provider, "the file list answered something unexpected").with_source(e)
        })?;
        let mut groups: Vec<(String, Vec<(u32, RepoFile)>)> = Vec::new();
        for entry in entries
            .into_iter()
            .filter(|e| e.kind == "file" && e.path.to_ascii_lowercase().ends_with(".gguf"))
        {
            let (key, part) = split_part(&entry.path).unwrap_or_else(|| (entry.path.clone(), 0));
            let file = RepoFile {
                size: entry.lfs.as_ref().and_then(|l| l.size).or(entry.size).unwrap_or(0),
                sha256: entry.lfs.and_then(|l| l.oid),
                path: entry.path,
            };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, parts)) => parts.push((part, file)),
                None => groups.push((key, vec![(part, file)])),
            }
        }
        let mut variants: Vec<Variant> = groups
            .into_iter()
            .map(|(key, mut parts)| {
                parts.sort_by_key(|(part, _)| *part);
                let name = key.rsplit('/').next().unwrap_or(&key).to_ascii_lowercase();
                Variant {
                    repo: repo.to_owned(),
                    quantisation: quantisation_of(&key),
                    projector: name.starts_with("mmproj"),
                    files: parts.into_iter().map(|(_, file)| file).collect(),
                }
            })
            .collect();
        variants.sort_by_key(|v| (v.projector, v.size()));
        Ok(variants)
    }

    /// The downloads of all the files of `variant`, to `<dest_dir>/<owner>--<name>/<path>`, each checked against its
    /// SHA-256 and carrying the token when there is one.
    #[must_use]
    pub fn requests(&self, variant: &Variant, dest_dir: &Path) -> Vec<DownloadRequest> {
        let folder: PathBuf = dest_dir.join(variant.repo.replace('/', "--"));
        variant
            .files
            .iter()
            .map(|file| {
                let url = format!("{}/{}/resolve/main/{}", self.base, variant.repo, file.path);
                let mut request = DownloadRequest::new(url, folder.join(&file.path));
                if let Some(sha) = &file.sha256 {
                    request = request.with_sha256(sha);
                }
                if let Some(token) = &self.token {
                    request = request.with_bearer(token);
                }
                request
            })
            .collect()
    }
}
