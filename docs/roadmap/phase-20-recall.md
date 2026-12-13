# Phase 20 — Recall across conversations (the memory's search)

**Status:** 20.0 to 20.3 done (2026-11-26): words, French, and meaning for the memory records; the conversations' passages are not embedded yet; 20.4 (links) later.

## Why

The agent forgets what an earlier conversation found. A long study (the West Africa real-estate one) is done in several
sessions, and the next one cannot ask "what did we conclude about land titles in Senegal?". Three things exist and one
is missing:

- the memory records (ADR 0012) are searched by full text (FTS5, `bm25`, accents folded) and recalled into a new
  conversation;
- the sessions are searched by **title only** (`search_title`);
- **missing:** the content of past conversations (what the person asked, what the agent answered, and what compaction
  archived) cannot be searched, by the agent or by the person.

This is **not** `apps/seshat-rag` (the Knowledge app: documents imported in bulk, OCR, collections, cited answers). That
app is for a person's documents. This phase is for **the agent's own memory**: small, growing by itself, answering "what do I
already know", through tools of the agent and almost no screen. The two may share an index engine later; nothing here is
built to be general before that day.

## Decisions (owner, 2026-11-26)

1. **Base first, in this order:** full text over past conversations, then better matching for French, then meaning
   (embeddings) as an option, then the graph of links between memories (later, if it proves worth it).
