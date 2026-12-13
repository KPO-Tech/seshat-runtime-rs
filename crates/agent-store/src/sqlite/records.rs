//! Memory records in `SQLite` (14.18b1): the `memory_records` table, its full-text index `memory_text` (FTS5, kept in
//! step by triggers, so in the same transaction as the write), and the move of the old entities into it.

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use serde::Deserialize;
use seshat_agent_memory::{
    Category, Filter, Memories, Memory, MemoryFuture, MemoryId, NewMemory, Origin, Scope, Status, chain, now_millis,
    search_words,
};
use seshat_core_types::Error;

use super::{SqliteStore, decode, storage};

/// The records' tables, created with the rest of the schema.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS memory_records (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        scope_kind TEXT NOT NULL,
        scope_id TEXT NOT NULL,
        category TEXT NOT NULL,
        kind TEXT NOT NULL,
        key TEXT,
        content TEXT NOT NULL,
        origin TEXT NOT NULL,
        origin_source TEXT,
        session TEXT,
        message INTEGER,
        status TEXT NOT NULL,
        valid_from INTEGER NOT NULL,
        valid_until INTEGER,
        supersedes INTEGER REFERENCES memory_records(id) ON DELETE SET NULL,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS memory_records_scope ON memory_records (scope_kind, scope_id, status);
    CREATE TABLE IF NOT EXISTS memory_vectors (
        memory_id INTEGER NOT NULL REFERENCES memory_records(id) ON DELETE CASCADE,
        model TEXT NOT NULL,
        dims INTEGER NOT NULL,
        vector BLOB NOT NULL,
        PRIMARY KEY (memory_id, model)
    );
    CREATE TRIGGER IF NOT EXISTS memory_vectors_stale AFTER UPDATE OF content ON memory_records BEGIN
        DELETE FROM memory_vectors WHERE memory_id = new.id;
    END;
    CREATE INDEX IF NOT EXISTS memory_records_supersedes ON memory_records (supersedes);
    CREATE VIRTUAL TABLE IF NOT EXISTS memory_text USING fts5(
        content, key,
        content = 'memory_records', content_rowid = 'id',
        tokenize = 'porter unicode61 remove_diacritics 2'
    );
    CREATE TRIGGER IF NOT EXISTS memory_records_added AFTER INSERT ON memory_records BEGIN
        INSERT INTO memory_text (rowid, content, key) VALUES (new.id, new.content, COALESCE(new.key, ''));
    END;
    CREATE TRIGGER IF NOT EXISTS memory_records_deleted AFTER DELETE ON memory_records BEGIN
        INSERT INTO memory_text (memory_text, rowid, content, key)
            VALUES ('delete', old.id, old.content, COALESCE(old.key, ''));
    END;
    CREATE TRIGGER IF NOT EXISTS memory_records_changed AFTER UPDATE OF content, key ON memory_records BEGIN
        INSERT INTO memory_text (memory_text, rowid, content, key)
            VALUES ('delete', old.id, old.content, COALESCE(old.key, ''));
        INSERT INTO memory_text (rowid, content, key) VALUES (new.id, new.content, COALESCE(new.key, ''));
    END;
";

const COLUMNS: &str = "r.id, r.scope_kind, r.scope_id, r.category, r.kind, r.key, r.content, r.origin, r.origin_source, \
     r.session, r.message, r.status, r.valid_from, r.valid_until, r.supersedes, r.created_at, r.updated_at";

/// An entity of the old `memories` table (14.7d2), as it was written.
#[derive(Deserialize)]
struct OldEntity {
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    observations: Vec<String>,
}

