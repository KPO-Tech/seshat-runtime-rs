## Phase 7 — Graph (`seshat-graph`)

### [x] 7.1 State graph (2026-11-13)
`StateGraph<S>` with nodes (async functions over the state), edges, conditional edges, `START`/`END`, compile-time
checks (unknown node, unreachable end), `invoke` and `stream` (events per node), step limit.
- **Look:** LangGraph's `StateGraph` concepts (ideas only).
- **Exit:** tests: linear, branching, looping with a limit.
- **Design:**
  - New crate `seshat-graph` (core). `StateGraph<S>` where `S: Clone + Send + Sync + 'static` (clones go into events
    now and into checkpoints in 7.3). `START` and `END` are reserved names.
  - Nodes: `.node(name, |state: S, ctx: NodeContext| async move { ... Ok(new_state) })`: a node takes the state and
    returns the next one (7.2 brings partial updates merged by reducers). `NodeContext { step, cancel }`. A node's
    error ends the run with that error.
  - Edges: `.edge(from, to)`, and `.conditional_edge(from, [targets], router)` where `router: Fn(&S) -> impl
    AsRef<str>` picks one of the declared targets (`END` allowed). Declaring the targets is what lets `compile` check
    the graph; a router that returns a target it did not declare is an `InvalidInput` error at run time.
  - `compile()` refuses, with an `InvalidInput` error that names the problem: a reserved or duplicate node name, an
    edge from or to an unknown node, `START` without an edge, a node without an outgoing edge or with two, a node
    that `START` cannot reach, and a graph from which `END` cannot be reached.
  - `CompiledGraph<S>`: `invoke(state, cancel) -> Result<GraphOutcome<S>>` and `stream(state, cancel) ->
    GraphStream<S>` (`Stream<Item = Result<GraphEvent<S>>>`). `GraphEvent`: `NodeStarted { node, step }`,
    `NodeFinished { node, step, state }`, then `Done(GraphOutcome { state, steps, path })`. `with_max_steps(n)`
    (default 25, as LangGraph's recursion limit): a run past it ends with an `ErrorKind::Limit` error, so a loop
    that never reaches `END` stops. Cancellation is checked before each node and raced with the node's future.
  - The graph is cheap to clone and shared (`Arc` inside): one compiled graph serves many runs.
  - Dependencies: `seshat-core`, `futures-core`, `futures-util`, `tokio` (`macros`), `tokio-util`.

### [x] 7.2 Agents as nodes and state reducers (2026-11-13)
An agent runs as a node; state fields declare how updates merge (replace, append).
- **Exit:** example graph: draft, review, revise.
- **Design:**
  - `trait State: Clone + Send + Sync + 'static { type Update: Send + 'static; fn apply(&mut self, update); }`: the
    state says how an update merges into it, field by field, with the helpers `reduce::replace` (a field set when the
    update carries it) and `reduce::append` (a list that only grows). Without fan-out (not yet), reducers mostly let a
    node return what it changes instead of the whole state; they are the base parallel branches will need.
  - `.update_node(name, |state: S, ctx| async { Ok(update) })` for a state that implements `State`: the node gets a
    clone of the state and its update is applied to the state. `.node` keeps returning the whole state (7.1), so a
    graph can mix both and plain states need no trait.
  - `.agent_node(name, agent, prepare, finish)`: `prepare(&S) -> Vec<Message>` builds the conversation the agent
    runs on, `finish(&S, AgentOutcome) -> Result<S::Update>` turns its outcome into an update. The agent runs with
    the node's cancel token. A run that stops with `Stop::Failed` or `Stop::Cancelled` fails the node with that kind
    and message; any other stop goes to `finish` (which sees `outcome.stop`). The agent's own events are not part of
    the graph's stream yet.
  - `seshat-graph` now depends on `seshat-agent`, as the architecture says.
  - The exit: `examples/review.rs`, a writer agent drafts, a reviewer agent approves or sends notes, the writer
    revises, until approval or a round limit. It runs offline on scripted models; the same graph is a test.

### [x] 7.3 Checkpoints, interrupts and resume (2026-11-13)
After each step the state is saved through a checkpointer (store from phase 6). A node can interrupt (for human input);
the graph resumes from the checkpoint with the answer.
- **Exit:** tests: crash between steps resumes from the last checkpoint; an interrupt survives a restart.
- **Design:**
  - `seshat_graph::checkpoint`: `Checkpoint { state, next, step, path, interrupt }` (serde; `state` is JSON) and
    `Interrupt { node, payload }`. `trait CheckpointStore: Send + Sync`: `save(thread, &Checkpoint)`, `load(thread)`,
    `delete(thread)`; one checkpoint per thread, the latest. Not generic over the state, so one store serves every
    graph and plain graphs need no serde. `MemoryCheckpoints` here; `SqliteCheckpoints` in `seshat-store` (feature
    `sqlite`, a `checkpoints(thread PRIMARY KEY, record)` table next to the sessions).
  - Threads, for `S: Serialize + DeserializeOwned`: `graph.stream_thread(store, thread, input, cancel)` and
    `invoke_thread`, with `ThreadInput::Start(state)` (a new run, whatever the thread held), `Continue` (go on from
    the checkpoint: after a crash, or a no-op on a finished thread) and `Resume(answer)` (answer the interrupt).
  - A checkpoint is saved when the run starts and after each node, before its `NodeFinished` event is sent, so a
    process that dies between steps loses nothing that was announced: `Continue` runs the next node, not the last
    one again.
  - Interrupts: `ctx.interrupt(payload) -> Result<Value>`. Without an answer it returns an `ErrorKind::Interrupted`
    error (a new core kind) that the node passes on with `?`; the run saves a checkpoint whose `next` is that node,
    with the state from before it, sends `GraphEvent::Interrupted(interrupt)`, then `Done` with
    `GraphOutcome::interrupt` set. `Resume(answer)` runs the node again, and this time `interrupt` returns the answer.
    A node that interrupts is re-run from its start, so it should interrupt before its side effects (as in
    LangGraph). Without a thread, an interrupt still ends the run the same way; there is just nothing to resume.
  - The step count and the path carry over a resume, so the step limit bounds the whole thread, not one call.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-13 | 7.2 | `State` (with `Update` and `apply`), `reduce::{replace, append}`, `StateGraph::update_node` and `agent_node`, `no_answer`; `seshat-graph` depends on `seshat-agent`. `examples/review.rs` runs the draft, review, revise graph offline (draft, review with a note, revise, approved, 4 steps). 4 tests: the loop and what each agent was given, the round limit with notes that append, a failing agent failing its node, whole-state and update nodes mixed. Checked: an `append` that replaces fails two tests (the approval's empty update then wiped the note). 239 tests with the standard harness. |
| 2026-11-13 | 7.3 | `checkpoint::{Checkpoint, Interrupt, CheckpointStore, MemoryCheckpoints}`, `ThreadInput::{Start, Continue, Resume}`, `stream_thread` and `invoke_thread`, `NodeContext::interrupt`, `GraphEvent::Interrupted`, `ErrorKind::Interrupted`. A checkpoint is saved at the start and after each node, before `NodeFinished`; an interrupting node is not counted and runs again with the answer. `SqliteStore` also stores checkpoints (schema 2, one row per thread). 7 tests: a cut thread goes on without running a node twice, an interrupt answered on resume, inputs checked against the thread, an interrupt without a thread, the store contract on memory and SQLite, an interrupt that survives a restart, a crash resumed after a restart. Checked: skipping the save after a node fails three tests. 246 tests with the standard harness. |
| 2026-11-13 | 7.1 | New crate `seshat-graph`: `StateGraph`, `CompiledGraph` (`invoke`, `stream`), `GraphEvent`, `GraphOutcome`, `NodeContext`, `START`, `END`, `CancellationToken` re-exported. While writing `compile`, "END reachable from START" turned out too weak: a branch into a loop with no exit passed it, so every node must now reach END (a backward walk from END). 10 tests: linear, branching, a loop ended by its router, a loop that never ends stopped at the step limit (exactly the limit ran), the event order, 11 refused graphs, an undeclared router target, a failing node, cancellation of a running node, one graph on two tasks. Checked: an off-by-one in the step limit fails its test. 234 tests with the standard harness. |
