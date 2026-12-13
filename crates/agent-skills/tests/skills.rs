//! Skills in folders: discovery and its problems, the catalog, and an agent that starts a skill whose allowed tools
//! then run without asking.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use seshat_agent_loop::approval::{Approval, Approver, ScriptedApprover};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentOutcome};
use seshat_agent_skills::{SKILL_TOOL, SkillSession, SkillSet};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput, ToolRegistry};
use seshat_core_types::{Message, ToolSpec};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};

fn write(root: &Path, path: &str, content: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, content).unwrap();
}

/// Two roots: the first with good and bad skills, the second with one more and one shadowed.
fn roots() -> (tempfile::TempDir, tempfile::TempDir) {
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(
        first.path(),
        "notes/SKILL.md",
        "---\nname: notes\ndescription: Keeps meeting notes.\nallowed-tools: write_note, Bash(git status:*)\nversion: 2\n---\n\nWrite the notes with `write_note`.\n",
    );
    write(first.path(), "notes/template.md", "# Notes\n");
    write(first.path(), "notes/scripts/clean.py", "print(1)\n");
    write(
        first.path(),
        "group/nested/deploy/SKILL.md",
        "---\ndescription: >\n  Deploys the app;\n  only when asked.\ndisable-model-invocation: true\n---\nDeploy.\n",
    );
    write(
        first.path(),
        "too/deep/to/be/found/SKILL.md",
        "---\ndescription: x\n---\n",
    );
    write(
        first.path(),
        ".hidden/secret/SKILL.md",
        "---\ndescription: hidden\n---\n",
    );
    write(first.path(), "nohead/SKILL.md", "Just text.\n");
    write(first.path(), "Bad_Name/SKILL.md", "---\ndescription: x\n---\n");
    write(first.path(), "silent/SKILL.md", "---\nname: silent\n---\n");
    write(
        second.path(),
        "notes/SKILL.md",
        "---\nname: notes\ndescription: The other notes.\n---\n",
    );
    write(
        second.path(),
        "review/SKILL.md",
        "---\ndescription: Reviews code.\n---\nReview.\n",
    );
    (first, second)
}

#[test]
fn skills_are_found_and_problems_reported() {
    let (first, second) = roots();
    let (set, problems) = SkillSet::discover(&[first.path(), second.path()]);
    let names: Vec<&str> = set.iter().map(|skill| skill.name.as_str()).collect();
    assert_eq!(
        names,
        ["deploy", "notes", "review"],
        "names default to the folder; hidden and too deep skipped"
    );

    let notes = set.get("notes").unwrap();
    assert_eq!(notes.description, "Keeps meeting notes.", "the first root wins");
    assert_eq!(notes.allowed_tools, ["write_note", "Bash(git status:*)"]);
    assert_eq!(notes.metadata.get("version").map(String::as_str), Some("2"));
    let deploy = set.get("deploy").unwrap();
    assert_eq!(deploy.description, "Deploys the app; only when asked.");
    assert!(!deploy.model_invocable);

    let messages: Vec<String> = problems.iter().map(ToString::to_string).collect();
    let has = |part: &str| messages.iter().any(|message| message.contains(part));
    assert_eq!(problems.len(), 4, "{messages:#?}");
    assert!(has("no `---` header"));
    assert!(has("the name `Bad_Name` must be"));
    assert!(has("no description"));
    assert!(has("the name `notes` is taken by"));

    let catalog = set.catalog();
    assert!(
        catalog.contains("- notes: Keeps meeting notes.\n- review: Reviews code."),
        "{catalog}"
    );
    assert!(!catalog.contains("deploy"), "the model may not start it");
    assert_eq!(SkillSet::default().catalog(), "");
}

/// A tool that changes things and records what it ran.
#[derive(Clone)]
struct Recorder {
    spec: ToolSpec,
    ran: Arc<Mutex<Vec<Value>>>,
}

impl Recorder {
    fn new(name: &str) -> Self {
        Self {
            spec: ToolSpec::new(name, "Records.", json!({"type": "object"})),
            ran: Arc::default(),
        }
    }

    fn ran(&self) -> Vec<Value> {
        self.ran.lock().unwrap().clone()
    }
}

impl Tool for Recorder {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        self.ran.lock().unwrap().push(input);
        Box::pin(std::future::ready(ToolOutput::text("done")))
    }
}

fn call(name: &str, input: Value) -> Turn {
    Turn::tool_call("c1", name, input)
}

