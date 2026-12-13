//! The lines of code of a ref (22.3b): its zip archive, read in memory and counted by language, kept by commit.
//!
//! Counted: every line, blank and comment included, of the files of a language listed here. Left out: folders of
//! dependencies and build output, minified files, files that are not text, and documents and data.

use std::collections::HashMap;
use std::io::{Cursor, Read as _};
use std::time::Duration;

use serde_json::{Value, json};

use super::GitHubError;
use super::client::TOO_BIG;
use super::read::{Reading, reference};

/// Asks GitHub for the commit a ref names, as its identifier alone.
const SHA: &str = "application/vnd.github.sha";
/// The biggest archive downloaded.
const ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
/// The longest the download of one may take.
const ARCHIVE_TIME: Duration = Duration::from_mins(3);
/// The most read out of an archive, and out of one file of it.
const UNPACKED_BYTES: u64 = 512 * 1024 * 1024;
const FILE_BYTES: u64 = 5 * 1024 * 1024;
/// The most languages named.
const LANGUAGES: usize = 12;
/// The folders of dependencies and of build output.
const LEFT_OUT: [&str; 5] = ["node_modules", "vendor", "target", "dist", "build"];

/// The language of a file, by its name; none for a document, data, or a file this module does not know.
fn language(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if name.ends_with(".min.js") || name.ends_with(".min.css") {
        return None;
    }
    if name == "dockerfile" {
        return Some("Dockerfile");
    }
    if name == "makefile" {
        return Some("Makefile");
    }
    let (_, extension) = name.rsplit_once('.')?;
    Some(match extension {
        "rs" => "Rust",
        "ts" | "tsx" | "mts" | "cts" => "TypeScript",
        "js" | "jsx" | "mjs" | "cjs" => "JavaScript",
        "py" => "Python",
        "go" => "Go",
        "java" => "Java",
        "kt" | "kts" => "Kotlin",
        "scala" => "Scala",
        "c" | "h" => "C",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "C++",
        "cs" => "C#",
        "m" | "mm" => "Objective-C",
        "swift" => "Swift",
        "dart" => "Dart",
        "rb" => "Ruby",
        "php" => "PHP",
        "lua" => "Lua",
        "r" => "R",
        "ex" | "exs" => "Elixir",
        "erl" => "Erlang",
        "hs" => "Haskell",
        "ml" | "mli" => "OCaml",
        "zig" => "Zig",
        "sh" | "bash" | "zsh" => "Shell",
        "ps1" | "psm1" => "PowerShell",
        "sql" => "SQL",
        "html" | "htm" => "HTML",
        "css" => "CSS",
        "scss" | "sass" | "less" => "Sass and Less",
        "vue" => "Vue",
        "svelte" => "Svelte",
        "proto" => "Protocol Buffers",
        "tf" => "Terraform",
        "mk" => "Makefile",
        _ => return None,
    })
}

/// The lines of `text`; a last one with no end counts.
fn lines_of(text: &[u8]) -> u64 {
    if text.is_empty() {
        return 0;
    }
    let pieces = text.split(|byte| *byte == b'\n').count() as u64;
    // After a last line that ends, there is no other.
    pieces - u64::from(text.ends_with(b"\n"))
}

/// What an archive holds, as the panel shows it.
#[derive(Debug, Default)]
struct Count {
    lines: u64,
    files: u64,
    languages: HashMap<&'static str, u64>,
    /// Some files were not read.
    partial: bool,
}

impl Count {
    fn into_json(self, sha: &str) -> Value {
        let mut languages: Vec<(&str, u64)> = self.languages.into_iter().collect();
        languages.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        languages.truncate(LANGUAGES);
        let languages: Vec<Value> = languages
            .into_iter()
            .map(|(name, lines)| json!({"name": name, "lines": lines}))
            .collect();
        json!({"sha": sha, "lines": self.lines, "files": self.files, "languages": languages, "partial": self.partial})
    }
}

