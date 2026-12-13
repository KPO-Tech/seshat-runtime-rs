//! The events of a turn as frames: what the frontend's reducers will be given, checked with no network.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use seshat_agent_loop::Stop;
use seshat_agent_loop::session::SessionId;
use seshat_core_human::{AskedPlace, Authorization, Question, QuestionOption};
use seshat_core_types::{ContentBlock, Message, Role, ToolUseId, Usage};
use seshat_host::TurnEvent;
use seshat_serve::messages::messages_json;
use seshat_serve::wire::{Frame, Mapper, prompt_id};

fn map(mapper: &mut Mapper, events: &[TurnEvent]) -> Vec<Frame> {
    events.iter().flat_map(|e| mapper.map(e)).collect()
}

fn started() -> TurnEvent {
    TurnEvent::Started {
        session: SessionId::new("session-7"),
        turn_id: "turn-1".into(),
    }
}

fn finished(stop: Stop) -> TurnEvent {
    TurnEvent::Finished {
        stop,
        turns: 2,
        usage: Usage {
            input_tokens: 10,
            output_tokens: 5,
            cache_read_tokens: 3,
            cache_write_tokens: 0,
        },
        cost: None,
        error: None,
    }
}

fn kinds(frames: &[Frame]) -> Vec<String> {
    frames
        .iter()
        .map(|f| match f {
            Frame::Chunk(v) => v["type"].as_str().unwrap().to_owned(),
            Frame::Runtime(v) => format!("runtime:{}", v["type"].as_str().unwrap()),
            Frame::Titled(_) => "titled".into(),
            Frame::Done(_) => "done".into(),
            Frame::Error(_) => "error".into(),
            _ => "?".into(),
        })
        .collect()
}

#[test]
fn text_is_one_block_opened_streamed_and_closed_and_a_turn_ends_with_completed_then_done() {
    let mut mapper = Mapper::new("");
    let frames = map(
        &mut mapper,
        &[
            started(),
            TurnEvent::Titled {
                title: "A title".into(),
            },
            TurnEvent::Text { text: "Hel".into() },
            TurnEvent::Text { text: "lo".into() },
            finished(Stop::Finished),
        ],
    );
    assert_eq!(
        kinds(&frames),
        [
            "runtime:turn.started",
            "titled",
            "content_block_start",
            "content_block_delta",
            "content_block_delta",
            "content_block_stop",
            "message_stop",
            "runtime:turn.completed"
        ]
    );
    assert_eq!(frames[0].data()["session_id"], "session-7");
    assert_eq!(frames[0].data()["execution_mode"], "execute");
    assert_eq!(
        frames[1].data(),
        &json!({"session_id": "session-7", "title": "A title", "provisional": true})
    );
    assert_eq!(frames[2].data()["content_block"], json!({"type": "text", "text": ""}));
    assert_eq!(
        frames[3].data(),
        &json!({"type": "content_block_delta", "delta": "Hel", "delta_type": "text_delta"})
    );
    assert_eq!(frames[6].data()["stop_reason"], "end_turn");
    let completed = frames[7].data();
    assert_eq!(completed["turn_number"], 2);
    assert_eq!(
        completed["usage"],
        json!({"input_tokens": 10, "output_tokens": 5, "cache_read_input_tokens": 3})
    );

    let messages = messages_json(&[Message::user("hi"), Message::assistant("Hello")]);
    let done = mapper.done(&messages).unwrap();
    assert_eq!(done.event(), Some("done"));
    assert_eq!(done.data()["messages"], Value::Array(messages));
    assert_eq!(
        (done.data()["stop_reason"].as_str(), done.data()["turn_number"].as_u64()),
        (Some("end_turn"), Some(2))
    );
    assert!(
        Mapper::new("x").done(&[]).is_none(),
        "nothing is done before the turn finished"
    );
}

#[test]
fn thinking_and_text_are_blocks_of_their_own() {
    let mut mapper = Mapper::new("s");
    let frames = map(
        &mut mapper,
        &[
            TurnEvent::Thinking { text: "hm".into() },
            TurnEvent::Text { text: "ok".into() },
            TurnEvent::Thinking { text: "again".into() },
        ],
    );
    assert_eq!(
        kinds(&frames),
        [
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "content_block_start",
            "content_block_delta"
        ]
    );
    assert_eq!(frames[0].data()["content_block"]["type"], "thinking");
    assert_eq!(frames[1].data()["delta_type"], "thinking_delta");
    assert_eq!(frames[3].data()["content_block"]["type"], "text");
}

