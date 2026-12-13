//! Team patterns as graphs: pipeline, parallel, supervisor and handoff, all over one [`TeamState`].

use std::fmt::Write as _;
use std::sync::Arc;

use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use seshat_agent_graph::{CancellationToken, END, NodeContext, START, StateGraph, no_answer};
use seshat_agent_loop::{Agent, AgentOutcome, Stop};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::{Error, ErrorKind, Message, ToolSpec};

/// The name of the node that runs the members of [`parallel`] together.
pub const FAN_OUT: &str = "fan_out";

/// The prefix of the tools a member picks the next one with.
pub const TRANSFER_PREFIX: &str = "transfer_to_";

/// What a team works on: the task, the work so far, and who goes next.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TeamState {
    /// What the team was asked.
    pub task: String,
    /// What each member answered, in order.
    pub work: Vec<Contribution>,
    /// The member picked to go next, by a supervisor or a handoff.
    pub next: Option<String>,
}

impl TeamState {
    /// A team given `task`, with no work yet.
    #[must_use]
    pub fn new(task: impl Into<String>) -> Self {
        Self {
            task: task.into(),
            ..Self::default()
        }
    }

    /// What a member is given: the task, then the work so far, each piece under its member's name.
    #[must_use]
    pub fn brief(&self) -> String {
        let mut brief = self.task.clone();
        if !self.work.is_empty() {
            brief.push_str("\n\nWork so far:");
            for piece in &self.work {
                // Writing to a `String` cannot fail.
                let _ = write!(brief, "\n\n[{}]\n{}", piece.member, piece.text);
            }
        }
        brief
    }

    /// The last piece of work: the team's answer once it is done.
    #[must_use]
    pub fn answer(&self) -> Option<&str> {
        self.work.last().map(|piece| piece.text.as_str())
    }
}

/// One piece of work.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Contribution {
    /// Who did it.
    pub member: String,
    /// What they answered.
    pub text: String,
}

impl Contribution {
    /// `text` by `member`.
    #[must_use]
    pub fn new(member: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            member: member.into(),
            text: text.into(),
        }
    }
}

/// An agent in a team: its node name, and what it is for (shown to whoever may pick it).
#[derive(Clone, Debug)]
pub struct Member {
    name: String,
    description: String,
    agent: Agent,
}

impl Member {
    /// `agent` as the member `name`.
    #[must_use]
    pub fn new(name: impl Into<String>, description: impl Into<String>, agent: Agent) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            agent,
        }
    }

    /// Its name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Each member in order, each seeing the work so far.
///
/// # Errors
///
/// An [`ErrorKind::InvalidInput`] error for a team with no member.
pub fn pipeline(members: impl IntoIterator<Item = Member>) -> seshat_core_types::Result<StateGraph<TeamState>> {
    let members = some(members)?;
    let mut graph = StateGraph::new();
    let mut previous = START.to_owned();
    for member in members {
        graph = member_node(graph, member.name.clone(), member.agent, Vec::new())
            .edge(std::mem::replace(&mut previous, member.name.clone()), member.name);
    }
    Ok(graph.edge(previous, END))
}

/// Every member at once on the task alone (the node [`FAN_OUT`], which keeps the members' order in the work), then
/// `merger` on all their work.
///
/// # Errors
///
/// An [`ErrorKind::InvalidInput`] error for a team with no member.
pub fn parallel(
    members: impl IntoIterator<Item = Member>,
    merger: Member,
) -> seshat_core_types::Result<StateGraph<TeamState>> {
    let members: Arc<[Member]> = some(members)?.into();
    let graph = StateGraph::new().node(FAN_OUT, move |mut state: TeamState, ctx: NodeContext| {
        let members = Arc::clone(&members);
        async move {
            let brief = state.brief();
            let runs = members
                .iter()
                .map(|member| work(&member.agent, brief.clone(), ctx.cancel.clone()));
            for (member, outcome) in members.iter().zip(join_all(runs).await) {
                contribute(&mut state, &member.name, &outcome?);
            }
            Ok(state)
        }
    });
    Ok(member_node(graph, merger.name.clone(), merger.agent, Vec::new())
        .edge(START, FAN_OUT)
        .edge(FAN_OUT, merger.name.clone())
        .edge(merger.name, END))
}

/// The lead picks a member (with a `transfer_to_<member>` tool), the member works, the lead again, until the lead
/// answers without picking anyone. The graph's step limit bounds the loop.
///
/// # Errors
///
/// An [`ErrorKind::InvalidInput`] error for a team with no member, or a member name that cannot be a tool name.
pub fn supervisor(
    lead: Member,
    members: impl IntoIterator<Item = Member>,
) -> seshat_core_types::Result<StateGraph<TeamState>> {
    let members = some(members)?;
    let names: Vec<String> = members.iter().map(|member| member.name.clone()).collect();
    let Member {
        name: lead_name,
        agent: lead_agent,
        ..
    } = lead;
    let lead_agent = lead_agent.with_tools(transfer_tools(&members))?;
    let mut graph = member_node(StateGraph::new(), lead_name.clone(), lead_agent, names.clone())
        .edge(START, lead_name.clone())
        .conditional_edge(lead_name.clone(), with_end(&names), route);
    for member in members {
        graph = member_node(graph, member.name.clone(), member.agent, Vec::new()).edge(member.name, lead_name.clone());
    }
    Ok(graph)
}

