//! What a frame holds, drawn into a test buffer: no terminal, no clock, the same bytes every run.

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use seshat_core_types::ToolUseId;
use seshat_host::TurnEvent;
use seshat_tui::state::{EngineEvent, Run, Screen, Setup};
use seshat_tui::view;

/// A conversation of one turn: a message, an answer in Markdown, a tool call with its result.
fn conversation() -> Screen {
    let mut screen = Screen::new("/work/seshat", "zai glm-4.6");
    screen.type_text("list the files");
    screen.submit();
    screen.apply(EngineEvent::Turn(TurnEvent::Text {
        text: "Here they are:\n\n- Cargo.toml\n- `src/`\n".to_owned(),
    }));
    screen.apply(EngineEvent::Turn(TurnEvent::ToolCall {
        id: ToolUseId::new("call_1"),
        name: "list_dir".to_owned(),
        input: serde_json::json!({"path": "."}),
    }));
    screen.apply(EngineEvent::Turn(TurnEvent::ToolResult {
        id: ToolUseId::new("call_1"),
        text: "Cargo.toml\nsrc".to_owned(),
        is_error: false,
    }));
    // The turn is over: the status line says so.
    screen.apply(EngineEvent::Closed);
    screen
}

/// Where the settings panel's box starts and ends, as line numbers: `(top, bottom)`, either missing when nothing draws
/// a box.
fn box_rows(frame: &str) -> (Option<usize>, Option<usize>) {
    (
        frame.lines().position(|line| line.contains('╭')),
        frame.lines().position(|line| line.contains('╰')),
    )
}

