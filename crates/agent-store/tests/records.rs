//! Memory records (14.18b1): the contract every store of records keeps, `SQLite`'s full-text search, and the move of
//! the old entities.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use seshat_agent_memory::{
    Category, Filter, Memories, Memory, MemoryId, MemoryRecords, NewMemory, Origin, Scope, Status,
};
use seshat_agent_store::SqliteStore;

fn user(id: &str) -> Scope {
    Scope::User(id.into())
}

fn project(id: &str) -> Scope {
    Scope::Project(id.into())
}

fn fact(scope: Scope, content: &str) -> NewMemory {
    NewMemory::new(scope, Category::Semantic, "fact", content, Origin::Stated)
}

fn ids(found: Vec<Memory>) -> Vec<MemoryId> {
    found.into_iter().map(|memory| memory.id).collect()
}

/// Scopes stay apart: a user against a user, a project against a project, a user's own against a project's.
async fn scopes_stay_apart(store: &dyn Memories) {
    let ana = store
        .add(fact(user("ana"), " Ana answers in French. ").with_key(" Answer_Language "))
        .await
        .unwrap();
    assert_eq!(ana.content, "Ana answers in French.", "trimmed");
    assert_eq!(ana.key.as_deref(), Some("answer_language"), "the key in lower case");
    assert_eq!(
        (ana.status, ana.supersedes, ana.valid_until),
        (Status::Active, None, None)
    );
    let bob = store.add(fact(user("bob"), "Bob answers in English.")).await.unwrap();
    let alpha = store
        .add(NewMemory::new(
            project("alpha"),
            Category::Project,
            "decision",
            "The build uses cargo xtask check.",
            Origin::Source("AGENTS.md".into()),
        ))
        .await
        .unwrap();
    store.add(fact(project("beta"), "The build uses make.")).await.unwrap();

    assert_eq!(store.get(&[user("bob")], ana.id).await.unwrap(), None);
    assert_eq!(store.get(&[user("ana")], ana.id).await.unwrap(), Some(ana.clone()));
    assert_eq!(
        ids(store.list(&[user("ana")], &Filter::default()).await.unwrap()),
        [ana.id]
    );
    assert_eq!(
        ids(store
            .list(&[user("ana"), project("alpha")], &Filter::default())
            .await
            .unwrap()),
        [alpha.id, ana.id],
        "the newest first"
    );
    assert!(
        store.list(&[], &Filter::default()).await.unwrap().is_empty(),
        "no scope, nothing"
    );
    assert_eq!(
        ids(store.search(&[user("ana")], "answers", 10).await.unwrap()),
        [ana.id]
    );
    assert_eq!(
        ids(store.search(&[project("alpha")], "build", 10).await.unwrap()),
        [alpha.id]
    );
    assert_eq!(
        store
            .get(&[project("alpha")], alpha.id)
            .await
            .unwrap()
            .map(|memory| memory.origin),
        Some(Origin::Source("AGENTS.md".into()))
    );
    assert!(
        !store.retire(&user("ana"), bob.id).await.unwrap(),
        "not ana's to retire"
    );
    assert!(
        !store.delete(&project("beta"), alpha.id).await.unwrap(),
        "not beta's to delete"
    );
    assert!(store.history(&user("bob"), ana.id).await.unwrap().is_empty());
    assert!(
        store.supersede(bob.id, fact(user("ana"), "Taken over.")).await.is_err(),
        "a record of another scope is not replaced"
    );
}

/// A key finds the active record; a change supersedes it and keeps the history.
async fn changes_keep_their_history(store: &dyn Memories) {
    let ana = store.by_key(&user("ana"), "ANSWER_LANGUAGE").await.unwrap().unwrap();
    assert_eq!(store.by_key(&user("bob"), "answer_language").await.unwrap(), None);
    let changed = store
        .supersede(
            ana.id,
            fact(user("ana"), "Ana answers in English now.").with_key("answer_language"),
        )
        .await
        .unwrap();
    assert_eq!(changed.supersedes, Some(ana.id));
    assert_eq!(
        store
            .by_key(&user("ana"), "answer_language")
            .await
            .unwrap()
            .map(|memory| memory.id),
        Some(changed.id)
    );
    let old = store.get(&[user("ana")], ana.id).await.unwrap().unwrap();
    assert_eq!(old.status, Status::Superseded);
    assert!(old.valid_until.is_some());
    assert!(
        store.supersede(ana.id, fact(user("ana"), "Again.")).await.is_err(),
        "a superseded record is not replaced twice"
    );
    let third = store
        .supersede(changed.id, fact(user("ana"), "Ana answers in Fon."))
        .await
        .unwrap();
    for id in [ana.id, changed.id, third.id] {
        assert_eq!(
            ids(store.history(&user("ana"), id).await.unwrap()),
            [ana.id, changed.id, third.id],
            "the same history from any version"
        );
    }
    assert_eq!(
        ids(store.list(&[user("ana")], &Filter::active()).await.unwrap()),
        [third.id],
        "only the newest is active"
    );
    assert_eq!(
        ids(store.search(&[user("ana")], "answers", 10).await.unwrap()),
        [third.id]
    );
}

