//! The words of past conversations (20.1): an FTS5 table of what the person and the agent wrote in each message, live and
//! archived, kept as messages are written, so that a word said in one conversation is found from another.
//!
//! The table's row id says where a hit is, so nothing else is stored: `session_seq << 25 | archived << 24 | position`
//! (a session has at most 16 million messages in each part). Deleting a session's rows is a range delete on the row id,
//! not a scan. Tool results are not indexed: they are bulky and rarely what a later conversation asks for.

use rusqlite::types::Value;
use rusqlite::{Connection, Transaction, params};
use serde_json::{Map, Value as Json};
use seshat_agent_loop::session::{MessageHit, SessionId};
use seshat_core_types::{Message, Role};

use super::{decode, storage};

pub(super) const SCHEMA: &str = "
    CREATE VIRTUAL TABLE IF NOT EXISTS message_search USING fts5(
        text, role UNINDEXED,
        tokenize = 'porter unicode61 remove_diacritics 2'
    );
";

/// The longest text of one message that is indexed, in characters.
const MAX_CHARS: usize = 20_000;
/// The span of row ids one session owns.
const SESSION_SPAN: i64 = 1 << 25;
/// The bit that marks an archived message.
const ARCHIVED: i64 = 1 << 24;

fn row_id(seq: i64, archived: bool, position: i64) -> i64 {
    seq * SESSION_SPAN + if archived { ARCHIVED } else { 0 } + position
}

/// The words of a message worth indexing: those of the person and of the agent, not the tool results.
fn indexed_text(message: &Message) -> Option<(&'static str, String)> {
    let text = message.text();
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let role = match message.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    Some((role, text.chars().take(MAX_CHARS).collect()))
}

/// Indexes the messages of one part of a session, from position `first`.
pub(super) fn index(
    transaction: &Transaction<'_>,
    seq: i64,
    archived: bool,
    first: i64,
    messages: &[Message],
) -> seshat_core_types::Result<()> {
    let mut statement = transaction
        .prepare_cached("INSERT INTO message_search (rowid, text, role) VALUES (?1, ?2, ?3)")
        .map_err(storage("the messages could not be indexed"))?;
    for (position, message) in (first..).zip(messages) {
        if let Some((role, text)) = indexed_text(message) {
            statement
                .execute(params![row_id(seq, archived, position), text, role])
                .map_err(storage("the messages could not be indexed"))?;
        }
    }
    Ok(())
}

/// Forgets everything indexed of a session.
pub(super) fn forget(transaction: &Transaction<'_>, seq: i64) -> seshat_core_types::Result<()> {
    transaction
        .execute(
            "DELETE FROM message_search WHERE rowid BETWEEN ?1 AND ?2",
            params![seq * SESSION_SPAN, (seq + 1) * SESSION_SPAN - 1],
        )
        .map_err(storage("the messages could not be indexed"))?;
    Ok(())
}

/// Indexes the sessions that were stored before the index existed.
pub(super) fn backfill(connection: &mut Connection) -> seshat_core_types::Result<()> {
    let transaction = connection
        .transaction()
        .map_err(storage("the messages could not be indexed"))?;
    for (table, archived) in [("messages", false), ("archived_messages", true)] {
        let mut rows: Vec<(i64, i64, String)> = Vec::new();
        {
            let mut statement = transaction
                .prepare(&format!("SELECT session_seq, position, body FROM {table}"))
                .map_err(storage("the messages could not be indexed"))?;
            let found = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .map_err(storage("the messages could not be indexed"))?;
            for row in found {
                rows.push(row.map_err(storage("the messages could not be indexed"))?);
            }
        }
        for (seq, position, body) in rows {
            // A body that no longer decodes is left out of the index, not a reason to refuse the database.
            if let Ok(message) = decode::<Message>(&body) {
                index(&transaction, seq, archived, position, std::slice::from_ref(&message))?;
            }
        }
    }
    transaction
        .commit()
        .map_err(storage("the messages could not be indexed"))
}

/// The terms to match for `words`, joined with OR: each word as a term, and a long word as a prefix of its stem too, so that
/// the plural, the feminine or the conjugated form of a French word is found (`terrains`, `acheté` and `achète` all start
/// with the stem of `acheter`); FTS5's own stemmer only knows English. Each word is quoted: it holds only letters and
/// digits, so it is a term and never FTS5 syntax.
pub(super) fn terms(words: &[String]) -> String {
    words
        .iter()
        .map(|word| {
            let letters = word.chars().count();
            if letters >= 6 {
                // Four to five letters: long enough to be specific, short enough to precede a French ending.
                let stem: String = word.chars().take((letters - 2).clamp(4, 5)).collect();
                format!("\"{word}\" OR \"{stem}\"*")
            } else {
                format!("\"{word}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// The best passages of past conversations for `words`, the best first.
pub(super) fn search(
    connection: &Connection,
    words: &[String],
    limit: usize,
) -> seshat_core_types::Result<Vec<MessageHit>> {
    if words.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let mut statement = connection
        .prepare_cached(
            "SELECT s.id, s.metadata, (m.rowid & 16777215), ((m.rowid >> 24) & 1), m.role, \
                    snippet(message_search, 0, '', '', ' … ', 64) \
             FROM message_search m JOIN sessions s ON s.seq = (m.rowid >> 25) \
             WHERE message_search MATCH ?1 ORDER BY bm25(message_search), m.rowid DESC LIMIT ?2",
        )
        .map_err(storage("the conversations could not be searched"))?;
    let found = statement
        .query_map(
            params![Value::Text(terms(words)), i64::try_from(limit).unwrap_or(i64::MAX)],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )
        .map_err(storage("the conversations could not be searched"))?;
    let mut hits = Vec::new();
    for row in found {
        let (id, metadata, position, archived, role, passage) =
            row.map_err(storage("the conversations could not be searched"))?;
        let mut hit = MessageHit::new(
            SessionId::new(id),
            usize::try_from(position).unwrap_or(0),
            archived == 1,
            role,
            passage,
        );
        hit.metadata = decode::<Map<String, Json>>(&metadata)?;
        hits.push(hit);
    }
    Ok(hits)
}
