//! The wire of the Language Server Protocol: JSON-RPC messages framed by a `Content-Length` header, and the `file:`
//! URIs that name documents.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// A message with its header, ready to write to the server's stdin.
pub(crate) fn frame(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    let mut bytes = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

/// Cuts the server's stdout into messages, however its bytes were split.
#[derive(Debug, Default)]
pub(crate) struct Reader {
    buffer: Vec<u8>,
}

impl Reader {
    /// Takes `bytes` and gives the whole messages they complete. A body that is not JSON is skipped; a header without
    /// a length drops what came before the next header.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<Value> {
        self.buffer.extend_from_slice(bytes);
        let mut messages = Vec::new();
        while let Some(end) = find(&self.buffer, b"\r\n\r\n") {
            let header = String::from_utf8_lossy(&self.buffer[..end]).into_owned();
            let length = header.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            });
            let Some(length) = length else {
                self.buffer.drain(..end + 4);
                continue;
            };
            let start = end + 4;
            if self.buffer.len() < start + length {
                break;
            }
            let body: Vec<u8> = self.buffer.drain(..start + length).skip(start).collect();
            if let Ok(message) = serde_json::from_slice(&body) {
                messages.push(message);
            }
        }
        messages
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

/// The `file:` URI of `path` (absolute): `/` separators, a drive letter after a slash, every byte other than the
/// unreserved ones and `/` and `:` percent-encoded.
pub(crate) fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy();
    // A verbatim path (`\\?\C:\...`) is the same file without its prefix.
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text).replace('\\', "/");
    let mut uri = String::from("file://");
    if !text.starts_with('/') {
        uri.push('/');
    }
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/:".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

/// `path` without the verbatim prefix a canonical path has on Windows (`\\?\C:\...`): some tools (Go's) cannot
/// work in such a folder.
pub(crate) fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\")
        .map_or_else(|| path.to_path_buf(), PathBuf::from)
}

/// The path a `file:` URI names, or `None` for another scheme.
pub(crate) fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let raw = rest.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        if raw[index] == b'%'
            && let Some(hex) = rest.get(index + 1..index + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            bytes.push(byte);
            index += 3;
            continue;
        }
        bytes.push(raw[index]);
        index += 1;
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if cfg!(windows) {
        // `/C:/a` is `C:\a`.
        let text = text
            .strip_prefix('/')
            .filter(|text| text.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(&text);
        Some(PathBuf::from(text.replace('/', "\\")))
    } else {
        Some(PathBuf::from(text))
    }
}

/// What two URIs of the same file have in common, whatever the server did to them (Windows: the drive letter's case,
/// `%3A` for `:`): the path they name, in lower case on Windows.
pub(crate) fn uri_key(uri: &str) -> String {
    let path = uri_path(uri).map_or_else(|| uri.to_owned(), |path| path.to_string_lossy().into_owned());
    if cfg!(windows) { path.to_lowercase() } else { path }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Reader, file_uri, frame, uri_key, uri_path};

    #[test]
    fn messages_are_read_however_the_bytes_were_split() {
        let one = frame(&json!({"jsonrpc": "2.0", "id": 1, "result": null}));
        let two = frame(&json!({"jsonrpc": "2.0", "method": "x", "params": {"text": "é"}}));
        let mut all = one.clone();
        all.extend_from_slice(&two);
        for split in [1, 7, one.len(), one.len() + 3, all.len()] {
            let mut reader = Reader::default();
            let mut got = reader.push(&all[..split]);
            got.extend(reader.push(&all[split..]));
            assert_eq!(got.len(), 2, "split at {split}");
            assert_eq!(got[1]["params"]["text"], "é");
        }
        let mut reader = Reader::default();
        let mut odd = b"X-Other: 1\r\n\r\n".to_vec();
        odd.extend_from_slice(b"content-length: 2\r\n\r\n{}");
        assert_eq!(reader.push(&odd), [json!({})], "a header without a length is skipped");
    }

    #[test]
    fn uris_name_the_same_file_back() {
        if cfg!(windows) {
            let path = std::path::Path::new(r"C:\Users\Ana\my project\src\main.rs");
            let uri = file_uri(path);
            assert_eq!(uri, "file:///C:/Users/Ana/my%20project/src/main.rs");
            assert_eq!(uri_path(&uri).unwrap(), path);
            assert_eq!(file_uri(std::path::Path::new(r"\\?\C:\a\b.rs")), "file:///C:/a/b.rs");
            assert_eq!(
                uri_key("file:///c%3A/Users/Ana/my%20project/src/main.rs"),
                uri_key(&uri),
                "a server's own spelling of the same file"
            );
        } else {
            let path = std::path::Path::new("/home/ana/my project/é.rs");
            let uri = file_uri(path);
            assert_eq!(uri, "file:///home/ana/my%20project/%C3%A9.rs");
            assert_eq!(uri_path(&uri).unwrap(), path);
        }
        assert!(uri_path("untitled:1").is_none());
    }
}