/// Retired or deleted: found by neither search nor key.
async fn retired_and_deleted_are_not_found(store: &dyn Memories) {
    let tone = store
        .add(fact(user("ana"), "Ana likes short answers.").with_key("tone"))
        .await
        .unwrap();
    assert!(store.retire(&user("ana"), tone.id).await.unwrap());
    assert!(!store.retire(&user("ana"), tone.id).await.unwrap(), "retired already");
    assert_eq!(store.by_key(&user("ana"), "tone").await.unwrap(), None);
    assert!(!ids(store.search(&[user("ana")], "short", 10).await.unwrap()).contains(&tone.id));
    let retired = Filter::default().with_status(Status::Retired);
    assert_eq!(
        ids(store.list(&[user("ana")], &retired).await.unwrap()),
        [tone.id],
        "kept until deleted"
    );
    assert!(store.delete(&user("ana"), tone.id).await.unwrap());
    assert_eq!(store.get(&[user("ana")], tone.id).await.unwrap(), None);
    assert!(!store.delete(&user("ana"), tone.id).await.unwrap(), "gone already");
    assert!(
        store.add(fact(user("ana"), "   ")).await.is_err(),
        "an empty memory is refused"
    );
}

async fn contract(store: Arc<dyn Memories>) {
    scopes_stay_apart(store.as_ref()).await;
    changes_keep_their_history(store.as_ref()).await;
    retired_and_deleted_are_not_found(store.as_ref()).await;
}

#[tokio::test]
async fn the_record_store_contract() {
    contract(Arc::new(MemoryRecords::new())).await;
    contract(Arc::new(SqliteStore::open_in_memory().unwrap())).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("records.db");
    contract(Arc::new(SqliteStore::open(&path).unwrap())).await;
    let reopened = SqliteStore::open(&path).unwrap();
    assert_eq!(
        reopened.list(&[user("ana")], &Filter::default()).await.unwrap().len(),
        3,
        "records survive a restart"
    );
}

#[tokio::test]
async fn full_text_search_folds_forms_and_accents_and_ranks_the_closest_first() {
    let store = SqliteStore::open_in_memory().unwrap();
    let ana = || user("ana");
    let running = store
        .add(fact(ana(), "Ana is running the tests nightly."))
        .await
        .unwrap();
    let cafe = store.add(fact(ana(), "Ana préfère le café le matin.")).await.unwrap();
    let both = store
        .add(fact(ana(), "Deploys go through staging, then production deploys."))
        .await
        .unwrap();
    let one = store.add(fact(ana(), "Staging has its own database.")).await.unwrap();
    assert_eq!(
        ids(store.search(&[ana()], "run", 10).await.unwrap()),
        [running.id],
        "an English form"
    );
    assert_eq!(
        ids(store.search(&[ana()], "prefere cafe", 10).await.unwrap()),
        [cafe.id],
        "accents folded"
    );
    assert_eq!(
        ids(store.search(&[ana()], "deploy staging", 10).await.unwrap()),
        [both.id, one.id],
        "the record with both words first"
    );
    assert_eq!(
        ids(store.search(&[ana()], "deploy staging", 1).await.unwrap()),
        [both.id],
        "the limit"
    );
    assert!(
        store.search(&[ana()], "\" OR * NEAR(", 10).await.unwrap().is_empty(),
        "FTS5 syntax is read as words"
    );
}

