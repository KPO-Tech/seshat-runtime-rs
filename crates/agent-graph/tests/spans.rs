//! Each node runs in a `seshat.graph.node` span, and an agent node's run nests under it.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use seshat_agent_graph::{CancellationToken, END, START, State, StateGraph};
use seshat_agent_loop::Agent;
use seshat_core_types::Message;
use seshat_model_api::{Model, ScriptedModel, Turn};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id};
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;

#[derive(Clone, Debug)]
struct Recorded {
    name: String,
    parent: Option<String>,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Recorded>>>);

struct Fields<'a>(&'a mut BTreeMap<String, String>);

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> tracing_subscriber::Layer<S> for Recorder {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let parent = ctx
            .span(id)
            .and_then(|span| span.parent())
            .map(|parent| parent.name().to_owned());
        let mut fields = BTreeMap::new();
        attrs.record(&mut Fields(&mut fields));
        self.0.lock().unwrap().push(Recorded {
            name: attrs.metadata().name().to_owned(),
            parent,
            fields,
        });
    }
}

/// The text a graph works on; an update replaces it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Text(String);

impl State for Text {
    type Update = String;

    fn apply(&mut self, update: String) {
        self.0 = update;
    }
}

#[tokio::test]
async fn each_node_has_a_span_and_an_agent_s_run_nests_under_it() {
    let recorder = Recorder::default();
    let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(recorder.clone()));
    let writer = Agent::builder()
        .shared_model(Arc::new(ScriptedModel::new([Turn::text("A draft.")])) as Arc<dyn Model>)
        .build()
        .unwrap();
    let graph = StateGraph::new()
        .node("start", |text: Text, _ctx| async move { Ok(Text(text.0 + " started")) })
        .agent_node(
            "write",
            writer,
            |text: &Text| vec![Message::user(text.0.clone())],
            |_, outcome| Ok(outcome.final_text()),
        )
        .edge(START, "start")
        .edge("start", "write")
        .edge("write", END)
        .compile()
        .unwrap();
    let outcome = graph
        .invoke(Text("topic".to_owned()), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(outcome.state, Text("A draft.".to_owned()));

    let spans = recorder.0.lock().unwrap().clone();
    let nodes: Vec<(String, String)> = spans
        .iter()
        .filter(|span| span.name == "seshat.graph.node")
        .map(|span| (span.fields["node"].clone(), span.fields["step"].clone()))
        .collect();
    assert_eq!(
        nodes,
        [
            ("start".to_owned(), "1".to_owned()),
            ("write".to_owned(), "2".to_owned())
        ]
    );
    let run = spans
        .iter()
        .find(|span| span.name == "seshat.agent.run")
        .expect("the agent's run");
    assert_eq!(run.parent.as_deref(), Some("seshat.graph.node"));
}
