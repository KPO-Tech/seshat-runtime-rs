# Phase 16 — Session titles on a small local model

The first words of the first message give a session its title at once (`titles.rs`). This phase lets a small model on
the machine give a better one a moment later. Three models only, each a few hundred megabytes, so it runs on a small
processor and leaves the graphics card to the chat.

## Decisions

- **Three models made for this one job**, not general small ones: each was trained to turn a first message into a
  title. Chosen on 2026-11-16 by running them on seven first messages in English and French (code, mail, travel):
  Chat Titles 230M (`OleFranz/Chat-Titles-230M-GGUF`, Q8_0, 247 MB, many languages, but answers in English to short
  French messages), BananaMind Title 350M (`mradermacher/BananaMind-Title-1.0-GGUF`, Q4_K_M, 229 MB, LFM Open
  License: read it before shipping, needs its own prompt format or it rambles), Little Titles 0.8B
  (`acon96/Little-Titles-GGUF`, Q4_K_M, 672 MB, best: follows the language of the message). Rejected: the general
  Gemma 3 270M, LFM2 350M and Qwen3 0.6B (copied examples or wrote sentences even with few-shot prompts), the two
  Supra models (base models, they answer the message instead of naming it), OpenWebUI's 270M (loops on emojis),
  Titlewen (only F16, 1.2 GB), Simplixity 0.8B (needs its own system prompt, English titles only).
- **Each model gets the format it was trained on** (`Style`): the message alone, or `Generate a short chat title.` /
  message / `Title:`. No system prompt, no examples.
- **At most five words** (`MAX_WORDS`); the reply is cut at the first line and cleaned (`<think>` block, quotes,
  label, `#`, closing punctuation).
- **Their own `llama-server`**, on port 8099, on the processor (`-ngl 0`), context 2048. It starts on the first title
  and stays up; it stops with the host, when its model is deleted or changed, or when titles are turned off. It does
  not touch the llama.cpp server of the Local models page (port 8080).
- **No new engine, no new downloader**: the models are downloaded by the downloads of 15.2 into the models folder, and
  `llama-server` is the one of 15.5 (the page offers the one-click install when it is missing).
- **Never in the way**: the title from the first words is set first. The model's title replaces it only if nobody
  renamed the session meanwhile. If there is no model, no engine, or anything fails, nothing changes and the page shows
  the reason.
- **On by default** (`titles_enabled`), but it does nothing until a model is downloaded.

## Interface

`GET/PUT /api/v1/titles` (state; `enabled`, `model`), `POST/DELETE /api/v1/titles/models/{id}` (download, delete),
`POST /api/v1/titles/test` (`{text}` → `{title}`).

## Steps

- 16.0 Host: the three models, the server, the title job, hook in the turn. Routes. The Titles page. **Done**
- [x] 16.0a A title written during a turn is kept: each writer of a session writes only its own part (done 2026-11-28;
  design below). Learned: a `replace` of a whole session is safe for its only writer; the same tests showed `SQLite`
  refusing an `append` ("database is locked", 16 runs of 100) when two openings of a file wrote at once. Format,
  clippy, 1,418 tests and the documentation of every crate but `seshat-web` green (its documentation has failed since
  `9b02c12`, left to that work). Seen the same day in Studio with a real model: "Always allow" on a command, and the
  written title stayed. A conversation whose title already
  went back keeps the first words until it is renamed.
- 16.1 Later: choose by measuring the three on real first messages in several languages; idle stop of the server;
  titles for sessions that already exist.

## 16.0a design

**The fault** (found by the owner, 2026-11-28; reproduced by a test). A conversation's title, written by the title
model during the first turn, went back to the first words of the question when the turn ended. `SessionStore::replace`
is the only way to change a stored session, and it writes all of it: transcript, archive, approvals, metadata. Whoever
calls it writes back everything it read earlier:

| Writer | Reads | Writes later | What it can lose |
|---|---|---|---|
| A run, after "Always allow" or a compaction | at the start of the turn | the whole session | a title, a pin, a project changed during the turn |
| The host's metadata edits (rename, pin, project, figures, last stop) | just before | the whole session | a message appended in between; another metadata edit |
| Compaction asked by the person, "ask again" | before the summary is written | the whole session | a rename made meanwhile |

The first row is the one reproduced; the others are read from the code.

**The change**: three writes on `SessionStore`, one per part, each applied by the store in one step.

```rust
/// Sets the keys of `changes` in the metadata of `id`, and removes those whose value is `null`; the other keys, the
/// transcript, the archive and the approvals stay as they are. `false` when there is no such session.
fn update_metadata<'a>(&'a self, id: &'a SessionId, changes: Map<String, Value>) -> StoreFuture<'a, bool>;

/// Adds `tools` to those approved for the whole session `id`; nothing else changes.
fn approve<'a>(&'a self, id: &'a SessionId, tools: &'a BTreeSet<String>) -> StoreFuture<'a, ()>;

/// Replaces the transcript and the archive of `id`; its metadata and approvals stay as they are.
fn rewrite_transcript<'a>(
    &'a self,
    id: &'a SessionId,
    messages: &'a [Message],
    archived: &'a [Message],
) -> StoreFuture<'a, ()>;
```

- **No default implementation.** A default could only load and replace the whole session, which is the fault; the
  compiler then names every store to complete. All of them are in this repository (`MemoryStore`, `SqliteStore`, one in
  a test); `seshat-platform-rs` has none.
- **Who calls what.** The engine writes the transcript and the approvals: the repair at the start of a turn and a
  compaction call `rewrite_transcript`, approvals call `approve`; it never writes metadata. The host writes metadata
  with `update_metadata`, and its own compaction and "ask again" call `rewrite_transcript`.
- **`replace` stays** for a session with one writer (a sub-agent's, kept by `keep_child`), and says so in its
  documentation.
- **`SQLite`**: every write of a session takes the write lock at the start of its transaction, so two openings of the
  same file wait for each other (a transaction that reads, then asks for the lock, fails at once instead: `append` did).
  A metadata edit no longer rewrites the transcript or its search index.
- **Left as it is**: the title model reads the title, then renames; a rename by the person between the two, a few
  microseconds, is still overwritten.

**Exit**: the reproduction keeps the title after "Always allow" and after a compaction; on the three stores, each write
leaves the other parts alone and concurrent metadata edits and appends are all kept; a rename during a compaction asked
by the person is kept.