/// A database as 14.18b1 left it: schema version 5, the old entities' table beside the records.
fn old_database(path: &std::path::Path, entities: &[(&str, &str, i64)], records: &[(&str, &str)]) {
    drop(SqliteStore::open(path).unwrap());
    let connection = rusqlite::Connection::open(path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE memories (user TEXT NOT NULL, name_key TEXT NOT NULL, record TEXT NOT NULL,              revision INTEGER NOT NULL, PRIMARY KEY (user, name_key)); PRAGMA user_version = 5;",
        )
        .unwrap();
    for (user, record, revision) in entities {
        let name: serde_json::Value = serde_json::from_str(record).unwrap();
        connection
            .execute(
                "INSERT INTO memories (user, name_key, record, revision) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![user, name["name"].as_str().unwrap().to_lowercase(), record, revision],
            )
            .unwrap();
    }
    for (user, content) in records {
        connection
            .execute(
                "INSERT INTO memory_records (scope_kind, scope_id, category, kind, content, origin, status,                  valid_from, created_at, updated_at) VALUES ('user', ?1, 'semantic', 'fact', ?2, 'inferred',                  'active', 1, 1, 1)",
                rusqlite::params![user, content],
            )
            .unwrap();
    }
}

#[tokio::test]
async fn old_entities_move_into_records_and_their_table_goes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    old_database(
        &path,
        &[
            (
                "ana",
                r#"{"name":"Build","kind":"Procedure","observations":["cargo xtask check","then commit"],"revision":1}"#,
                1,
            ),
            (
                "ana",
                r#"{"name":"tone","kind":"preference","observations":["French","Short answers"],"revision":2}"#,
                2,
            ),
            (
                "bob",
                r#"{"name":"Build","kind":"procedure","observations":["make"],"revision":3}"#,
                3,
            ),
        ],
        // What 14.18b1 moved already; "Short answers" was added after it.
        &[
            ("ana", "Build: cargo xtask check"),
            ("ana", "Build: then commit"),
            ("ana", "tone: French"),
        ],
    );
    let store = SqliteStore::open(&path).unwrap();
    let ana = store.list(&[user("ana")], &Filter::default()).await.unwrap();
    let mut contents: Vec<&str> = ana.iter().map(|memory| memory.content.as_str()).collect();
    contents.sort_unstable();
    assert_eq!(
        contents,
        [
            "Build: cargo xtask check",
            "Build: then commit",
            "tone: French",
            "tone: Short answers"
        ],
        "nothing twice, the new one moved"
    );
    let short = ana
        .iter()
        .find(|memory| memory.content == "tone: Short answers")
        .unwrap();
    assert_eq!(
        (short.category, short.kind.as_str(), &short.origin, short.status),
        (Category::Semantic, "preference", &Origin::Inferred, Status::Active)
    );
    let bob = store.list(&[user("bob")], &Filter::default()).await.unwrap();
    assert_eq!(
        (bob[0].content.as_str(), bob[0].category),
        ("Build: make", Category::Procedural),
        "each user's into their own scope"
    );
    drop(store);
    let connection = rusqlite::Connection::open(&path).unwrap();
    let old_table: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'memories')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!old_table, "the old table is dropped");
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    // 7 since the archive of compacted messages (17.8), 8 since the index of the words of conversations (20.1): opening an
    // old file creates their tables too.
    assert_eq!(version, 8);
    drop(connection);
    assert_eq!(
        SqliteStore::open(&path)
            .unwrap()
            .list(&[user("ana")], &Filter::default())
            .await
            .unwrap()
            .len(),
        4,
        "reopened, nothing moves"
    );
}

/// 14.18c's measure: a recall over 5,000 records of two people and three projects, from a file, with a ten-word query
/// and the default size. The figures are printed (`--nocapture`); the bound is wide, to catch a slow change only.
#[tokio::test]
async fn a_recall_over_five_thousand_records_is_fast() {
    const TOPICS: [&str; 10] = [
        "deploy", "staging", "database", "invoice", "garden", "cargo", "release", "backup", "printer", "budget",
    ];
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open(dir.path().join("many.db")).unwrap();
    let scopes = [user("ana"), user("bob"), project("p1"), project("p2"), project("p3")];
    for n in 0..5_000_usize {
        let scope = scopes[n % scopes.len()].clone();
        let kind = if n % 50 == 0 { "preference" } else { "fact" };
        let content = format!(
            "Note {n}: the {} work of week {} touches the {} and the {}.",
            TOPICS[n % 10],
            n / 100,
            TOPICS[(n / 10) % 10],
            TOPICS[(n / 7) % 10]
        );
        store
            .add(NewMemory::new(
                scope,
                Category::Semantic,
                kind,
                content,
                Origin::Inferred,
            ))
            .await
            .unwrap();
    }
    let query = "how should the deploy to staging handle the database backup before the release";
    let started = std::time::Instant::now();
    let recalled = seshat_agent_memory::recall(&store, &[user("ana"), project("p1")], query, 0, &[])
        .await
        .unwrap();
    let took = started.elapsed();
    println!(
        "recall over 5,000 records: {} ms, {} memories, {} characters",
        took.as_millis(),
        recalled.ids.len(),
        recalled.block.len()
    );
    assert!(!recalled.ids.is_empty() && recalled.block.len() <= seshat_agent_memory::DEFAULT_RECALL_CHARS);
    assert!(took < std::time::Duration::from_millis(250), "{took:?}");
}

