# Sources probed for the keyless search (2026-12-02)

One request each from a Windows machine on a home connection, with a browser-like `User-Agent`. The raw answers were
kept in `tmp/probes/` (not versioned). **The status of a site changes with the address it is asked from and with how
often it was asked that day**; this is a snapshot, not a guarantee.

## Integrated (14.10v, 14.10w)

| Source | Kind | Asked when | Answer |
|---|---|---|---|
| Bing News RSS | news | `kind: news` | 200, 0.2 s, dated press articles |
| crates.io | Rust crates | the words `rust`, `cargo`, `crate` | 200 JSON, 0.5 s |
| npm | JavaScript packages | `npm`, `node`, `javascript`, `react`, `package`... | 200 JSON, 0.7 s |
| MDN | web platform docs | `javascript`, `css`, `html`, `dom`, `http`, `cors`... | 200 JSON, 0.3 s |
| GitHub (repositories) | code | `github`, `repo`, `library`, `framework`... | 200 JSON, 0.7 s; 10 requests a minute without a key |
| Hugging Face | ML models | `model`, `dataset`, `embedding`, `llm`... | 200 JSON, 0.2 s |
| Open Library | books | `book`, `livre`, `isbn`, `author`... | 200 JSON, but 2 s to 20 s |

**Brave Search** is now integrated too (14.10y): its page, then each link's check page for the real address; `429` after heavy probing the same day.

## Blocked or limited from this address, not fixable by code

- **DuckDuckGo** (HTML and Lite): HTTP 202 with the "anomaly" challenge page. **Mojeek**: a captcha page. Both answered
  in earlier sessions; this machine asked them hundreds of times while measuring on 2026-12-01 and 2026-12-02. The
  honest remedy is to ask less (the host already rests a blocked source for an hour) and to wait. Passing the
  challenge is not something the tool does.
- **GDELT**: HTTP 429 "one request every 5 seconds", after about 11 s. The tool now keeps a gap of 6 s between two
  requests to it and rests it two minutes after a 429 (was an hour).

## Reachable but not integrated

- **Google News RSS**: answers fast (0.6 s, 100 items), but every link is a `news.google.com/rss/articles/...` token
  that needs a second request to resolve, and `web_fetch` cannot follow it. Revisit if the token can be decoded.
- **Mwmbl** (own small index, JSON): 200, 1.9 KB for a query, very thin. **Wiby**: retro-web index, HTML, thin.
- **Yahoo News** (HTML, no RSS honoured): 200; not needed now that Bing News answers.
- **Docker Hub**, **dev.to**, **Internet Archive**, **PyPI** (simple index only, no search): answer, but nothing in the
  questions measured needs them yet. Cheap to add the same way as the six above.

## Refused or behind a challenge

Yahoo web (bot verification redirect), Startpage, Lobsters and a public SearXNG (proof-of-work page "Anubis"), Qwant
(403), Ecosia (403), Reddit JSON (403), Yandex (302 to a captcha), Wikidata and Wikinews from the API without a
descriptive `User-Agent` (429), Nominatim (629), Stract (404), Marginalia (no answer in 20 s).

## Scholarly track (14.10x, same day)

| Source | Answer | Notes |
|---|---|---|
| arXiv | its **search page** (HTML), 3 s | the API answered `403` from this address whatever the `User-Agent`; each hit carries the PDF address |
| Europe PMC | JSON, 3 s to 8 s | life sciences, PubMed, preprints; open PDFs when it has one; waited for 15 s |
| HAL | JSON, 0.2 s to 9 s | the French open archive; full text address in `fileMain_s`; waited for 15 s |
| DOAJ | JSON, 0.2 s | open-access journals |
| OpenAlex (already in) | JSON | now also gives the open full text (`best_oa_location.pdf_url`, else `open_access.oa_url`) |

Left out: **Semantic Scholar** (429 "too many requests" without a key: a shared pool), **CORE** (429, a key is needed),
**PubMed** E-utilities (answers ids only, a second request gives the records; Europe PMC covers PubMed), **bioRxiv**
(a date-range feed, no search), **Unpaywall** (asks for an e-mail address of the user: not sent without their word).

Reading what a search finds: a "Full text (PDF)" address in a result goes to `web_fetch`, which reads a PDF by pages and
by `find`; read live on 2026-12-02: arXiv 2005.11401, 19 pages, the abstract and the pages around `knowledge-intensive`.

## Later, as the owner asked: finance, management, investment

Real estate, listed markets, private equity, company data. Candidates to probe (none tried yet): SEC EDGAR full-text
search and company filings, FRED and the ECB data portal, the World Bank and IMF data APIs, Banque de France and INSEE
series, data.gouv.fr (property transactions `DVF`), the AMF and company registers (Companies House, Pappers, OpenCorporates,
GLEIF), and the news side through the Bing News feed already in. Many give figures, not pages: they may want a tool
of their own (a series, a filing) rather than a place among the search sources.