2. **Embeddings come from a source the person chose, local first:** a local model (Ollama today, `seshat-embed` later), or a
   configured provider that offers an embeddings endpoint (the owner's correction, 2026-11-26: not Ollama alone); without
   either, the search stays on words. The default is local: the memories are the person's private notes, so a cloud
   provider is used only when the person has set it for this, and the settings say that the text of memories is sent to it.
   The code sees an `Embedder` (texts in, vectors out) and knows nothing of where it runs. How the lists are fused is
   decided by the measurement below, not by the first rule that comes to mind.
3. **What is indexed of a conversation:** the words of the person and of the agent (not the tool results, which are
   bulky), the archived part after a compaction included. A summary kept as a durable memory is the extraction's job
   (ADR 0012, opt-in), not a second mechanism.
4. **Who sees what:** a search stays within the person; in a conversation that belongs to a project it stays in that
   project (and the conversations of no project), unless the agent asks for `scope: all`.
5. **The graph** (connections between memories rather than whole texts) comes after, as ADR 0012 says: entities and
   links next to the records, recall joining graph and retrieval. Not designed here.

## Steps

- [x] **20.1 Full text over past conversations.** An FTS5 table of the words of each message (user and assistant, live and
  archived), kept by the SQLite session store as messages are written and rebuilt for the sessions that already exist; a
  `search` method on the session store (default: nothing found, for stores without it); the agent's tool
  `session_search` (query, optional `scope`, limit) answering with the conversation, the place in it and a short passage;
  never the conversation the agent is in. Exit: a word said in one conversation is found from another; a deleted or
  compacted conversation stays consistent; the scope rule holds; tests offline.
- [x] **20.2 Words in French.** FTS5's `porter` stemmer is English: `terrain` and `terrains`, `acheter` and `achète` are
  different terms. Matching by prefix on the stem of longer words (and the accent folding already there) for both the
  memory records and 20.1. Exit: a small French set (plurals, conjugations, accents) found by both searches, measured
  before and after.
- [x] **20.3 Meaning (optional).** An embedding of each memory record and, later, of the conversation passages, from a local
  model when one is configured; a vector search fused with the full-text list by reciprocal rank fusion; off without a
  model. Needs the embedding model to be chosen and measured (French quality, size, speed). Exit set when started.
- [ ] **20.4 Links between memories.** Later, after 20.3 and a look at what the flat records lack in real use.

## Journal

| Date | Step | What was done and learned |
|---|---|---|
| 2026-11-26 | 20.0 | Read the stores. Memory records already use FTS5 with `bm25` (`memory_text`, `porter unicode61 remove_diacritics 2`); the word counting of `MemoryRecords` is only the in-process version for tests. Sessions are searched by title only. No embedding provider exists in the host (`seshat-local` has Ollama's `/api/embed`; `seshat-embed` is phase 15.6). Plan and decisions written. |
| 2026-11-26 | 20.1 | `message_search` (FTS5, `porter unicode61 remove_diacritics 2`) in the sessions database, schema version 8: the row id is `session << 25 | archived << 24 | position`, so a session's rows are deleted by range, not by scan, and nothing else is stored. Kept by `append`, `replace` (compaction: live and archived parts) and `delete`; sessions that already exist are indexed when an older database opens. `SessionStore::search` (default: nothing; `MemoryStore` scans) and `MessageHit`. Tool `session_search` (query, `scope` project or all, limit up to 12): never the current conversation, project scope by default in a project's conversation, tool results not indexed. 8 store tests (found from another conversation, ranking, tool results left out, compaction and rewrite leave no stale row, delete, old database rebuilt, French) and 3 tool tests. Real trial with glm-4.6: one conversation on the risks of buying land at Diamniadio, then another asked, with other words, what had been concluded: it called `session_search` (nine times: it iterated), found that conversation and two earlier ones on land risks in Senegal, and answered from them. |
| 2026-11-26 | 20.2 | FTS5's stemmer is English, so a word of six letters or more is also matched as the prefix (4 to 5 letters) of its stem, in one helper used by the memory records and by the conversations: `terrain` finds `terrains`, `acheter` finds `acheté`, `achète` and `achetons`, `propriétaire` finds `propriétaires`, `francais` finds `français`. The cost is precision (`terra*` also reaches `terrasse`): the exact term is quoted beside it and `bm25` ranks the exact ones first. 1 memory test and the French conversation test pass. Not measured on a larger French set yet. |
| 2026-11-26 | 20.1b | The real trial called `session_search` nine times. The first result was the person's *question* (it holds every word) with a 28-token extract, never the answer, so the model reworded the query again and again. Corrected: at most two passages per conversation (the others are not crowded out), a 64-token extract, the description says one search is usually enough, and a new tool `session_read` (conversation id, message number, count; the project rule applies; the current conversation refused) to read the answer after a question that was found. Replayed: one `session_search` and two `session_read`. 2 more tests. |
| 2026-11-26 | 20.3 measure | **Set:** `crates/seshat-store/tests/data/recall-fr.json`, 50 French documents (memories and passages, 10 of them far from the questions) and 51 questions: 38 reworded without a content word in common (hard), 7 close, 6 exact names or figures. **Script:** `scripts/measure-recall.py` (full text as the host does it, vectors from an Ollama model by cosine, and fusions). Ollama 0.40, Windows, CPU/GPU as the machine has. Right document in the first 5 (R@5), first (R@1), mean reciprocal rank (MRR):

| Search | R@1 | R@5 | MRR | Hard R@5 | Warm: 50 docs, one query | Size, dims |
|---|---|---|---|---|---|---|
| Full text (the host today) | 0.49 | 0.71 | 0.58 | 0.61 | n/a | n/a |
| `embeddinggemma-2` (prefixes `title: none \| text:` and `task: search result \| query:`) | 0.90 | 0.98 | 0.93 | 0.97 | 1.4 s, 31 ms | 1.3 GB, 768 |
| `qwen3-embedding:0.6b` (no instruction) | 0.92 | 0.94 | 0.94 | 0.92 | 1.9 s, 35 ms | 639 MB, 1024 |
| `bge-m3` | 0.94 | 1.00 | 0.96 | 1.00 | 5.5 s, 71 ms | 1.2 GB, 1024 |

**Learned:** (1) any of the three lifts R@5 from 0.71 to 0.94-1.00; the full text only wins by never being wrong on a shared word, which the vectors also get. (2) The three models are within a few points of each other on 51 questions (one question is two points): the set cannot rank them, only `bge-m3`'s perfect R@5 and the lightness of `qwen3-embedding:0.6b` are worth keeping. (3) **Fusing with equal weights is worse than vectors alone** (R@5 0.82-0.86, MRR 0.71-0.73) because the full-text list is long and its top is often wrong on a reworded question; weighting the vectors 3 to 1 with k=10 gets back to R@5 0.96-0.98 but not R@1. (4) Dropping the French stop words from the full-text query does not help (R@1 falls): its limit is the words that differ, not the noise. (5) Putting first the documents that hold *every* content word of the question, then the vector order, is harmless (same numbers) and keeps the exact match safe when a corpus is larger and the vectors blur two close names; it cannot be shown to help on 50 documents. (6) The first call of a model after a pause costs 15 s to 150 s (the load), the index of a memory 30 to 110 ms: embed a memory when it is written, not when it is searched. Not measured: a cloud provider (it needs a key used from the host, which the `Embedder` will allow), more than 50 documents, longer passages of conversations. |
| 2026-11-26 | 20.3 build | **`seshat-embed`** (new crate): `Embedder` (texts in, vectors out, a model name), `OllamaEmbedder` (over the existing `OllamaEngine::embed`), `OpenAiEmbedder` (any `POST {base}/embeddings`: OpenAI, Z.AI, vLLM, llama.cpp server), per-model `Prefixes` (embeddinggemma, nomic, e5; none for bge-m3, qwen3 and OpenAI's), `cosine`, vector bytes; every call through the egress client. 6 tests against a local fake server (key and prefixes sent, vectors reordered by index, 401 and miscounts reported). Along the way `seshat-local` could not be built with the `ollama` feature alone (its `huggingface` module was not gated): fixed. **Store:** `memory_vectors` (a vector per record and model, a BLOB, `ON DELETE CASCADE`, dropped by a trigger when the words of a record change) and three defaulted methods on `Memories` (`put_vector`, `vectors`, `without_vector`): a store with none keeps working. **Host:** the preference `embedding_model` (`{provider, model}`, null by default: words only); `Semantic` wraps the memory store, so recall, `memory_search`/`memory_save`, the extraction and the by-hand writes all gain it: a write also keeps the vector, a search embeds a few missing memories first (at most 16, at most 4 s) and then looks by meaning (the nearest, only those at least 2.5 standard deviations above the mean score of the scope, at least 8 vectors to compare, else words), completes with the words after it, and falls back to the words when the embedder fails. **Measured to choose the rule:** the cosine of the right memory (bge-m3: 0.41 to 0.79, median 0.59) and of the best answer to an unrelated question (0.33 to 0.48) overlap, so no fixed floor works, and even the z-score does not separate them cleanly (right: median 3.4, p10 2.5; unrelated best: median 2.8 to 3.1, max 3.3 to 3.8): about half of off-topic questions still get their nearest memory, bounded by the recall's character budget; this is a known limit. 5 tests of `Semantic` with a deterministic fake embedder (meaning without a shared word, the words complete and the memories written before the embedder are embedded at search, too few vectors or a server down fall back to words, a retired memory is not found). **Real trial:** Ollama `bge-m3`, ten French memories written through the API (vectorised on write), glm-4.6 asked two reworded questions through `memory_search`: both found the right memories first (double vente and bornage for a lotissement; the notary's fees for the ministerial officer). Not done: the settings page for the model (the preference is set through the API), a provider test with a key, vectors for the conversations' passages, an index of memories written before the embedder is chosen beyond 16 per search (it fills up over searches). |
| 2026-11-26 | 20.3b settings card | **Route** `POST /settings/embedding/check` (`{provider, model_id}` in, `{ok, dims, millis}` out; `Host::check_embedder`, which shares `build_embedder` with the search): it asks the model for the vector of a short text, so a wrong choice is seen at once instead of the search quietly staying on words. Errors say why (no such provider, a kind with no embeddings, no key, the engine's own message). **Page:** a card "Search by meaning" in Settings, Memories (`EmbeddingCard.tsx`, pure rules in `embeddingSettings.ts`): the provider (None, a local Ollama, or any provider that can answer; a sign-in account is left out), the model (a free field with proposals: `bge-m3`, `qwen3-embedding:0.6b`, `embeddinggemma`, `nomic-embed-text` for a local one, `text-embedding-3-small`, `text-embedding-3-large`, `embedding-3` for a hosted one), "Test and use" (the choice is saved only when the test answers), "Turn off", and a warning in red when the provider is not on this machine: the text of the memories and of the questions is sent to it. English and French. 1 route test (missing parts, unknown provider, a fake OpenAI-style server answering one vector of three numbers, the preference kept and cleared), 5 page tests (113 in all); typecheck clean. **Checked in the browser against a real host with Ollama:** the card shows, choosing Ollama and typing `bge-m3` then "Test and use" says "vectors of 1024 numbers, 483 ms" and keeps it; a model that does not exist shows Ollama's own "model not found" and leaves the saved choice as it was; "Turn off" clears it. The first call after a pause took 19.6 s (the model loading): the test shows that cost once. Not checked: the dark theme and a narrow window, a hosted provider with a key, the page in the real window.

