//! Sessions in `SQLite`.

mod records;
mod search;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Map, Value};
use seshat_agent_graph::checkpoint::{Checkpoint, CheckpointFuture, CheckpointStore};
use seshat_agent_loop::session::{MessageHit, Session, SessionId, SessionStore, SessionSummary, StoreFuture};
use seshat_core_types::{Error, ErrorKind, Message};

/// The schema version this code writes, kept in `SQLite`'s `user_version`.
const SCHEMA_VERSION: i64 = 8;

/// The version that indexes the words of past conversations (20.1): opening an older database indexes what it holds.
const SEARCH_VERSION: i64 = 8;

/// The version that keeps memory as records only (14.18b2): opening an older database moves its last entities into
/// them and drops the entities' table.
const RECORDS_VERSION: i64 = 6;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS sessions (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        id TEXT UNIQUE,
        metadata TEXT NOT NULL,
        approved TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS messages (
        session_seq INTEGER NOT NULL REFERENCES sessions(seq) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        body TEXT NOT NULL,
        PRIMARY KEY (session_seq, position)
    );
    CREATE TABLE IF NOT EXISTS archived_messages (
        session_seq INTEGER NOT NULL REFERENCES sessions(seq) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        body TEXT NOT NULL,
        PRIMARY KEY (session_seq, position)
    );
    CREATE TABLE IF NOT EXISTS checkpoints (
        thread TEXT PRIMARY KEY,
        record TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
";

/// Sessions in a `SQLite` database: a file, or memory for tests.
///
/// One connection behind a mutex; every operation runs on tokio's blocking pool, so the async runtime never waits
/// on the disk. Appending a turn is a few inserts in one transaction.
///
/// ```
/// use seshat_agent_loop::session::SessionStore;
/// use seshat_agent_store::SqliteStore;
///
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// let store = SqliteStore::open_in_memory().unwrap();
/// let session = store.create(Default::default()).await.unwrap();
/// assert_eq!(store.list().await.unwrap().len(), 1);
/// # let _ = session;
/// # });
/// ```
#[derive(Clone, Debug)]
pub struct SqliteStore {
    connection: Arc<Mutex<Connection>>,
}

impl SqliteStore {
    /// Opens (or creates) the database at `path`. It runs once, before any session is used: the opening itself
    /// blocks, as opening a file does.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::Storage`] error when the file cannot be opened, or holds a newer schema.
    pub fn open(path: impl AsRef<Path>) -> seshat_core_types::Result<Self> {
        let connection = Connection::open(path).map_err(storage("the database could not be opened"))?;
        Self::prepare(connection, true)
    }

    /// A database in memory, gone with the store.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::Storage`] error if `SQLite` cannot start.
    pub fn open_in_memory() -> seshat_core_types::Result<Self> {
        let connection = Connection::open_in_memory().map_err(storage("the database could not be opened"))?;
        Self::prepare(connection, false)
    }

    fn prepare(mut connection: Connection, file: bool) -> seshat_core_types::Result<Self> {
        if file {
            // Readers do not block the writer, and a commit is durable enough without a sync on every write.
            connection
                .execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")
                .map_err(storage("the database could not be set up"))?;
        }
        connection
            .execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(storage("the database could not be set up"))?;
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(storage("the schema version could not be read"))?;
        if version > SCHEMA_VERSION {
            return Err(Error::new(
                ErrorKind::Storage,
                format!("the database has schema version {version}; this code knows up to {SCHEMA_VERSION}"),
            ));
        }
        connection
            .execute_batch(SCHEMA)
            .map_err(storage("the schema could not be created"))?;
        connection
            .execute_batch(records::SCHEMA)
            .map_err(storage("the schema could not be created"))?;
        if version < RECORDS_VERSION {
            records::import_entities(&mut connection)?;
        }
        connection
            .execute_batch(search::SCHEMA)
            .map_err(storage("the schema could not be created"))?;
        if version < SEARCH_VERSION {
            search::backfill(&mut connection)?;
        }
        connection
            .execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
            .map_err(storage("the schema version could not be written"))?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    /// The settings row, as the JSON a host wrote, or `None` when there is none yet.
    ///
    /// The store keeps the text and does not read it: its shape belongs to the host that owns the settings.
    #[must_use]
    pub fn settings_json(&self) -> StoreFuture<'_, Option<String>> {
        self.with(|connection| {
            connection
                .query_row("SELECT value FROM settings WHERE key = 'settings'", [], |row| {
                    row.get(0)
                })
                .optional()
                .map_err(storage("the settings could not be read"))
        })
    }

    /// Writes the settings row, replacing the one before it.
    #[must_use]
    pub fn save_settings_json(&self, json: String) -> StoreFuture<'_, ()> {
        self.with(move |connection| {
            connection
                .execute(
                    "INSERT INTO settings (key, value) VALUES ('settings', ?1)\n                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![json],
                )
                .map(|_| ())
                .map_err(storage("the settings could not be written"))
        })
    }

    /// Runs `work` on the connection, on the blocking pool.
    fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> seshat_core_types::Result<T> + Send + 'static,
    ) -> StoreFuture<'static, T> {
        let connection = Arc::clone(&self.connection);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || work(&mut lock(&connection)))
                .await
                .map_err(|error| Error::new(ErrorKind::Storage, "the store task failed").with_source(error))?
        })
    }
}

