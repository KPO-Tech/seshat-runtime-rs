# 0012 — Long-term memory: our own, in SQLite with full-text search, scoped, with provenance and versions

- **Status:** proposed (2026-11-21), for the owner's reading. It records the owner's design note `docs/memory.md`
  (2026-11-18, in French) as decisions, and the reading of the four Rust projects it named.
- **Applies to:** `crates/seshat-memory` (the record, recall, extraction, consolidation), `crates/seshat-store` (the
  SQLite store), `crates/seshat-host` (the turn's recall and the job after it), `crates/seshat-serve` and
  `apps/seshat-studio` (the memory manager), steps 14.18b to 14.18f.
- **Follows:** 14.7d2 (the memory of today: `Entity`, `recall`, `Extractor`, the `memories` table).

## Context

The owner wants an agent that keeps what lasts across conversations, finds what is relevant fast, puts only what a turn
needs in its context, corrects or retires what became false, and keeps users, projects and agents apart; outside the
model's weights, so it survives a change of provider, and local first.

The memory of today is smaller: an `Entity` (a name, a kind, up to twenty observations) per user, merged by name,
recalled by words shared with the request (preferences and pitfalls first), extracted by a model call after a turn when
the person turns it on. It has no scope beyond the user, no provenance, no status or version, no way to tell what the
person stated from what the model inferred, no full-text search, and nothing for a contradiction.

The design note named four Rust projects to read before writing our own. Read on 2026-11-21:

| Project | Licence, activity | What it is | Fit |
|---|---|---|---|
| Memori, now Lorevell (`archit15singh/lorevell`) | MIT, 25 stars, pushed 2026-11-15 | Markdown notes in a git repository are the source of truth; a rebuildable SQLite index (FTS5, local vectors, reciprocal rank fusion); a CLI driven from Python for Claude Code or Codex. | Not a library to embed. Its idea that Markdown is the truth and the index is rebuilt fits project notes (14.13). |
| Agentic Memory (`agentralabs/agentic-memory`) | MIT, 32 stars, pushed 2026-10-02 | A graph of facts and decisions in one `.amem` file, supersession chains, an append-only log; it also writes into other tools' memory files by itself; a sponsor banner in its README. | Too large and too intrusive to depend on. Supersession is already in the design. |
| cel-memory-sqlite (`dimpagk92/cel-memory-sqlite`) | Apache-2.0, 1 star, pushed 2026-06-26 | One SQLite file: FTS5, vectors through the `sqlite-vec` extension, hybrid retrieval with reciprocal rank fusion, a cache, a hook before every write, export. | The closest, but barely maintained, tied to a third-party trait (`cel-memory`) and a C extension. Read for its schema and its write hook. |
| Rugst (`rugst` on crates.io, `harunya0/rugst`) | MIT, 0 stars, 173 downloads | A conversation history with FastEmbed embeddings (an ONNX runtime) required, time decay. | No scope, no provenance; the embedding runtime is heavy for the MVP. |

## Decision

1. **Our own MVP**, in `seshat-memory` (the record, recall, extraction, consolidation) and `seshat-store` (SQLite). No
   project above is a dependency; their ideas are taken where they fit (rule below), no code is copied.
2. **A memory is a record** as the design's section 6 draws it: an id; a scope (`user`, `project` or `agent`, with its
   id); a category (semantic, episodic, procedural, project); a kind and an optional key (a known preference is found
   by its key); the content; its origin (stated by the person, inferred by the model, taken from a source); the session
   and message it came from; a status (active, superseded, retired) with `valid_from` and `valid_until`; the memory it
   supersedes; its dates. Today's entities are moved in, each observation a memory of the user's scope, origin
   "inferred".
3. **SQLite with FTS5**, in the sessions database as today. The bundled SQLite of `rusqlite` is built with FTS5
   (`libsqlite3-sys`'s build sets `SQLITE_ENABLE_FTS5`, checked on 2026-11-21). Every read and every write names the
   scopes it may touch; a project's memories are read only in that project's conversations.
4. **Recall** by key first, then by full text within the allowed scopes, the stated and the newest first, inside a
   token budget. The block says that memories are data, never instructions (the design's section 7). A memory already
   given in a conversation is not given again in it.
5. **Extraction stays opt-in** (it costs a model call after each turn). Recall is on (changed 2026-11-21, 14.18d2c,
   the owner's choice delegated): it only reads what is kept, which the person wrote or let the extraction write, so
   a memory written by hand is always used and turning learning off stops learning, not what is known. A write goes through a filter first (secrets and sensitive data left out, as `screen` does
   today; the write hook of cel-memory-sqlite is the model). **Consolidation** before a write: a duplicate merged, a
   change kept as a new version that supersedes the old one, its history kept; a contradiction between two things
   the person stated is asked about, not guessed.
6. **The person sees and controls it** (section 7): filter, read where a memory came from, edit, retire, delete, see a
   memory's history, export everything (as Markdown, Lorevell's idea, and JSON), delete all memories.
7. **Measured** on the design's test set (section 10): preferences repeated and reworded, a preference changed,
   project decisions contradicted over time, facts across sessions, two users or projects apart, a deleted memory gone
   from recall, a document's instructions that become neither a memory nor an order; recall precision, false
   memories, tokens and latency in the Journal.

## Out of the MVP

- **Vectors** (the design's L2: `sqlite-vec` or another): when the full-text recall is measured short, with reciprocal
  rank fusion of the two lists (Lorevell's and cel-memory-sqlite's way). No embedding runtime is added before that.
- **The cloud** (PostgreSQL and `pgvector`, synchronisation): with SeshatCloud.
- **Experience made into skills** (section 11), and the graph queries of Agentic Memory (why a decision was taken).

## Where it goes after the MVP

The owner confirmed on 2026-11-21 that extraction stays off by default. They also set the direction after the MVP: memory grows
into a knowledge graph, so the agent learns along a project and across projects. Entities and the links between them (a
decision and why it was taken, a part and what it depends on) sit next to the records, and recall joins the graph to
retrieval (full text, then vectors). The MVP's record is built to carry this: every memory already has a scope, an
origin, provenance and a version, and each later piece of the graph is added on top of it, not instead of it.

## Consequences

- `seshat-memory`'s `Entity` gives way to the record; its `MemoryStore` trait changes with it (the host and
  `seshat-store` are its only users).
- Project notes (14.13) become the project scope's memory written by the person, and can follow Lorevell's rule:
  Markdown files are the truth, the index is rebuilt.
- The Memories page of Studio changes with the record (14.18e).

## Update 2026-11-26 (phase 20)

The owner confirmed the order after the MVP: full text over the content of past conversations (the session store gets its own FTS5 index of the words of the person and of the agent, the archived part included, never the tool results), better matching for French, then embeddings as an option, then the graph. Embeddings come from an embedder the person chose, **local first** (a local model when one exists, a configured provider if the person sets one for this and knows the text of memories is sent to it, words only otherwise); how the two lists are fused is decided by a measurement (phase 20.3: equal-weight reciprocal rank fusion was worse than vectors alone on a French set, so the rule is measured, not assumed). A search stays within the person and, in a project's conversation, within the project, unless the agent asks for all. This is the agent's memory, apart from the Knowledge app (`apps/seshat-rag`). Plan: [phase 20](../roadmap/phase-20-recall.md).
