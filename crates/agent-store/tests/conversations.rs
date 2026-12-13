//! The words of past conversations (20.1): what the person and the agent wrote is found from another conversation, the
//! archived part after a compaction too, tool results are not indexed, a deleted conversation is forgotten, an old database
//! is indexed when opened, and French words are found in their other forms (20.2).
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Map, json};
use seshat_agent_loop::session::{MessageHit, SessionId, SessionStore};
use seshat_agent_store::SqliteStore;
use seshat_core_types::{ContentBlock, Message, Role};

fn words(text: &str) -> Vec<String> {
    seshat_agent_memory::search_words(text)
}

async fn session_with(store: &SqliteStore, title: &str, texts: &[&str]) -> SessionId {
    let mut metadata = Map::new();
    metadata.insert("title".into(), json!(title));
    let session = store.create(metadata).await.unwrap();
    let messages: Vec<Message> = texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            if i % 2 == 0 {
                Message::user(*text)
            } else {
                Message::assistant(*text)
            }
        })
        .collect();
    store.append(&session.id, &messages).await.unwrap();
    session.id
}

async fn found(store: &SqliteStore, query: &str) -> Vec<MessageHit> {
    store.search(&words(query), 10).await.unwrap()
}

#[tokio::test]
async fn a_word_said_in_one_conversation_is_found_from_another() {
    let store = SqliteStore::open_in_memory().unwrap();
    let dakar = session_with(
        &store,
        "Dakar land",
        &[
            "What are the land title risks in Dakar?",
            "Titles are often disputed: check the titre foncier first.",
        ],
    )
    .await;
    session_with(&store, "Cooking", &["How long do I boil rice?", "Twelve minutes."]).await;
    let hits = found(&store, "land title risks").await;
    // The question and the answer that speaks of titles, both of that conversation, the question first.
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(hits.iter().all(|hit| hit.session == dakar));
    assert_eq!(
        (hits[0].position, hits[0].archived, hits[0].role.as_str()),
        (0, false, "user")
    );
    assert_eq!(hits[0].metadata["title"], "Dakar land");
    assert!(hits[0].passage.contains("title"), "{}", hits[0].passage);
    assert!(found(&store, "kubernetes").await.is_empty());
    assert!(found(&store, "").await.is_empty());
}

#[tokio::test]
async fn the_best_match_comes_first() {
    let store = SqliteStore::open_in_memory().unwrap();
    session_with(
        &store,
        "A",
        &["Rice is mentioned once in a long text about many other things like beans and corn."],
    )
    .await;
    let best = session_with(&store, "B", &["Rice rice rice."]).await;
    assert_eq!(found(&store, "rice").await[0].session, best);
}

#[tokio::test]
async fn tool_results_are_not_indexed() {
    let store = SqliteStore::open_in_memory().unwrap();
    let session = store.create(Map::new()).await.unwrap();
    let mut result = Message::user("");
    result.content = vec![ContentBlock::tool_result("call-1", "the secret page said zanzibar")];
    assert_eq!(result.role, Role::User);
    store
        .append(
            &session.id,
            &[
                Message::user("Read the page."),
                result,
                Message::assistant("It is about islands."),
            ],
        )
        .await
        .unwrap();
    assert!(
        found(&store, "zanzibar").await.is_empty(),
        "a tool result is bulky, not recalled"
    );
    assert_eq!(found(&store, "islands").await.len(), 1);
}

#[tokio::test]
async fn what_a_compaction_archived_is_still_found_and_a_rewrite_leaves_no_stale_row() {
    let store = SqliteStore::open_in_memory().unwrap();
    let id = session_with(
        &store,
        "Long",
        &["First question about cadastre maps.", "Answer about cadastre."],
    )
    .await;
    let mut session = store.load(&id).await.unwrap().unwrap();
    // A compaction: the old messages move to the archive and a summary takes their place.
    session.archived = std::mem::take(&mut session.messages);
    session.messages = vec![Message::user("Summary of the earlier conversation.")];
    store.replace(&session).await.unwrap();
    let hits = found(&store, "cadastre").await;
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(hits.iter().all(|hit| hit.archived));
    assert_eq!(found(&store, "summary").await.len(), 1);
    // Rewritten again: nothing of the previous state remains.
    session.archived.clear();
    store.replace(&session).await.unwrap();
    assert!(found(&store, "cadastre").await.is_empty());
    assert_eq!(found(&store, "summary").await.len(), 1);
}

