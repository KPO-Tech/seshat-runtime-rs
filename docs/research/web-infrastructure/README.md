# Web infrastructure: research notes and frozen measurements

What was learned while building `seshat-web` (phase 14.10), kept in the repository so that a number quoted in the roadmap
or in a code comment can be checked. The working journal itself (plan, progress log, the three reference-project analyses,
benchmark protocol, architecture decisions, the 2026-12-01 audit) is written in French and still lives in the ignored
`tmp/research/` of the machine it was written on; this folder holds what the code and the roadmap point at.

| File | What it is |
|---|---|
| `audit-2026-12-02.md` | The audit of the web infrastructure against the owner's brief, and the order the fixes were done in (14.10n to 14.10t). |
| `data/after-live.txt`, `data/after-live2.txt`, `data/baseline-live.txt` | Raw output of `examples/keyless_probe.rs` on the real web (2026-11-28): what the keyless search returned before and after the off-subject filter. Cited by comments in `keyless.rs` and `query.rs`. |
| `data/real-results-*.json` | Frozen pools: what the keyless engines returned for the same eight queries on 2026-11-29, as written by `examples/real_qrels.rs run`. `before`, `before-filtered`, `half`, `strict` are the first pool (epoch 1795914573) under different filter rules, `real-results.json` is a second run, `after` and `after-cleaned` and `v3` are later runs (after title cleaning and entity decoding). |
| `data/real-qrels-*.json` | The judgements of those pools: 2 answers the query, 1 partial help, 0 another subject. **Made by the agent from title, address and snippet, not by a person and never from the page itself**: a reading, not a ground truth. A pair `real-results-X.json` and `real-qrels-X.json` is scored with `real_qrels score`. |
| `data/real-results-wide.json`, `data/real-qrels-wide.json` | The wide bench of 2026-12-02: 24 queries (many paraphrased, some in French), up to 20 results each with no relevance gate (`real_qrels run --unfiltered`), 371 judgements by the agent made before any semantic score was seen. The test bed of the semantic reranker (roadmap 14.10t). |

## Reproducing a number

```powershell
cargo run -p seshat-web --release --example real_qrels -- score docs/research/web-infrastructure/data/real-results-v3.json docs/research/web-infrastructure/data/real-qrels-v3.json
cargo run -p seshat-web --release --example real_qrels -- rerank docs/research/web-infrastructure/data/real-results-v3.json out.json 1.0
```

The BM25 gain of roadmap entry 14.10p (+0.012 to +0.016 nDCG@10) was measured on `real-results-after-cleaned.json` and
`real-results-v3.json` with their judgements. Eight queries and a few dozen judgements: read the direction, not the decimals.

## Not here

The three reference projects (OpenSERP, Reader, Wigolo) were cloned for reading and never added to the repository; their
commits are `0f9eefd2`, `2e535374` and `ba2070ae`. Wigolo is AGPL-3.0: ideas only, no code (see `docs/references.md`).

The semantic reranker of 14.10t is measured with `real_qrels semantic <results> <out> <ollama model> <weight>` (a local Ollama on 127.0.0.1:11434, feature `semantic`), then `real_qrels score <out> <qrels>`.