struct Run {
    outcome: AgentOutcome,
    model: Arc<ScriptedModel>,
    note: Recorder,
    bash: Recorder,
}

async fn run(session: &SkillSession, policy: Policy, fallback: Option<Arc<dyn Approver>>, turns: Vec<Turn>) -> Run {
    let (note, bash) = (Recorder::new("write_note"), Recorder::new("bash"));
    let mut tools = ToolRegistry::new();
    for tool in [session.tool(), Arc::new(note.clone()) as _, Arc::new(bash.clone()) as _] {
        tools.register(tool).unwrap();
    }
    let model = Arc::new(ScriptedModel::new(turns));
    let agent = Agent::builder()
        .shared_model(Arc::clone(&model) as Arc<dyn Model>)
        .instructions(session.skills().catalog())
        .tools(tools)
        .permissions(policy)
        .approver(session.approver(fallback))
        .build()
        .unwrap();
    let outcome = agent
        .run(vec![Message::user("notes")], CancellationToken::new())
        .await
        .unwrap();
    Run {
        outcome,
        model,
        note,
        bash,
    }
}

fn sent(run: &Run, index: usize) -> String {
    serde_json::to_string(&run.model.requests()[index].messages).unwrap()
}

#[tokio::test]
async fn a_started_skill_lets_its_allowed_tools_run_without_asking() {
    let (first, second) = roots();
    let session = SkillSession::new(Arc::new(SkillSet::discover(&[first.path(), second.path()]).0));
    let run = run(
        &session,
        Policy::default().deny("write_note(secret*)"),
        None,
        vec![
            call("write_note", json!({"path": "before"})),
            call(SKILL_TOOL, json!({"name": "notes"})),
            call("write_note", json!({"path": "after"})),
            call("write_note", json!({"path": "secret.txt"})),
            call("bash", json!({"command": "git status --short"})),
            call("bash", json!({"command": "git status; rm -rf x"})),
            Turn::text("noted"),
        ],
    )
    .await;
    assert_eq!(run.outcome.final_text(), "noted");
    assert_eq!(session.active(), ["notes"]);
    assert_eq!(
        run.note.ran(),
        [json!({"path": "after"})],
        "before the skill it asked, and a deny rule still wins"
    );
    assert_eq!(
        run.bash.ran(),
        [json!({"command": "git status --short"})],
        "only what the pattern allows"
    );

    let before = sent(&run, 1);
    assert!(before.contains("no started skill allows it"), "{before}");
    let started = sent(&run, 2);
    assert!(started.contains("The skill `notes` is started."), "{started}");
    assert!(
        started.contains("scripts/clean.py\\ntemplate.md"),
        "the files beside it: {started}"
    );
    assert!(started.contains("Write the notes with `write_note`."));
    assert!(sent(&run, 4).contains("the rule `write_note(secret*)`"));
    assert!(
        run.model.requests()[0]
            .system
            .as_deref()
            .unwrap()
            .contains("- notes: Keeps meeting notes.")
    );
}

#[tokio::test]
async fn other_calls_go_to_the_host_s_approver() {
    let (first, _second) = roots();
    let session = SkillSession::new(Arc::new(SkillSet::discover(&[first.path()]).0));
    let host = Arc::new(ScriptedApprover::new([Approval::Once]));
    let run = run(
        &session,
        Policy::default(),
        Some(Arc::clone(&host) as Arc<dyn Approver>),
        vec![call("write_note", json!({"path": "a"})), Turn::text("done")],
    )
    .await;
    assert_eq!(host.requests().len(), 1);
    assert_eq!(run.note.ran().len(), 1, "the host approved it");
}

#[tokio::test]
async fn a_skill_the_model_may_not_start_is_left_to_the_host() {
    let (first, _second) = roots();
    let session = SkillSession::new(Arc::new(SkillSet::discover(&[first.path()]).0));
    let tool = session.tool();
    assert_eq!(tool.spec().input_schema["properties"]["name"]["enum"], json!(["notes"]));
    let ctx = ToolContext::new(".", CancellationToken::new());
    let refused = tool.call(json!({"name": "deploy"}), &ctx).await;
    assert!(refused.is_error);
    assert_eq!(
        refused.text_content(),
        "no skill `deploy` to start; the skills are: notes"
    );
    assert!(session.active().is_empty());

    let text = session.activate("deploy").unwrap();
    assert!(text.ends_with("Deploy."), "{text}");
    assert!(text.contains("Files beside it:\nnone"));
    assert_eq!(session.active(), ["deploy"]);
    assert!(
        session
            .activate("missing")
            .unwrap_err()
            .message
            .contains("no skill is named `missing`")
    );
}