#[tokio::test]
async fn a_deleted_conversation_is_forgotten_and_the_others_stay() {
    let store = SqliteStore::open_in_memory().unwrap();
    let gone = session_with(&store, "Gone", &["Mangrove restoration plan."]).await;
    session_with(&store, "Kept", &["Mangrove nursery notes."]).await;
    assert_eq!(found(&store, "mangrove").await.len(), 2);
    assert!(store.delete(&gone).await.unwrap());
    let hits = found(&store, "mangrove").await;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].metadata["title"], "Kept");
}

#[tokio::test]
async fn a_database_from_before_the_index_is_indexed_when_opened() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sessions.db");
    {
        let store = SqliteStore::open(&file).unwrap();
        session_with(
            &store,
            "Old",
            &["A question about solar panels.", "Panels cost less each year."],
        )
        .await;
    }
    // Make it look like an older database: no index, an earlier version.
    {
        let connection = rusqlite::Connection::open(&file).unwrap();
        connection
            .execute_batch("DROP TABLE message_search; PRAGMA user_version = 7;")
            .unwrap();
    }
    let store = SqliteStore::open(&file).unwrap();
    assert_eq!(found(&store, "solar panels").await.len(), 2);
}

#[tokio::test]
async fn french_words_are_found_in_their_other_forms() {
    let store = SqliteStore::open_in_memory().unwrap();
    session_with(
        &store,
        "FR",
        &[
            "Quels sont les terrains disponibles à Diamniadio ?",
            "J'ai acheté deux parcelles et il faut acheter les titres fonciers rapidement.",
            "Les propriétaires vendent leurs maisons.",
        ],
    )
    .await;
    for (query, expected) in [
        ("terrain", 1),      // singular of "terrains"
        ("terrains", 1),     // plural
        ("acheter", 1),      // the infinitive and "acheté"/"acheter" in the text
        ("achète", 1),       // another conjugation, with its accent
        ("achetons", 1),     // and another
        ("propriétaire", 1), // singular of "propriétaires", accents folded
        ("maison", 1),
        ("diamniadio", 1),
    ] {
        assert_eq!(found(&store, query).await.len(), expected, "{query}");
    }
    assert!(found(&store, "voiture").await.is_empty());
}

#[tokio::test]
async fn the_memory_records_find_french_words_in_their_other_forms_too() {
    use seshat_agent_memory::{Category, Memories, NewMemory, Origin, Scope};
    let store = SqliteStore::open_in_memory().unwrap();
    let ana = Scope::User("ana".into());
    for text in [
        "Les terrains de Diamniadio sont plus chers que ceux de Thiès.",
        "Elle préfère acheter des parcelles titrées.",
        "Réponds toujours en français.",
    ] {
        store
            .add(NewMemory::new(
                ana.clone(),
                Category::Semantic,
                "fact",
                text,
                Origin::Stated,
            ))
            .await
            .unwrap();
    }
    for (query, wanted) in [
        ("terrain", "terrains"),
        ("achète", "acheter"),
        ("achetons", "acheter"),
        ("francais", "français"),
        ("parcelle", "parcelles"),
    ] {
        let hits = Memories::search(&store, std::slice::from_ref(&ana), query, 5)
            .await
            .unwrap();
        assert!(
            hits.iter().any(|memory| memory.content.contains(wanted)),
            "{query}: {hits:?}"
        );
    }
}

