# Seshat RAG (Knowledge)

**Status: not started.** This folder holds the place of the app; there is no code and no roadmap phase for it yet.

The Knowledge application of Seshat: a person's documents turned into collections that agents can search and cite.
[ADR 0008](../../docs/decisions/0008-host-and-rich-apps-on-tauri.md) keeps it **apart from Seshat Studio**: the desktop
app is the chat and code areas, Knowledge is its own app with its own backend.

## What it is for

- **Import** documents from a folder or a file picker (PDF, Office, text, images), later from connectors.
- **Extract** their content: text, tables, headings, scanned pages through OCR.
- **Index** them into collections: chunks, embeddings, a full-text index, kept on this machine by default.
- **Search** a collection (hybrid: words and meaning, then reranking) and **answer** from it, with the passages cited.
- **Serve** the collections to the other apps: Seshat Studio asks a collection through an authorized API instead of
  holding a copy of the index.

## How it will be built

The same way as Studio: a Rust backend built on the crates of this repository, and a frontend taken from the Knowledge
screens of the current SeshatOS rather than rewritten.

- **Engine pieces** go into library crates, each created by the step that first needs it: embeddings and reranking in
  `seshat-model-embed` (planned in [phase 15](../../docs/roadmap/phase-15-models-and-downloads.md), 15.6), document reading
  next to the `read_file` tools of `seshat-agent-tools`, the index in its own crate.
- **What it learns from** (paths from the repository root, as in `AGENTS.md`): the Go runtime and SeshatOS
  (`../../seshat/seshat-runtime`, `../../seshat/SeshatOS`: corpora, sources, folder plans, embedder and reranker
  settings) and the benchmark material in `../../seshat/rag-testpack`. As
  everywhere here: read to learn, never copied as a whole, never changed from here.
- **Local first:** extraction, indexing and search run on the machine. Shared collections and organizations belong to
  the SeshatOS platform and SeshatCloud, behind traits like those of `seshat-host`.

## Before any code

A roadmap phase (or an ADR for the lasting choices: the index, the embedding models, the API Studio calls), as
[AGENTS.md](../../AGENTS.md) requires. Nothing is built here before that plan exists.
