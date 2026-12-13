//! The host's first part on a real folder: sessions, files, workspaces, settings, projects, sweeps.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use serde_json::json;
use seshat_agent_loop::session::SessionId;
use seshat_core_types::{ErrorKind, Message};
use seshat_host::{Host, NewSession, ProjectRemoval};

fn host() -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    (dir, host)
}

#[tokio::test]
async fn sessions_are_created_renamed_pinned_and_listed_pinned_first_then_latest() {
    let (_dir, host) = host();
    let s = host.sessions();
    let a = s.create(NewSession::default()).await.unwrap();
    let b = s
        .create(NewSession {
            title: Some("  Budget  ".into()),
            ..NewSession::default()
        })
        .await
        .unwrap();
    assert_eq!(b.meta.title.as_deref(), Some("Budget"), "trimmed");
    assert!(a.meta.title.is_none() && a.meta.created_at > 0 && a.meta.created_at == a.meta.updated_at);

    assert!(s.rename(&a.id, "Trip to Lyon").await.unwrap());
    assert!(
        !s.rename(&SessionId::new("session-999"), "x").await.unwrap(),
        "unknown session"
    );
    let ids = |list: &[seshat_host::SessionInfo]| list.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
    assert!(ids(&s.list(None).await.unwrap()).contains(&a.id));

    assert!(s.set_pinned(&a.id, true).await.unwrap());
    let list = s.list(None).await.unwrap();
    assert_eq!(list[0].id, a.id, "pinned first");
    assert!(list[0].meta.pinned);

    assert!(s.rename(&a.id, "  ").await.unwrap());
    assert!(
        s.meta(&a.id).await.unwrap().unwrap().title.is_none(),
        "an empty title removes it"
    );
}

#[tokio::test]
async fn projects_filter_the_listing_and_a_session_can_move() {
    let (dir, host) = host();
    let folder = dir.path().join("app");
    std::fs::create_dir(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    assert_eq!(
        host.projects().add("Other name", &folder).unwrap(),
        project,
        "one project per folder"
    );
    assert!(host.projects().add("x", &dir.path().join("missing")).is_err());

    let s = host.sessions();
    let inside = s
        .create(NewSession {
            project: Some(project.id.clone()),
            ..NewSession::default()
        })
        .await
        .unwrap();
    let outside = s.create(NewSession::default()).await.unwrap();
    let only = s.list(Some(&project.id)).await.unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].id, inside.id);

    assert!(s.set_project(&outside.id, Some(&project.id)).await.unwrap());
    assert_eq!(s.list(Some(&project.id)).await.unwrap().len(), 2);
    assert!(s.set_project(&inside.id, None).await.unwrap());
    assert_eq!(s.list(Some(&project.id)).await.unwrap().len(), 1);

    let reopened = Host::open(host.data_dir()).unwrap();
    assert_eq!(
        reopened.projects().list().unwrap(),
        std::slice::from_ref(&project),
        "projects survive a reopen"
    );
    assert!(reopened.projects().remove(&project.id).unwrap() && !reopened.projects().remove(&project.id).unwrap());
    assert!(folder.is_dir(), "the folder is left alone");
}