#[tokio::test]
async fn vectors_are_kept_per_model_and_follow_their_record() {
    use seshat_agent_memory::{Category, Memories, NewMemory, Origin, Scope};
    let store = SqliteStore::open_in_memory().unwrap();
    let (ana, bob) = (Scope::User("ana".into()), Scope::User("bob".into()));
    let fact =
        |scope: &Scope, text: &str| NewMemory::new(scope.clone(), Category::Semantic, "fact", text, Origin::Stated);
    let one = store
        .add(fact(&ana, "Ana likes the land of Diamniadio."))
        .await
        .unwrap();
    let two = store.add(fact(&ana, "Ana pays in FCFA.")).await.unwrap();
    let theirs = store.add(fact(&bob, "Bob reads novels.")).await.unwrap();
    let scopes = std::slice::from_ref(&ana);

    // Nothing embedded yet: everything of the scope is to do, the newest first, and only that scope's.
    let todo = Memories::without_vector(&store, scopes, "bge-m3", 10).await.unwrap();
    assert_eq!(todo.iter().map(|m| m.id).collect::<Vec<_>>(), vec![two.id, one.id]);
    assert_eq!(
        Memories::without_vector(&store, scopes, "bge-m3", 1)
            .await
            .unwrap()
            .len(),
        1
    );

    store.put_vector(one.id, "bge-m3", &[1.0, 0.5, -2.0]).await.unwrap();
    store.put_vector(theirs.id, "bge-m3", &[9.0]).await.unwrap();
    store.put_vector(one.id, "other-model", &[7.0]).await.unwrap();
    let found = Memories::vectors(&store, scopes, "bge-m3").await.unwrap();
    assert_eq!(found, vec![(one.id, vec![1.0, 0.5, -2.0])], "this scope, this model");
    assert_eq!(
        Memories::without_vector(&store, scopes, "bge-m3", 10)
            .await
            .unwrap()
            .iter()
            .map(|m| m.id)
            .collect::<Vec<_>>(),
        vec![two.id]
    );
    // A vector for a record that does not exist is not kept.
    store
        .put_vector(seshat_agent_memory::MemoryId(9999), "bge-m3", &[1.0])
        .await
        .unwrap();
    // Putting again replaces.
    store.put_vector(one.id, "bge-m3", &[3.0]).await.unwrap();
    assert_eq!(
        Memories::vectors(&store, scopes, "bge-m3").await.unwrap(),
        vec![(one.id, vec![3.0])]
    );

    // A retired record is no longer searched by meaning, and deleting one takes its vectors away.
    store.retire(&ana, one.id).await.unwrap();
    assert!(Memories::vectors(&store, scopes, "bge-m3").await.unwrap().is_empty());
    Memories::delete(&store, &ana, one.id).await.unwrap();
    assert!(
        Memories::vectors(&store, &[ana.clone(), bob.clone()], "other-model")
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        Memories::vectors(&store, std::slice::from_ref(&bob), "bge-m3")
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_vector_is_dropped_when_the_words_of_its_record_change() {
    use seshat_agent_memory::{Category, Memories, NewMemory, Origin, Scope};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("m.db");
    let store = SqliteStore::open(&file).unwrap();
    let ana = Scope::User("ana".into());
    let memory = store
        .add(NewMemory::new(
            ana.clone(),
            Category::Semantic,
            "fact",
            "Old words.",
            Origin::Stated,
        ))
        .await
        .unwrap();
    store.put_vector(memory.id, "m", &[1.0, 2.0]).await.unwrap();
    assert_eq!(
        Memories::vectors(&store, std::slice::from_ref(&ana), "m")
            .await
            .unwrap()
            .len(),
        1
    );
    {
        let connection = rusqlite::Connection::open(&file).unwrap();
        connection
            .execute(
                "UPDATE memory_records SET content = 'New words.' WHERE id = ?1",
                [memory.id.0.cast_signed()],
            )
            .unwrap();
    }
    assert!(
        Memories::vectors(&store, std::slice::from_ref(&ana), "m")
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        Memories::without_vector(&store, std::slice::from_ref(&ana), "m", 5)
            .await
            .unwrap()
            .len(),
        1
    );
}
