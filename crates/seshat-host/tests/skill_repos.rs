//! Skill repositories (14.10d2), offline: what an installed repository offers the agent (the chosen skills, none while
//! it waits), the list of installed ones and the app's catalog, removal, and the addresses refused before anything is
//! downloaded. The download itself is tried in Studio's window, against GitHub.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use seshat_host::{Host, INSTALL_FILE, SkillRepoEntry};

fn write_skill(dir: &Path, name: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: The {name} skill.\n---\nDo {name}.\n"),
    )
    .unwrap();
}

/// A repository as a download leaves it: two skills at the top, one kept in `.claude/skills`, the marker of an
/// archive download.
fn installed_repo(data: &Path, name: &str, install: Option<&str>) {
    let repo = data.join("skill-repos").join(name);
    write_skill(&repo.join("brainstorming"), "brainstorming");
    write_skill(&repo.join("writing-plans"), "writing-plans");
    write_skill(&repo.join(".claude/skills/hidden-one"), "hidden-one");
    std::fs::write(
        repo.join(".seshat-model-download"),
        format!("https://github.com/someone/{name}"),
    )
    .unwrap();
    if let Some(install) = install {
        std::fs::write(repo.join(INSTALL_FILE), install).unwrap();
    }
}

fn names(host: &Host) -> Vec<(String, String)> {
    let (skills, _) = host.skills().list().unwrap();
    skills
        .into_iter()
        .map(|skill| (skill.name, skill.source.to_owned()))
        .collect()
}

#[tokio::test]
async fn an_installed_repository_offers_its_chosen_skills_and_none_while_it_waits() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let host = Host::open(&data).unwrap();
    installed_repo(&data, "everything", None);
    installed_repo(&data, "chosen", Some(r#"{"include":["writing-plans"]}"#));
    installed_repo(&data, "waiting", Some(r#"{"pending":true}"#));

    let seen = names(&host);
    for (name, source) in &seen {
        assert_eq!(source, "repository", "{seen:?}");
        assert_ne!(name, "", "{seen:?}");
    }
    let found: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
    // The first repository's skills keep their names; the same names in the others are taken already.
    assert!(
        found.contains(&"brainstorming") && found.contains(&"writing-plans"),
        "{found:?}"
    );
    assert!(
        found.contains(&"hidden-one"),
        "the skills kept in `.claude/skills` are read too: {found:?}"
    );

    let installed = host.skill_repos().installed();
    let counts: Vec<(&str, usize, Option<&str>)> = installed
        .iter()
        .map(|repo| (repo.name.as_str(), repo.skill_count, repo.url.as_deref()))
        .collect();
    assert_eq!(
        counts,
        [
            ("chosen", 1, Some("https://github.com/someone/chosen")),
            ("everything", 3, Some("https://github.com/someone/everything")),
            ("waiting", 0, Some("https://github.com/someone/waiting")),
        ]
    );
}

#[tokio::test]
async fn the_catalog_says_what_is_installed_and_a_repository_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let host = Host::open(&data).unwrap().with_skill_catalog(vec![
        SkillRepoEntry::new("superpowers", "https://github.com/obra/superpowers", "Ways of working.")
            .at("22f0b463e7a5e579904dd6211a520321035526f7")
            .category("Method")
            .skills(["brainstorming", "writing-plans"]),
        SkillRepoEntry::new("ppt-master", "https://github.com/hugohe3/ppt-master", "Decks.").needs(["Python 3.10+"]),
    ]);
    installed_repo(
        &data,
        "superpowers",
        Some(r#"{"include":["brainstorming","writing-plans"]}"#),
    );

    let catalog = host.skill_repos().catalog();
    assert_eq!(catalog.len(), 2);
    assert!(catalog[0].installed && !catalog[1].installed);
    assert_eq!(
        (catalog[0].skill_count, catalog[0].category.as_deref()),
        (Some(2), Some("Method"))
    );
    assert_eq!(catalog[1].needs, ["Python 3.10+"]);

    let refused = host
        .skill_repos()
        .install("https://github.com/obra/superpowers.git")
        .unwrap_err();
    assert!(refused.message().contains("already installed"), "{refused}");

    assert!(host.skill_repos().remove("superpowers").unwrap());
    assert!(!host.skill_repos().remove("superpowers").unwrap());
    assert!(host.skill_repos().remove("..").is_err());
    assert!(names(&host).is_empty());
    assert!(!host.skill_repos().catalog()[0].installed);
}

#[tokio::test]
async fn an_address_off_https_github_or_gitlab_is_refused_before_any_download() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap();
    for url in [
        "http://github.com/obra/superpowers",
        "https://example.com/obra/superpowers",
        "https://github.com/obra",
        "file:///C:/repos/superpowers",
    ] {
        assert!(host.skill_repos().install(url).is_err(), "{url}");
    }
    assert!(host.background_tasks().list().is_empty(), "nothing started");
}
