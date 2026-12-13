//! What the header of a GGUF file says about its model: the architecture, a size label, the longest context.
//!
//! Only the start of the file is read, and only until the keys wanted are found: the weights, and the tokenizer that
//! comes after the keys of the architecture, are never read. A file that is not GGUF, or is cut, gives `None`.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// A string longer than this in the header is skipped, not read.
const MAX_STRING: u64 = 1 << 20;

/// More keys than this and the header is not one we read (a real one has a few dozen before the tokenizer).
const MAX_KEYS: u64 = 4096;

/// An array of strings this long is the tokenizer: the keys wanted come before it.
const BIG_ARRAY: u64 = 10_000;

/// What the header says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GgufSummary {
    /// The architecture (`llama`, `gemma3`, `bert`).
    pub architecture: Option<String>,
    /// The name the maker gave the model.
    pub name: Option<String>,
    /// The size label (`0.8B`, `350M`).
    pub size_label: Option<String>,
    /// The longest context the model supports, in tokens.
    pub context_length: Option<u64>,
    /// The size of its hidden state (the vectors, for an embedding model).
    pub embedding_length: Option<u64>,
}

struct Header<R> {
    input: R,
}

impl<R: Read + Seek> Header<R> {
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut buffer = [0u8; N];
        self.input.read_exact(&mut buffer).ok()?;
        Some(buffer)
    }

    fn u32(&mut self) -> Option<u32> {
        self.bytes().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.bytes().map(u64::from_le_bytes)
    }

    fn skip(&mut self, count: u64) -> Option<()> {
        self.input.seek(SeekFrom::Current(i64::try_from(count).ok()?)).ok()?;
        Some(())
    }

    /// A string; one that is too long is skipped and read as empty.
    fn string(&mut self) -> Option<String> {
        let length = self.u64()?;
        if length > MAX_STRING {
            self.skip(length)?;
            return Some(String::new());
        }
        let mut buffer = vec![0u8; usize::try_from(length).ok()?];
        self.input.read_exact(&mut buffer).ok()?;
        Some(String::from_utf8_lossy(&buffer).into_owned())
    }
}

/// The size in bytes of a value of a fixed-size type, or `None` for a string or an array.
fn fixed_size(kind: u32) -> Option<u64> {
    match kind {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    }
}

/// Reads the header of the GGUF file at `path`.
#[must_use]
pub fn read_summary(path: &Path) -> Option<GgufSummary> {
    let mut header = Header {
        input: BufReader::new(File::open(path).ok()?),
    };
    if header.bytes::<4>()? != *b"GGUF" {
        return None;
    }
    let version = header.u32()?;
    if !(2..=3).contains(&version) {
        return None;
    }
    let _tensors = header.u64()?;
    let keys = header.u64()?.min(MAX_KEYS);
    let mut summary = GgufSummary::default();
    let mut context_key: Option<String> = None;
    let mut embedding_key: Option<String> = None;
    for _ in 0..keys {
        let key = header.string()?;
        let kind = header.u32()?;
        match kind {
            8 => {
                let value = header.string()?;
                match key.as_str() {
                    "general.architecture" => {
                        context_key = Some(format!("{value}.context_length"));
                        embedding_key = Some(format!("{value}.embedding_length"));
                        summary.architecture = Some(value);
                    }
                    "general.name" => summary.name = Some(value),
                    "general.size_label" => summary.size_label = Some(value),
                    _ => {}
                }
            }
            9 => {
                let element = header.u32()?;
                let count = header.u64()?;
                match fixed_size(element) {
                    Some(size) => header.skip(count.checked_mul(size)?)?,
                    None if element == 8 => {
                        if count > BIG_ARRAY {
                            break;
                        }
                        for _ in 0..count {
                            header.string()?;
                        }
                    }
                    None => break,
                }
            }
            _ => {
                let size = fixed_size(kind)?;
                if Some(&key) == context_key.as_ref() || Some(&key) == embedding_key.as_ref() {
                    let value = match size {
                        4 => u64::from(header.u32()?),
                        8 => header.u64()?,
                        _ => {
                            header.skip(size)?;
                            continue;
                        }
                    };
                    if Some(&key) == context_key.as_ref() {
                        summary.context_length = Some(value);
                    } else {
                        summary.embedding_length = Some(value);
                    }
                } else {
                    header.skip(size)?;
                }
            }
        }
        if summary.context_length.is_some() && summary.embedding_length.is_some() {
            break;
        }
    }
    Some(summary)
}

#[cfg(test)]
mod tests {
    use super::read_summary;

    fn string(out: &mut Vec<u8>, text: &str) {
        out.extend((text.len() as u64).to_le_bytes());
        out.extend(text.as_bytes());
    }

    fn file() -> Vec<u8> {
        let mut out = b"GGUF".to_vec();
        out.extend(3u32.to_le_bytes());
        out.extend(0u64.to_le_bytes());
        out.extend(6u64.to_le_bytes());
        string(&mut out, "general.architecture");
        out.extend(8u32.to_le_bytes());
        string(&mut out, "gemma3");
        string(&mut out, "general.name");
        out.extend(8u32.to_le_bytes());
        string(&mut out, "Gemma 3 270M");
        string(&mut out, "general.size_label");
        out.extend(8u32.to_le_bytes());
        string(&mut out, "270M");
        // An array of strings before the keys of the architecture, as `general.tags` is.
        string(&mut out, "general.tags");
        out.extend(9u32.to_le_bytes());
        out.extend(8u32.to_le_bytes());
        out.extend(2u64.to_le_bytes());
        string(&mut out, "text-generation");
        string(&mut out, "gguf");
        string(&mut out, "gemma3.context_length");
        out.extend(4u32.to_le_bytes());
        out.extend(32768u32.to_le_bytes());
        string(&mut out, "gemma3.embedding_length");
        out.extend(4u32.to_le_bytes());
        out.extend(640u32.to_le_bytes());
        out
    }

    #[test]
    fn the_header_gives_the_architecture_the_size_and_the_context() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.gguf");
        std::fs::write(&path, file()).unwrap();
        let summary = read_summary(&path).unwrap();
        assert_eq!(summary.architecture.as_deref(), Some("gemma3"));
        assert_eq!(summary.name.as_deref(), Some("Gemma 3 270M"));
        assert_eq!(summary.size_label.as_deref(), Some("270M"));
        assert_eq!(summary.context_length, Some(32768));
        assert_eq!(summary.embedding_length, Some(640));
    }

    #[test]
    fn a_file_that_is_not_gguf_or_is_cut_gives_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("a.gguf");
        std::fs::write(&text, b"not a model at all").unwrap();
        assert!(read_summary(&text).is_none());
        let cut = dir.path().join("b.gguf");
        std::fs::write(&cut, &file()[..60]).unwrap();
        assert!(read_summary(&cut).is_none() || read_summary(&cut).unwrap().context_length.is_none());
        assert!(read_summary(&dir.path().join("missing.gguf")).is_none());
    }
}
