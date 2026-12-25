//! Tests of the prompt, offline: the texts of the crate through `build`, and the template rules on small texts.
// Tests assert by panicking, as in the other crates' tests.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};

use crate::template::render;
use crate::{Error, MAX_PROJECT_INSTRUCTIONS, Profile, PromptInput, Stage, Surface, build};

/// Every tool name the texts mention: with all of them, every gated line is kept.
const ALL_TOOLS: &[&str] = &[
    "glob",
    "grep",
    "read_file",
    "list_dir",
    "edit_file",
    "apply_patch",
    "write_file",
    "remove_file",
    "bash",
    "job_output",
    "job_kill",
    "write_stdin",
    "web_search",
    "web_fetch",
    "ask_user_question",
    "submit_plan",
    "exit_plan_mode",
    "task_create",
    "task_update",
    "task_get",
    "agent",
    "spawn_agent",
    "wait_agent",
    "request_permissions",
    "skill",
    "mcp",
    "tool_search",
    "repo_map",
    "diagnostics",
];

fn input(tools: &[&str]) -> PromptInput {
    let mut input = PromptInput::new();
    input.tools = tools.iter().map(|&name| name.to_owned()).collect();
    input.model = "claude-sonnet-5-5".to_owned();
    input.provider = "anthropic".to_owned();
    input.platform = "windows".to_owned();
    input.date = "2026-11-15".to_owned();
    input.working_directory = "D:/work/app".to_owned();
    input
}