#[test]
fn a_tool_call_and_its_result_are_progress_events_that_remember_the_input() {
    let mut mapper = Mapper::new("s");
    let id = ToolUseId::from("c1");
    let frames = map(
        &mut mapper,
        &[
            TurnEvent::Text {
                text: "Let me look.".into(),
            },
            TurnEvent::ToolCall {
                id: id.clone(),
                name: "read_file".into(),
                input: json!({"path": "a.txt"}),
            },
            TurnEvent::ToolResult {
                id: id.clone(),
                text: "line one\nline two".into(),
                is_error: false,
            },
        ],
    );
    assert_eq!(
        kinds(&frames),
        [
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "runtime:tool.progress",
            "runtime:tool.progress"
        ],
        "a call closes the text before it"
    );
    let running = &frames[3].data()["tool_progress"];
    assert_eq!(running["stage"], "running");
    assert_eq!(
        (running["tool_name"].as_str(), running["tool_use_id"].as_str()),
        (Some("read_file"), Some("c1"))
    );
    assert_eq!(running["metadata"]["tool_input"], json!({"path": "a.txt"}));
    let done = &frames[4].data()["tool_progress"];
    assert_eq!(done["stage"], "completed");
    assert_eq!(done["tool_name"], "read_file", "the result knows its tool");
    assert_eq!(done["message"], "line one");
    assert_eq!(done["metadata"]["content"], "line one\nline two");
    assert_eq!(done["metadata"]["tool_input"], json!({"path": "a.txt"}));

    let failed = map(
        &mut mapper,
        &[
            TurnEvent::ToolCall {
                id: ToolUseId::from("c2"),
                name: "bash".into(),
                input: json!({}),
            },
            TurnEvent::ToolResult {
                id: ToolUseId::from("c2"),
                text: "boom".into(),
                is_error: true,
            },
            TurnEvent::Denied {
                id: ToolUseId::from("c3"),
                name: "write_file".into(),
                reason: "read only".into(),
            },
        ],
    );
    assert_eq!(failed[1].data()["tool_progress"]["stage"], "failed");
    assert_eq!(failed[2].data()["tool_progress"]["stage"], "failed");
    assert_eq!(failed[2].data()["tool_progress"]["message"], "read only");
}

#[test]
fn an_approval_carries_the_tool_use_id_the_frontend_answers_under() {
    let mut mapper = Mapper::new("s");
    let frames = map(
        &mut mapper,
        &[TurnEvent::ApprovalRequested {
            request_id: "ask-1".into(),
            tool_use_id: ToolUseId::from("c9"),
            tool: "write_file".into(),
            input: json!({"path": "x"}),
            reason: "writes a file".into(),
            each: true,
        }],
    );
    let request = &frames[0].data()["permission_request"];
    assert_eq!(frames[0].data()["type"], "tool.permission_required");
    assert_eq!(
        request["tool_use_id"], "c9",
        "not the host's request id: the frontend posts /permissions/<tool_use_id>"
    );
    assert_eq!(
        (request["tool_name"].as_str(), request["description"].as_str()),
        (Some("write_file"), Some("writes a file"))
    );
    assert_eq!(request["tool_input"], json!({"path": "x"}));
    assert_eq!(request["each_time"], true, "the page does not offer \"always\"");
}