/// Counts the code in a zip archive of a repository, whose files are all inside one folder of its own.
fn count(archive: Vec<u8>) -> Result<Count, GitHubError> {
    let broken = |_| GitHubError::Invalid("the archive GitHub gave could not be read".to_owned());
    let mut archive = zip::ZipArchive::new(Cursor::new(archive)).map_err(broken)?;
    let (mut count, mut read) = (Count::default(), 0u64);
    for index in 0..archive.len() {
        let file = archive.by_index(index).map_err(broken)?;
        if !file.is_file() {
            continue;
        }
        let name = file.name().map_err(broken)?.into_owned();
        let Some((_, path)) = name.split_once('/') else {
            continue;
        };
        let mut folders = path.split('/');
        folders.next_back();
        let Some(language) = language(path).filter(|_| !folders.any(|folder| LEFT_OUT.contains(&folder))) else {
            continue;
        };
        if file.size() > FILE_BYTES {
            count.partial = true;
            continue;
        }
        let mut text = Vec::new();
        // The size the archive declares is not taken on trust.
        if file.take(FILE_BYTES + 1).read_to_end(&mut text).is_err() || text.len() as u64 > FILE_BYTES {
            count.partial = true;
            continue;
        }
        read = read.saturating_add(text.len() as u64);
        if read > UNPACKED_BYTES {
            count.partial = true;
            break;
        }
        if text.contains(&0) {
            continue;
        }
        let lines = lines_of(&text);
        count.lines += lines;
        count.files += 1;
        *count.languages.entry(language).or_default() += lines;
    }
    Ok(count)
}

pub(super) async fn lines(reading: &Reading<'_>, at: &str) -> Result<Value, GitHubError> {
    let (token, generation) = (&reading.access.token, reading.access.generation);
    let url = reading.url(&["commits", reference(at)?], &[])?;
    let named = reading
        .context
        .get_as(token, url, SHA, Some(generation), reading.cancel)
        .await?
        .body();
    let sha = std::str::from_utf8(&named)
        .ok()
        .map(str::trim)
        .filter(|sha| (40..=64).contains(&sha.len()) && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| GitHubError::Invalid("GitHub named no commit".to_owned()))?;
    let key = format!("{}/{}@{sha}", reading.remote.owner, reading.remote.repo);
    if let Some(known) = reading.context.counted(&key, generation) {
        return Ok(known);
    }
    let url = reading.url(&["zipball", sha], &[])?;
    let downloaded = reading
        .context
        .download_tail(token, url, ARCHIVE_BYTES, ARCHIVE_TIME, generation, reading.cancel)
        .await;
    let archive = match downloaded {
        Ok((archive, false)) => archive,
        Ok((_, true)) => return Ok(json!({"sha": sha, "too_big": true})),
        Err(GitHubError::Unexpected { message, .. }) if message == TOO_BIG => {
            return Ok(json!({"sha": sha, "too_big": true}));
        }
        Err(error) => return Err(error),
    };
    // Reading an archive holds a thread: off the ones that serve requests.
    let counted = tokio::task::spawn_blocking(move || count(archive))
        .await
        .map_err(|_| GitHubError::Invalid("the lines could not be counted".to_owned()))??;
    let answer = counted.into_json(sha);
    reading.context.keep_count(key, answer.clone(), generation);
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::{language, lines_of};

    #[test]
    fn a_file_is_code_by_its_name() {
        for (path, said) in [
            ("src/main.rs", Some("Rust")),
            ("a/B.TSX", Some("TypeScript")),
            ("Dockerfile", Some("Dockerfile")),
            ("deep/Makefile", Some("Makefile")),
            ("rules.mk", Some("Makefile")),
            ("web/app.min.js", None),
            ("README.md", None),
            ("Cargo.lock", None),
            ("data.json", None),
            ("LICENSE", None),
            ("a.rs/notes", None),
        ] {
            assert_eq!(language(path), said, "{path}");
        }
    }

    #[test]
    fn a_last_line_with_no_end_is_a_line() {
        for (text, lines) in [
            ("", 0),
            ("a", 1),
            ("a\n", 1),
            ("a\n\nb", 3),
            ("\n", 1),
            ("a\r\nb\r\n", 2),
        ] {
            assert_eq!(lines_of(text.as_bytes()), lines, "{text:?}");
        }
    }
}
