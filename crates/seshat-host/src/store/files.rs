//! Files a person attaches to a session.
//!
//! One folder per file: `<root>/<id>/meta.json` and the content under its own name, so the agent gets a path with the
//! right extension and reads it on demand (the chat reading plan); the host never hands the bytes to the model.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use seshat_agent_loop::session::SessionId;

use crate::util::{new_id, now, safe_component, storage, write_atomic};

const META: &str = "meta.json";

/// What is known about an attached file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileRecord {
    /// Its id.
    pub id: String,
    /// The session it was attached to.
    pub session: String,
    /// Its name, as it is on disk.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// When it was attached, in seconds since the Unix epoch.
    pub created_at: u64,
}

/// The attached files, under one folder.
#[derive(Clone, Debug)]
pub struct FileStore {
    root: PathBuf,
}

impl FileStore {
    /// Files under `root` (created on the first `add`).
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Attaches `bytes` to `session` under `name` (cleaned to one safe file name).
    ///
    /// # Errors
    /// The session id is not a plain id, or the file cannot be written.
    pub fn add(&self, session: &SessionId, name: &str, bytes: &[u8]) -> seshat_core_types::Result<FileRecord> {
        safe_component(session.as_str())?;
        let record = FileRecord {
            id: new_id("file"),
            session: session.as_str().to_owned(),
            name: clean_name(name),
            size: bytes.len() as u64,
            created_at: now(),
        };
        let dir = self.root.join(&record.id);
        std::fs::create_dir_all(&dir).map_err(|e| storage(format!("`{}` could not be created", dir.display()), e))?;
        let meta =
            serde_json::to_vec_pretty(&record).map_err(|e| storage("the file record could not be encoded", e))?;
        let written = write_atomic(&dir.join(&record.name), bytes).and_then(|()| write_atomic(&dir.join(META), &meta));
        if let Err(e) = written {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
        Ok(record)
    }

    /// The record of file `id`.
    ///
    /// # Errors
    /// The id is not a plain id, or the record cannot be read.
    pub fn get(&self, id: &str) -> seshat_core_types::Result<Option<FileRecord>> {
        let meta = self.root.join(safe_component(id)?).join(META);
        match std::fs::read_to_string(&meta) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| storage(format!("`{}` is not a file record", meta.display()), e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(storage(format!("`{}` could not be read", meta.display()), e)),
        }
    }

    /// The path of the content of file `id`: what the agent is given.
    ///
    /// # Errors
    /// As [`get`](Self::get).
    pub fn content_path(&self, id: &str) -> seshat_core_types::Result<Option<PathBuf>> {
        Ok(self.get(id)?.map(|r| self.root.join(&r.id).join(&r.name)))
    }

    /// The content of file `id`.
    ///
    /// # Errors
    /// As [`get`](Self::get), or the content cannot be read.
    pub fn read(&self, id: &str) -> seshat_core_types::Result<Option<Vec<u8>>> {
        let Some(path) = self.content_path(id)? else {
            return Ok(None);
        };
        std::fs::read(&path)
            .map(Some)
            .map_err(|e| storage(format!("`{}` could not be read", path.display()), e))
    }

    /// The files of `session`, oldest first.
    ///
    /// # Errors
    /// The folder cannot be read.
    pub fn list(&self, session: &SessionId) -> seshat_core_types::Result<Vec<FileRecord>> {
        let mut found: Vec<FileRecord> = self
            .all()
            .into_iter()
            .filter(|r| r.session == session.as_str())
            .collect();
        found.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
        Ok(found)
    }

    /// Deletes file `id`; `false` when there was none.
    ///
    /// # Errors
    /// The id is not a plain id, or the folder cannot be deleted.
    pub fn delete(&self, id: &str) -> seshat_core_types::Result<bool> {
        let dir = self.root.join(safe_component(id)?);
        if !dir.is_dir() {
            return Ok(false);
        }
        std::fs::remove_dir_all(&dir).map_err(|e| storage(format!("`{}` could not be deleted", dir.display()), e))?;
        Ok(true)
    }

    /// Deletes every file of `session`; how many there were.
    ///
    /// # Errors
    /// As [`delete`](Self::delete).
    pub fn delete_session(&self, session: &SessionId) -> seshat_core_types::Result<usize> {
        let mut count = 0;
        for record in self.list(session)? {
            if self.delete(&record.id)? {
                count += 1;
            }
        }
        Ok(count)
    }

    fn all(&self) -> Vec<FileRecord> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut records = Vec::new();
        for entry in entries.flatten() {
            // A folder that is not a file of ours (or half written) is skipped, not an error for the others.
            if let Some(id) = entry.file_name().to_str()
                && let Ok(Some(record)) = self.get(id)
            {
                records.push(record);
            }
        }
        records
    }
}

/// One safe file name: no folders, no characters Windows refuses, no leading dots or spaces, never empty or `meta.json`.
fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = last
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let cleaned: String = cleaned.chars().take(120).collect();
    if cleaned.is_empty() || cleaned.eq_ignore_ascii_case(META) {
        "file".to_owned()
    } else {
        cleaned
    }
}

/// An attached file with no panel of its own, read as Markdown: an HTML page as `web_fetch` reads one, TeX as its text.
/// `None` for any other kind (sound would need speech-to-text, which the host does not have).
#[must_use]
pub fn file_markdown(name: &str, bytes: &[u8]) -> Option<String> {
    let extension = name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase())?;
    let text = || String::from_utf8_lossy(bytes).into_owned();
    match extension.as_str() {
        "html" | "htm" => Some(seshat_web_fetch::html_to_markdown(&text())),
        "tex" => Some(text()),
        _ => None,
    }
}
