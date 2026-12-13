"""Measures how well full text, meaning (an embedding model) and the two fused find the right memory for a French question.

Usage: python scripts/measure-recall.py fts | <ollama model> [prefix style: none|gemma|qwen]
The full-text side reproduces what the host does (FTS5 `porter unicode61 remove_diacritics 2`, bm25, the words as terms and a
long word also as the prefix of its stem)."""
import json
import re
import sqlite3
import sys
import time
import urllib.request

import os
SET = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'crates', 'seshat-agent-store', 'tests', 'data', 'recall-fr.json')
data = json.load(open(SET, encoding='utf-8'))
DOCS = data['documents']
QUERIES = data['queries']


def words(text):
    out = []
    for w in re.split(r'[^\w]+', text.lower()):
        if len(w) >= 2 and w not in out and not w.isspace() and '_' not in w:
            out.append(w)
    return out


STOP = set("""le la les un une des du de d l au aux et ou a à en dans sur sous par pour avec sans se sa son ses ce cet cette ces leur leurs
qui que quoi dont où quel quelle quels quelles quand comment pourquoi combien est sont etre être a ont avoir faut fait faire doit dois
dit y il elle ils elles on nous vous je tu me te lui ne pas plus ni si ainsi donc car mais comme entre vers chez the of and to in is are for a an on with""".split())


def keep(ws):
    import os
    if not os.environ.get('STOP'):  # the host does not drop stop words: set STOP=1 to try it
        return ws
    kept = [w for w in ws if w not in STOP]
    return kept or ws


def terms(ws):
    ws = keep(ws)
    parts = []
    for w in ws:
        n = len(w)
        if n >= 6:
            stem = w[:min(max(n - 2, 4), 5)]
            parts.append('"%s" OR "%s"*' % (w, stem))
        else:
            parts.append('"%s"' % w)
    return ' OR '.join(parts)


def fts_ranking():
    db = sqlite3.connect(':memory:')
    db.execute("CREATE VIRTUAL TABLE t USING fts5(text, tokenize='porter unicode61 remove_diacritics 2')")
    ids = []
    for i, d in enumerate(DOCS):
        db.execute('INSERT INTO t(rowid, text) VALUES (?, ?)', (i + 1, d['text']))
        ids.append(d['id'])
    ranks = {}
    for q in QUERIES:
        ws = words(q['text'])
        rows = db.execute('SELECT rowid FROM t WHERE t MATCH ? ORDER BY bm25(t) LIMIT 20', (terms(ws),)).fetchall()
        ranks[q['id']] = [ids[r[0] - 1] for r in rows]
    return ranks


def and_hits():
    """Documents that hold every content word of the question (each word or its stem prefix): a strong, precise match."""
    db = sqlite3.connect(':memory:')
    db.execute("CREATE VIRTUAL TABLE t USING fts5(text, tokenize='porter unicode61 remove_diacritics 2')")
    ids = []
    for i, d in enumerate(DOCS):
        db.execute('INSERT INTO t(rowid, text) VALUES (?, ?)', (i + 1, d['text']))
        ids.append(d['id'])
    out = {}
    for q in QUERIES:
        ws = keep(words(q['text']))
        parts = []
        for w in ws:
            n = len(w)
            parts.append('("%s" OR "%s"*)' % (w, w[:min(max(n - 2, 4), 5)]) if n >= 6 else '"%s"' % w)
        rows = db.execute('SELECT rowid FROM t WHERE t MATCH ? ORDER BY bm25(t) LIMIT 5', (' AND '.join(parts),)).fetchall() if parts else []
        out[q['id']] = [ids[r[0] - 1] for r in rows]
    return out


def boosted(vec, strong):
    out = {}
    for q in QUERIES:
        first = [d for d in vec[q['id']] if d in strong[q['id']]]
        out[q['id']] = first + [d for d in vec[q['id']] if d not in first]
    return out


def embed(model, texts):
    body = json.dumps({'model': model, 'input': texts}).encode()
    req = urllib.request.Request('http://127.0.0.1:11434/api/embed', data=body, headers={'Content-Type': 'application/json'})
    return json.load(urllib.request.urlopen(req, timeout=600))['embeddings']


def cosine(a, b):
    num = sum(x * y for x, y in zip(a, b))
    da = sum(x * x for x in a) ** 0.5
    db = sum(y * y for y in b) ** 0.5
    return num / (da * db) if da and db else 0.0


def vector_ranking(model, style):
    doc_prefix, query_prefix = '', ''
    if style == 'gemma':
        doc_prefix, query_prefix = 'title: none | text: ', 'task: search result | query: '
    elif style == 'qwen':
        query_prefix = 'Instruct: Given a French question, retrieve the stored note that answers it\nQuery: '
    start = time.time()
    doc_vectors = embed(model, [doc_prefix + d['text'] for d in DOCS])
    index_seconds = time.time() - start
    ranks = {}
    latencies = []
    for q in QUERIES:
        t = time.time()
        qv = embed(model, [query_prefix + q['text']])[0]
        latencies.append(time.time() - t)
        scored = sorted(((cosine(qv, dv), DOCS[i]['id']) for i, dv in enumerate(doc_vectors)), reverse=True)
        ranks[q['id']] = [d for _, d in scored[:20]]
    return ranks, index_seconds, sum(latencies) / len(latencies), len(doc_vectors[0])


def rrf(a, b, k=60, wa=1.0, wb=1.0):
    out = {}
    for q in QUERIES:
        score = {}
        for weight, ranking in ((wa, a[q['id']]), (wb, b[q['id']])):
            for pos, d in enumerate(ranking):
                score[d] = score.get(d, 0.0) + weight / (k + pos + 1)
        out[q['id']] = [d for d, _ in sorted(score.items(), key=lambda kv: -kv[1])]
    return out


def metrics(ranks, only=None):
    hits1 = hits5 = rr = n = 0
    for q in QUERIES:
        if only is not None and q['hard'] != only:
            continue
        n += 1
        r = ranks[q['id']]
        if q['gold'] in r:
            pos = r.index(q['gold']) + 1
            hits1 += pos == 1
            hits5 += pos <= 5
            rr += 1.0 / pos
    return {'n': n, 'R@1': round(hits1 / n, 3), 'R@5': round(hits5 / n, 3), 'MRR': round(rr / n, 3)}


def show(label, ranks):
    print('%-34s all %s | hard %s | easy %s' % (label, metrics(ranks), metrics(ranks, True)['R@5'], metrics(ranks, False)['R@5']))


mode = sys.argv[1]
fts = fts_ranking()
if mode == 'fts':
    show('full text (what the host does)', fts)
else:
    style = sys.argv[2] if len(sys.argv) > 2 else 'none'
    vec, index_s, query_s, dims = vector_ranking(mode, style)
    print('%s [prefix %s] dims=%d index %d docs in %.1fs, query %.0f ms' % (mode, style, dims, len(DOCS), index_s, query_s * 1000))
    show('  full text', fts)
    show('  vectors only', vec)
    show('  vectors + all-words boost', boosted(vec, and_hits()))
    show('  fused RRF 1:1', rrf(fts, vec))
    show('  fused RRF text 1 : vectors 2', rrf(fts, vec, wa=1.0, wb=2.0))
    show('  fused RRF text 1 : vectors 3', rrf(fts, vec, wa=1.0, wb=3.0))
    show('  fused RRF k=10 text 1 : vec 3', rrf(fts, vec, k=10, wa=1.0, wb=3.0))
