//! `tool_search` and `Deferred`: finding a tool by what it does, loading what is found.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, Deferred, ToolContext, ToolOutput, ToolRegistry, ToolSearch};
use seshat_core_types::ToolSpec;

fn spec(name: &str, description: &str, params: &[(&str, &str)]) -> ToolSpec {
    let properties: serde_json::Map<String, Value> = params
        .iter()
        .map(|(key, doc)| ((*key).to_owned(), json!({"type": "string", "description": doc})))
        .collect();
    ToolSpec::new(name, description, json!({"type": "object", "properties": properties}))
}

fn catalogue() -> Vec<ToolSpec> {
    vec![
        spec(
            "git_diff",
            "Shows the changes between two commits or the working tree.",
            &[("rev", "The revision to compare."), ("path", "Limit to a path.")],
        ),
        spec(
            "git_log",
            "Shows the history of commits of a branch.",
            &[("branch", "The branch."), ("limit", "How many commits.")],
        ),
        spec(
            "send_email",
            "Sends an email message to one or more recipients.",
            &[
                ("to", "Who receives it."),
                ("subject", "The subject line."),
                ("body", "The text."),
            ],
        ),
        spec(
            "slack_send_message",
            "Posts a message to a Slack channel.",
            &[("channel", "The channel."), ("text", "The message.")],
        ),
        spec(
            "calendar_create_event",
            "Creates an event in the calendar with a title, a date and guests.",
            &[
                ("title", "The title."),
                ("start", "When it starts."),
                ("attendees", "Who is invited."),
            ],
        ),
        spec(
            "read_spreadsheet",
            "Reads the cells of one sheet of a spreadsheet.",
            &[("sheet", "The sheet."), ("range", "The cells to read.")],
        ),
        spec(
            "image_generate",
            "Generates an image from a text prompt.",
            &[("prompt", "What to draw."), ("size", "The size.")],
        ),
    ]
}

struct Search {
    deferred: Deferred,
    registry: ToolRegistry,
}

impl Search {
    fn new() -> Self {
        let deferred = Deferred::new(catalogue());
        let mut registry = ToolRegistry::new();
        registry.register_typed(ToolSearch::new(&deferred)).unwrap();
        Self { deferred, registry }
    }

    async fn call(&self, input: Value) -> ToolOutput {
        self.registry
            .call("tool_search", input, &ToolContext::new(".", CancellationToken::new()))
            .await
    }

    /// The names a search listed, in order, taken from its result.
    async fn names(&self, query: &str) -> Vec<String> {
        let output = self.call(json!({"query": query})).await;
        assert!(!output.is_error, "{}", output.text_content());
        output
            .text_content()
            .lines()
            .filter_map(|line| line.strip_prefix("  "))
            .filter_map(|line| line.split(" - ").next())
            .map(str::to_owned)
            .collect()
    }
}

#[tokio::test]
async fn a_tool_is_found_by_what_it_does() {
    let s = Search::new();
    assert_eq!(s.names("git changes").await[0], "git_diff");
    assert_eq!(s.names("calendar event").await[0], "calendar_create_event");
    assert_eq!(
        s.names("send message slack").await[0],
        "slack_send_message",
        "slack beats email on the word that tells them apart"
    );
    assert_eq!(s.names("spreadsheet cells").await[0], "read_spreadsheet");
    assert_eq!(s.names("draw a picture from text").await[0], "image_generate");
}

#[tokio::test]
async fn the_parameters_and_the_description_are_searched_too() {
    let s = Search::new();
    assert_eq!(
        s.names("attendees").await,
        ["calendar_create_event"],
        "a parameter name"
    );
    assert_eq!(s.names("recipients").await, ["send_email"], "a word of the description");
    assert_eq!(
        s.names("subject line").await[0],
        "send_email",
        "a parameter description"
    );
    assert_eq!(
        s.names("SLACK").await,
        ["slack_send_message"],
        "the case does not matter"
    );
}

