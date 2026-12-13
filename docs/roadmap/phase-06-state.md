## Phase 6 — State

### [x] 6.1 Sessions and the store trait (2026-11-12)
A session holds the transcript and metadata. `SessionStore` trait; in-memory store. Resume a session and continue.
- **Exit:** tests: resume after an interrupted turn keeps its work and stays valid for the provider.
- **Design:**
  - Module `seshat_agent::session`. `Session { id, messages, approved_tools, metadata }` (`#[non_exhaustive]`, serde):
    the transcript, the tools approved with `Approval::Always` (so "always" now lasts for the session, as 5.2 said),
    and free metadata for the host (a title...). `SessionId` is a transparent string chosen by the store.
  - `trait SessionStore: Send + Sync`, boxed futures: `create(metadata) -> Session`, `load(id) -> Option<Session>`,
    `append(id, &[Message])`, `replace(&Session)`, `delete(id) -> bool`, `list() -> Vec<SessionSummary>` (id,
    metadata, message count, in creation order). Appending is the common write, so a database store never rewrites a
    whole transcript per turn; `replace` is for repairs and approvals. An unknown id is `InvalidInput`; a failing store
    is the new `ErrorKind::Storage`.
  - `MemoryStore`: the in-memory store, next to the trait (it needs nothing). `seshat-store` keeps the persistent
    stores (SQLite in 6.2).
  - `agent.stream_in(store, id, prompt, cancel)` and `run_in`: load the session (an unknown id is an `Err`), repair its
    transcript (`repair_transcript`) and save the repair if it changed anything, add the prompt, take its approved
    tools, and run. The run writes as it goes, so a crash loses little: each model message as soon as it is complete,
    everything new before each model call and when the run ends. A process that dies while a tool runs leaves the
    model's message stored without its results; the next run repairs that (an `INTERRUPTED` result) and the
    transcript stays valid. New `Always` approvals are saved at the end. A store error ends the run with
    `Stop::Failed(ErrorKind::Storage)`.
  - Turn-start context (5.3) is added before the messages are written, so the store holds what the model read.

### [x] 6.2 SQLite store (`seshat-store`, feature `sqlite`) (2026-11-12)
- **Exit:** the same test suite runs against both stores.
- **Design:**
  - New crate `seshat-store` (core, agent), feature `sqlite`: `SqliteStore::open(path)` and `open_in_memory()`,
    implementing `SessionStore`. `rusqlite` with the bundled SQLite (no system library to install), one connection
    behind a mutex, every operation on tokio's blocking pool. WAL journal, `synchronous = NORMAL`, foreign keys on.
  - Schema: `sessions(seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT UNIQUE, metadata TEXT, approved TEXT)` and
    `messages(session_seq, position, body, PRIMARY KEY (session_seq, position))` with `ON DELETE CASCADE`; messages and
    metadata are JSON. Ids are `session-<seq>`; `AUTOINCREMENT` never reuses a number, so a deleted session's id never
    comes back. `append` inserts rows after the last position, in one transaction, so a turn costs a few inserts;
    `replace` rewrites one session in one transaction. A `user_version` pragma records the schema version.
  - Errors: SQLite and JSON failures are `ErrorKind::Storage` with their source; an unknown id is `InvalidInput`, as
    in the memory store.
  - The suite: `seshat-store/tests/suite.rs` runs one set of tests against `MemoryStore`, an in-memory SQLite store
    and a SQLite file: the store contract, and agent runs on it (two runs that build on each other, the resume after
    a run cut during a tool, approvals kept for the session). The file store also gets a reopen test: what was
    written is there after the process opens the file again.
  - New dependency (optional, feature `sqlite`): `rusqlite` 0.42 with `bundled` (MIT).