/// The frame as text, each line trimmed at its end.
fn text(screen: &Screen, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| view::draw(frame, screen)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_conversation_is_drawn_at_eighty_by_twenty_four() {
    let frame = text(&conversation(), 80, 24);
    assert!(frame.contains("▌ list the files"), "{frame}");
    // The rule the person's message sits above, as the Go client draws it.
    assert!(frame.contains(&"─".repeat(80)), "{frame}");
    assert!(frame.contains("   → list_dir"), "{frame}");
    assert!(frame.contains("Here they are:"), "{frame}");
    assert!(frame.contains("Cargo.toml"), "{frame}");
    assert!(frame.contains("→ list_dir"), "{frame}");
    assert!(frame.contains("← Cargo.toml"), "{frame}");
    assert!(frame.contains("SESHAT  zai glm-4.6"), "{frame}");
    assert!(frame.contains("ready"), "{frame}");
    assert_eq!(frame.lines().count(), 24);
}

#[test]
fn the_landing_page_shows_the_mark_the_wordmark_and_the_folder() {
    let screen = Screen::new("/work/seshat", "zai glm-4.6");
    let frame = text(&screen, 100, 30);
    assert!(frame.contains("SESHAT"), "{frame}");
    assert!(frame.contains("One runtime. Any LLM. Any language."), "{frame}");
    assert!(frame.contains("/work/seshat"), "{frame}");
    assert!(frame.contains("alt+enter newline"), "{frame}");
    assert!(
        frame.chars().any(|cell| ('\u{2800}'..='\u{28ff}').contains(&cell)),
        "the mark is not drawn with braille dots:\n{frame}"
    );
    assert!(frame.contains("confined"), "{frame}");
}

#[test]
fn a_narrow_terminal_keeps_the_landing_page_and_drops_the_mark() {
    let screen = Screen::new("/work/seshat", "scripted");
    let frame = text(&screen, 60, 14);
    assert!(frame.contains("SESHAT"), "{frame}");
    assert!(frame.contains("One runtime."), "{frame}");
    assert!(
        !frame.chars().any(|cell| ('\u{2800}'..='\u{28ff}').contains(&cell)),
        "{frame}"
    );
    assert_eq!(frame.lines().count(), 14);
}

#[test]
fn a_wider_terminal_shows_the_same_conversation() {
    let frame = text(&conversation(), 120, 40);
    assert!(frame.contains("list the files"), "{frame}");
    assert!(frame.contains("→ list_dir"), "{frame}");
    assert_eq!(frame.lines().count(), 40);
}

#[test]
fn no_line_is_wider_than_the_terminal() {
    let frame = text(&conversation(), 60, 20);
    for line in frame.lines() {
        assert!(line.chars().count() <= 60, "a line is wider than the terminal: {line}");
    }
}

#[test]
fn the_composer_grows_with_a_multiline_input() {
    let mut screen = Screen::new("/work", "scripted");
    screen.type_text("first line");
    screen.newline();
    screen.type_text("second line");
    let frame = text(&screen, 80, 24);
    assert!(frame.contains("first line"), "{frame}");
    assert!(frame.contains("second line"), "{frame}");
    assert!(!frame.contains("Ask Seshat..."), "{frame}");
}

#[test]
fn a_terminal_too_small_says_so_instead_of_breaking() {
    let mut screen = Screen::new("/work", "scripted");
    screen.tell("something happened");
    let frame = text(&screen, 30, 3);
    assert!(frame.contains("too small"), "{frame}");
}

#[test]
fn the_status_line_says_where_the_turn_is() {
    let mut screen = conversation();
    let frame = text(&screen, 80, 24);
    assert!(frame.contains("zai glm-4.6"), "{frame}");

    screen.apply(EngineEvent::Turn(TurnEvent::ContextUsed {
        used: 4_000,
        estimated: true,
        window: 200_000,
        compact_at: 160_000,
    }));
    let frame = text(&screen, 80, 24);
    assert!(frame.contains("context ~4.0k/200.0k"), "{frame}");
}

#[test]
fn the_settings_panel_is_the_hub_of_its_sections() {
    let mut screen = conversation();
    screen.open_panel();
    let frame = text(&screen, 100, 30);
    assert!(frame.contains("Settings"), "{frame}");
    assert!(frame.contains("> Search settings..."), "{frame}");
    assert!(frame.contains("choose a section"), "{frame}");
    assert!(frame.contains("commands"), "{frame}");
    assert!(frame.contains("providers"), "{frame}");
    assert!(frame.contains("web config"), "{frame}");
    assert!(frame.contains("browser"), "{frame}");
    assert!(frame.contains("mcp servers"), "{frame}");
    assert!(frame.contains("skills"), "{frame}");
    assert!(frame.contains("environment"), "{frame}");
    // What this run is and what limits it live in the sidebar, beside the conversation, not in the hub.
    assert!(!frame.contains("limits"), "{frame}");
    assert!(!frame.contains("24 per turn"), "{frame}");
    // The keys the hub answers to, in its box and in the line under the composer, where the run's keys would be.
    assert!(frame.contains("↓ next · enter open · esc close"), "{frame}");
    assert!(frame.contains("esc close"), "{frame}");
    assert!(!frame.contains("ctrl+c quit"), "{frame}");
    // The composer stays visible under the panel.
    assert!(frame.contains("Ask Seshat..."), "{frame}");
    assert_eq!(frame.lines().count(), 30);
}

/// A screen with the run the command line resolved.
fn with_run() -> Screen {
    let mut screen = conversation();
    screen.set_run(Run {
        provider: "zai".to_owned(),
        model: "glm-4.6".to_owned(),
        approvals: "ask before a write".to_owned(),
        session: "session-7".to_owned(),
        max_turns: 24,
        budget: 200_000,
    });
    screen
}

#[test]
fn the_sidebar_says_what_this_run_is_and_what_limits_one_turn() {
    let frame = text(&with_run(), 120, 30);
    assert!(frame.contains(" this run"), "{frame}");
    assert!(frame.contains(" limits"), "{frame}");
    assert!(frame.contains(" provider  zai"), "{frame}");
    assert!(frame.contains(" model     glm-4.6"), "{frame}");
    assert!(frame.contains(" folder    /work/seshat"), "{frame}");
    assert!(frame.contains(" sandbox   confined"), "{frame}");
    assert!(frame.contains(" approvals ask before a write"), "{frame}");
    assert!(frame.contains(" session   session-7"), "{frame}");
    assert!(frame.contains("calls") && frame.contains("24 per turn"), "{frame}");
    assert!(frame.contains("200.0k tokens"), "{frame}");
    // The conversation keeps its room to the left.
    assert!(frame.contains("▌ list the files"), "{frame}");
}

#[test]
fn a_narrow_terminal_keeps_the_sidebar_out_and_the_run_off_the_screen() {
    let frame = text(&with_run(), 80, 24);
    assert!(!frame.contains("this run"), "{frame}");
    assert!(!frame.contains("ask before a write"), "{frame}");
    // The sandbox is not repeated in the header: `ready` is the whole of what it says on the right.
    assert!(!frame.contains("confined"), "{frame}");
    assert!(frame.contains("ready"), "{frame}");
    assert!(frame.contains("ctrl+p settings"), "{frame}");
}

#[test]
fn a_section_says_where_the_turns_go() {
    let mut screen = with_run();
    screen.set_setup(Setup {
        providers: vec![
            ("provider".to_owned(), "zai · an OpenAI-compatible endpoint".to_owned()),
            ("model".to_owned(), "glm-4.6".to_owned()),
            ("endpoint".to_owned(), "https://api.example/v1".to_owned()),
            ("key".to_owned(), "from ZAI_KEY".to_owned()),
            ("window".to_owned(), "200.0k tokens, 128.0k out".to_owned()),
            ("price".to_owned(), "$0.60 in, $2.20 out per 1M".to_owned()),
            ("catalogue".to_owned(), "embedded, 69 providers".to_owned()),
            (
                String::new(),
                "the command line chose this provider and this model;".to_owned(),
            ),
        ],
        ..Setup::default()
    });
    screen.open_panel();
    screen.panel_type("provider");
    screen.panel_enter();
    let frame = text(&screen, 100, 30);
    assert!(frame.contains("Settings  ›  providers"), "{frame}");
    assert!(
        frame.contains("    provider    zai · an OpenAI-compatible endpoint"),
        "{frame}"
    );
    assert!(frame.contains("    model       glm-4.6"), "{frame}");
    assert!(frame.contains("    endpoint    https://api.example/v1"), "{frame}");
    assert!(frame.contains("    key         from ZAI_KEY"), "{frame}");
    assert!(frame.contains("    window      200.0k tokens, 128.0k out"), "{frame}");
    assert!(frame.contains("    price       $0.60 in, $2.20 out per 1M"), "{frame}");
    assert!(frame.contains("    catalogue   embedded, 69 providers"), "{frame}");
    assert!(frame.contains("the command line chose this provider"), "{frame}");
    // The section says the one key it answers to: `Esc` goes back to the hub, not out; the sidebar has the stage to it.
    assert!(frame.contains("esc back"), "{frame}");
    assert!(!frame.contains("this run"), "{frame}");
}

#[test]
fn a_section_lists_the_servers_and_the_skills_the_host_set_up() {
    let mut screen = conversation();
    screen.set_setup(Setup {
        mcp: vec![
            ("github".to_owned(), "4 tools · npx".to_owned()),
            ("docs".to_owned(), "failed: no such command".to_owned()),
        ],
        skills: vec![("pdf".to_owned(), "on · local · read a PDF".to_owned())],
        ..Setup::default()
    });
    screen.open_panel();
    screen.panel_type("mcp");
    screen.panel_enter();
    let frame = text(&screen, 100, 30);
    assert!(frame.contains("Settings  ›  mcp servers"), "{frame}");
    assert!(frame.contains("    github      4 tools · npx"), "{frame}");
    assert!(frame.contains("    docs        failed: no such command"), "{frame}");

    let mut skills = conversation();
    skills.set_setup(Setup {
        skills: vec![("pdf".to_owned(), "on · local · read a PDF".to_owned())],
        ..Setup::default()
    });
    skills.open_panel();
    skills.panel_type("skills");
    skills.panel_enter();
    let frame = text(&skills, 100, 30);
    assert!(frame.contains("Settings  ›  skills"), "{frame}");
    assert!(frame.contains("    pdf         on · local · read a PDF"), "{frame}");
}

#[test]
fn a_section_says_what_web_the_browser_and_the_sandbox_are_set_to() {
    let mut screen = conversation();
    screen.set_setup(Setup {
        web: vec![
            ("search".to_owned(), "on".to_owned()),
            ("tavily".to_owned(), "used · from the environment".to_owned()),
        ],
        browser: vec![
            ("browser".to_owned(), "internal".to_owned()),
            ("network".to_owned(), "default".to_owned()),
        ],
        environment: vec![
            ("sandbox".to_owned(), "on".to_owned()),
            ("running".to_owned(), "confined".to_owned()),
        ],
        ..Setup::default()
    });
    for (query, title) in [
        ("web", "Settings  ›  web config"),
        ("browser", "Settings  ›  browser"),
        ("environment", "Settings  ›  environment"),
    ] {
        screen.open_panel();
        screen.panel_type(query);
        screen.panel_enter();
        let frame = text(&screen, 100, 30);
        assert!(frame.contains(title), "{frame}");
        assert!(!frame.contains("none set up for this run"), "{frame}");
        screen.close_panel();
    }
    screen.open_panel();
    screen.panel_type("environment");
    screen.panel_enter();
    let frame = text(&screen, 100, 30);
    assert!(frame.contains("    sandbox     on"), "{frame}");
    assert!(frame.contains("    running     confined"), "{frame}");
}

#[test]
fn a_section_with_nothing_set_up_says_so_instead_of_drawing_an_empty_page() {
    let mut screen = conversation();
    screen.open_panel();
    screen.panel_type("skills");
    screen.panel_enter();
    let frame = text(&screen, 100, 30);
    assert!(frame.contains("Settings  ›  skills"), "{frame}");
    assert!(frame.contains("none set up for this run"), "{frame}");
}

#[test]
fn the_settings_box_keeps_one_size_whatever_it_shows() {
    let mut screen = conversation();
    screen.open_panel();
    let hub = text(&screen, 100, 30);
    assert!(box_rows(&hub).0.is_some(), "{hub}");
    screen.panel_next();
    let moved = text(&screen, 100, 30);
    screen.panel_enter();
    let page = text(&screen, 100, 30);
    assert_eq!(box_rows(&hub), box_rows(&moved), "{hub}\n{moved}");
    assert_eq!(box_rows(&hub), box_rows(&page), "{hub}\n{page}");
}

#[test]
fn the_hub_search_keeps_the_sections_it_matches() {
    let mut screen = conversation();
    screen.open_panel();
    screen.panel_type("brow");
    let frame = text(&screen, 100, 30);
    assert!(frame.contains("> brow"), "{frame}");
    assert!(frame.contains("browser"), "{frame}");
    assert!(!frame.contains("environment"), "{frame}");
    assert!(!frame.contains("commands"), "{frame}");
    screen.panel_type(" nothing");
    let frame = text(&screen, 100, 30);
    assert!(frame.contains("nothing matches"), "{frame}");
}

#[test]
fn markdown_keeps_its_structure_in_a_line() {
    let mut screen = Screen::new("/work", "scripted");
    screen.apply(EngineEvent::Turn(TurnEvent::Text {
        text:
            "## A title\n\nSome **bold** and `code`, and a [link](https://example.com).\n\n```rust\nlet x = 1;\n```\n"
                .to_owned(),
    }));
    let frame = text(&screen, 80, 20);
    assert!(frame.contains("A title"), "{frame}");
    assert!(frame.contains("Some bold and code"), "{frame}");
    assert!(frame.contains("(https://example.com)"), "{frame}");
    assert!(frame.contains("let x = 1;"), "{frame}");
}