/// The first member starts; each may pass control to any other (with a `transfer_to_<member>` tool), until one
/// answers without passing it on. The graph's step limit bounds the loop.
///
/// # Errors
///
/// An [`ErrorKind::InvalidInput`] error for a team with no member, or a member name that cannot be a tool name.
pub fn handoff(members: impl IntoIterator<Item = Member>) -> seshat_core_types::Result<StateGraph<TeamState>> {
    let members = some(members)?;
    let mut graph = StateGraph::new().edge(START, members[0].name.clone());
    for member in &members {
        let others: Vec<Member> = members
            .iter()
            .filter(|other| other.name != member.name)
            .cloned()
            .collect();
        let names: Vec<String> = others.iter().map(|other| other.name.clone()).collect();
        let agent = member.agent.with_tools(transfer_tools(&others))?;
        graph = member_node(graph, member.name.clone(), agent, names.clone()).conditional_edge(
            member.name.clone(),
            with_end(&names),
            route,
        );
    }
    Ok(graph)
}

fn some(members: impl IntoIterator<Item = Member>) -> seshat_core_types::Result<Vec<Member>> {
    let members: Vec<Member> = members.into_iter().collect();
    if members.is_empty() {
        return Err(Error::new(ErrorKind::InvalidInput, "a team needs at least one member"));
    }
    Ok(members)
}

fn with_end(names: &[String]) -> Vec<String> {
    names.iter().cloned().chain([END.to_owned()]).collect()
}

/// Where a supervisor or a handoff goes next: the member picked, or the end.
fn route(state: &TeamState) -> String {
    state.next.clone().unwrap_or_else(|| END.to_owned())
}

/// A node running `agent` on the brief; with `picks`, the last transfer to one of them decides `next`.
fn member_node(graph: StateGraph<TeamState>, name: String, agent: Agent, picks: Vec<String>) -> StateGraph<TeamState> {
    let member = name.clone();
    graph.node(name, move |mut state: TeamState, ctx: NodeContext| {
        let (agent, member, picks) = (agent.clone(), member.clone(), picks.clone());
        async move {
            let outcome = work(&agent, state.brief(), ctx.cancel).await?;
            contribute(&mut state, &member, &outcome);
            state.next = chosen(&outcome, &picks);
            Ok(state)
        }
    })
}

/// Runs a member on `brief`. A failed or cancelled run fails, and so does one that stopped short with no text.
async fn work(agent: &Agent, brief: String, cancel: CancellationToken) -> seshat_core_types::Result<AgentOutcome> {
    let outcome = agent.run(vec![Message::user(brief)], cancel).await?;
    match outcome.stop {
        Stop::Failed(kind) => Err(Error::new(
            kind,
            outcome.error.unwrap_or_else(|| "the agent failed".to_owned()),
        )),
        Stop::Cancelled => Err(Error::cancelled()),
        Stop::Finished => Ok(outcome),
        _ if outcome.final_text().is_empty() => Err(no_answer(&outcome)),
        _ => Ok(outcome),
    }
}

/// Adds the member's answer to the work, unless it is empty.
fn contribute(state: &mut TeamState, member: &str, outcome: &AgentOutcome) {
    let text = outcome.final_text();
    if !text.trim().is_empty() {
        state.work.push(Contribution::new(member, text));
    }
}

/// The member the run's last transfer call picked, among `picks`.
fn chosen(outcome: &AgentOutcome, picks: &[String]) -> Option<String> {
    outcome
        .messages
        .iter()
        .flat_map(Message::tool_uses)
        .filter_map(|call| call.name.strip_prefix(TRANSFER_PREFIX))
        .filter(|name| picks.iter().any(|pick| pick == name))
        .last()
        .map(str::to_owned)
}

/// One `transfer_to_<member>` tool per member.
fn transfer_tools(members: &[Member]) -> Vec<Arc<dyn Tool>> {
    members
        .iter()
        .map(|member| {
            let spec = ToolSpec::new(
                format!("{TRANSFER_PREFIX}{}", member.name),
                format!("Hand the work to `{}`: {}", member.name, member.description),
                json!({"type": "object", "properties": {}, "additionalProperties": false}),
            );
            Arc::new(Transfer {
                spec,
                to: member.name.clone(),
            }) as Arc<dyn Tool>
        })
        .collect()
}

/// A tool whose only effect is its answer: the node reads the call from the transcript.
struct Transfer {
    spec: ToolSpec,
    to: String,
}

impl Tool for Transfer {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, _input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        let text = format!(
            "`{}` goes next once you end your turn. End it now with a short note of what they should do.",
            self.to
        );
        Box::pin(std::future::ready(ToolOutput::text(text)))
    }

    fn read_only(&self) -> bool {
        true
    }
}