#[test]
fn each_question_is_a_prompt_with_its_own_id() {
    let mut mapper = Mapper::new("s");
    let questions = vec![
        Question::new(
            "City",
            "Which city?",
            vec![
                QuestionOption::new("Lyon", "France"),
                QuestionOption::new("Turin", "Italy"),
            ],
        ),
        Question::new(
            "Days",
            "How many days?",
            vec![
                QuestionOption::new("2", "a weekend"),
                QuestionOption::new("5", "a week"),
            ],
        )
        .multi_select(),
    ];
    let frames = map(
        &mut mapper,
        &[TurnEvent::QuestionAsked {
            request_id: "ask-4".into(),
            questions,
        }],
    );
    assert_eq!(kinds(&frames), ["runtime:prompt.request", "runtime:prompt.request"]);
    let first = &frames[0].data()["prompt_request"];
    assert_eq!(
        (first["type"].as_str(), first["message"].as_str()),
        (Some("choice"), Some("Which city?"))
    );
    assert_eq!(
        first["options"][0],
        json!({"label": "Lyon", "value": "Lyon", "description": "France"})
    );
    assert_eq!(first["metadata"]["prompt_id"], prompt_id("ask-4", 0));
    assert_eq!(first["metadata"]["tool_name"], "ask_user_question");
    let second = &frames[1].data()["prompt_request"];
    assert_eq!(second["metadata"]["prompt_id"], "ask-4.1");
    assert_eq!(second["metadata"]["multi_select"], true);
    assert_eq!(second["metadata"]["question_count"], 2);
    assert!(first["metadata"].get("authorization").is_none());
}

#[test]
fn a_permission_the_host_asks_for_is_named_apart_with_what_it_is_about() {
    let asked = |authorization| {
        Question::new("Access", "May it?", vec![QuestionOption::new("Deny", "no")]).authorizing(authorization)
    };
    let questions = vec![
        asked(Authorization::Places {
            places: vec![AskedPlace::new("D:\\Data", true), AskedPlace::new("/srv/notes", false)],
            reason: None,
            runs_later: true,
            shared: false,
        }),
        asked(Authorization::OutsideSandbox {
            script: "npm i -g x".to_owned(),
            shell: "bash".to_owned(),
            reason: "a tool folder".to_owned(),
        }),
        asked(Authorization::BrowserCode {
            code: "1".to_owned(),
            reason: "a loop".to_owned(),
        }),
        asked(Authorization::CardDone {
            title: "The study".to_owned(),
            reason: "written and read".to_owned(),
        }),
        asked(Authorization::MilestoneReached {
            title: "A first version".to_owned(),
            reason: "every card is done".to_owned(),
        }),
    ];
    let mut mapper = Mapper::new("s");
    let frames = map(
        &mut mapper,
        &[TurnEvent::QuestionAsked {
            request_id: "ask-5".into(),
            questions,
        }],
    );
    let metadata: Vec<&Value> = frames
        .iter()
        .map(|frame| &frame.data()["prompt_request"]["metadata"])
        .collect();
    for (n, metadata) in metadata.iter().enumerate() {
        assert_eq!(metadata["tool_name"], "authorization");
        assert_eq!(metadata["prompt_id"], prompt_id("ask-5", n));
    }
    assert_eq!(
        metadata[0]["authorization"],
        json!({
            "kind": "places",
            "places": [{"path": "D:\\Data", "write": true}, {"path": "/srv/notes", "write": false}],
            "reason": null,
            "runs_later": true,
            "shared": false,
        })
    );
    assert_eq!(
        metadata[1]["authorization"],
        json!({"kind": "outside_sandbox", "code": "npm i -g x", "language": "bash", "reason": "a tool folder"})
    );
    assert_eq!(
        metadata[2]["authorization"],
        json!({"kind": "browser_code", "code": "1", "language": "javascript", "reason": "a loop"})
    );
    assert_eq!(
        metadata[3]["authorization"],
        json!({"kind": "card_done", "title": "The study", "reason": "written and read"})
    );
    assert_eq!(
        metadata[4]["authorization"],
        json!({"kind": "milestone_reached", "title": "A first version", "reason": "every card is done"})
    );
    // The words and choices stay, for a page that draws questions only.
    let first = &frames[0].data()["prompt_request"];
    assert_eq!(first["message"], "May it?");
    assert_eq!(first["options"][0]["label"], "Deny");
}

#[test]
fn compaction_a_failure_and_a_stop_other_than_the_end_are_told() {
    let mut mapper = Mapper::new("s");
    let frames = map(
        &mut mapper,
        &[TurnEvent::Compacted {
            trimmed: 1,
            summarized: 4,
            tokens_before: 9000,
            tokens_after: 3000,
        }],
    );
    assert_eq!(
        frames[0].data()["compaction_event"],
        json!({"pre_compact_tokens": 9000, "post_compact_tokens": 3000})
    );

    let mut limited = Mapper::new("s");
    let frames = map(&mut limited, &[finished(Stop::MaxTurns)]);
    assert_eq!(frames[0].data()["stop_reason"], "max_turns");

    let mut failed = Mapper::new("s");
    let frames = map(
        &mut failed,
        &[
            TurnEvent::Text { text: "x".into() },
            TurnEvent::Failed {
                message: "the model is down".into(),
            },
        ],
    );
    assert_eq!(
        kinds(&frames),
        [
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "runtime:turn.failed",
            "error"
        ]
    );
    assert_eq!(
        frames[4].data(),
        &json!({"error": "the model is down", "error_kind": "internal", "retryable": false})
    );
    assert!(failed.done(&[]).is_none(), "a failed turn has no done frame");
}