// A panic inside a transaction rolls it back when the transaction is dropped, so the connection is still sound.
fn lock(connection: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    connection.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SessionStore for SqliteStore {
    fn create(&self, metadata: Map<String, Value>) -> StoreFuture<'_, Session> {
        let metadata_json = Value::Object(metadata.clone()).to_string();
        self.with(move |connection| {
            let transaction = writing(connection, "the session could not be created")?;
            transaction
                .execute(
                    "INSERT INTO sessions (metadata, approved) VALUES (?1, '[]')",
                    params![metadata_json],
                )
                .map_err(storage("the session could not be created"))?;
            let seq = transaction.last_insert_rowid();
            let id = format!("session-{seq}");
            transaction
                .execute("UPDATE sessions SET id = ?1 WHERE seq = ?2", params![id, seq])
                .map_err(storage("the session could not be created"))?;
            transaction
                .commit()
                .map_err(storage("the session could not be created"))?;
            Ok(Session::new(SessionId::new(id), metadata))
        })
    }

    fn load<'a>(&'a self, id: &'a SessionId) -> StoreFuture<'a, Option<Session>> {
        let id = id.clone();
        self.with(move |connection| {
            let row: Option<(i64, String, String)> = connection
                .query_row(
                    "SELECT seq, metadata, approved FROM sessions WHERE id = ?1",
                    params![id.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(storage("the session could not be read"))?;
            let Some((seq, metadata, approved)) = row else {
                return Ok(None);
            };
            let mut statement = connection
                .prepare_cached("SELECT body FROM messages WHERE session_seq = ?1 ORDER BY position")
                .map_err(storage("the transcript could not be read"))?;
            let bodies = statement
                .query_map(params![seq], |row| row.get::<_, String>(0))
                .map_err(storage("the transcript could not be read"))?;
            let mut messages = Vec::new();
            for body in bodies {
                let body = body.map_err(storage("the transcript could not be read"))?;
                messages.push(decode::<Message>(&body)?);
            }
            let mut archived = Vec::new();
            let mut statement = connection
                .prepare_cached("SELECT body FROM archived_messages WHERE session_seq = ?1 ORDER BY position")
                .map_err(storage("the archive could not be read"))?;
            let bodies = statement
                .query_map(params![seq], |row| row.get::<_, String>(0))
                .map_err(storage("the archive could not be read"))?;
            for body in bodies {
                let body = body.map_err(storage("the archive could not be read"))?;
                archived.push(decode::<Message>(&body)?);
            }
            let mut session = Session::new(id, decode::<Map<String, Value>>(&metadata)?);
            session.messages = messages;
            session.archived = archived;
            session.approved_tools = decode(&approved)?;
            Ok(Some(session))
        })
    }

    fn append<'a>(&'a self, id: &'a SessionId, messages: &'a [Message]) -> StoreFuture<'a, ()> {
        let id = id.clone();
        let bodies = match encode_all(messages) {
            Ok(bodies) => bodies,
            Err(error) => return Box::pin(std::future::ready(Err(error))),
        };
        let written = messages.to_vec();
        self.with(move |connection| {
            let transaction = writing(connection, "the messages could not be written")?;
            let seq = seq_of(&transaction, &id)?;
            let next: i64 = transaction
                .query_row(
                    "SELECT COALESCE(MAX(position) + 1, 0) FROM messages WHERE session_seq = ?1",
                    params![seq],
                    |row| row.get(0),
                )
                .map_err(storage("the messages could not be written"))?;
            insert_messages(&transaction, seq, next, &bodies)?;
            search::index(&transaction, seq, false, next, &written)?;
            transaction
                .commit()
                .map_err(storage("the messages could not be written"))
        })
    }

    fn replace<'a>(&'a self, session: &'a Session) -> StoreFuture<'a, ()> {
        let id = session.id.clone();
        let metadata = Value::Object(session.metadata.clone()).to_string();
        let encoded = encode_all(&session.messages).and_then(|bodies| {
            let archived = encode_all(&session.archived)?;
            serde_json::to_string(&session.approved_tools)
                .map(|approved| (bodies, archived, approved))
                .map_err(json)
        });
        let (bodies, archived, approved) = match encoded {
            Ok(encoded) => encoded,
            Err(error) => return Box::pin(std::future::ready(Err(error))),
        };
        let (live_messages, archived_messages) = (session.messages.clone(), session.archived.clone());
        self.with(move |connection| {
            let transaction = writing(connection, "the session could not be written")?;
            let seq = seq_of(&transaction, &id)?;
            transaction
                .execute(
                    "UPDATE sessions SET metadata = ?1, approved = ?2 WHERE seq = ?3",
                    params![metadata, approved, seq],
                )
                .map_err(storage("the session could not be written"))?;
            write_transcript(
                &transaction,
                seq,
                (&bodies, &live_messages),
                (&archived, &archived_messages),
            )?;
            transaction
                .commit()
                .map_err(storage("the session could not be written"))
        })
    }

    fn update_metadata<'a>(&'a self, id: &'a SessionId, changes: Map<String, Value>) -> StoreFuture<'a, bool> {
        let id = id.clone();
        self.with(move |connection| {
            let transaction = writing(connection, "the session could not be written")?;
            let stored: Option<String> = transaction
                .query_row(
                    "SELECT metadata FROM sessions WHERE id = ?1",
                    params![id.as_str()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(storage("the session could not be read"))?;
            let Some(stored) = stored else { return Ok(false) };
            let mut metadata = decode::<Map<String, Value>>(&stored)?;
            for (key, value) in changes {
                if value.is_null() {
                    metadata.remove(&key);
                } else {
                    metadata.insert(key, value);
                }
            }
            transaction
                .execute(
                    "UPDATE sessions SET metadata = ?1 WHERE id = ?2",
                    params![Value::Object(metadata).to_string(), id.as_str()],
                )
                .map_err(storage("the session could not be written"))?;
            transaction
                .commit()
                .map_err(storage("the session could not be written"))?;
            Ok(true)
        })
    }

    fn approve<'a>(&'a self, id: &'a SessionId, tools: &'a BTreeSet<String>) -> StoreFuture<'a, ()> {
        let id = id.clone();
        let tools = tools.clone();
        self.with(move |connection| {
            let transaction = writing(connection, "the session could not be written")?;
            let seq = seq_of(&transaction, &id)?;
            let stored: String = transaction
                .query_row("SELECT approved FROM sessions WHERE seq = ?1", params![seq], |row| {
                    row.get(0)
                })
                .map_err(storage("the session could not be read"))?;
            let mut approved: BTreeSet<String> = decode(&stored)?;
            approved.extend(tools);
            let approved = serde_json::to_string(&approved).map_err(json)?;
            transaction
                .execute(
                    "UPDATE sessions SET approved = ?1 WHERE seq = ?2",
                    params![approved, seq],
                )
                .map_err(storage("the session could not be written"))?;
            transaction
                .commit()
                .map_err(storage("the session could not be written"))
        })
    }

    fn rewrite_transcript<'a>(
        &'a self,
        id: &'a SessionId,
        messages: &'a [Message],
        archived: &'a [Message],
    ) -> StoreFuture<'a, ()> {
        let id = id.clone();
        let encoded = encode_all(messages).and_then(|bodies| Ok((bodies, encode_all(archived)?)));
        let (bodies, archived_bodies) = match encoded {
            Ok(encoded) => encoded,
            Err(error) => return Box::pin(std::future::ready(Err(error))),
        };
        let (messages, archived) = (messages.to_vec(), archived.to_vec());
        self.with(move |connection| {
            let transaction = writing(connection, "the session could not be written")?;
            let seq = seq_of(&transaction, &id)?;
            write_transcript(&transaction, seq, (&bodies, &messages), (&archived_bodies, &archived))?;
            transaction
                .commit()
                .map_err(storage("the session could not be written"))
        })
    }

    fn delete<'a>(&'a self, id: &'a SessionId) -> StoreFuture<'a, bool> {
        let id = id.clone();
        self.with(move |connection| {
            let transaction = writing(connection, "the session could not be deleted")?;
            if let Ok(seq) = seq_of(&transaction, &id) {
                search::forget(&transaction, seq)?;
            }
            let deleted = transaction
                .execute("DELETE FROM sessions WHERE id = ?1", params![id.as_str()])
                .map_err(storage("the session could not be deleted"))?;
            transaction
                .commit()
                .map_err(storage("the session could not be deleted"))?;
            Ok(deleted > 0)
        })
    }

    fn search<'a>(&'a self, words: &'a [String], limit: usize) -> StoreFuture<'a, Vec<MessageHit>> {
        let words = words.to_vec();
        self.with(move |connection| search::search(connection, &words, limit))
    }

    fn list(&self) -> StoreFuture<'_, Vec<SessionSummary>> {
        self.with(|connection| {
            let mut statement = connection
                .prepare_cached(
                    "SELECT id, metadata, (SELECT COUNT(*) FROM messages WHERE session_seq = seq)
                     FROM sessions ORDER BY seq",
                )
                .map_err(storage("the sessions could not be listed"))?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })
                .map_err(storage("the sessions could not be listed"))?;
            let mut summaries = Vec::new();
            for row in rows {
                let (id, metadata, count) = row.map_err(storage("the sessions could not be listed"))?;
                summaries.push(summary(
                    SessionId::new(id),
                    decode(&metadata)?,
                    usize::try_from(count).unwrap_or(0),
                ));
            }
            Ok(summaries)
        })
    }
}

