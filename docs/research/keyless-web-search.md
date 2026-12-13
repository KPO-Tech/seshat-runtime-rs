# Web search without a key: trial (14.10j1)

2026-11-20, on the owner's machine (Windows 11, a home connection). The question: can `web_search` work on a fresh
install with no key and nothing to deploy, light and fast, by asking several search engines ourselves, as Python's
`ddgs` (and its Rust port `websearch-rs`) does?

**Short answer: not by reading the engines' result pages.** The general engines that answer a plain HTTP client
block it after a handful of queries, for a long time, and the block is on the machine's address, so a real browser
does not get past it either. The official keyless APIs work and are fast, but each covers one kind of question.

## Method

A throwaway probe outside the repository (`reqwest` 0.12.28 on rustls, the client `EgressClient` wraps), thirty
queries of eleven kinds (code, a library's option, news, a definition, a person, a place, a how-to, a live value, an
opinion; French and English), sent to four engines at once, one query a second. Then the engines that refused were
asked through a headless Edge (`--dump-dom`), the official keyless APIs were asked once each, DuckDuckGo was asked
again at one query every five seconds after its block lifted, and its and Brave's recovery was watched every three
minutes.

## Result pages over plain HTTP

| Engine | Answered with results | Time | How it stopped |
|---|---|---|---|
| DuckDuckGo (`html.duckduckgo.com/html`) | 13 of 30 | 0.55 to 0.8 s | from the 14th query, `202` and its "anomaly" page; lifted after 5 to 10 minutes; then, at one query every five seconds, blocked again from the **2nd** query (29 of 30 refused) |
| Brave (`search.brave.com`) | 7 of 30 | 0.7 to 0.9 s | from the 8th query, `429` and a captcha; still refused at the last check, about 50 minutes later (checked every three minutes) |
| Bing (`www.bing.com/search`) | 30 of 30 | 0.15 to 0.5 s | never refused, but **answers the wrong query**: mostly the first word only ("tokio select macro example" gives Tokyo, "Ada Lovelace" a car rental, "Linus Torvalds biography" a classifieds site); right only for a few French queries. The same in a real Edge, so it is not our client. `ddgs` disables Bing for text search too |
| Wikipedia API, browser user agent | 10 of 30 then 3 more | 0.25 to 0.5 s | `429` from the 11th query to the 27th: its policy asks for a user agent that names the tool |
| Wikipedia API, honest user agent (`Seshat/0.1 (…)`) | 30 of 30 | 0.25 to 0.5 s | none |
| Mojeek, Startpage, DuckDuckGo lite, Yahoo | 0 (first look with `curl`) | | a captcha, a bot check, a bot page, an error 500 at the first query |

The first results, read by hand, were relevant for DuckDuckGo and Brave while they answered (for "rust async http
client": reqwest's docs and repository, surf, comparisons), and for Wikipedia on definitions, people and places
(little on code: one to three hits for the code queries).

**Through a real browser** (headless Edge, a fresh profile), once the address was flagged: Brave showed its captcha,
DuckDuckGo its anomaly page, Bing the same wrong results. A browser is no way back.

## Official keyless APIs (one query each)

| API | Time | Results | Limit |
|---|---|---|---|
| Stack Exchange (`api.stackexchange.com/2.3/search/advanced`, Stack Overflow) | 0.2 s | exact for code ("Tokio select macro conditions and arm evaluation"…) | 300 requests a day per address without a key |
| DuckDuckGo instant answers (`api.duckduckgo.com`) | 0.2 s | an abstract and its source for an entity (Ada Lovelace from Wikipedia) | not a web search: entities and definitions only |
| Wikipedia search API | 0.3 s | encyclopedic | a user agent naming the tool |
| Hacker News through Algolia (`hn.algolia.com/api/v1`) | 0.7 to 0.9 s | technology news (by relevance unless sorted by date) | generous |
| Marginalia (`api.marginalia.nu/public`) | 0.3 s, once over 10 s | relevant on technical queries, a small independent index | a shared public quota |
| Mwmbl (`api.mwmbl.org`) | 0.2 s | weak (Python's aiohttp for a Rust query) | small index |

## What this means

- **No reliable general web search without a key from the person's own address.** Reading result pages works for a
  few queries, then the engine blocks the address for minutes (DuckDuckGo) or close to an hour and more (Brave), and the blocks get
  stricter. An agent searches in bursts (several queries a turn), so it would hit them in its first session. Imitating
  a browser's TLS (what `websearch-rs` does) or a real browser does not lift a block on the address; it only delays
  the first one, and it works against the engines' own rules.
- **What works without a key is specialized**: Wikipedia and DuckDuckGo's instant answers (definitions, people,
  places), Stack Exchange (code, 300 a day), Hacker News (technology news), Marginalia (technical pages). Nothing
  without a key covers current general news, weather, prices or the whole web reliably.
- Every keyed provider already in the host has a free tier (Tavily, Brave's API, LangSearch, Jina), and SearXNG covers
  the self-hosted case.

## Options for 14.10j2 (to decide with the owner)

1. **A keyless provider of official APIs only**: Wikipedia, DuckDuckGo instant answers, Stack Exchange, Hacker News,
   Marginalia, asked at once and merged by reciprocal rank, on by default and last after any keyed provider. Honest
   about what it covers (the tool's answer says it searched these sources, not the whole web). Reliable, fast, no
   scraping.
2. **The same, plus DuckDuckGo's result page as a best effort**: used while it answers, left out for an hour after its
   first refusal. Gains general results for the first queries of a session; adds scraping and its fragility.
3. **Make a free key one click away instead**: the first search without a provider tells the person which free tier to
   take and where (and the page links to it), keeping the general web search keyed.

Options 1 and 3 go together: the keyless sources answer at once, and the page points to a free key for the general
web.
