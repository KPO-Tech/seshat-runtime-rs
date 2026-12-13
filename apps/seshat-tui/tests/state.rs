//! What the screen shows, from the engine's events alone: no terminal is opened here.

use seshat_agent_loop::Stop;
use seshat_core_types::{ToolUseId, Usage};
use seshat_host::TurnEvent;
use seshat_tui::state::{Block, EngineEvent, Panel, Screen, Section, Status};

fn screen() -> Screen {
    Screen::new("/work/seshat", "ollama lfm3")
}

fn call(id: &str, name: &str) -> TurnEvent {
    TurnEvent::ToolCall {
        id: ToolUseId::new(id),
        name: name.to_owned(),
        input: serde_json::json!({"path": "src/main.rs"}),
    }
}

#[test]
fn the_answer_is_appended_as_it_streams() {
    let mut screen = screen();
    screen.apply(EngineEvent::Turn(TurnEvent::Text { text: "Bon".to_owned() }));
    screen.apply(EngineEvent::Turn(TurnEvent::Text {
        text: "jour".to_owned(),
    }));
    assert_eq!(screen.blocks(), &[Block::Answer("Bonjour".to_owned())]);
}

#[test]
fn the_reasoning_stays_one_block() {
    let mut screen = screen();
    screen.apply(EngineEvent::Turn(TurnEvent::Thinking {
        text: "first ".to_owned(),
    }));
    screen.apply(EngineEvent::Turn(TurnEvent::Thinking {
        text: "then".to_owned(),
    }));
    assert_eq!(screen.blocks(), &[Block::Thinking("first then".to_owned())]);
}

#[test]
fn a_result_finds_its_call_by_id() {
    let mut screen = screen();
    screen.apply(EngineEvent::Turn(call("call_1", "read_file")));
    screen.apply(EngineEvent::Turn(call("call_2", "grep")));
    screen.apply(EngineEvent::Turn(TurnEvent::ToolResult {
        id: ToolUseId::new("call_2"),
        text: "2 matches".to_owned(),
        is_error: false,
    }));
    let Block::Call {
        name,
        result: Some(result),
        ..
    } = &screen.blocks()[1]
    else {
        panic!("the second call did not take its result");
    };
    assert_eq!(name, "grep");
    assert_eq!(result.text, "2 matches");
    assert!(!result.is_error);
    let Block::Call { result: None, .. } = &screen.blocks()[0] else {
        panic!("the first call took the wrong result");
    };
}

#[test]
fn a_second_message_while_a_turn_runs_is_refused() {
    let mut screen = screen();
    screen.type_text("hello");
    assert_eq!(screen.submit(), Some("hello".to_owned()));
    assert_eq!(screen.status(), Status::Running);
    screen.type_text("again");
    assert_eq!(screen.submit(), None);
    assert!(
        screen.note().is_some_and(|note| note.contains("already running")),
        "the refusal is not on the screen"
    );
    assert_eq!(screen.input(), "again", "the draft must be kept");
}

#[test]
fn a_turn_is_stopping_then_idle() {
    let mut screen = screen();
    screen.type_text("hello");
    screen.submit();
    screen.cancelling();
    assert_eq!(screen.status(), Status::Cancelling);
    screen.apply(EngineEvent::Closed);
    assert_eq!(screen.status(), Status::Idle);
}

#[test]
fn the_end_of_a_turn_says_what_it_used() {
    let mut screen = screen();
    screen.type_text("hello");
    screen.submit();
    screen.apply(EngineEvent::Turn(TurnEvent::Finished {
        stop: Stop::Finished,
        turns: 2,
        usage: Usage {
            input_tokens: 1_200,
            output_tokens: 340,
            ..Usage::default()
        },
        cost: None,
        error: None,
    }));
    let Block::Turn(line) = &screen.blocks()[1] else {
        panic!("the turn did not leave its line");
    };
    assert!(line.contains("finished"), "{line}");
    assert!(line.contains("2 model calls"), "{line}");
    assert!(line.contains("1.2k in"), "{line}");
    assert!(line.contains("340 out"), "{line}");
    assert_eq!(screen.status(), Status::Idle);
}

#[test]
fn a_failed_turn_says_why_and_frees_the_composer() {
    let mut screen = screen();
    screen.type_text("hello");
    screen.submit();
    screen.apply(EngineEvent::Failed("no key".to_owned()));
    assert_eq!(screen.status(), Status::Idle);
    assert_eq!(screen.note(), Some("no key"));
}

#[test]
fn the_panel_walks_its_sections_and_goes_back() {
    let mut screen = screen();
    screen.open_panel();
    assert!(screen.panel_open());
    screen.panel_next();
    assert_eq!(screen.panel().map(Panel::selected), Some(1));
    screen.panel_enter();
    assert_eq!(screen.panel().and_then(Panel::section), Some(Section::Providers));
    // `Esc` in a section goes back to the hub, and again out of the panel.
    screen.panel_back();
    assert!(screen.panel_open());
    assert_eq!(screen.panel().and_then(Panel::section), None);
    screen.panel_back();
    assert!(!screen.panel_open());
}

#[test]
fn a_search_keeps_the_sections_it_matches_and_opens_one() {
    let mut screen = screen();
    screen.open_panel();
    screen.panel_type("key");
    let kept = screen.panel().map(Panel::kept).unwrap_or_default();
    assert_eq!(kept.len(), 1, "`key` is only in the commands section");
    screen.panel_enter();
    assert_eq!(screen.panel().and_then(Panel::section), Some(Section::Commands));
}

#[test]
fn a_section_takes_no_search_and_a_closed_panel_takes_nothing() {
    let mut screen = screen();
    screen.open_panel();
    screen.panel_enter();
    screen.panel_type("x");
    screen.panel_backspace();
    assert_eq!(screen.panel().map(Panel::query), Some(""));
    screen.close_panel();
    screen.panel_type("x");
    assert!(!screen.panel_open());
}

#[test]
fn the_panel_wraps_its_sections_and_opens_the_one_under_the_cursor() {
    let mut screen = screen();
    screen.open_panel();
    screen.panel_previous();
    assert_eq!(screen.panel().map(Panel::selected), Some(6));
    screen.panel_enter();
    assert_eq!(screen.panel().and_then(Panel::section), Some(Section::Environment));
}

#[test]
fn the_context_line_follows_the_host() {
    let mut screen = screen();
    screen.apply(EngineEvent::Turn(TurnEvent::ContextUsed {
        used: 12_300,
        estimated: false,
        window: 100_000,
        compact_at: 80_000,
    }));
    assert_eq!(screen.context_label().as_deref(), Some("context 12.3k/100.0k, 12%"));
}

#[test]
fn a_refused_call_is_a_note() {
    let mut screen = screen();
    screen.apply(EngineEvent::Turn(TurnEvent::Denied {
        id: ToolUseId::new("call_1"),
        name: "write_file".to_owned(),
        reason: "the rules deny it".to_owned(),
    }));
    assert_eq!(screen.note(), Some("write_file refused: the rules deny it"));
    assert!(screen.blocks().is_empty(), "a refusal is not a call");
}