#[tokio::test]
async fn a_word_with_a_plus_is_required() {
    let s = Search::new();
    let loose = s.names("message").await;
    assert!(
        loose.contains(&"slack_send_message".to_owned()) && loose.contains(&"send_email".to_owned()),
        "{loose:?}"
    );
    assert_eq!(s.names("+slack message").await, ["slack_send_message"]);
    assert_eq!(s.names("+email send").await, ["send_email"]);
    let none = s.call(json!({"query": "+slack +email"})).await;
    assert!(
        none.text_content().contains("No deferred tool matched"),
        "no tool has both: {}",
        none.text_content()
    );
}

#[tokio::test]
async fn select_loads_the_tools_named_in_the_order_given_and_says_what_is_missing() {
    let s = Search::new();
    let output = s
        .call(json!({"query": "select:send_email, Git_Diff,no_such_tool"}))
        .await;
    let text = output.text_content();
    assert!(!output.is_error && text.starts_with("2 tool(s) found"), "{text}");
    let at = |name: &str| {
        text.find(&format!("  {name} - "))
            .unwrap_or_else(|| panic!("{name} missing from {text}"))
    };
    assert!(at("send_email") < at("git_diff"), "in the order named: {text}");
    assert!(text.contains("Not found: no_such_tool."), "{text}");
    assert_eq!(s.deferred.loaded(), ["git_diff", "send_email"]);
    let only_missing = s.call(json!({"query": "select:ghost"})).await.text_content();
    assert!(
        only_missing.contains("No deferred tool matched") && only_missing.contains("Not found: ghost."),
        "{only_missing}"
    );
}

#[tokio::test]
async fn every_match_is_loaded_and_the_result_says_they_can_be_called() {
    let s = Search::new();
    assert!(s.deferred.is_hidden("slack_send_message") && s.deferred.is_hidden("send_email"));
    let text = s.call(json!({"query": "message"})).await.text_content();
    assert!(text.contains("they are loaded, so you can call them now"), "{text}");
    assert!(
        text.contains("slack_send_message - Posts a message to a Slack channel."),
        "a line each, with the first sentence: {text}"
    );
    for name in s.names("message").await {
        assert!(!s.deferred.is_hidden(&name), "{name} was returned, so it is loaded");
    }
    assert!(s.deferred.is_hidden("git_diff"), "what was not found stays hidden");
    assert!(
        !s.names("message").await.is_empty(),
        "a tool already loaded is found again"
    );
}

#[tokio::test]
async fn the_number_of_results_is_bounded() {
    let s = Search::new();
    let one = s
        .call(json!({"query": "message", "max_results": 1}))
        .await
        .text_content();
    assert!(one.starts_with("1 tool(s) found"), "{one}");
    assert_eq!(s.deferred.loaded().len(), 1, "only what was returned is loaded");
    let zero = s
        .call(json!({"query": "message", "max_results": 0}))
        .await
        .text_content();
    assert!(zero.starts_with("1 tool(s) found"), "at least one: {zero}");
    let many = Search::new();
    assert!(many.names("message").await.len() <= 8, "the default is eight");
}

#[tokio::test]
async fn a_search_that_finds_nothing_loads_nothing_and_says_so() {
    let s = Search::new();
    let text = s.call(json!({"query": "xyzzy"})).await.text_content();
    assert!(
        text.contains("No deferred tool matched `xyzzy` (searched 7 tools)"),
        "{text}"
    );
    assert!(s.deferred.loaded().is_empty());
    assert!(
        s.call(json!({"query": "the of and"}))
            .await
            .text_content()
            .contains("No deferred tool matched"),
        "only stop words"
    );
    assert!(s.call(json!({"query": "  "})).await.is_error);
    let empty = Deferred::default();
    let mut registry = ToolRegistry::new();
    registry.register_typed(ToolSearch::new(&empty)).unwrap();
    let text = registry
        .call(
            "tool_search",
            json!({"query": "anything"}),
            &ToolContext::new(".", CancellationToken::new()),
        )
        .await
        .text_content();
    assert!(text.starts_with("No deferred tools"), "{text}");
}