/// Moves each observation of the old entities (14.7d2) into a record of its user's scope, inferred, its kind kept and
/// its entity's name before it (`Name: observation`), in the order they were last changed, then drops their table, in
/// one transaction. An observation already a record of that scope (moved by 14.18b1) is not added again. A database
/// without the old table has nothing to move.
pub(super) fn import_entities(connection: &mut Connection) -> seshat_core_types::Result<usize> {
    let transaction = connection
        .transaction()
        .map_err(storage("the old memories could not be moved"))?;
    let old_table: bool = transaction
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'memories')",
            [],
            |row| row.get(0),
        )
        .map_err(storage("the old memories could not be read"))?;
    if !old_table {
        return Ok(0);
    }
    let rows: Vec<(String, String)> = {
        let mut statement = transaction
            .prepare("SELECT user, record FROM memories ORDER BY revision, rowid")
            .map_err(storage("the old memories could not be read"))?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(storage("the old memories could not be read"))?;
        rows.collect::<Result<_, _>>()
            .map_err(storage("the old memories could not be read"))?
    };
    let mut moved = 0;
    for (user, record) in rows {
        let entity: OldEntity = decode(&record)?;
        let kind = match entity.kind.trim().to_lowercase() {
            kind if kind.is_empty() => "fact".to_owned(),
            kind => kind,
        };
        for observation in &entity.observations {
            let content = format!("{}: {}", entity.name.trim(), observation.trim());
            let known: bool = transaction
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM memory_records WHERE scope_kind = 'user' AND scope_id = ?1 \
                     AND content = ?2)",
                    params![user, content],
                    |row| row.get(0),
                )
                .map_err(storage("the old memories could not be moved"))?;
            if known {
                continue;
            }
            let new = NewMemory::new(
                Scope::User(user.clone()),
                Category::of_entity_kind(&kind),
                kind.clone(),
                content,
                Origin::Inferred,
            );
            insert(&transaction, new, None, now_millis())?;
            moved += 1;
        }
    }
    transaction
        .execute_batch("DROP TABLE memories;")
        .map_err(storage("the old memories could not be moved"))?;
    transaction
        .commit()
        .map_err(storage("the old memories could not be moved"))?;
    Ok(moved)
}

fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn insert(
    connection: &Connection,
    new: NewMemory,
    supersedes: Option<MemoryId>,
    now: u64,
) -> seshat_core_types::Result<Memory> {
    insert_as(connection, new, supersedes, Status::Active, now)
}

fn insert_as(
    connection: &Connection,
    new: NewMemory,
    supersedes: Option<MemoryId>,
    status: Status,
    now: u64,
) -> seshat_core_types::Result<Memory> {
    let (origin, source) = match &new.origin {
        Origin::Stated => ("stated", None),
        Origin::Inferred => ("inferred", None),
        Origin::Source(source) => ("source", Some(source.as_str())),
    };
    connection
        .execute(
            "INSERT INTO memory_records (scope_kind, scope_id, category, kind, key, content, origin, origin_source, \
             session, message, status, valid_from, supersedes, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?13, ?11, ?12, ?11, ?11)",
            params![
                new.scope.kind(),
                new.scope.id(),
                new.category.as_str(),
                new.kind,
                new.key,
                new.content,
                origin,
                source,
                new.session,
                new.message.map(to_i64),
                to_i64(now),
                supersedes.map(|id| to_i64(id.0)),
                status.as_str(),
            ],
        )
        .map_err(storage("the memory could not be written"))?;
    let id = u64::try_from(connection.last_insert_rowid()).unwrap_or_default();
    let mut memory = Memory::from_new(MemoryId(id), new, supersedes, now);
    memory.status = status;
    Ok(memory)
}

fn read(row: &Row<'_>) -> rusqlite::Result<Memory> {
    let unknown = |column: usize, text: &str| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            format!("unknown value {text:?}").into(),
        )
    };
    let number = |value: i64| u64::try_from(value).unwrap_or_default();
    let (scope_kind, scope_id): (String, String) = (row.get(1)?, row.get(2)?);
    let category: String = row.get(3)?;
    let origin: String = row.get(7)?;
    let status: String = row.get(11)?;
    let mut memory = Memory::from_new(
        MemoryId(number(row.get(0)?)),
        NewMemory::new(
            Scope::from_parts(&scope_kind, scope_id).ok_or_else(|| unknown(1, &scope_kind))?,
            Category::parse(&category).ok_or_else(|| unknown(3, &category))?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(6)?,
            match origin.as_str() {
                "stated" => Origin::Stated,
                "inferred" => Origin::Inferred,
                "source" => Origin::Source(row.get::<_, Option<String>>(8)?.unwrap_or_default()),
                _ => return Err(unknown(7, &origin)),
            },
        ),
        row.get::<_, Option<i64>>(14)?.map(|id| MemoryId(number(id))),
        number(row.get(15)?),
    );
    memory.key = row.get(5)?;
    memory.session = row.get(9)?;
    memory.message = row.get::<_, Option<i64>>(10)?.map(number);
    memory.status = Status::parse(&status).ok_or_else(|| unknown(11, &status))?;
    memory.valid_from = number(row.get(12)?);
    memory.valid_until = row.get::<_, Option<i64>>(13)?.map(number);
    memory.updated_at = number(row.get(16)?);
    Ok(memory)
}