### [x] 6.3 Context management (2026-11-12)
Token estimates, a budget per request, compaction (summarize older turns with the model) and tool-output trimming.
- **Look:** Go `internal/engine/session_compact.go`; Wayland `crates/wcore-compact`.
- **Exit:** tests with the scripted model: a long session stays under budget and keeps the call/result pairs valid.
- **Design:**
  - Module `seshat_agent::context`. `estimate_tokens(&Message)` and `estimate_request(&ModelRequest)`: about four
    characters a token for text, thinking, tool inputs and results, a fixed 1 600 per image, plus the system prompt
    and the tool specs. A cheap, provider-free estimate; it only has to be on the safe side of a budget.
  - `ContextPolicy::new(budget)` (`AgentBuilder::context`; none by default, so nothing changes for a short run):
    `budget` is the most tokens a request may hold, `compact_at` the share of it that starts the work (0.8),
    `keep_recent` the last messages always kept as they are (6), `trimmed_result_chars` (2 000), `summary_max_tokens`
    (2 000), and an optional `summary_model` (default: the agent's model).
  - Before each model call, when the request is over `compact_at × budget`: first, tool results older than the kept
    messages are cut to `trimmed_result_chars` with `[... N characters trimmed]` (no model call; the Go runtime's micro
    compaction). If still over, compaction: the older part is replaced by one user message holding a summary the
    model writes from a rendering of it (texts whole, tool inputs cut at 300 characters, results at 600, as the Go
    runtime does), with the Go runtime's handoff instructions. The cut falls just before an assistant message, so no
    tool result loses its call and the roles still alternate: `[summary, assistant..., ...]`.
  - A model call that fails with `ContextTooLong` is answered once per turn by a compaction and the same call again.
    A failed summary call ends the run with that error.
  - `AgentEvent::Compacted { trimmed, summarized, tokens_before, tokens_after }` tells the host. The summary call's
    usage counts in the run's usage.
  - The transcript the run holds is the compacted one. With a session, the session is replaced by it after a
    compaction, so the next run starts from the summary. `AgentOutcome::messages` keeps what the run added that is
    still there: when a compaction folds some of the run's own early messages into the summary, they are not listed.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-12 | 6.3 | `seshat_agent::context` (`ContextPolicy`, `estimate_tokens`, `estimate_request`, `SUMMARY_INSTRUCTIONS`, `SUMMARY_HEADER`), `AgentBuilder::context`, `AgentEvent::Compacted`. Found by a unit test: a trimmed result carries its marker and is then longer than the limit, so it was trimmed again on every turn; results that carry the marker are now left alone. 6 tests with a model that keeps no copy of the requests (the 4.4 lesson): 40 turns of 4 500-character results under a 6 000-token budget, every request under budget and valid; no policy, requests grow past 10 000; trimming enough on its own; `ContextTooLong` answered by one compaction and the same call; a session that continues from its summary; an empty summary ends the run. Checked: a cut that lands on a user message breaks the pairs and fails two tests. Phase 6 complete. 223 tests with the standard harness. |
| 2026-11-12 | 6.2 | New crate `seshat-store` with `SqliteStore` (feature `sqlite`, `rusqlite` 0.42 bundled), and `SessionSummary::new` in `seshat-agent` (a `#[non_exhaustive]` struct cannot be built outside its crate). One suite of six tests runs on the memory store, SQLite in memory and a SQLite file (18 cases: the contract, every kind of block back unchanged, ids never reused after a delete, runs that build on each other, the resume after a cut, approvals kept), plus a reopen test and a refused newer schema. Checked: reading messages in reverse order fails the nine SQLite cases and none of the memory ones. 213 tests with the standard harness. |
| 2026-11-12 | 6.1 | `seshat_agent::session` (`Session`, `SessionId`, `SessionSummary`, `SessionStore`, `StoreFuture`, `MemoryStore`), `Agent::stream_in` / `run_in`, `ErrorKind::Storage`; the in-memory store sits next to the trait (architecture updated). The run writes each model message as soon as it is complete and the rest before each model call and at the end; the repair reports whether it changed anything, so a resumed session is rewritten only when needed. 7 tests, among them the exit case: a stream dropped while a tool runs leaves the prompt and the model's message stored, and the resumed run sends that work with an `INTERRUPTED` result and stays valid (checked: without the early write, it fails). The resumed prompt is its own user message after the repaired results; both providers accept two user messages in a row. Also fixed a flaky hang seen once in a full workspace run: the refused-connection test reused a just-freed port, which another test's server could take, so it now targets port 1 with a 10 s idle timeout. |