#[test]
fn messages_have_the_shape_of_the_frontends_type() {
    let call = ContentBlock::ToolUse {
        id: ToolUseId::from("c1"),
        name: "read_file".into(),
        input: json!({"path": "a"}),
        provider_data: Some(json!({"secret": "never sent"})),
    };
    let messages = vec![
        Message::user("read a"),
        Message::new(Role::Assistant, vec![ContentBlock::text("Reading."), call]),
        Message::new(Role::User, vec![ContentBlock::tool_result("c1", "contents")]),
        Message::new(
            Role::Assistant,
            vec![
                ContentBlock::Thinking {
                    thinking: "hm".into(),
                    provider_data: None,
                },
                ContentBlock::text("Done."),
            ],
        ),
    ];
    let json = messages_json(&messages);
    assert_eq!(
        json[0],
        json!({"role": "user", "content": [{"type": "text", "text": "read a"}]})
    );
    assert_eq!(
        json[1]["content"][1],
        json!({"type": "tool_use", "id": "c1", "name": "read_file", "input": {"path": "a"}}),
        "provider data stays on the server"
    );
    assert_eq!(
        json[2]["content"][0],
        json!({"type": "tool_result", "tool_use_id": "c1", "content": "contents"})
    );
    assert_eq!(json[3]["content"][0], json!({"type": "thinking", "thinking": "hm"}));
}

#[test]
fn a_turn_that_stops_on_an_error_says_why_with_its_kind() {
    let mut mapper = Mapper::new("");
    let mut failed = finished(Stop::Failed(seshat_core_types::ErrorKind::Auth));
    if let TurnEvent::Finished { error, .. } = &mut failed {
        *error = Some("HTTP 403 Forbidden: This model is not available in your subscription tier".into());
    }
    let frames = map(&mut mapper, &[started(), failed]);
    assert_eq!(kinds(&frames), ["runtime:turn.started", "runtime:turn.failed", "error"]);
    let Some(Frame::Error(error)) = frames.last() else {
        panic!("{frames:?}")
    };
    assert_eq!(
        (error["error_kind"].clone(), error["retryable"].clone()),
        (json!("access"), json!(false)),
        "another model or another subscription, not a retry: {error}"
    );
    assert!(
        error["error"].as_str().unwrap().contains("subscription tier"),
        "the provider's own words"
    );
    assert!(
        mapper.done(&[]).is_none(),
        "no `done`: the page keeps the error, not an empty answer"
    );

    for (message, kind) in [
        ("HTTP 401 Unauthorized", "auth"),
        ("HTTP 429 Too Many Requests", "rate_limit"),
        ("openai could not be reached: timed out", "network"),
        ("the prompt is too long for the context", "context_length"),
        ("HTTP 500 Internal Server Error", "provider"),
    ] {
        assert_eq!(seshat_serve::wire::error_kind_of(message), kind, "{message}");
    }
}