impl CheckpointStore for SqliteStore {
    fn save<'a>(&'a self, thread: &'a str, checkpoint: &'a Checkpoint) -> CheckpointFuture<'a, ()> {
        let thread = thread.to_owned();
        let record = match serde_json::to_string(checkpoint) {
            Ok(record) => record,
            Err(error) => return Box::pin(std::future::ready(Err(json(error)))),
        };
        self.with(move |connection| {
            connection
                .execute(
                    "INSERT INTO checkpoints (thread, record) VALUES (?1, ?2)
                     ON CONFLICT (thread) DO UPDATE SET record = excluded.record",
                    params![thread, record],
                )
                .map_err(storage("the checkpoint could not be written"))?;
            Ok(())
        })
    }

    fn load<'a>(&'a self, thread: &'a str) -> CheckpointFuture<'a, Option<Checkpoint>> {
        let thread = thread.to_owned();
        self.with(move |connection| {
            let record: Option<String> = connection
                .query_row(
                    "SELECT record FROM checkpoints WHERE thread = ?1",
                    params![thread],
                    |row| row.get(0),
                )
                .optional()
                .map_err(storage("the checkpoint could not be read"))?;
            record.map(|record| decode(&record)).transpose()
        })
    }

    fn delete<'a>(&'a self, thread: &'a str) -> CheckpointFuture<'a, bool> {
        let thread = thread.to_owned();
        self.with(move |connection| {
            let deleted = connection
                .execute("DELETE FROM checkpoints WHERE thread = ?1", params![thread])
                .map_err(storage("the checkpoint could not be deleted"))?;
            Ok(deleted > 0)
        })
    }
}