#[tokio::test]
async fn titles_are_searched_without_regard_to_case() {
    let (_dir, host) = host();
    let s = host.sessions();
    for title in ["Quarterly BUDGET review", "Holiday plans", "budget draft"] {
        s.create(NewSession {
            title: Some(title.into()),
            ..NewSession::default()
        })
        .await
        .unwrap();
    }
    s.create(NewSession::default()).await.unwrap();
    let found = s.search_title("Budget").await.unwrap();
    assert_eq!(found.len(), 2);
    assert!(s.search_title("zzz").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_session_keeps_its_messages_and_fields_when_reopened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    let id = {
        let host = Host::open(&path).unwrap();
        let info = host.sessions().create(NewSession::default()).await.unwrap();
        host.sessions()
            .store()
            .append(&info.id, &[Message::user("hello")])
            .await
            .unwrap();
        host.sessions().rename(&info.id, "Kept").await.unwrap();
        info.id
    };
    let host = Host::open(&path).unwrap();
    let session = host.sessions().get(&id).await.unwrap().unwrap();
    assert_eq!(session.messages.len(), 1);
    let list = host.sessions().list(None).await.unwrap();
    assert_eq!(list[0].meta.title.as_deref(), Some("Kept"));
    assert_eq!(list[0].message_count, 1);
}

#[tokio::test]
async fn files_round_trip_by_path_and_names_cannot_escape() {
    let (_dir, host) = host();
    let session = host.sessions().create(NewSession::default()).await.unwrap();
    let f = host.files();
    let record = f.add(&session.id, "..\\..\\evil/report?.pdf", b"%PDF-1").unwrap();
    assert_eq!(record.name, "report_.pdf", "folders and refused characters are gone");
    assert_eq!(record.size, 6);
    let path = f.content_path(&record.id).unwrap().unwrap();
    assert!(path.starts_with(host.data_dir().join("files")), "{}", path.display());
    assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1");
    assert_eq!(f.read(&record.id).unwrap().unwrap(), b"%PDF-1");
    assert_eq!(f.get(&record.id).unwrap().unwrap(), record);

    assert_eq!(
        f.add(&session.id, "meta.json", b"{}").unwrap().name,
        "file",
        "the record's own name is taken"
    );
    assert_eq!(f.add(&session.id, "...", b"x").unwrap().name, "file");
    assert_eq!(f.list(&session.id).unwrap().len(), 3);
    assert!(f.get("../x").is_err(), "an id is never a path");
    assert!(f.get("file-nope").unwrap().is_none());
    assert!(f.delete(&record.id).unwrap() && !f.delete(&record.id).unwrap());
}

#[tokio::test]
async fn deleting_a_session_deletes_its_files_and_its_folder() {
    let (_dir, host) = host();
    let keep = host.sessions().create(NewSession::default()).await.unwrap();
    let gone = host.sessions().create(NewSession::default()).await.unwrap();
    host.files().add(&gone.id, "a.txt", b"a").unwrap();
    let kept = host.files().add(&keep.id, "b.txt", b"b").unwrap();
    let folder = host.workspace().session_dir(&gone.id).unwrap();
    std::fs::write(folder.join("work.txt"), "w").unwrap();

    assert!(host.delete_session(&gone.id).await.unwrap());
    assert!(!folder.exists());
    assert!(host.files().list(&gone.id).unwrap().is_empty());
    assert!(
        host.files().get(&kept.id).unwrap().is_some(),
        "another session's file stays"
    );
    assert!(!host.delete_session(&gone.id).await.unwrap(), "already gone");
    assert!(host.workspace().session_dir(&SessionId::new("../up")).is_err());
}

#[test]
fn settings_are_typed_by_key_and_survive_a_reopen() {
    let (_dir, host) = host();
    let s = host.settings();
    assert_eq!(s.get::<String>("theme").unwrap(), None);
    s.set("theme", &"dark").unwrap();
    s.set("limits", &json!({"turns": 20})).unwrap();
    assert_eq!(s.get::<String>("theme").unwrap().as_deref(), Some("dark"));
    assert_eq!(s.keys().unwrap(), ["limits", "theme"]);
    assert!(
        s.get::<u32>("theme").is_err(),
        "a value of another shape is an error, not a default"
    );

    let reopened = Host::open(host.data_dir()).unwrap();
    assert_eq!(
        reopened.settings().get::<String>("theme").unwrap().as_deref(),
        Some("dark")
    );
    assert!(reopened.settings().remove("theme").unwrap() && !reopened.settings().remove("theme").unwrap());
}

#[test]
fn a_settings_file_that_cannot_be_read_is_refused_and_left_as_it_is() {
    let (_dir, host) = host();
    let file = host.data_dir().join("settings.json");
    std::fs::write(&file, "{ not json").unwrap();
    let err = host.settings().set("theme", &"dark").unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Storage);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{ not json",
        "never overwritten"
    );

    std::fs::write(&file, r#"{"version": 99, "values": {}}"#).unwrap();
    let err = host.settings().get::<String>("theme").unwrap_err();
    assert!(err.message().contains("newer version"), "{}", err.message());
}

#[tokio::test]
async fn the_sweep_removes_abandoned_sessions_and_orphan_folders_only_when_old_enough() {
    let (_dir, host) = host();
    let empty = host.sessions().create(NewSession::default()).await.unwrap();
    let used = host.sessions().create(NewSession::default()).await.unwrap();
    host.sessions()
        .store()
        .append(&used.id, &[Message::user("hi")])
        .await
        .unwrap();
    host.workspace().session_dir(&used.id).unwrap();
    host.workspace().session_dir(&SessionId::new("session-orphan")).unwrap();

    let none = host.sweep(Duration::from_hours(1)).await.unwrap();
    assert_eq!((none.sessions, none.workspaces), (0, 0), "too recent to remove");

    tokio::time::sleep(Duration::from_millis(2100)).await;
    let report = host.sweep(Duration::from_secs(1)).await.unwrap();
    assert_eq!((report.sessions, report.workspaces), (1, 1));
    let left = host.sessions().list(None).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, used.id);
    assert!(host.sessions().get(&empty.id).await.unwrap().is_none());
    assert!(host.workspace().session_dir(&used.id).unwrap().is_dir());
}