/// The id `agent.spawn.end` gives a child.
fn spawned_id(frames: &[Frame]) -> Value {
    frames
        .iter()
        .find_map(|frame| match frame {
            Frame::Runtime(v) if v["type"] == "agent.spawn.end" => Some(v["agent_event"]["agent_id"].clone()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn a_child_s_steps_are_drawn_inside_the_parent_s_call() {
    use seshat_host::ChildEvent;
    let mut mapper = Mapper::new("");
    let step = |event: ChildEvent| TurnEvent::SubAgent {
        call: ToolUseId::new("c0"),
        event,
    };
    let ended = |error: Option<&str>| ChildEvent::Ended {
        turns: 2,
        usage: Usage {
            input_tokens: 7,
            output_tokens: 3,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
        },
        error: error.map(str::to_owned),
    };
    let frames = map(
        &mut mapper,
        &[
            step(ChildEvent::Started {
                agent_type: "explore".into(),
                task: "dig".into(),
                agent_id: None,
                resumed: false,
            }),
            step(ChildEvent::Thinking("Let me look.".into())),
            step(ChildEvent::ToolCall {
                id: ToolUseId::new("k1"),
                name: "look".into(),
                input: json!({}),
            }),
            step(ChildEvent::ToolResult {
                id: ToolUseId::new("k1"),
                text: "ok".into(),
                is_error: false,
            }),
            step(ChildEvent::Text("Found ".into())),
            step(ChildEvent::Text("it.".into())),
            step(ended(None)),
        ],
    );
    let described: Vec<String> = frames
        .iter()
        .map(|frame| match frame {
            Frame::Runtime(v) => {
                assert_eq!(v["agent_tool_use_id"], "c0", "every frame names the parent's call: {v}");
                match v["type"].as_str().unwrap() {
                    "response.chunk" => format!("chunk:{}", v["chunk"]["type"].as_str().unwrap()),
                    "tool.progress" => format!("tool:{}", v["tool_progress"]["stage"].as_str().unwrap()),
                    other => other.to_owned(),
                }
            }
            other => panic!("only runtime frames for a child: {other:?}"),
        })
        .collect();
    // The panel stops a child by the id of the call that started it.
    assert_eq!(spawned_id(&frames), "c0");
    assert_eq!(
        described,
        [
            "turn.started",
            "agent.spawn.end",
            "chunk:content_block_start",
            "chunk:content_block_delta",
            "chunk:content_block_stop",
            "tool:running",
            "tool:completed",
            "chunk:content_block_start",
            "chunk:content_block_delta",
            "chunk:content_block_delta",
            "chunk:content_block_stop",
            "turn.completed",
        ]
    );
    let Frame::Runtime(result) = &frames[6] else { panic!() };
    assert_eq!(
        (
            result["tool_progress"]["tool_name"].clone(),
            result["tool_progress"]["metadata"]["content"].clone()
        ),
        (json!("look"), json!("ok")),
        "a result names its tool"
    );
    let Frame::Runtime(done) = frames.last().unwrap() else {
        panic!()
    };
    assert_eq!(
        (done["turn_number"].clone(), done["usage"]["input_tokens"].clone()),
        (json!(2), json!(7))
    );

    let failed = map(&mut mapper, &[step(ended(Some("the model refused")))]);
    let Some(Frame::Runtime(failed)) = failed.last() else {
        panic!()
    };
    assert_eq!(
        (failed["type"].clone(), failed["error"].clone()),
        (json!("turn.failed"), json!("the model refused"))
    );
    assert!(mapper.done(&[]).is_none(), "a child's end is not the turn's");
}

#[test]
fn a_turn_stopped_for_repeating_a_failing_call_says_so() {
    let mut mapper = Mapper::new("");
    let mut repeated = finished(Stop::Repeated);
    if let TurnEvent::Finished { error, .. } = &mut repeated {
        *error = Some("the model sent the same `browser_open` call 5 times in a row and it failed each time".into());
    }
    let frames = map(&mut mapper, &[started(), repeated]);
    assert_eq!(kinds(&frames), ["runtime:turn.started", "runtime:turn.failed", "error"]);
    let Some(Frame::Error(error)) = frames.last() else {
        panic!("{frames:?}")
    };
    assert!(error["error"].as_str().unwrap().contains("browser_open"), "{error}");
}

/// The `tool.progress` frames of the parent's call `call`, as (stage, `background`, `subagent_finished`, message).
fn call_progress(frames: &[Frame], call: &str) -> Vec<(String, Value, Value, Value)> {
    frames
        .iter()
        .filter_map(|frame| match frame {
            Frame::Runtime(v)
                if v["type"] == "tool.progress"
                    && v["tool_progress"]["tool_use_id"] == call
                    && v.get("agent_tool_use_id").is_none() =>
            {
                let p = &v["tool_progress"];
                Some((
                    p["stage"].as_str().unwrap().to_owned(),
                    p["metadata"]["background"].clone(),
                    p["metadata"]["subagent_finished"].clone(),
                    p["message"].clone(),
                ))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_child_in_the_background_answers_at_once_and_its_end_comes_later_to_its_call() {
    use seshat_host::ChildEvent;
    let mut mapper = Mapper::new("s");
    let step = |call: &str, event: ChildEvent| TurnEvent::SubAgent {
        call: ToolUseId::from(call),
        event,
    };
    let ended = |error: Option<&str>| ChildEvent::Ended {
        turns: 3,
        usage: Usage::default(),
        error: error.map(str::to_owned),
    };
    let started = || ChildEvent::Started {
        agent_type: "browse".into(),
        task: "dig".into(),
        agent_id: Some("agent-1".into()),
        resumed: false,
    };
    // `agent` with run_in_background (as GLM writes it) and `spawn_agent`: each answers at once.
    let dispatched = map(
        &mut mapper,
        &[
            TurnEvent::ToolCall {
                id: ToolUseId::from("bg"),
                name: "agent".into(),
                input: json!({"type": "browse", "task": "dig", "run_in_background": true}),
            },
            step("bg", started()),
            TurnEvent::ToolResult {
                id: ToolUseId::from("bg"),
                text: "agent_id: agent-1\nstatus: running".into(),
                is_error: false,
            },
            TurnEvent::ToolCall {
                id: ToolUseId::from("sp"),
                name: "spawn_agent".into(),
                input: json!({"task": "dig more"}),
            },
            step("sp", started()),
            TurnEvent::ToolResult {
                id: ToolUseId::from("sp"),
                text: "agent_id: agent-2".into(),
                is_error: false,
            },
        ],
    );
    for call in ["bg", "sp"] {
        let progress = call_progress(&dispatched, call);
        assert_eq!(
            progress.last().map(|(stage, background, finished, _)| (
                stage.as_str(),
                background.clone(),
                finished.clone()
            )),
            Some(("completed", json!(true), Value::Null)),
            "the answer is marked as not the child's end: {progress:?}"
        );
    }

    // Their ends, later: one finished, one failed.
    let later = map(
        &mut mapper,
        &[step("bg", ended(None)), step("sp", ended(Some("the model refused")))],
    );
    assert_eq!(
        call_progress(&later, "bg"),
        [("completed".to_owned(), json!(true), json!(true), Value::Null)]
    );
    assert_eq!(
        call_progress(&later, "sp"),
        [(
            "failed".to_owned(),
            json!(true),
            json!(true),
            json!("the model refused")
        )]
    );

    // A child in the foreground: its call's answer is its end, with no marker and no second frame.
    let foreground = map(
        &mut mapper,
        &[
            TurnEvent::ToolCall {
                id: ToolUseId::from("fg"),
                name: "agent".into(),
                input: json!({"task": "dig"}),
            },
            step("fg", started()),
            step("fg", ended(None)),
            TurnEvent::ToolResult {
                id: ToolUseId::from("fg"),
                text: "found it".into(),
                is_error: false,
            },
        ],
    );
    assert_eq!(
        call_progress(&foreground, "fg")
            .into_iter()
            .map(|(stage, background, finished, _)| (stage, background, finished))
            .collect::<Vec<_>>(),
        [
            ("running".to_owned(), Value::Null, Value::Null),
            ("completed".to_owned(), Value::Null, Value::Null)
        ]
    );
}

#[test]
fn a_child_carrying_on_after_a_message_resumes_under_its_first_call_and_its_end_is_told_there() {
    use seshat_host::ChildEvent;
    let mut mapper = Mapper::new("s");
    let step = |event: ChildEvent| TurnEvent::SubAgent {
        call: ToolUseId::from("s1"),
        event,
    };
    let start = |task: &str, resumed: bool| {
        step(ChildEvent::Started {
            agent_type: "browse".into(),
            task: task.into(),
            agent_id: Some("agent-3".into()),
            resumed,
        })
    };
    let end = || {
        step(ChildEvent::Ended {
            turns: 2,
            usage: Usage::default(),
            error: None,
        })
    };
    // Started in the background, ended; then the parent sends it a message (call m1) and it carries on under s1.
    map(
        &mut mapper,
        &[
            TurnEvent::ToolCall {
                id: ToolUseId::from("s1"),
                name: "spawn_agent".into(),
                input: json!({"task": "dig"}),
            },
            start("dig", false),
            TurnEvent::ToolResult {
                id: ToolUseId::from("s1"),
                text: "agent_id: agent-3".into(),
                is_error: false,
            },
            end(),
        ],
    );
    let resumed = map(
        &mut mapper,
        &[
            TurnEvent::ToolCall {
                id: ToolUseId::from("m1"),
                name: "send_agent_message".into(),
                input: json!({"agent_id": "agent-3", "message": "finish with what you have"}),
            },
            start("finish with what you have", true),
            TurnEvent::ToolResult {
                id: ToolUseId::from("m1"),
                text: "agent agent-3 carries on in the background".into(),
                is_error: false,
            },
            end(),
        ],
    );
    let started = resumed
        .iter()
        .find_map(|frame| match frame {
            Frame::Runtime(v) if v["type"] == "turn.started" && v["agent_tool_use_id"] == "s1" => Some(v.clone()),
            _ => None,
        })
        .expect("the same child starts again under its first call");
    assert_eq!(started["agent_event"]["resumed"], true, "{started}");
    assert_eq!(started["description"], "finish with what you have");
    assert_eq!(
        spawned_id(&resumed),
        "agent-3",
        "the panel knows it by the id the message names"
    );
    assert_eq!(
        call_progress(&resumed, "s1"),
        [("completed".to_owned(), json!(true), json!(true), Value::Null)],
        "its new end is told to its first call"
    );
}

#[test]
fn how_full_the_context_is_goes_to_the_page_as_the_turn_runs() {
    let mut mapper = Mapper::new("s");
    let frames = map(
        &mut mapper,
        &[TurnEvent::ContextUsed {
            used: 1_550,
            estimated: false,
            window: 10_000,
            compact_at: 8_000,
        }],
    );
    let Some(Frame::Runtime(usage)) = frames.first() else {
        panic!("{frames:?}")
    };
    assert_eq!(usage["type"], "context.usage");
    assert_eq!(
        usage["context_usage_event"],
        json!({"used_tokens": 1_550, "window_tokens": 10_000, "auto_compact_at_tokens": 8_000, "source": "reported"})
    );
}

#[test]
fn a_retried_call_voids_what_was_shown_and_says_when_the_wait_is_over() {
    let mut mapper = Mapper::new("session-7");
    let frames = map(
        &mut mapper,
        &[
            started(),
            TurnEvent::Text { text: "A half".into() },
            TurnEvent::Retrying {
                attempt: 1,
                wait_secs: 2,
                reason: "the stream broke".into(),
            },
            TurnEvent::Text {
                text: "The whole".into(),
            },
        ],
    );
    let names = kinds(&frames);
    let retry = names.iter().position(|k| k.contains("model.retrying")).unwrap();
    // The block of the failed call is closed before the page is told, and the page is told again when the wait is over.
    assert!(names[retry - 1].contains("content_block_stop"), "{names:?}");
    assert_eq!(frames[retry].data()["attempt"], 1);
    assert_eq!(frames[retry].data()["wait_secs"], 2);
    assert_eq!(frames[retry].data()["resumed"], false);
    let resumed = names.iter().rposition(|k| k.contains("model.retrying")).unwrap();
    assert!(resumed > retry, "{names:?}");
    assert_eq!(frames[resumed].data()["resumed"], true);
}

#[test]
fn a_turn_that_falls_back_voids_what_was_shown_and_names_the_model() {
    let mut mapper = Mapper::new("session-7");
    let frames = map(
        &mut mapper,
        &[
            started(),
            TurnEvent::Text { text: "A half".into() },
            TurnEvent::FellBack {
                model: "backup-model".into(),
                reason: "bad key".into(),
            },
        ],
    );
    let names = kinds(&frames);
    let at = names.iter().position(|k| k == "runtime:model.fallback").unwrap();
    assert!(names[at - 1].contains("content_block_stop"), "{names:?}");
    assert_eq!(frames[at].data()["model"], "backup-model");
    assert_eq!(frames[at].data()["reason"], "bad key");
}

#[test]
fn a_turn_a_hook_stopped_ends_with_the_halted_reason() {
    let mut mapper = Mapper::new("session-7");
    let frames = map(&mut mapper, &[started(), finished(Stop::Halted)]);
    let stop = frames
        .iter()
        .find(|f| matches!(f, Frame::Chunk(v) if v["type"] == "message_stop"))
        .unwrap();
    assert_eq!(stop.data()["stop_reason"], "halted");
}