#[test]
fn a_set_without_some_skills_keeps_the_rest() {
    let (first, second) = roots();
    let (set, _) = SkillSet::discover(&[first.path(), second.path()]);
    let fewer = set.clone().without(["notes", "no-such-skill"]);
    let names: Vec<&str> = fewer.iter().map(|skill| skill.name.as_str()).collect();
    assert_eq!(names, ["deploy", "review"], "a name that is not there is ignored");
    assert_eq!(set.len(), 3, "the original is untouched");
    assert!(set.clone().without(["deploy", "notes", "review"]).is_empty());
}

#[test]
fn a_hosts_preamble_comes_before_a_skills_instructions_and_only_that_skills() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["charts", "notes"] {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
        std::fs::write(
            dir.path().join(name).join("SKILL.md"),
            format!("---\nname: {name}\ndescription: The {name} skill.\n---\nDo {name}.\n"),
        )
        .unwrap();
    }
    let (set, problems) = SkillSet::discover(&[dir.path()]);
    assert!(problems.is_empty(), "{problems:?}");
    let set = set
        .with_preamble("charts", "Python for this skill: \"C:/envs/charts/python.exe\".")
        .with_preamble("no-such-skill", "ignored");
    assert_eq!(
        set.get("charts").unwrap().instructions().unwrap(),
        "Python for this skill: \"C:/envs/charts/python.exe\".\n\nDo charts."
    );
    assert_eq!(set.get("notes").unwrap().instructions().unwrap(), "Do notes.");
}

#[test]
fn a_description_over_the_formats_limit_is_cut_at_a_word_and_the_skill_kept() {
    let dir = tempfile::tempdir().unwrap();
    let long = "Make professional documents with LaTeX. ".repeat(80);
    std::fs::create_dir_all(dir.path().join("latex")).unwrap();
    std::fs::write(
        dir.path().join("latex").join("SKILL.md"),
        format!("---\nname: latex\ndescription: >\n  {long}\n---\nWrite LaTeX.\n"),
    )
    .unwrap();
    let (set, problems) = SkillSet::discover(&[dir.path()]);
    assert!(problems.is_empty(), "{problems:?}");
    let description = &set.get("latex").expect("the skill is kept").description;
    assert!(description.chars().count() <= 1024, "{}", description.chars().count());
    assert!(
        description.ends_with("LaTeX.…") || description.ends_with('…'),
        "{description}"
    );
    assert!(!description.ends_with(" …"), "cut at a word: {description}");
}

#[test]
fn a_header_with_a_nested_metadata_map_is_read_and_its_skill_kept() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("ppt-master")).unwrap();
    std::fs::write(
        dir.path().join("ppt-master").join("SKILL.md"),
        "---\nname: ppt-master\ndescription: >\n  Build decks.\nmetadata:\n  version: \"6.8.0\"\n  author: someone\n---\nMake slides.\n",
    )
    .unwrap();
    let (set, problems) = SkillSet::discover(&[dir.path()]);
    assert!(problems.is_empty(), "{problems:?}");
    let skill = set.get("ppt-master").expect("the skill is kept");
    assert_eq!(skill.description, "Build decks.");
    assert_eq!(
        skill.metadata.get("metadata").map(String::as_str),
        Some("version: \"6.8.0\"\nauthor: someone")
    );
}

/// 27.2: a danger is asked of the person every time, so a started skill that allows the tool does not answer it.
#[tokio::test]
async fn a_started_skill_does_not_answer_a_danger() {
    use seshat_agent_loop::danger::{Guard, Protection};

    let (first, second) = roots();
    let session = SkillSession::new(Arc::new(SkillSet::discover(&[first.path(), second.path()]).0));
    let run = run(
        &session,
        Policy::default().guarded(Guard::new(Protection::default())),
        None,
        vec![
            call(SKILL_TOOL, json!({"name": "notes"})),
            call("write_note", json!({"path": "after"})),
            call("write_note", json!({"path": "/etc/hosts"})),
            Turn::text("noted"),
        ],
    )
    .await;
    assert_eq!(
        run.note.ran(),
        [json!({"path": "after"})],
        "the skill allows its tool, but not into a protected place"
    );
}