#[test]
fn the_deferral_tracks_what_is_hidden_what_is_loaded_and_what_to_keep_with_the_session() {
    let mut registry = ToolRegistry::new();
    for spec in catalogue() {
        registry.register(std::sync::Arc::new(Dummy(spec))).unwrap();
    }
    let deferred = Deferred::from_registry(&registry, ["git_diff", "send_email", "not_in_the_registry"]);
    assert_eq!(
        deferred.hidden_names(),
        ["git_diff", "send_email"],
        "a name the registry lacks is left out, the order is kept"
    );
    assert!(
        deferred.is_hidden("git_diff") && !deferred.is_hidden("git_log"),
        "git_log is not deferred at all"
    );
    assert_eq!(
        deferred.load(["send_email", "send_email", "git_log"]),
        1,
        "new ones only; a tool that is not deferred is ignored"
    );
    assert_eq!(deferred.hidden_names(), ["git_diff"]);
    assert_eq!(deferred.loaded(), ["send_email"]);

    let resumed = Deferred::from_registry(&registry, ["git_diff", "send_email"]);
    resumed.restore(deferred.loaded());
    assert!(!resumed.is_hidden("send_email") && resumed.is_hidden("git_diff"));
    let shared = deferred.clone();
    shared.load(["git_diff"]);
    assert!(!deferred.is_hidden("git_diff"), "a clone is the same state");
}

#[test]
fn the_tool_is_read_only_and_explains_its_forms() {
    let s = Search::new();
    assert!(s.registry.is_read_only("tool_search"));
    let spec = s.registry.specs().iter().find(|s| s.name == "tool_search").unwrap();
    assert!(spec.description.contains("select:name1,name2") && spec.description.contains("+slack send"));
    let schema = spec.input_schema.to_string();
    assert!(schema.contains("query") && schema.contains("max_results"), "{schema}");
}

/// A tool that only has a spec.
struct Dummy(ToolSpec);

impl seshat_agent_tools::Tool for Dummy {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call<'a>(&'a self, _input: Value, _ctx: &'a ToolContext) -> seshat_agent_tools::ToolFuture<'a> {
        Box::pin(std::future::ready(ToolOutput::text("ok")))
    }
}

/// A catalogue with a family of twelve `browser_*` tools, whose snapshot ranks low for `browser`, and two others.
fn with_a_family() -> Search {
    let mut tools: Vec<ToolSpec> = (1..=11)
        .map(|n| {
            spec(
                &format!("browser_action{n}"),
                "Acts on a browser page of the browser: browser, browser, browser.",
                &[],
            )
        })
        .collect();
    tools.push(spec(
        "browser_snapshot",
        "Reads the visible text of a page and numbers its elements, so that the other tools can name them; a long \
         description that makes this tool rank last among the family for the word of its name.",
        &[("page_id", "Which page.")],
    ));
    tools.push(spec(
        "git_diff",
        "Shows the changes, as a browser of commits would.",
        &[],
    ));
    tools.push(spec("send_email", "Sends an email.", &[]));
    let deferred = Deferred::new(tools);
    let mut registry = ToolRegistry::new();
    registry.register_typed(ToolSearch::new(&deferred)).unwrap();
    Search { deferred, registry }
}

#[tokio::test]
async fn a_family_named_in_the_query_is_found_whole_before_the_other_matches() {
    let s = with_a_family();
    let names = s.names("browser").await;
    assert_eq!(
        names.len(),
        12,
        "the whole family, past the default of eight: {names:?}"
    );
    assert!(names.contains(&"browser_snapshot".to_owned()), "{names:?}");
    assert!(
        names.iter().all(|name| name.starts_with("browser_")),
        "the family before the other match (git_diff): {names:?}"
    );
    assert_eq!(s.deferred.loaded().len(), 12, "every tool listed is loaded");

    let asked = s
        .call(json!({"query": "browser", "max_results": 3}))
        .await
        .text_content();
    assert!(
        asked.starts_with("3 tool(s) found"),
        "a max_results given is kept: {asked}"
    );

    // A word that starts one tool name only is no family: the default of eight holds.
    let one = with_a_family();
    assert_eq!(one.names("send email").await, ["send_email"]);
}