#[test]
fn the_local_user_is_always_there() {
    let (_dir, host) = host();
    let user = host.identity().current();
    assert_eq!(user.id, "local");
    assert!(!user.name.is_empty());
}

#[tokio::test]
async fn a_project_with_a_session_is_kept_and_one_without_is_forgotten_with_its_folder_left_alone() {
    let (dir, host) = host();
    let folder = dir.path().join("work");
    std::fs::create_dir(&folder).unwrap();
    let project = host.projects().add("", &folder).unwrap();
    let session = host.sessions().create(NewSession::default()).await.unwrap();
    host.sessions()
        .set_project(&session.id, Some(&project.id))
        .await
        .unwrap();

    assert_eq!(
        host.remove_project(&project.id).await.unwrap(),
        ProjectRemoval::InUse { sessions: 1 }
    );
    host.sessions().set_project(&session.id, None).await.unwrap();
    assert_eq!(host.remove_project(&project.id).await.unwrap(), ProjectRemoval::Removed);
    assert!(host.projects().list().unwrap().is_empty() && folder.is_dir());
    assert_eq!(
        host.remove_project(&project.id).await.unwrap(),
        ProjectRemoval::NotFound
    );
}

#[tokio::test]
async fn a_sub_agent_is_kept_with_its_conversation_out_of_the_list_replaced_when_resumed_and_deleted_with_it() {
    use seshat_host::{ChildOutcome, KeptChild};
    let (dir, host) = host();
    let s = host.sessions();
    let parent = s.create(NewSession::default()).await.unwrap().id;
    let work = vec![Message::user("dig"), Message::assistant("found it")];
    let child = s
        .keep_child(
            &parent,
            KeptChild::new("call-1", "explore", "dig", ChildOutcome::Finished, 2, work).with_run(100, 10, 5),
        )
        .await
        .unwrap();

    let listed: Vec<String> = s
        .list(None)
        .await
        .unwrap()
        .iter()
        .map(|i| i.id.as_str().to_owned())
        .collect();
    assert_eq!(listed, [parent.as_str()], "a child is not a conversation of the list");
    let children = s.children(&parent).await.unwrap();
    assert_eq!(children.len(), 1);
    let kept = &children[0];
    assert_eq!(
        (
            kept.id.clone(),
            kept.call.as_str(),
            kept.agent_type.as_str(),
            kept.task.as_str(),
            kept.outcome,
            kept.turns
        ),
        (child.clone(), "call-1", "explore", "dig", ChildOutcome::Finished, 2)
    );
    let meta = s.meta(&child).await.unwrap().unwrap();
    assert_eq!(
        (
            meta.parent.as_deref(),
            meta.parent_call.as_deref(),
            meta.source.as_deref()
        ),
        (Some(parent.as_str()), Some("call-1"), Some("subagent"))
    );

    // Carried on after a message: the same session, its whole conversation again, its task kept as its title.
    let more = vec![
        Message::user("dig"),
        Message::assistant("found it"),
        Message::user("shorter"),
        Message::assistant("it"),
    ];
    let again = s
        .keep_child(
            &parent,
            KeptChild::new("call-1", "explore", "shorter", ChildOutcome::Stopped, 3, more)
                .with_error(Some("cancelled".into()))
                .with_run(200, 3, 2),
        )
        .await
        .unwrap();
    assert_eq!(again, child);
    let children = s.children(&parent).await.unwrap();
    assert_eq!(
        (
            children.len(),
            children[0].message_count,
            children[0].task.as_str(),
            children[0].outcome,
            children[0].error.as_deref()
        ),
        (1, 4, "dig", ChildOutcome::Stopped, Some("cancelled"))
    );

    assert_eq!(
        (
            children[0].started_at,
            children[0].input_tokens,
            children[0].output_tokens
        ),
        (100, 13, 7),
        "its first start stays, its tokens add up over its runs"
    );
    // Read again by a host opened on the same data, then gone with its conversation.
    drop(host);
    let reopened = Host::open(dir.path().join("data")).unwrap();
    assert_eq!(reopened.sessions().children(&parent).await.unwrap().len(), 1);
    assert!(reopened.delete_session(&parent).await.unwrap());
    assert!(
        reopened.sessions().get(&child).await.unwrap().is_none(),
        "the child goes with its conversation"
    );
}