fn tools(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

#[test]
fn every_text_renders_for_every_mode_with_all_the_tools_and_with_none() {
    for tool_set in [ALL_TOOLS, &[][..]] {
        for profile in [Profile::Code, Profile::Chat, Profile::Analyst] {
            for surface in [Surface::Terminal, Surface::Window] {
                for stage in [
                    Stage::Default,
                    Stage::ToolCall,
                    Stage::ToolResult,
                    Stage::Continuation,
                    Stage::Plan,
                ] {
                    let mut input = input(tool_set);
                    input.profile = profile;
                    input.surface = surface;
                    input.stage = stage;
                    let prompt = build(&input).unwrap_or_else(|e| panic!("{profile:?} {surface:?} {stage:?}: {e}"));
                    let text = prompt.system();
                    assert!(
                        !text.contains("{{") && !text.contains("<!--"),
                        "nothing of the template machinery shows: {text}"
                    );
                    assert!(!prompt.stable.is_empty() && !prompt.dynamic.is_empty());
                    assert!(!text.contains("\n\n\n"), "never two blank lines in a row");
                }
            }
        }
    }
}

#[test]
fn a_tool_that_is_not_given_is_not_mentioned() {
    let bare = build(&input(&["read_file", "bash"])).unwrap();
    for name in [
        "ask_user_question",
        "submit_plan",
        "task_create",
        "`agent`",
        "web_search",
        "write_file",
        "edit_file",
        "tool_search",
    ] {
        assert!(
            !bare.system().contains(name),
            "{name} was not given but is in the prompt"
        );
    }
    assert!(bare.stable.contains("`bash`"));
    assert!(
        bare.stable.contains("Do not invent a tool"),
        "the rule for a missing capability is always there"
    );
    for section in [
        "# Asking the user",
        "# Plans and tasks",
        "# Research and reports",
        "# Delegation",
    ] {
        assert!(
            !bare.stable.contains(section),
            "{section} needs tools that are not there"
        );
    }

    let rich = build(&input(ALL_TOOLS)).unwrap();
    for section in [
        "# Asking the user",
        "# Plans and tasks",
        "# Research and reports",
        "# Delegation",
        "# Verifying your work",
    ] {
        assert!(
            rich.stable.contains(section),
            "{section} should appear when its tools are given"
        );
    }
    assert!(rich.stable.contains("`ask_user_question`") && rich.stable.contains("`task_create` call"));
}

#[test]
fn a_list_in_a_text_never_shows_a_gap_when_a_line_is_left_out() {
    // No numbered list in a gated text: leaving a line out would leave "3." where "1." was.
    for tool_set in [&["web_search"][..], &["web_search", "ask_user_question"], ALL_TOOLS] {
        let text = build(&input(tool_set)).unwrap().stable;
        for line in text.lines() {
            let numbered = line
                .split_once(". ")
                .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            assert!(
                !numbered,
                "a numbered line in the prompt, which a gate could leave with a gap: `{line}`"
            );
        }
    }
}

#[test]
fn a_line_needing_two_tools_needs_both() {
    let one = build(&input(&["edit_file"])).unwrap().stable;
    assert!(
        !one.contains("`read_file` first, then `edit_file`"),
        "the row needs read_file as well"
    );
    assert!(
        one.contains("Read before you change"),
        "the principle only needs edit_file"
    );
    let both = build(&input(&["edit_file", "read_file"])).unwrap().stable;
    assert!(both.contains("`read_file` first, then `edit_file`"));
}

#[test]
fn the_stable_prefix_depends_only_on_profile_surface_and_tools() {
    let base = build(&input(&["bash", "read_file", "glob"])).unwrap();
    let mut other = input(&["glob", "read_file", "bash", "bash", " "]);
    other.date = "2030-01-01".to_owned();
    other.model = "another".to_owned();
    other.working_directory = "/somewhere/else".to_owned();
    other.git_context = Some("# Git\n\nbranch: main".to_owned());
    other.memory = Some("likes tabs".to_owned());
    other.project_instructions = Some("Use tabs.".to_owned());
    other.stage = Stage::Plan;
    let changed = build(&other).unwrap();
    assert_eq!(
        base.stable, changed.stable,
        "tool order, duplicates and blanks do not matter, nor does anything dynamic"
    );
    assert_ne!(base.dynamic, changed.dynamic);
    let mut chat = input(&["bash", "read_file", "glob"]);
    chat.profile = Profile::Chat;
    assert_ne!(base.stable, build(&chat).unwrap().stable);
    let mut window = input(&["bash", "read_file", "glob"]);
    window.surface = Surface::Window;
    assert_ne!(base.stable, build(&window).unwrap().stable);
}

#[test]
fn the_profile_and_the_surface_change_what_they_should() {
    let code = build(&input(&["bash"])).unwrap().stable;
    assert!(code.contains("on their code and their machine") && code.contains("You are writing in a terminal"));
    let mut chat = input(&["bash"]);
    chat.profile = Profile::Chat;
    chat.surface = Surface::Window;
    let chat = build(&chat).unwrap().stable;
    assert!(chat.contains("general-purpose AI assistant") && !chat.contains("on their code"));
    assert!(chat.contains("rendered markdown in an app") && !chat.contains("in a terminal"));
}

#[test]
fn the_project_lines_come_with_their_tools() {
    let full = build(&input(&["grep", "write_file", "repo_map", "diagnostics", "web_fetch"])).unwrap();
    let system = full.system();
    for line in [
        "Your knowledge stops at a date and libraries move.",
        "When you know where the official documentation is, read it with `web_fetch` rather than guess.",
        "| See the shape of the project, or where a name is defined | The repository map in your context first",
        "| After an edit | Read the errors its answer reports from the language server",
    ] {
        assert!(
            system.contains(line),
            "`{line}` missing from:
{system}"
        );
    }
    let bare = build(&input(&["grep", "write_file"])).unwrap().system();
    assert!(
        bare.contains("Your knowledge stops at a date"),
        "the check itself needs no tool"
    );
    assert!(
        !system.contains("`web_search`"),
        "no line names a tool the turn does not have"
    );
    for line in [
        "official documentation",
        "The repository map in your context",
        "| After an edit |",
    ] {
        assert!(
            !bare.contains(line),
            "`{line}` without its tool:
{bare}"
        );
    }
}

#[test]
fn a_deferred_tool_is_listed_apart_and_said_not_loaded() {
    let mut input = input(&["bash", "tool_search", "git_status", "diagnostics"]);
    input.deferred_tools = vec!["git_status".to_owned(), "diagnostics".to_owned()];
    let prompt = build(&input).unwrap();
    let dynamic = &prompt.dynamic;
    assert!(
        dynamic.contains(
            "available_tools: bash, tool_search
"
        ),
        "{dynamic}"
    );
    assert!(
        dynamic.contains(
            "tool_count: 2
"
        ),
        "{dynamic}"
    );
    assert!(
        dynamic.contains(
            "These are not loaded yet: `tool_search` finds them and loads what it finds, for your next step.
<available-deferred-tools>
diagnostics
git_status
</available-deferred-tools>"
        ),
        "{dynamic}"
    );
    assert!(dynamic.contains("load it with `tool_search`"));
    // The lines a deferred tool gates are kept: it is the turn's, only not loaded.
    assert!(prompt.stable.contains("| After an edit |"), "{}", prompt.stable);
}

#[test]
fn the_repo_map_follows_the_context_in_a_session_of_code_only() {
    let mut input = input(&["bash", "repo_map"]);
    input.git_context = Some(
        "# Git

branch: main"
            .to_owned(),
    );
    input.repo_map = Some(
        "src/lib.rs
  L1 pub fn run()"
            .to_owned(),
    );
    let dynamic = build(&input).unwrap().dynamic;
    let map = dynamic
        .find(
            "# Repository map

src/lib.rs
  L1 pub fn run()",
        )
        .expect(&dynamic);
    assert!(dynamic.find("# Git").unwrap() < map && map < dynamic.find("# Runtime guidance").unwrap());
    assert!(dynamic.contains("`repo_map` gives a wider map"), "{dynamic}");

    let mut without_tool = input.clone();
    without_tool.tools = vec!["bash".to_owned()];
    let dynamic = build(&without_tool).unwrap().dynamic;
    assert!(
        dynamic.contains("# Repository map") && !dynamic.contains("`repo_map`"),
        "{dynamic}"
    );

    let mut chat = input;
    chat.profile = Profile::Chat;
    assert!(!build(&chat).unwrap().dynamic.contains("# Repository map"));
}

#[test]
fn the_dynamic_part_comes_in_the_go_order_and_says_what_the_host_gave() {
    let mut input = input(&["bash", "tool_search"]);
    input.additional_directories = vec!["/data".to_owned(), "/other".to_owned()];
    input.deferred_tools = vec!["zeta".to_owned(), "alpha".to_owned(), "alpha".to_owned()];
    input.git_context = Some("# Git\n\nbranch: main\nworking tree: clean".to_owned());
    input.project_instructions = Some("  Always run the tests.  ".to_owned());
    input.stage = Stage::ToolResult;
    input.memory = Some("The user prefers short answers.".to_owned());
    input.append_system_prompt = Some("APPENDED".to_owned());
    let dynamic = build(&input).unwrap().dynamic;
    let at = |needle: &str| {
        dynamic
            .find(needle)
            .unwrap_or_else(|| panic!("`{needle}` is missing from:\n{dynamic}"))
    };
    let order = [
        at("# Runtime context"),
        at("# Runtime guidance"),
        at("# Project instructions"),
        at("# Stage: integrating tool results"),
        at("# Memory context"),
        at("APPENDED"),
    ];
    assert!(
        order.windows(2).all(|pair| pair[0] < pair[1]),
        "context, guidance, project, stage, memory, append: {order:?}"
    );
    for line in [
        "date: 2026-11-15",
        "platform: windows",
        "working_directory: D:/work/app",
        "additional_working_directories: /data, /other",
        "model: claude-sonnet-5-5",
        "provider: anthropic",
        "available_tools: bash, tool_search",
        "tool_count: 2",
        "alpha\nzeta",
        "branch: main",
        "Always run the tests.",
        "load it with `tool_search`",
    ] {
        assert!(dynamic.contains(line), "`{line}` is missing from:\n{dynamic}");
    }
    assert_eq!(
        dynamic.matches("alpha").count(),
        1,
        "a deferred tool listed twice shows once"
    );
}

#[test]
fn what_the_host_left_out_reads_unknown_and_nothing_empty_is_shown() {
    let dynamic = build(&PromptInput::new()).unwrap().dynamic;
    for line in [
        "date: unknown",
        "model: unknown",
        "working_directory: unknown",
        "additional_working_directories: none",
        "tool_count: 0",
    ] {
        assert!(dynamic.contains(line), "{line}");
    }
    for section in [
        "# Project instructions",
        "# Memory context",
        "# Stage",
        "# Git",
        "<available-deferred-tools>",
    ] {
        assert!(!dynamic.contains(section), "{section} has nothing to say");
    }
}

#[test]
fn each_stage_has_its_overlay_and_a_host_can_replace_it() {
    let overlay = |stage| {
        let mut input = input(&["ask_user_question", "submit_plan"]);
        input.stage = stage;
        build(&input).unwrap().dynamic
    };
    assert!(!overlay(Stage::Default).contains("# Stage"));
    assert!(overlay(Stage::ToolCall).contains("# Stage: tool dispatch"));
    assert!(overlay(Stage::ToolResult).contains("# Stage: integrating tool results"));
    assert!(overlay(Stage::Continuation).contains("# Stage: continuation"));
    let plan = overlay(Stage::Plan);
    assert!(
        plan.contains("# Stage: plan mode") && plan.contains("`ask_user_question`, `submit_plan` and `exit_plan_mode`")
    );
    let mut without = input(&["read_file"]);
    without.stage = Stage::Plan;
    assert!(
        !build(&without).unwrap().dynamic.contains("ask_user_question"),
        "plan-control tools only when they are there"
    );

    let mut replaced = input(&[]);
    replaced.stage = Stage::Plan;
    replaced.stage_overrides = BTreeMap::from([(Stage::Plan, "  Think out loud.  ".to_owned())]);
    let dynamic = build(&replaced).unwrap().dynamic;
    assert!(dynamic.contains("Think out loud.") && !dynamic.contains("# Stage: plan mode"));
}

#[test]
fn a_custom_system_prompt_replaces_the_stable_part_and_the_rest() {
    let mut custom = input(ALL_TOOLS);
    custom.custom_system_prompt = Some("  You are a pirate.  ".to_owned());
    custom.append_system_prompt = Some("Say arr.".to_owned());
    custom.memory = Some("ignored".to_owned());
    let prompt = build(&custom).unwrap();
    assert_eq!(prompt.stable, "You are a pirate.");
    assert_eq!(prompt.dynamic, "Say arr.");
    assert_eq!(prompt.system(), "You are a pirate.\n\nSay arr.");
}

#[test]
fn project_instructions_are_cut_with_a_note_and_the_cut_is_on_a_character() {
    let mut long = input(&[]);
    long.project_instructions = Some("é".repeat(MAX_PROJECT_INSTRUCTIONS + 500));
    let dynamic = build(&long).unwrap().dynamic;
    assert_eq!(
        dynamic.matches('é').count(),
        MAX_PROJECT_INSTRUCTIONS,
        "cut at the limit, in characters"
    );
    assert!(dynamic.contains("were cut here"));
    let mut exact = input(&[]);
    exact.project_instructions = Some("a".repeat(MAX_PROJECT_INSTRUCTIONS));
    assert!(!build(&exact).unwrap().dynamic.contains("were cut here"));
}

#[test]
fn the_system_prompt_joins_the_two_parts() {
    let prompt = build(&input(&["bash"])).unwrap();
    assert_eq!(prompt.system(), format!("{}\n\n{}", prompt.stable, prompt.dynamic));
}

#[test]
fn blocks_nest_and_a_closed_outer_block_closes_the_inner_ones() {
    let text = "a\n<!-- if x -->\nb\n<!-- if y -->\nc\n<!-- end -->\nd\n<!-- end -->\ne\n";
    let render = |names: &[&str]| render("t", text, &tools(names), &BTreeMap::new()).unwrap();
    assert_eq!(render(&[]), "a\ne");
    assert_eq!(render(&["x"]), "a\nb\nd\ne");
    assert_eq!(
        render(&["y"]),
        "a\ne",
        "y alone does not open anything under a closed x"
    );
    assert_eq!(render(&["x", "y"]), "a\nb\nc\nd\ne");
    let any = "<!-- if-any x y -->\nhit\n<!-- end -->";
    assert_eq!(render_with(any, &["y"]), "hit");
    assert_eq!(render_with(any, &[]), "");
}

fn render_with(text: &str, names: &[&str]) -> String {
    render("t", text, &tools(names), &BTreeMap::new()).unwrap()
}

#[test]
fn a_mistake_in_a_text_is_an_error_not_a_leak() {
    let none = BTreeSet::new();
    let values = BTreeMap::new();
    let bad = |text: &str| render("t", text, &none, &values);
    assert!(matches!(
        bad("<!-- iff x -->\nz\n<!-- end -->"),
        Err(Error::BadDirective { .. })
    ));
    assert!(
        matches!(bad("<!-- if -->\nz\n<!-- end -->"), Err(Error::BadDirective { .. })),
        "an `if` that tests nothing"
    );
    assert!(matches!(
        bad("<!-- a plain comment -->"),
        Err(Error::BadDirective { .. })
    ));
    assert!(matches!(
        bad("<!-- if x -->\nz"),
        Err(Error::UnbalancedDirective { .. })
    ));
    assert!(matches!(bad("z\n<!-- end -->"), Err(Error::UnbalancedDirective { .. })));
    assert_eq!(
        bad("{{nope}}"),
        Err(Error::MissingVariable {
            text: "t",
            name: "nope".to_owned()
        })
    );
    assert_eq!(
        bad("a {{ unclosed").unwrap(),
        "a {{ unclosed",
        "a `{{` never closed is just text"
    );
    let with = BTreeMap::from([("name", "World".to_owned())]);
    assert_eq!(
        render("t", "Hello {{ name }} and {{name}}.", &none, &with).unwrap(),
        "Hello World and World."
    );
}

#[test]
fn a_variable_in_a_block_that_is_left_out_is_not_required() {
    let text = "<!-- if x -->\n{{only_with_x}}\n<!-- end -->\nalways";
    assert_eq!(render_with(text, &[]), "always");
}

#[test]
fn the_writing_style_comes_last_in_the_stable_part_only_when_asked_for() {
    let off = build(&input(&["bash", "read_file"])).unwrap();
    assert!(!off.system().contains("Writing style"), "off by default");
    let mut asked = input(&["bash", "read_file"]);
    asked.natural_writing = true;
    let on = build(&asked).unwrap();
    assert!(on.stable.starts_with(&off.stable), "the rest of the prefix is the same");
    let style = &on.stable[off.stable.len()..];
    assert!(
        style.trim_start().starts_with("# Writing style: plain and human"),
        "{style}"
    );
    for rule in [
        "No preamble",
        "Plongeons dans",
        "Do not use the em dash",
        "groups of three",
    ] {
        assert!(style.contains(rule), "{rule}");
    }
    assert_eq!(on.dynamic, off.dynamic, "nothing of a turn changes");
}

#[test]
fn the_rich_answers_teach_every_family_by_default_and_leave_a_turned_off_one_out() {
    use crate::{RichFamilies, rich_answers_block, rich_family_words};
    let all = rich_answers_block(RichFamilies::all());
    assert!(all.starts_with("# Rich answers"), "{}", &all[..80]);
    for part in [
        "- Table(",
        "- BarChart(",
        "- Form(",
        "- Browser(",
        "- Pyramid(",
        "- Architecture(",
        "Icons, for the icon argument:",
        "Tones, for every tone argument:",
        "```seshat-ui",
    ] {
        assert!(all.contains(part), "{part}");
    }
    assert!(
        !all.contains("More components exist"),
        "nothing to offer when every family is taught"
    );

    let mut no_charts = RichFamilies::all();
    no_charts.set("charts", false);
    let without = rich_answers_block(no_charts);
    assert!(
        !without.contains("- BarChart(") && !without.contains("In a Curve the formula"),
        "its components and notes go"
    );
    assert!(
        without.contains("- Table(") && without.contains("- Form("),
        "the others stay"
    );
    assert!(
        without.contains("More components exist"),
        "the person can still be offered it"
    );
    assert!(
        !without.contains("BarChart(") && !without.contains("LineChart("),
        "no example draws a component that is not taught"
    );
    assert!(without.len() < all.len());

    let words = rich_family_words();
    assert_eq!(words.len(), 5);
    assert!(words.values().all(|&w| w > 20), "{words:?}");
}

#[test]
fn the_rich_answers_ask_for_variety_and_keep_the_architecture_advice_with_its_family() {
    use crate::{RichFamilies, rich_answers_block};
    let all = rich_answers_block(RichFamilies::all());
    assert!(all.contains("Let the content choose the form"));
    assert!(
        all.contains("shape decision"),
        "the decision branches are taught with the architecture"
    );
    assert!(all.contains("status (todo, running, done, failed)"));

    let mut no_architecture = RichFamilies::all();
    no_architecture.set("architecture", false);
    let without = rich_answers_block(no_architecture);
    assert!(
        without.contains("Let the content choose the form"),
        "variety is for every answer"
    );
    assert!(
        !without.contains("shape decision") && !without.contains("Architecture of Panels"),
        "no advice on a component that is not taught"
    );
    assert!(without.contains("a Timeline"), "the basics stay");
}

#[test]
fn the_rich_answers_sit_in_the_stable_part_before_the_writing_style_and_only_when_on() {
    use crate::RichFamilies;
    let plain = build(&input(&["bash"])).unwrap();
    assert!(!plain.system().contains("# Rich answers"));
    let mut rich = input(&["bash"]);
    rich.rich_answers = Some(RichFamilies::all());
    rich.natural_writing = true;
    let built = build(&rich).unwrap();
    let at = built.stable.find("# Rich answers").expect("in the stable part");
    let style = built.stable.find("# Writing style").unwrap();
    assert!(at < style, "the components, then how to write");
    assert!(
        built.stable.contains("{{essay}}"),
        "the app's placeholders are kept as written"
    );
    assert_eq!(built.dynamic, plain.dynamic);
}

#[test]
fn the_presenting_section_is_there_only_with_present_artifact() {
    let bare = build(&input(&["read_file", "write_file"])).unwrap().stable;
    assert!(
        !bare.contains("# Presenting what you made") && !bare.contains("`present_artifact`"),
        "no section without the tool"
    );
    let with = build(&input(&["read_file", "write_file", "present_artifact"]))
        .unwrap()
        .stable;
    assert!(
        with.contains("# Presenting what you made")
            && with.contains("the deliverable")
            && with.contains("not your working files"),
        "{with}"
    );
}

#[test]
fn the_long_jobs_section_teaches_only_the_tools_that_are_there() {
    // Without any of its tools the section is not there at all.
    let bare = build(&input(&["read_file", "bash"])).unwrap();
    assert!(
        !bare.stable.contains("# Memory, history and long work"),
        "no section without its tools"
    );
    for word in [
        "create_goal",
        "session_search",
        "memory_search",
        "append: true",
        "schedule_job",
    ] {
        assert!(!bare.stable.contains(word), "{word} is not a tool of this turn");
    }

    // Each tool brings its own line, and no other.
    let search = build(&input(&["read_file", "session_search"])).unwrap().stable;
    assert!(
        search.contains("# Memory, history and long work")
            && search.contains("`session_search`")
            && search.contains("`session_read`"),
        "{search}"
    );
    assert!(
        !search.contains("create_goal")
            && !search.contains("memory_search")
            && !search.contains("get_context_remaining")
    );

    let goal = build(&input(&["create_goal", "update_goal", "get_context_remaining"]))
        .unwrap()
        .stable;
    assert!(
        goal.contains("`create_goal`") && goal.contains("`update_goal`") && goal.contains("`get_context_remaining`"),
        "{goal}"
    );
    assert!(!goal.contains("session_search"));

    let writing = build(&input(&["write_file"])).unwrap().stable;
    assert!(
        writing.contains("# Memory, history and long work")
            && writing.contains("`append: true`")
            && writing.contains("markdown_path"),
        "{writing}"
    );

    let research = build(&input(&["web_search", "web_fetch"])).unwrap().stable;
    assert!(
        research.contains("sources are limited") && research.contains("`web_fetch`"),
        "{research}"
    );

    let all = build(&input(&[
        "session_search",
        "memory_search",
        "create_goal",
        "get_context_remaining",
        "write_file",
        "schedule_job",
        "web_search",
    ]))
    .unwrap()
    .stable;
    for word in [
        "session_search",
        "memory_search",
        "create_goal",
        "get_context_remaining",
        "append: true",
        "schedule_job",
        "sources are limited",
    ] {
        assert!(all.contains(word), "{word} missing");
    }
    // The section is part of the stable prefix, so it costs nothing to a turn that has none of the tools, and it stays small.
    let section = &all[all.find("# Memory, history and long work").unwrap()..];
    let section = &section[..section.find("\n\n# ").unwrap_or(section.len())];
    assert!(section.len() < 2_600, "the section is {} characters", section.len());
}

#[test]
fn the_playwright_section_is_there_only_with_its_tools() {
    let without = build(&input(&["read_file", "bash"])).unwrap().stable;
    assert!(
        !without.contains("Browsing with Playwright"),
        "no section without the tools"
    );
    let with = build(&input(&[
        "read_file",
        "mcp__playwright__browser_snapshot",
        "mcp__playwright__browser_click",
    ]))
    .unwrap()
    .stable;
    for word in [
        "Browsing with Playwright",
        "never reuse an old ref",
        "browser_handle_dialog",
        "browser_wait_for",
    ] {
        assert!(with.contains(word), "{word}");
    }
    assert!(
        with.len() - without.len() < 2_000,
        "the section stays short: {} characters",
        with.len() - without.len()
    );
}

#[test]
fn the_prompt_states_the_agent_limit_and_how_deferred_tools_are_loaded() {
    let with = build(&input(&["agent", "wait_agent", "web_search", "tool_search"])).unwrap();
    let all = format!("{}\n{}", with.stable, with.dynamic);
    assert!(
        all.contains("no more than 6") && !all.contains("{{max_agents}}"),
        "{all}"
    );
    assert!(all.contains("fails twice"), "{all}");
    assert!(all.contains("select:<name>"), "{all}");
    let bare = build(&input(&["read_file"])).unwrap();
    assert!(!bare.stable.contains("no more than 6") && !bare.stable.contains("select:<name>"));
}

#[test]
fn the_git_row_and_the_narrow_look_ups_are_in_the_prompt() {
    let git = build(&input(&["bash", "git_status", "git_diff", "git_log", "git_commit"]))
        .unwrap()
        .stable;
    assert!(git.contains("`git_status`, `git_diff`, `git_log`"), "{git}");
    let bare = build(&input(&["bash"])).unwrap().stable;
    assert!(!bare.contains("git_status"));

    let recall = build(&input(&[
        "session_search",
        "session_read",
        "memory_search",
        "memory_save",
    ]))
    .unwrap()
    .stable;
    assert!(
        recall.contains("refers to earlier work") && recall.contains("A fresh subject needs no look-up"),
        "{recall}"
    );
    assert!(
        recall.contains("would change the result") && !recall.contains("Before redoing work"),
        "{recall}"
    );
}

#[test]
fn a_deferred_tool_is_listed_with_what_it_is_for_when_a_summary_is_given() {
    let mut given = input(&["read_file", "tool_search", "write_docx", "monitor"]);
    given.deferred_tools = vec!["write_docx".to_owned(), "monitor".to_owned()];
    given.deferred_summaries.insert(
        "write_docx".to_owned(),
        "Create a Word file from Markdown, only when asked for one.".to_owned(),
    );
    let prompt = build(&given).unwrap();
    let all = format!(
        "{}
{}",
        prompt.stable, prompt.dynamic
    );
    assert!(
        all.contains("write_docx: Create a Word file from Markdown, only when asked for one."),
        "{all}"
    );
    // A tool with no summary is still listed, by its name alone.
    assert!(all.lines().any(|line| line == "monitor"), "{all}");
}

#[test]
fn the_shell_rows_say_which_shell_for_what() {
    let both = build(&input(&["bash", "powershell"])).unwrap().stable;
    assert!(both.contains("| Run, build or test something | `bash` |"), "{both}");
    assert!(both.contains("registry, services"), "{both}");
    let only_powershell = build(&input(&["powershell"])).unwrap().stable;
    assert!(
        only_powershell.contains("when `bash` is not in your list"),
        "{only_powershell}"
    );
    assert!(!only_powershell.contains("| Run, build or test something | `bash` |"));
    let only_bash = build(&input(&["bash"])).unwrap().stable;
    assert!(!only_bash.contains("registry, services"));
    // The git row does not depend on the shell.
    let git_without_bash = build(&input(&["powershell", "git_status", "git_diff"])).unwrap().stable;
    assert!(
        git_without_bash.contains("`git_status`, `git_diff`, `git_log`"),
        "{git_without_bash}"
    );
}

#[test]
fn the_chat_profile_verifies_against_the_request_and_the_code_one_with_tests() {
    let tools = ["read_file", "bash", "web_search"];
    let mut chat = input(&tools);
    chat.profile = Profile::Chat;
    let chat = build(&chat).unwrap().stable;
    assert!(
        chat.contains("# Verifying your work") && chat.contains("note exactly what the user asked for"),
        "{chat}"
    );
    assert!(
        !chat.contains("acceptance criteria") && !chat.contains("speedup"),
        "{chat}"
    );

    let mut code = input(&tools);
    code.profile = Profile::Code;
    let code = build(&code).unwrap().stable;
    assert!(
        code.contains("acceptance criteria") && code.contains("speedup"),
        "{code}"
    );
}

#[test]
fn the_delegation_section_states_the_limit_the_host_gives() {
    let mut given = input(&["agent", "wait_agent"]);
    given.max_parallel_agents = 3;
    let prompt = build(&given).unwrap();
    assert!(
        prompt
            .stable
            .contains("no more than 3: at most 3 agents run at the same time"),
        "{}",
        prompt.stable
    );
}

#[test]
fn the_situations_follow_the_profile() {
    let tools = [
        "read_file",
        "edit_file",
        "apply_patch",
        "repo_map",
        "diagnostics",
        "git_status",
        "git_diff",
        "tool_search",
    ];
    let mut code = input(&tools);
    code.profile = Profile::Code;
    let code = build(&code).unwrap().stable;
    assert!(code.contains("`apply_patch`") && code.contains("`repo_map`") && code.contains("`diagnostics`"));
    assert!(!code.contains("Home chat"), "no inner name");

    let mut chat = input(&tools);
    chat.profile = Profile::Chat;
    let chat = build(&chat).unwrap().stable;
    assert!(!chat.contains("`repo_map`") && !chat.contains("`diagnostics`") && !chat.contains("| Several changes"));
    assert!(
        chat.contains("load them with `tool_search` first"),
        "git is deferred in the chat"
    );
}

#[test]
fn the_chat_is_told_what_a_project_is_for_and_its_plans_are_shorter() {
    let tools = ["read_file", "submit_plan", "task_create", "agent"];
    let mut chat = input(&tools);
    chat.profile = Profile::Chat;
    let chat = build(&chat).unwrap().stable;
    let mut code = input(&tools);
    code.profile = Profile::Code;
    let code = build(&code).unwrap().stable;
    assert!(chat.contains("a project would hold it") && !code.contains("a project would hold it"));
    let size = |text: &str| text[text.find("# Plans and tasks").unwrap()..].len();
    assert!(size(&chat) < size(&code), "the chat's plans and delegation are shorter");
    assert!(chat.contains("# Delegation") && chat.contains("`submit_plan`"));
}

const ANALYST_TOOLS: &[&str] = &[
    "mcp__analytics__describe",
    "mcp__analytics__query",
    "mcp__analytics__sample",
    "mcp__analytics__run_python",
    "mcp__analytics__chart",
    "mcp__analytics__dashboard",
    "mcp__analytics__remember",
    "ask_user_question",
    "skill",
];

fn analyst(tool_set: &[&str]) -> String {
    let mut input = input(tool_set);
    input.profile = Profile::Analyst;
    build(&input).unwrap().system()
}

#[test]
fn the_analyst_profile_is_a_data_analyst_with_its_own_contract() {
    let text = analyst(ANALYST_TOOLS);
    assert!(text.contains("You are Seshat, a data analyst"));
    assert!(text.contains("# How an analysis goes"));
    assert!(text.contains("# Verifying your work"));
    assert!(text.contains("denominator"));
    assert!(text.contains("# People in the data"));
    for tool in [
        "`describe`",
        "`query`",
        "`sample`",
        "`run_python`",
        "`chart`",
        "`remember`",
        "`ask_user_question`",
    ] {
        assert!(text.contains(tool), "the situations table names {tool}");
    }
    assert!(!text.contains("<!--") && !text.contains("{{"));
}

#[test]
fn the_analyst_prompt_names_only_the_tools_it_has() {
    let few = analyst(&["mcp__analytics__describe", "mcp__analytics__query"]);
    assert!(few.contains("`describe`") && few.contains("`query`"));
    for absent in [
        "`run_python`",
        "`chart`",
        "`sample`",
        "`remember`",
        "`web_search`",
        "`bash`",
    ] {
        assert!(
            !few.contains(absent),
            "{absent} is not in the list, so the prompt does not offer it"
        );
    }
    let none = analyst(&[]);
    assert!(!none.contains("# What the data engine gives you"));
    assert!(!none.contains("never compute a figure in your head"));
}

#[test]
fn the_other_profiles_do_not_carry_the_analysts_texts() {
    for profile in [Profile::Code, Profile::Chat] {
        let mut input = input(ANALYST_TOOLS);
        input.profile = profile;
        let text = build(&input).unwrap().system();
        assert!(!text.contains("# How an analysis goes") && !text.contains("data analyst"));
    }
}

#[test]
fn the_analyst_stable_prefix_is_a_pure_function_of_its_inputs() {
    assert_eq!(analyst(ANALYST_TOOLS), analyst(ANALYST_TOOLS));
}