/// A memory to confirm (14.18d1): kept pending beside the one it would replace, found by nothing until settled.
async fn pending_waits_for_the_person(store: Arc<dyn Memories>) {
    let old = store
        .add(fact(user("ana"), "Ana works from the office.").with_key("workplace"))
        .await
        .unwrap();
    let new = store
        .propose(old.id, fact(user("ana"), "Ana works from home.").with_key("workplace"))
        .await
        .unwrap();
    assert_eq!((new.status, new.supersedes), (Status::Pending, Some(old.id)));
    assert!(
        store.propose(old.id, fact(user("bob"), "Taken over.")).await.is_err(),
        "only beside an active memory of the same scope"
    );
    assert_eq!(
        store.by_key(&user("ana"), "workplace").await.unwrap().map(|m| m.id),
        Some(old.id)
    );
    assert!(ids(store.search(&[user("ana")], "home", 10).await.unwrap()).is_empty());
    assert!(ids(store.list(&[user("ana")], &Filter::active()).await.unwrap()).contains(&old.id));
    let pending = Filter::default().with_status(Status::Pending);
    assert_eq!(ids(store.list(&[user("ana")], &pending).await.unwrap()), [new.id]);
    assert!(
        !store.resolve(&user("bob"), new.id, true).await.unwrap(),
        "not bob's to settle"
    );
    assert!(
        !store.resolve(&user("ana"), old.id, true).await.unwrap(),
        "only a pending memory"
    );

    assert!(store.resolve(&user("ana"), new.id, true).await.unwrap());
    assert_eq!(
        store.by_key(&user("ana"), "workplace").await.unwrap().map(|m| m.id),
        Some(new.id)
    );
    assert_eq!(
        store.get(&[user("ana")], old.id).await.unwrap().map(|m| m.status),
        Some(Status::Superseded)
    );
    assert_eq!(
        ids(store.history(&user("ana"), new.id).await.unwrap()),
        [old.id, new.id]
    );

    // Keeping the old one sets the new one aside.
    let other = store
        .propose(new.id, fact(user("ana"), "Ana works from the train."))
        .await
        .unwrap();
    assert!(store.resolve(&user("ana"), other.id, false).await.unwrap());
    assert_eq!(
        store.get(&[user("ana")], other.id).await.unwrap().map(|m| m.status),
        Some(Status::Retired)
    );
    assert_eq!(
        store.get(&[user("ana")], new.id).await.unwrap().map(|m| m.status),
        Some(Status::Active)
    );
}

#[tokio::test]
async fn a_pending_memory_waits_on_both_stores() {
    pending_waits_for_the_person(Arc::new(MemoryRecords::new())).await;
    pending_waits_for_the_person(Arc::new(SqliteStore::open_in_memory().unwrap())).await;
}

/// Clearing one scope (14.18e1) leaves every other.
async fn clearing_one_scope_leaves_the_others(store: Arc<dyn Memories>) {
    let ana = store.add(fact(user("ana"), "Ana one.")).await.unwrap();
    store.supersede(ana.id, fact(user("ana"), "Ana two.")).await.unwrap();
    store.add(fact(user("bob"), "Bob one.")).await.unwrap();
    store.add(fact(project("alpha"), "Alpha one.")).await.unwrap();
    assert_eq!(store.clear(&user("ana")).await.unwrap(), 2, "every status");
    assert!(store.list(&[user("ana")], &Filter::default()).await.unwrap().is_empty());
    assert!(store.search(&[user("ana")], "one two", 10).await.unwrap().is_empty());
    assert_eq!(
        store
            .list(&[user("bob"), project("alpha")], &Filter::default())
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(store.clear(&user("ana")).await.unwrap(), 0);
}

#[tokio::test]
async fn clearing_a_scope_on_both_stores() {
    clearing_one_scope_leaves_the_others(Arc::new(MemoryRecords::new())).await;
    clearing_one_scope_leaves_the_others(Arc::new(SqliteStore::open_in_memory().unwrap())).await;
}