#[tokio::test]
async fn a_removed_project_takes_its_memories_with_it() {
    // 14.21c: kept, nothing showed them any more, not even "delete all".
    use std::sync::Arc;

    use seshat_agent_memory::{Category, Filter, Memories, MemoryRecords, NewMemory, Origin, Scope};
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryRecords::new());
    let host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_memory_store(Arc::clone(&store) as Arc<dyn Memories>);
    let folder = dir.path().join("work");
    std::fs::create_dir(&folder).unwrap();
    let project = host.projects().add("", &folder).unwrap();
    let scope = Scope::Project(project.id.clone());
    host.keep_memory(NewMemory::new(
        scope.clone(),
        Category::Project,
        "decision",
        "Ships on Fridays.",
        Origin::Stated,
    ))
    .await
    .unwrap();
    host.keep_memory(NewMemory::new(
        Scope::User(String::new()),
        Category::Semantic,
        "fact",
        "Mine.",
        Origin::Stated,
    ))
    .await
    .unwrap();
    assert_eq!(host.remove_project(&project.id).await.unwrap(), ProjectRemoval::Removed);
    assert!(store.list(&[scope], &Filter::default()).await.unwrap().is_empty());
    assert_eq!(host.memories().await.unwrap().len(), 1, "the person's own stay");
}

#[tokio::test]
async fn the_tokens_of_the_kept_conversations_are_added_by_day() {
    use seshat_host::{ChildOutcome, KeptChild};

    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    let s = host.sessions();
    let nothing = s.token_activity().await.unwrap();
    assert!(nothing.days.is_empty() && nothing.today.len() == 10, "{nothing:?}");

    let kept = s.create(NewSession::default()).await.unwrap().id;
    let other = s.create(NewSession::default()).await.unwrap().id;
    let usage = |input, output, read, written| {
        let mut usage = seshat_core_types::Usage::default();
        (usage.input_tokens, usage.output_tokens) = (input, output);
        (usage.cache_read_tokens, usage.cache_write_tokens) = (read, written);
        usage
    };
    for (session, spent) in [
        (&kept, usage(100, 10, 7, 3)),
        (&kept, usage(1, 2, 0, 0)),
        (&other, usage(1000, 20, 0, 0)),
    ] {
        assert!(s.record_usage(session, &spent, (1, 2, 3)).await.unwrap());
    }
    let work = vec![seshat_core_types::Message::user("dig")];
    let child =
        || KeptChild::new("call-1", "explore", "dig", ChildOutcome::Finished, 1, work.clone()).with_run(1, 5, 4);
    s.keep_child(&kept, child()).await.unwrap();
    // Kept again after it carried on: what it spent since is added.
    s.keep_child(&kept, child()).await.unwrap();

    let activity = s.token_activity().await.unwrap();
    let [day] = activity.days.as_slice() else {
        panic!("one day: {activity:?}")
    };
    assert_eq!(day.date, activity.today);
    assert_eq!((day.input_tokens, day.output_tokens, day.cache_tokens), (1111, 40, 10));

    // A deleted conversation takes its days with it, its sub-agents' too.
    host.delete_session(&kept).await.unwrap();
    let activity = s.token_activity().await.unwrap();
    let day = &activity.days[0];
    assert_eq!((day.input_tokens, day.output_tokens, day.cache_tokens), (1000, 20, 0));
    assert!(
        !s.record_usage(&kept, &usage(1, 1, 0, 0), (1, 2, 3)).await.unwrap(),
        "gone"
    );
}