fn summary(id: SessionId, metadata: Map<String, Value>, message_count: usize) -> SessionSummary {
    let mut summary = SessionSummary::new(id, message_count);
    summary.metadata = metadata;
    summary
}

fn seq_of(transaction: &Transaction<'_>, id: &SessionId) -> seshat_core_types::Result<i64> {
    transaction
        .query_row("SELECT seq FROM sessions WHERE id = ?1", params![id.as_str()], |row| {
            row.get(0)
        })
        .optional()
        .map_err(storage("the session could not be found"))?
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, format!("there is no session `{id}`")))
}

/// A transaction that holds the write lock from its start, for a write to a session: one that read first and asked for
/// the lock after would fail, without waiting, when another opening of the file wrote in between.
fn writing<'a>(connection: &'a mut Connection, failure: &'static str) -> seshat_core_types::Result<Transaction<'a>> {
    connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage(failure))
}

/// Puts `live` in place of the transcript of the session `seq`, and `archive` in place of its archive: each is the rows
/// to store and the messages to index.
fn write_transcript(
    transaction: &Transaction<'_>,
    seq: i64,
    live: (&[String], &[Message]),
    archive: (&[String], &[Message]),
) -> seshat_core_types::Result<()> {
    transaction
        .execute("DELETE FROM messages WHERE session_seq = ?1", params![seq])
        .map_err(storage("the session could not be written"))?;
    insert_messages(transaction, seq, 0, live.0)?;
    transaction
        .execute("DELETE FROM archived_messages WHERE session_seq = ?1", params![seq])
        .map_err(storage("the session could not be written"))?;
    for (position, body) in (0_i64..).zip(archive.0) {
        transaction
            .execute(
                "INSERT INTO archived_messages (session_seq, position, body) VALUES (?1, ?2, ?3)",
                params![seq, position, body],
            )
            .map_err(storage("the session could not be written"))?;
    }
    search::forget(transaction, seq)?;
    search::index(transaction, seq, false, 0, live.1)?;
    search::index(transaction, seq, true, 0, archive.1)
}

fn insert_messages(
    transaction: &Transaction<'_>,
    seq: i64,
    first: i64,
    bodies: &[String],
) -> seshat_core_types::Result<()> {
    let mut statement = transaction
        .prepare_cached("INSERT INTO messages (session_seq, position, body) VALUES (?1, ?2, ?3)")
        .map_err(storage("the messages could not be written"))?;
    for (position, body) in (first..).zip(bodies) {
        statement
            .execute(params![seq, position, body])
            .map_err(storage("the messages could not be written"))?;
    }
    Ok(())
}

fn encode_all(messages: &[Message]) -> seshat_core_types::Result<Vec<String>> {
    messages
        .iter()
        .map(|message| serde_json::to_string(message).map_err(json))
        .collect()
}

fn decode<T: serde::de::DeserializeOwned>(text: &str) -> seshat_core_types::Result<T> {
    serde_json::from_str(text).map_err(json)
}

fn json(error: serde_json::Error) -> Error {
    Error::new(ErrorKind::Storage, "a stored value is not valid JSON").with_source(error)
}

fn storage(message: &'static str) -> impl Fn(rusqlite::Error) -> Error {
    move |error| Error::new(ErrorKind::Storage, message).with_source(error)
}