/// `(r.scope_kind = ? AND r.scope_id = ?) OR ...` for `scopes`, and its values.
fn scope_clause(scopes: &[Scope]) -> (String, Vec<Value>) {
    let clause = vec!["(r.scope_kind = ? AND r.scope_id = ?)"; scopes.len()].join(" OR ");
    let values = scopes
        .iter()
        .flat_map(|scope| [Value::Text(scope.kind().to_owned()), Value::Text(scope.id().to_owned())])
        .collect();
    (format!("({clause})"), values)
}

fn query(connection: &Connection, sql: &str, values: Vec<Value>) -> seshat_core_types::Result<Vec<Memory>> {
    let mut statement = connection
        .prepare(sql)
        .map_err(storage("the memory could not be read"))?;
    let rows = statement
        .query_map(params_from_iter(values), read)
        .map_err(storage("the memory could not be read"))?;
    rows.collect::<Result<_, _>>()
        .map_err(storage("the memory could not be read"))
}

/// A vector as bytes (little-endian `f32`).
fn vector_bytes(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// A vector from its bytes; `None` for bytes that are not whole numbers.
fn vector_of(bytes: &[u8]) -> Option<Vec<f32>> {
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    Some(
        bytes
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
    )
}

fn not_active() -> Error {
    Error::new(
        seshat_core_types::ErrorKind::InvalidInput,
        "the memory to replace is not an active memory of that scope",
    )
}

impl Memories for SqliteStore {
    fn add(&self, new: NewMemory) -> MemoryFuture<'_, Memory> {
        self.with(move |connection| insert(connection, new.normalized()?, None, now_millis()))
    }

    fn get<'a>(&'a self, scopes: &'a [Scope], id: MemoryId) -> MemoryFuture<'a, Option<Memory>> {
        let scopes = scopes.to_vec();
        self.with(move |connection| {
            if scopes.is_empty() {
                return Ok(None);
            }
            let (clause, mut values) = scope_clause(&scopes);
            values.insert(0, Value::Integer(to_i64(id.0)));
            let sql = format!("SELECT {COLUMNS} FROM memory_records r WHERE r.id = ? AND {clause}");
            Ok(query(connection, &sql, values)?.into_iter().next())
        })
    }

    fn list<'a>(&'a self, scopes: &'a [Scope], filter: &'a Filter) -> MemoryFuture<'a, Vec<Memory>> {
        let (scopes, filter) = (scopes.to_vec(), filter.clone());
        self.with(move |connection| {
            if scopes.is_empty() {
                return Ok(Vec::new());
            }
            let (clause, mut values) = scope_clause(&scopes);
            // The filter in the query, so a large memory is not read whole for a few records.
            let mut sql = format!("SELECT {COLUMNS} FROM memory_records r WHERE {clause}");
            if let Some(category) = filter.category {
                sql.push_str(" AND r.category = ?");
                values.push(Value::Text(category.as_str().to_owned()));
            }
            if let Some(kind) = &filter.kind {
                sql.push_str(" AND r.kind = ?");
                values.push(Value::Text(kind.trim().to_lowercase()));
            }
            if let Some(status) = filter.status {
                sql.push_str(" AND r.status = ?");
                values.push(Value::Text(status.as_str().to_owned()));
            }
            sql.push_str(" ORDER BY r.id DESC");
            query(connection, &sql, values)
        })
    }

    fn by_key<'a>(&'a self, scope: &'a Scope, key: &'a str) -> MemoryFuture<'a, Option<Memory>> {
        let (scope, key) = (scope.clone(), key.trim().to_lowercase());
        self.with(move |connection| {
            let (clause, mut values) = scope_clause(std::slice::from_ref(&scope));
            values.push(Value::Text(key));
            let sql = format!(
                "SELECT {COLUMNS} FROM memory_records r WHERE {clause} AND r.status = 'active' AND r.key = ? \
                 ORDER BY r.id DESC LIMIT 1"
            );
            Ok(query(connection, &sql, values)?.into_iter().next())
        })
    }

    fn search<'a>(&'a self, scopes: &'a [Scope], text: &'a str, limit: usize) -> MemoryFuture<'a, Vec<Memory>> {
        let (scopes, words) = (scopes.to_vec(), search_words(text));
        self.with(move |connection| {
            if scopes.is_empty() || words.is_empty() || limit == 0 {
                return Ok(Vec::new());
            }
            // The words as terms, a long word also as the prefix of its stem (French plurals and conjugations).
            let terms = super::search::terms(&words);
            let (clause, scope_values) = scope_clause(&scopes);
            let mut values = vec![Value::Text(terms)];
            values.extend(scope_values);
            values.push(Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
            let sql = format!(
                "SELECT {COLUMNS} FROM memory_text JOIN memory_records r ON r.id = memory_text.rowid \
                 WHERE memory_text MATCH ? AND {clause} AND r.status = 'active' \
                 ORDER BY bm25(memory_text), r.id DESC LIMIT ?"
            );
            query(connection, &sql, values)
        })
    }

    fn supersede(&self, old: MemoryId, new: NewMemory) -> MemoryFuture<'_, Memory> {
        self.with(move |connection| {
            let new = new.normalized()?;
            let now = now_millis();
            let transaction = connection
                .transaction()
                .map_err(storage("the memory could not be written"))?;
            let changed = transaction
                .execute(
                    "UPDATE memory_records SET status = 'superseded', valid_until = ?1, updated_at = ?1 \
                     WHERE id = ?2 AND scope_kind = ?3 AND scope_id = ?4 AND status = 'active'",
                    params![to_i64(now), to_i64(old.0), new.scope.kind(), new.scope.id()],
                )
                .map_err(storage("the memory could not be written"))?;
            if changed == 0 {
                return Err(not_active());
            }
            let memory = insert(&transaction, new, Some(old), now)?;
            transaction
                .commit()
                .map_err(storage("the memory could not be written"))?;
            Ok(memory)
        })
    }

    fn propose(&self, old: MemoryId, new: NewMemory) -> MemoryFuture<'_, Memory> {
        self.with(move |connection| {
            let new = new.normalized()?;
            let active: bool = connection
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM memory_records WHERE id = ?1 AND scope_kind = ?2                      AND scope_id = ?3 AND status = 'active')",
                    params![to_i64(old.0), new.scope.kind(), new.scope.id()],
                    |row| row.get(0),
                )
                .map_err(storage("the memory could not be read"))?;
            if !active {
                return Err(not_active());
            }
            insert_as(connection, new, Some(old), Status::Pending, now_millis())
        })
    }

    fn resolve<'a>(&'a self, scope: &'a Scope, id: MemoryId, keep_new: bool) -> MemoryFuture<'a, bool> {
        let scope = scope.clone();
        self.with(move |connection| {
            let now = to_i64(now_millis());
            let transaction = connection
                .transaction()
                .map_err(storage("the memory could not be written"))?;
            let old: Option<Option<i64>> = transaction
                .query_row(
                    "SELECT supersedes FROM memory_records WHERE id = ?1 AND scope_kind = ?2 AND scope_id = ?3                      AND status = 'pending'",
                    params![to_i64(id.0), scope.kind(), scope.id()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(storage("the memory could not be read"))?;
            let Some(old) = old else {
                return Ok(false);
            };
            let write = |sql: &str, values: &[&dyn rusqlite::ToSql]| {
                transaction
                    .execute(sql, values)
                    .map_err(storage("the memory could not be written"))
            };
            if keep_new {
                write(
                    "UPDATE memory_records SET status = 'active', valid_from = ?1, updated_at = ?1 WHERE id = ?2",
                    &[&now, &to_i64(id.0)],
                )?;
                if let Some(old) = old {
                    write(
                        "UPDATE memory_records SET status = 'superseded', valid_until = ?1, updated_at = ?1                          WHERE id = ?2 AND status = 'active'",
                        &[&now, &old],
                    )?;
                }
            } else {
                write(
                    "UPDATE memory_records SET status = 'retired', valid_until = ?1, updated_at = ?1 WHERE id = ?2",
                    &[&now, &to_i64(id.0)],
                )?;
            }
            transaction
                .commit()
                .map_err(storage("the memory could not be written"))?;
            Ok(true)
        })
    }

    fn retire<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, bool> {
        let scope = scope.clone();
        self.with(move |connection| {
            let now = to_i64(now_millis());
            let changed = connection
                .execute(
                    "UPDATE memory_records SET status = 'retired', valid_until = ?1, updated_at = ?1 \
                     WHERE id = ?2 AND scope_kind = ?3 AND scope_id = ?4 AND status = 'active'",
                    params![now, to_i64(id.0), scope.kind(), scope.id()],
                )
                .map_err(storage("the memory could not be written"))?;
            Ok(changed > 0)
        })
    }

    fn delete<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, bool> {
        let scope = scope.clone();
        self.with(move |connection| {
            let deleted = connection
                .execute(
                    "DELETE FROM memory_records WHERE id = ?1 AND scope_kind = ?2 AND scope_id = ?3",
                    params![to_i64(id.0), scope.kind(), scope.id()],
                )
                .map_err(storage("the memory could not be written"))?;
            Ok(deleted > 0)
        })
    }

    fn clear<'a>(&'a self, scope: &'a Scope) -> MemoryFuture<'a, usize> {
        let scope = scope.clone();
        self.with(move |connection| {
            connection
                .execute(
                    "DELETE FROM memory_records WHERE scope_kind = ?1 AND scope_id = ?2",
                    params![scope.kind(), scope.id()],
                )
                .map_err(storage("the memories could not be deleted"))
        })
    }

    fn put_vector<'a>(&'a self, id: MemoryId, model: &'a str, vector: &'a [f32]) -> MemoryFuture<'a, ()> {
        let (model, bytes, dims) = (
            model.to_owned(),
            vector_bytes(vector),
            i64::try_from(vector.len()).unwrap_or(0),
        );
        self.with(move |connection| {
            connection
                .execute(
                    "INSERT OR REPLACE INTO memory_vectors (memory_id, model, dims, vector) \
                     SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM memory_records WHERE id = ?1)",
                    params![to_i64(id.0), model, dims, bytes],
                )
                .map(|_| ())
                .map_err(storage("the vector could not be kept"))
        })
    }

    fn vectors<'a>(&'a self, scopes: &'a [Scope], model: &'a str) -> MemoryFuture<'a, Vec<(MemoryId, Vec<f32>)>> {
        let (scopes, model) = (scopes.to_vec(), model.to_owned());
        self.with(move |connection| {
            if scopes.is_empty() {
                return Ok(Vec::new());
            }
            let (clause, mut values) = scope_clause(&scopes);
            values.push(Value::Text(model));
            let sql = format!(
                "SELECT r.id, v.vector FROM memory_records r JOIN memory_vectors v ON v.memory_id = r.id \
                 WHERE {clause} AND r.status = 'active' AND v.model = ?"
            );
            let mut statement = connection
                .prepare(&sql)
                .map_err(storage("the vectors could not be read"))?;
            let rows = statement
                .query_map(params_from_iter(values), |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
                })
                .map_err(storage("the vectors could not be read"))?;
            let mut found = Vec::new();
            for row in rows {
                let (id, bytes) = row.map_err(storage("the vectors could not be read"))?;
                if let Some(vector) = vector_of(&bytes) {
                    found.push((MemoryId(u64::try_from(id).unwrap_or(0)), vector));
                }
            }
            Ok(found)
        })
    }

    fn without_vector<'a>(
        &'a self,
        scopes: &'a [Scope],
        model: &'a str,
        limit: usize,
    ) -> MemoryFuture<'a, Vec<Memory>> {
        let (scopes, model) = (scopes.to_vec(), model.to_owned());
        self.with(move |connection| {
            if scopes.is_empty() || limit == 0 {
                return Ok(Vec::new());
            }
            let (clause, mut values) = scope_clause(&scopes);
            values.push(Value::Text(model));
            values.push(Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
            let sql = format!(
                "SELECT {COLUMNS} FROM memory_records r WHERE {clause} AND r.status = 'active' \
                 AND NOT EXISTS (SELECT 1 FROM memory_vectors v WHERE v.memory_id = r.id AND v.model = ?) \
                 ORDER BY r.id DESC LIMIT ?"
            );
            query(connection, &sql, values)
        })
    }

    fn history<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, Vec<Memory>> {
        let scope = scope.clone();
        self.with(move |connection| {
            let exists = connection
                .query_row(
                    "SELECT 1 FROM memory_records WHERE id = ?1 AND scope_kind = ?2 AND scope_id = ?3",
                    params![to_i64(id.0), scope.kind(), scope.id()],
                    |_| Ok(()),
                )
                .optional()
                .map_err(storage("the memory could not be read"))?;
            if exists.is_none() {
                return Ok(Vec::new());
            }
            // The versions before it (what it supersedes, and so on) and after it (what supersedes it).
            let sql = format!(
                "WITH RECURSIVE back(id, previous) AS ( \
                     SELECT id, supersedes FROM memory_records WHERE id = ?1 \
                     UNION SELECT m.id, m.supersedes FROM memory_records m JOIN back b ON m.id = b.previous), \
                 ahead(id) AS ( \
                     SELECT ?1 UNION SELECT m.id FROM memory_records m JOIN ahead a ON m.supersedes = a.id) \
                 SELECT {COLUMNS} FROM memory_records r \
                 WHERE (r.id IN (SELECT id FROM back) OR r.id IN (SELECT id FROM ahead)) \
                 AND r.scope_kind = ?2 AND r.scope_id = ?3"
            );
            let values = vec![
                Value::Integer(to_i64(id.0)),
                Value::Text(scope.kind().to_owned()),
                Value::Text(scope.id().to_owned()),
            ];
            Ok(chain(&query(connection, &sql, values)?, id))
        })
    }
}
