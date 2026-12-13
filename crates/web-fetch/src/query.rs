//! Query processing for the keyless meta-search: what a query asks, in which language, and how well a result answers
//! it.
//!
//! Two jobs. First, read the query the way the model wrote it: whitespace flattened, the operators it knows
//! (`site:`, `filetype:`, `-word`, a quoted phrase) taken out and used as filters, its content words folded (lower case,
//! accents removed) so that `photosynthese` and `photosynthèse` meet. Second, score a result against those words, on its
//! title and its snippet, so that a result which only shares one common word with the question can be dropped instead of
//! filling the agent's context with an off-topic page.
//!
//! The score is deliberately lexical and explainable: no model, no download, it runs everywhere and it can be tested
//! with fixtures. It is a filter and a tie-breaker, not a ranker: the engines' own order, fused across independent
//! indexes, still decides.

/// The language a query reads as. It picks the engines' locale parameters and the Wikipedia asked.
use crate::text::decode_entities;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    /// French.
    Fr,
    /// Anything else, English by default (the engines' own default).
    En,
}

impl Language {
    /// The BCP-47 tag sent to an engine.
    #[must_use]
    pub fn tag(self) -> &'static str {
        match self {
            Self::Fr => "fr",
            Self::En => "en",
        }
    }
}

/// A query, read: its words, its operators and its language.
#[derive(Clone, Debug)]
pub struct Analyzed {
    /// The query without its operators, whitespace flattened; what the engines are asked.
    pub text: String,
    /// What it reads as.
    pub language: Language,
    /// Its content words, folded and deduplicated: what a result must talk about.
    pub terms: Vec<String>,
    /// Its quoted phrases, folded: a result that holds none of them answers another question.
    pub phrases: Vec<String>,
    /// `site:` — the one domain asked for, when the query names it.
    pub site: Option<String>,
    /// `filetype:` — the extension asked for.
    pub filetype: Option<String>,
    /// `-word`: results holding one of them are dropped.
    pub excluded: Vec<String>,
    /// Whether the query reads as a programming question: `Stack Exchange` is worth asking only then.
    pub code: bool,
    /// Whether it reads as a question about what is current: `Hacker News` is worth asking then.
    pub news: bool,
}

/// Words that say a question is about code, a tool or a machine.
const CODE_WORDS: &[&str] = &[
    "rust",
    "cargo",
    "crate",
    "python",
    "javascript",
    "typescript",
    "java",
    "kotlin",
    "swift",
    "golang",
    "cpp",
    "csharp",
    "dotnet",
    "api",
    "sdk",
    "cli",
    "error",
    "errors",
    "exception",
    "panic",
    "compile",
    "compiler",
    "npm",
    "pnpm",
    "yarn",
    "node",
    "nodejs",
    "deno",
    "bun",
    "react",
    "vue",
    "svelte",
    "angular",
    "nextjs",
    "django",
    "flask",
    "fastapi",
    "sql",
    "sqlite",
    "postgres",
    "postgresql",
    "mysql",
    "redis",
    "docker",
    "kubernetes",
    "git",
    "github",
    "regex",
    "async",
    "thread",
    "mutex",
    "borrow",
    "borrower",
    "lifetime",
    "trait",
    "struct",
    "enum",
    "function",
    "class",
    "method",
    "library",
    "framework",
    "server",
    "client",
    "http",
    "https",
    "json",
    "yaml",
    "xml",
    "wasm",
    "debug",
    "segfault",
    "timeout",
    "tls",
    "ssh",
    "aws",
    "azure",
    "gcp",
    "linux",
    "windows",
    "macos",
    "bash",
    "shell",
    "powershell",
    "vim",
    "neovim",
    "ide",
    "terminal",
    "config",
    "configuration",
    "install",
    "installation",
    "dependency",
    "dependencies",
    "build",
    "package",
    "packages",
    "version",
    "tests",
    "unittest",
    "pytest",
    "cargo.toml",
];

/// Words that say a question is about what happened lately.
const NEWS_WORDS: &[&str] = &[
    "news",
    "actualite",
    "actualites",
    "aujourdhui",
    "today",
    "latest",
    "derniere",
    "dernier",
    "derniere",
    "breaking",
    "release",
    "releases",
    "annonce",
    "announcement",
    "changelog",
    "launch",
    "startup",
    "funding",
    "bourse",
    "election",
    "elections",
    "resultats",
    "resultats",
    "budget",
    "inflation",
    "croissance",
];

/// Whether `words` name a tool, a language or a machine.
fn reads_as_code(words: &[String]) -> bool {
    words.iter().any(|word| CODE_WORDS.contains(&word.as_str()))
}

/// Whether `words` look at the present: a year, or a word about what is new.
fn reads_as_news(words: &[String]) -> bool {
    words.iter().any(|word| {
        NEWS_WORDS.contains(&word.as_str()) || (word.len() == 4 && (word.starts_with("20") || word.starts_with("19")))
    })
}

/// Words too common to say what a question is about, in both languages the runtime is used in. Short on purpose: a
/// wrong entry removes a word that mattered.
const STOPWORDS: &[&str] = &[
    // English
    "the",
    "and",
    "for",
    "are",
    "but",
    "not",
    "you",
    "your",
    "with",
    "what",
    "when",
    "where",
    "which",
    "who",
    "why",
    "how",
    "does",
    "did",
    "can",
    "could",
    "should",
    "would",
    "about",
    "from",
    "into",
    "than",
    "then",
    "them",
    "they",
    "this",
    "that",
    "these",
    "those",
    "there",
    "here",
    "have",
    "has",
    "had",
    "was",
    "were",
    "will",
    "just",
    "like",
    "per",
    "via",
    "using",
    "use",
    "get",
    "got",
    "its",
    "it's",
    "a",
    "an",
    "of",
    "in",
    "on",
    "to",
    "is",
    "be",
    "or",
    "do",
    "at",
    "by",
    "as",
    "if",
    "so",
    "no",
    "my",
    "me",
    "we",
    "us",
    "our",
    // French
    "le",
    "la",
    "les",
    "un",
    "une",
    "des",
    "du",
    "de",
    "dans",
    "sur",
    "avec",
    "pour",
    "par",
    "est",
    "sont",
    "être",
    "qui",
    "que",
    "quoi",
    "quel",
    "quelle",
    "quels",
    "quelles",
    "comment",
    "pourquoi",
    "quand",
    "où",
    "et",
    "ou",
    "au",
    "aux",
    "ce",
    "cet",
    "cette",
    "ces",
    "son",
    "sa",
    "ses",
    "mon",
    "ma",
    "mes",
    "notre",
    "nos",
    "votre",
    "vos",
    // The elisions a query keeps once its apostrophes are split ("qu'est-ce" gives "qu").
    "qu",
    "c",
    "d",
    "j",
    "l",
    "m",
    "n",
    "s",
    "t",
    "il",
    "elle",
    "ils",
    "elles",
    "je",
    "tu",
    "nous",
    "vous",
    "on",
    "se",
    "ne",
    "pas",
    "plus",
    "moins",
    "tout",
    "tous",
    "toute",
    "toutes",
    "aussi",
    "comme",
    "chez",
    "entre",
    "sans",
    "sous",
    "vers",
    "d'un",
    "d'une",
    "l'un",
    "l'une",
    "aujourd'hui",
    "svp",
    "merci",
];

/// The letters of a French word without its diacritics, lower case.
fn fold_char(c: char) -> char {
    match c {
        'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => 'a',
        'ç' => 'c',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' | 'í' | 'ì' => 'i',
        'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
        'ù' | 'û' | 'ü' | 'ú' => 'u',
        'ÿ' | 'ý' => 'y',
        'ñ' => 'n',
        other => other,
    }
}

/// `text` folded: HTML entities decoded, then lower case, diacritics removed, `œ`/`æ` spelled out. What both sides of a
/// comparison go through.
#[must_use]
pub fn fold(text: &str) -> String {
    let decoded = decode_entities(text);
    let lower = decoded.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    for c in lower.chars() {
        match c {
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            c => out.push(fold_char(c)),
        }
    }
    out
}

/// A title as a search engine hands it back: sometimes the page's real title, sometimes the site's address glued to
/// a breadcrumb trail (`w3schools.comhttps://www.w3schools.com › postgresql › index.php`). The glued part is not the
/// page's title and must not count as its words: `index` from `index.php` is not a word the page is about, it is a
/// file name, and counting it hands a free word to a page that is not about the question.
pub fn clean_title(title: &str) -> String {
    // A glued address is a host (no space, with a dot) immediately followed by `http://` or `https://`: a normal title
    // has a space before a link, if it has one at all.
    let marker = if let Some(idx) = title.find("https://") {
        Some((idx, "https://"))
    } else {
        title.find("http://").map(|idx| (idx, "http://"))
    };
    let Some((idx, _)) = marker else {
        return title.to_owned();
    };
    if idx == 0 || title[..idx].contains(char::is_whitespace) || !title[..idx].contains('.') {
        return title.to_owned();
    }
    // The whole title is the address and its trail; the real title, when there is one, is in the snippet.
    String::new()
}

/// The words of `text`, folded, two characters or more, in order and without repetition.
pub fn words(text: &str) -> Vec<String> {
    let folded = fold(text);
    let mut seen = std::collections::HashSet::new();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2)
        .filter(|word| seen.insert((*word).to_owned()))
        .map(str::to_owned)
        .collect()
}

/// Whether `word` is one a question is not about.
fn stopword(word: &str) -> bool {
    STOPWORDS.contains(&word)
}

/// Words only a French question uses.
const FRENCH_WORDS: &[&str] = &[
    "le",
    "la",
    "les",
    "des",
    "une",
    "est",
    "sont",
    "qui",
    "que",
    "quoi",
    "comment",
    "pourquoi",
    "quel",
    "quelle",
    "quels",
    "quelles",
    "dans",
    "avec",
    "pour",
    "sur",
    "entre",
    "cette",
    "ces",
    "aux",
    "du",
    "au",
    "et",
    "ou",
    "ne",
    "pas",
    "plus",
    "tout",
    "tous",
    "toute",
    "toutes",
    "mais",
    "donc",
    "car",
    "quand",
    "comme",
    "chez",
    "sans",
    "sous",
    "vers",
    "depuis",
    "pendant",
    "apres",
    "avant",
    "deja",
    "encore",
    "toujours",
    "jamais",
    "rien",
    "beaucoup",
    "trop",
    "assez",
    "meilleur",
    "meilleure",
    "bon",
    "bonne",
    "nouveau",
    "nouvelle",
    "grand",
    "grande",
    "petit",
    "petite",
    "prix",
    "cout",
    "marche",
    "taux",
    "chiffre",
    "donnees",
    "resultat",
    "exemple",
    "explication",
    "histoire",
    "actualite",
    "actualites",
    "gouvernement",
    "entreprise",
    "travail",
    "emploi",
    "logement",
    "immobilier",
    "loyer",
    "achat",
    "vente",
    "voiture",
    "sante",
    "education",
    "ecole",
    "universite",
    "recherche",
    "etude",
    "rapport",
    "article",
    "document",
    "logiciel",
    "fichier",
    "image",
    "video",
    "musique",
    "film",
    "livre",
    "auteur",
    "artiste",
    "difference",
    "fonctionnement",
    "combien",
    "aujourdhui",
    "hier",
    "demain",
    "annee",
    "mois",
    "semaine",
    "heure",
    "minute",
    "salaire",
    "impot",
    "impots",
    "loi",
    "droit",
    "guerre",
    "recette",
    "cuisine",
    "voyage",
    "hotel",
    "billet",
    "train",
    "avion",
    "meteo",
    "temperature",
    "climat",
    "energie",
    "electricite",
    "eau",
    "nourriture",
    "sport",
    "equipe",
    "joueur",
    "match",
    "saison",
    "championnat",
    "bourse",
    "banque",
    "argent",
    "credit",
    "assurance",
    "facture",
];

/// Words only an English question uses.
const ENGLISH_WORDS: &[&str] = &[
    "the",
    "and",
    "of",
    "to",
    "in",
    "is",
    "are",
    "for",
    "with",
    "what",
    "how",
    "why",
    "when",
    "which",
    "who",
    "does",
    "can",
    "should",
    "best",
    "price",
    "market",
    "news",
    "definition",
    "example",
    "guide",
    "tutorial",
    "review",
    "vs",
    "versus",
    "near",
    "my",
    "your",
    "it",
    "this",
    "that",
    "these",
    "those",
    "from",
    "about",
    "between",
    "after",
    "before",
    "already",
    "still",
    "always",
    "never",
    "much",
    "many",
    "more",
    "less",
    "first",
    "last",
    "new",
    "old",
    "good",
    "bad",
    "big",
    "small",
    "next",
    "week",
    "month",
    "year",
    "hour",
    "minute",
    "day",
    "today",
    "tomorrow",
    "yesterday",
    "salary",
    "rent",
    "housing",
    "car",
    "health",
    "school",
    "university",
    "research",
    "study",
    "report",
    "article",
    "document",
    "software",
    "file",
    "image",
    "video",
    "music",
    "movie",
    "book",
    "author",
    "artist",
    "difference",
    "between",
    "weather",
    "climate",
    "energy",
    "water",
    "food",
    "sport",
    "team",
    "player",
    "match",
    "season",
    "league",
    "bank",
    "money",
    "credit",
    "insurance",
    "bill",
];

/// Whether `text` reads as French: an accented letter, or more French words than English ones.
///
/// The accent is decisive on its own (`définition`, `photosynthèse`), and the word counts settle the rest: a French
/// question without accents ("prix immobilier Abidjan") must not be asked in English, which is how a general engine
/// came to answer with United States travel pages (measured: `docs/research/web-infrastructure/data/after-live.txt`).
fn reads_as_french(text: &str) -> bool {
    let lower = text.to_lowercase();
    if lower.chars().any(|c| "àâçéèêëîïôûùüÿœæ".contains(c)) {
        return true;
    }
    let (mut french, mut english) = (0_u32, 0_u32);
    for word in lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        if FRENCH_WORDS.contains(&word) {
            french += 1;
        }
        if ENGLISH_WORDS.contains(&word) {
            english += 1;
        }
    }
    french > english
}

/// Reads `raw` as a query: the operators out, the words folded, the language told.
pub fn analyze(raw: &str) -> Analyzed {
    let mut text_words: Vec<String> = Vec::new();
    let mut phrases: Vec<String> = Vec::new();
    let mut site = None;
    let mut filetype = None;
    let mut excluded: Vec<String> = Vec::new();

    // A quoted phrase may hold spaces: a quote is looked for before the query is split on spaces, so that
    // `"per request"` is one phrase and not two words.
    let mut rest = raw.trim();
    while !rest.is_empty() {
        if let Some(opened) = rest.strip_prefix('"') {
            if let Some(end) = opened.find('"') {
                let phrase = opened[..end].trim();
                if !phrase.is_empty() {
                    phrases.push(fold(phrase));
                }
                rest = opened[end + 1..].trim_start();
            } else {
                // Unterminated: the phrase runs to the end of the query.
                if !opened.trim().is_empty() {
                    phrases.push(fold(opened.trim()));
                }
                rest = "";
            }
            continue;
        }
        let (token, after) = match rest.find(char::is_whitespace) {
            Some(end) => (&rest[..end], rest[end..].trim_start()),
            None => (rest, ""),
        };
        rest = after;
        let lower = token.to_lowercase();
        if let Some(domain) = lower.strip_prefix("site:") {
            let domain = domain
                .trim_matches(|c: char| c == '"' || c == '/')
                .trim_start_matches("www.");
            if !domain.is_empty() && domain.contains('.') {
                site = Some(domain.to_owned());
                continue;
            }
        }
        if let Some(kind) = lower.strip_prefix("filetype:")
            && !kind.is_empty()
        {
            filetype = Some(kind.trim_matches('.').to_owned());
            continue;
        }
        if let Some(word) = lower.strip_prefix('-')
            && word.chars().count() >= 2
        {
            excluded.push(fold(word));
            continue;
        }
        text_words.push(token.to_owned());
    }

    let text = text_words.join(" ");
    let mut terms: Vec<String> = Vec::new();
    for word in words(&text) {
        if !stopword(&word) && !terms.contains(&word) {
            terms.push(word);
        }
    }
    // Every word was a stopword (a query of "how to"): keep them after all, or nothing is left to match on.
    if terms.is_empty() {
        terms = words(&text);
    }
    for phrase in &phrases {
        for word in words(phrase) {
            if !stopword(&word) && !terms.contains(&word) {
                terms.push(word);
            }
        }
    }
    let language = if reads_as_french(raw) {
        Language::Fr
    } else {
        Language::En
    };
    // The signals are read on the whole question, operators included: `site:` or a year tell as much as a word.
    let asked = words(raw);
    Analyzed {
        text: if text.is_empty() { raw.trim().to_owned() } else { text },
        language,
        terms,
        phrases,
        site,
        filetype,
        excluded,
        code: reads_as_code(&asked),
        news: reads_as_news(&asked),
    }
}

/// How much of the query one word holds: a title match is worth more than a snippet match, and a word that only
/// prefixes another counts for less than an exact one.
fn word_score(term: &str, title: &[String], snippet: &[String]) -> f32 {
    let exact_title = title.iter().any(|word| word == term);
    if exact_title {
        return 1.0;
    }
    let long = term.chars().count() >= 4;
    if long && title.iter().any(|word| word.starts_with(term)) {
        return 0.8;
    }
    if snippet.iter().any(|word| word == term) {
        return 0.6;
    }
    if long && snippet.iter().any(|word| word.starts_with(term)) {
        return 0.45;
    }
    0.0
}

impl Analyzed {
    /// Whether the question names one of `cues` (`None`: a source asked whatever the words, so always).
    #[must_use]
    pub fn names(&self, cues: Option<&[&str]>) -> bool {
        cues.is_none_or(|cues| self.terms.iter().any(|term| cues.contains(&term.as_str())))
    }

    /// How well a result answers the query, from 0 (another subject) to 1 (the page the query names), every word
    /// weighing the same: how a single result is judged without a set to weigh its words against.
    #[cfg(test)]
    #[must_use]
    pub fn relevance(&self, title: &str, snippet: &str) -> f32 {
        self.relevance_weighted(title, snippet, &WordWeights::default())
    }

    /// How many of the query's words a result must hold to be worth showing: **more than half** — which is all of them
    /// for a one- or two-word question (`sqlite fts5`, `rust timeout`: half of one word is another subject).
    ///
    /// The count is a count of words, not a share of a scale that moves with what came back, and it depends on the
    /// length of the question only through "more than half". Letting a long question settle for exactly half was
    /// measured and rejected (2026-12-01, replaying the frozen pool of `docs/research/web-infrastructure/data/real-results-before.json` through
    /// the current rule and through the relaxed one, 34 results over 8 queries): at four words, half let three pages
    /// graded 0 into the top three of "reciprocal rank fusion formula" (`Positional voting`, `List of statistics
    /// articles`, `Vertex operator algebra` — they hold `rank` and `formula` by accident), and every measure fell
    /// (Precision@5 0.400 → 0.343, Precision@10 0.200 → 0.171, nDCG@10 0.728 → 0.624). At six words nothing changed:
    /// the page that answers "git undo last commit keep changes" holds four of its six words, not three. A page that
    /// holds only half of a question talks about half of it, so the relaxation was not kept.
    fn needed(&self) -> usize {
        let terms = self.terms.len();
        if terms == 0 { 0 } else { terms / 2 + 1 }
    }

    /// Whether a result holds enough of the query's words to be shown at all: the count [`Self::needed`] asks for, in
    /// its title or its snippet. It reads the question and not the result set, so it gives the same answer offline and
    /// online, and an engine's answer can be judged before anything is fused.
    #[must_use]
    pub fn covers_most(&self, title: &str, snippet: &str) -> bool {
        if self.terms.is_empty() {
            return true;
        }
        let title_words = words(&clean_title(title));
        let snippet_words = words(snippet);
        self.held(&title_words, &snippet_words) >= self.needed()
    }

    /// How many of the query's words `title` and `snippet`, already split, hold.
    fn held(&self, title_words: &[String], snippet_words: &[String]) -> usize {
        self.terms
            .iter()
            .filter(|term| word_score(term, title_words, snippet_words) > 0.0)
            .count()
    }

    /// How well a result answers the query, the words weighing `weights` (a word this result set rarely holds tells
    /// much more about a question than one every page shares).
    ///
    /// `site:` and `filetype:` are filters, applied by the caller; an excluded word takes the score to 0 here, since no
    /// caller wants a page the person ruled out.
    #[must_use]
    pub fn relevance_weighted(&self, title: &str, snippet: &str, weights: &WordWeights) -> f32 {
        let title = clean_title(title);
        if !self.excluded.is_empty() {
            let haystack = format!("{} {}", fold(&title), fold(snippet));
            if self.excluded.iter().any(|word| haystack.contains(word.as_str())) {
                return 0.0;
            }
        }
        if self.terms.is_empty() {
            return 1.0;
        }
        let title_words = words(&title);
        let snippet_words = words(snippet);
        let mut total = 0.0_f32;
        let mut held = 0.0_f32;
        let matched_terms = self.held(&title_words, &snippet_words);
        for term in &self.terms {
            let matched = word_score(term, &title_words, &snippet_words);
            match weights.idf(term) {
                Some(weight) => {
                    total += weight;
                    held += weight * matched;
                }
                // A word no result holds cannot separate them, so it is not held against a page either: a district name
                // the engines ignored, a French word among English results. Counting it would sink the one page that
                // does answer the question (measured: `docs/research/web-infrastructure/data/after-live.txt`). That forgiveness is why the shape
                // of the question is checked below as well, on every word and not only on the weighed ones.
                None if weights.is_empty() => {
                    total += 1.0;
                    held += matched;
                }
                None => {}
            }
        }
        // The share above is a share of the words *some result holds*, so when no result holds the words that make
        // this question this question, a page sharing the one word every result shares takes the whole scale and
        // scores 1.0. Measured 2026-11-29: "rust reqwest timeout configuration" came back as ten pages about the Rust
        // language, the game and the metal (one word of four, none of them `reqwest`), each at 1.0; "reciprocal rank
        // fusion formula" as three Wikipedia articles holding "reciprocal" and "rank" and neither of the words that
        // make the question (two of four, and both of them rare in that pool, so rarity alone does not tell). So a
        // page must hold a counted share of the question's words, whatever the result set makes of them: a count of
        // words, not a share of a scale that moves with what came back. It is the same rule for every pool, so it can
        // be checked without asking the web again, and [`Self::needed`] is the share, which depends on the length of
        // the question rather than on one absolute cut.
        if matched_terms < self.needed() {
            return 0.0;
        }
        if total == 0.0 {
            total = 1.0;
        }
        let mut score = (held / total).clamp(0.0, 1.0);
        // A page named by the question itself is the answer, whatever the word count says.
        let title_folded = fold(&title);
        if self.phrases.iter().any(|phrase| title_folded.contains(phrase.as_str())) {
            score += 0.35;
        }
        // The whole query, when it is more than one word, in the title or the snippet.
        let asked = fold(&self.text);
        if asked.split_whitespace().count() >= 2 && (title_folded.contains(&asked) || fold(snippet).contains(&asked)) {
            score += 0.25;
        }
        score.min(1.0)
    }

    /// The weight of each of the query's words in a result set of `documents` titles and snippets: BM25's inverse
    /// document frequency, so that a word every result shares counts for little and a rare one ("photosynthèse" in a
    /// question about it) for much. This is what keeps a page answering the rare word from being beaten by pages that
    /// share two common words ("simple", "definition") and nothing else.
    pub fn weights<'a>(&self, documents: impl Iterator<Item = (&'a str, &'a str)>) -> WordWeights {
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        let mut results = 0_usize;
        for (title, snippet) in documents {
            results += 1;
            let held = words(&clean_title(title))
                .into_iter()
                .chain(words(snippet))
                .collect::<Vec<_>>();
            for term in &self.terms {
                if held.contains(term) {
                    *counts.entry(term.as_str()).or_default() += 1;
                }
            }
        }
        #[allow(clippy::cast_precision_loss)] // a page of results
        let total = results as f32;
        let mut idf = std::collections::HashMap::new();
        for term in &self.terms {
            let Some(&seen) = counts.get(term.as_str()) else {
                continue;
            };
            #[allow(clippy::cast_precision_loss)] // a page of results
            let seen = seen as f32;
            let weight = (1.0 + (total - seen + 0.5) / (seen + 0.5)).ln();
            // No floor worth speaking of: a word every result shares tells nothing, so a page holding only those is
            // not an answer (it scored 1.0 and let a fuel-price page pass for "prix immobilier Abidjan 2026").
            idf.insert(term.clone(), weight.clamp(0.05, 3.0));
        }
        WordWeights { idf, results }
    }
}

/// BM25's term-frequency saturation: the second occurrence of a word counts for less than the first.
const BM25_K1: f32 = 1.2;
/// BM25's length normalisation: a long snippet holds more words by chance, so its words count for less.
const BM25_B: f32 = 0.75;
/// How many times a word counts in a title against one in the snippet: a title says what the page is about.
const TITLE_BOOST: f32 = 3.0;
/// What a word that only starts with the query's (`timeouts` for `timeout`) counts for, against the word itself.
const PREFIX_SHARE: f32 = 0.5;

/// Every word of `text` folded, repeats kept (BM25 counts them).
fn tokens(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2)
        .map(str::to_owned)
        .collect()
}

/// How often `term` occurs among `tokens`: the word itself once each, a longer word that starts with it (from four
/// letters, a cheap stem) for [`PREFIX_SHARE`] of one.
fn frequency(term: &str, tokens: &[String]) -> f32 {
    let long = term.chars().count() >= 4;
    tokens
        .iter()
        .map(|token| {
            if token == term {
                1.0
            } else if long && token.starts_with(term) {
                PREFIX_SHARE
            } else {
                0.0
            }
        })
        .sum()
}

impl Analyzed {
    /// BM25 of each `(title, snippet)` against the question's words, over this set of results as the corpus: the
    /// inverse document frequency comes from the set, the average length too, and a word in the title counts
    /// [`TITLE_BOOST`] times one in the snippet. A rank among these results, not a probability: only comparable within
    /// the call. A result holding none of the words scores 0.
    ///
    /// `relevance_weighted` decides whether a result is about the question at all; this orders those that are, which
    /// it did not (it shared a score among pages holding the same words, and the engines' rank decided).
    #[must_use]
    pub fn bm25(&self, docs: &[(&str, &str)]) -> Vec<f32> {
        if self.terms.is_empty() || docs.is_empty() {
            return vec![0.0; docs.len()];
        }
        let fields: Vec<(Vec<String>, Vec<String>)> = docs
            .iter()
            .map(|(title, snippet)| (tokens(&clean_title(title)), tokens(snippet)))
            .collect();
        #[allow(clippy::cast_precision_loss)] // a page of results
        let lengths: Vec<f32> = fields
            .iter()
            .map(|(title, snippet)| title.len() as f32 * TITLE_BOOST + snippet.len() as f32)
            .collect();
        #[allow(clippy::cast_precision_loss)] // a page of results
        let average = (lengths.iter().sum::<f32>() / lengths.len() as f32).max(1.0);
        #[allow(clippy::cast_precision_loss)] // a page of results
        let count = docs.len() as f32;
        let mut scores = vec![0.0_f32; docs.len()];
        for term in &self.terms {
            let counts: Vec<f32> = fields
                .iter()
                .map(|(title, snippet)| frequency(term, title) * TITLE_BOOST + frequency(term, snippet))
                .collect();
            #[allow(clippy::cast_precision_loss)] // a page of results
            let holding = counts.iter().filter(|count| **count > 0.0).count() as f32;
            if holding == 0.0 {
                continue;
            }
            let idf = (1.0 + (count - holding + 0.5) / (holding + 0.5)).ln();
            for ((score, tf), length) in scores.iter_mut().zip(&counts).zip(&lengths) {
                if *tf > 0.0 {
                    *score += idf * tf * (BM25_K1 + 1.0) / (tf + BM25_K1 * (1.0 - BM25_B + BM25_B * length / average));
                }
            }
        }
        scores
    }
}

/// How the query's words weigh in one result set: BM25's inverse document frequency, for the words at least one
/// result holds. The share it makes is a share of the result set, which is why the filter also counts the question's
/// words (`relevance_weighted`), a count that no result set moves.
#[derive(Default)]
pub struct WordWeights {
    idf: std::collections::HashMap<String, f32>,
    /// How many results were weighed; 0 when there is no set to weigh against.
    results: usize,
}

impl WordWeights {
    /// The weight of `term`, when at least one result holds it.
    fn idf(&self, term: &str) -> Option<f32> {
        self.idf.get(term).copied()
    }

    /// Whether there is no set to weigh against (no result at all).
    fn is_empty(&self) -> bool {
        self.results == 0
    }
}

/// The score below which a result is taken for another subject: what a page must reach to be shown, over and above the
/// counted share of the question's words `Analyzed::needed` asks for. Chosen so that a page holding enough of the
/// question's words (or its one rare word in the title) stays, and a page sharing a single common word goes.
pub const RELEVANT_ENOUGH: f32 = 0.34;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bm25_orders_by_the_words_held_the_title_and_the_rarity() {
        let analyzed = analyze("reqwest timeout configuration");
        let docs = [
            ("Rust HTTP clients", "A comparison of clients, with a timeout."),
            ("reqwest timeout configuration", "How to set a timeout in reqwest."),
            ("Guide", "reqwest and its timeout, the timeout of a client"),
            ("Cooking", "A recipe for pancakes."),
        ];
        let scores = analyzed.bm25(&docs);
        assert!(scores[1] > scores[2] && scores[2] > scores[0], "{scores:?}");
        assert!(scores[3].abs() < 1e-6, "{scores:?}");
    }

    #[test]
    fn bm25_counts_a_longer_word_for_less_and_a_repeat_with_saturation() {
        let analyzed = analyze("timeout");
        let docs = [
            ("Page", "timeout"),
            ("Page", "timeouts"),
            ("Page", "timeout timeout timeout timeout"),
            ("Page", "nothing here"),
        ];
        let scores = analyzed.bm25(&docs);
        // The word itself beats the longer word; four repeats beat one but not four times over.
        assert!(scores[0] > scores[1] && scores[1] > 0.0, "{scores:?}");
        assert!(scores[2] > scores[0] && scores[2] < scores[0] * 4.0, "{scores:?}");
    }

    #[test]
    fn bm25_of_nothing_is_zero() {
        assert!(analyze("the of").bm25(&[("A", "b")]).iter().all(|score| *score == 0.0));
        assert!(analyze("rust").bm25(&[]).is_empty());
    }

    #[test]
    fn operators_are_read_and_removed_from_the_asked_text() {
        let analyzed = analyze("site:docs.rs reqwest timeout filetype:html -java \"per request\"");
        assert_eq!(analyzed.site.as_deref(), Some("docs.rs"));
        assert_eq!(analyzed.filetype.as_deref(), Some("html"));
        assert_eq!(analyzed.excluded, ["java"]);
        assert_eq!(analyzed.phrases, ["per request"]);
        assert_eq!(analyzed.text, "reqwest timeout");
        assert!(analyzed.terms.contains(&"reqwest".to_owned()));
    }

    #[test]
    fn an_unterminated_quote_still_asks_its_words() {
        let analyzed = analyze("\"open source licence");
        assert_eq!(analyzed.phrases, ["open source licence"]);
        assert!(analyzed.terms.contains(&"licence".to_owned()));
    }

    #[test]
    fn accents_and_case_are_folded_for_both_sides() {
        assert_eq!(fold("Photosynthèse — ŒUVRE"), "photosynthese — oeuvre");
        let analyzed = analyze("photosynthèse");
        assert_eq!(analyzed.terms, ["photosynthese"]);
        let score = analyzed.relevance("Photosynthèse", "La photosynthese convertit la lumiere.");
        assert!(score > 0.9, "{score}");
    }

    #[test]
    fn french_and_english_are_told_apart() {
        assert_eq!(analyze("qu'est-ce que la photosynthèse").language, Language::Fr);
        assert_eq!(analyze("recette des crepes").language, Language::Fr);
        assert_eq!(analyze("rust async http client").language, Language::En);
        assert_eq!(analyze("Ada Lovelace").language, Language::En);
    }

    #[test]
    fn a_page_sharing_one_common_word_is_not_relevant() {
        let analyzed = analyze("prix immobilier Abidjan 2026");
        // A Wikipedia article on the city: one word of four, and not the point of the question.
        let score = analyzed.relevance("Abidjan", "Abidjan est la ville la plus peuplee de Cote d'Ivoire.");
        assert!(score < RELEVANT_ENOUGH, "{score}");
        let other = analyzed.relevance(
            "Prix de l'immobilier a Abidjan en 2026",
            "Les prix de l'immobilier a Abidjan augmentent en 2026.",
        );
        assert!(other >= 0.9, "{other}");
    }

    #[test]
    fn the_whole_question_in_the_title_answers_it() {
        let analyzed = analyze("rust ownership borrow checker");
        let score = analyzed.relevance("Rust ownership and the borrow checker", "");
        assert!(score >= 0.9, "{score}");
    }

    #[test]
    fn an_excluded_word_empties_the_score() {
        let analyzed = analyze("reqwest timeout -java");
        assert!(analyzed.relevance("Reqwest timeout in Java", "java reqwest timeout") <= f32::EPSILON);
        assert!(analyzed.relevance("Reqwest timeout", "reqwest timeout") > 0.5);
    }

    #[test]
    fn a_query_of_stopwords_only_keeps_its_words() {
        let analyzed = analyze("how to");
        assert!(!analyzed.terms.is_empty(), "terms: {:?}", analyzed.terms);
        assert!(analyzed.relevance("How to do it", "") > 0.4);
    }

    #[test]
    fn a_french_question_without_an_accent_is_still_french() {
        // Asked in English, a general engine answered it with United States travel pages.
        assert_eq!(analyze("prix immobilier Abidjan 2026").language, Language::Fr);
        assert_eq!(analyze("photosynthèse définition simple").language, Language::Fr);
        assert_eq!(analyze("logement a louer a Paris").language, Language::Fr);
    }

    #[test]
    fn a_question_tells_whether_it_is_about_code_or_news() {
        // The route that keeps Stack Overflow out of a question about a plant.
        assert!(analyze("rust async timeout").code);
        assert!(analyze("pourquoi cargo refuse de compiler").code);
        assert!(!analyze("photosynthèse définition simple").code);
        assert!(!analyze("photosynthèse définition simple").news);
        assert!(analyze("actualités 2026").news);
        assert!(
            analyze("prix immobilier Abidjan 2026").news,
            "a year is a question about now"
        );
    }

    #[test]
    fn a_word_no_result_holds_does_not_sink_the_results_that_do() {
        // "immobilier" and "abidjan" are in the question, in no page the engines returned: only the words they do
        // hold are weighed (the other order let every page score 1.0 on the one word they shared).
        let analyzed = analyze("prix immobilier Abidjan 2026");
        // What a general engine actually returned for that question: fuel prices, and one page that answers it.
        let documents = [
            ("Prix du carburant", "Les prix du carburant en 2026"),
            ("Prix du fioul", "Les prix du fioul en 2026"),
            ("Prix du baril", "Le cours du petrole en 2026"),
            ("Comparateur de prix", "Les prix en temps reel en 2026"),
            ("Prix des carburants", "Les prix a la pompe en 2026"),
            (
                "Prix de l'immobilier a Abidjan",
                "Les prix de l'immobilier a Abidjan en 2026",
            ),
        ];
        let weights = analyzed.weights(documents.iter().copied());
        let fuel = analyzed.relevance_weighted(documents[0].0, documents[0].1, &weights);
        assert!(fuel < RELEVANT_ENOUGH, "a page about fuel prices: {fuel}");
        let answer = analyzed.relevance_weighted(documents[5].0, documents[5].1, &weights);
        assert!(answer >= RELEVANT_ENOUGH, "the page that answers it: {answer}");
    }

    #[test]
    fn a_page_sharing_only_the_word_every_result_shares_is_not_relevant() {
        // Measured 2026-11-29 on the real web: the engines answered "rust reqwest timeout configuration" with ten
        // pages about the Rust language, the Rust game and the Rust metal — one word of four, and none of the words
        // that make the question this question. Without a set holding `reqwest`, the score normalised on the only
        // word they had, which every one of them shared: `rust-lang.org` scored 1.0 for a question about reqwest.
        let analyzed = analyze("rust reqwest timeout configuration");
        let rust_only = [
            (
                "Rust Programming Language",
                "Rust is blazingly fast and memory-efficient: with no runtime or garbage collector.",
            ),
            (
                "Rust on Steam",
                "The only aim in Rust is to survive. Everything wants you to die.",
            ),
            (
                "Rust (programming language) - Wikipedia",
                "The first stable release, Rust 1.0, was published in May 2015.",
            ),
            (
                "Install Rust - Rust Programming Language",
                "To start using Rust, download the installer, then run the program.",
            ),
            (
                "Rust - Wikipedia",
                "Rust is permeable to air and water, therefore the interior metallic iron continues to corrode.",
            ),
        ];
        let weights = analyzed.weights(rust_only.iter().copied());
        for (title, snippet) in rust_only {
            let score = analyzed.relevance_weighted(title, snippet, &weights);
            assert!(score < RELEVANT_ENOUGH, "{title}: {score}");
        }
        // And the page that does answer it, in the same set, is not what gets dropped.
        let with_answer = rust_only.iter().copied().chain([(
            "Reqwest timeout configuration",
            "Client::builder().timeout(Duration::from_secs(10)) sets the request timeout in reqwest.",
        )]);
        let weights = analyzed.weights(with_answer);
        let answer = analyzed.relevance_weighted(
            "Reqwest timeout configuration",
            "Client::builder().timeout(Duration::from_secs(10)) sets the request timeout in reqwest.",
            &weights,
        );
        assert!(answer >= RELEVANT_ENOUGH, "the page that answers it: {answer}");
        let language = analyzed.relevance_weighted(rust_only[0].0, rust_only[0].1, &weights);
        assert!(language < RELEVANT_ENOUGH, "the language home page: {language}");
    }

    #[test]
    fn a_title_glued_to_its_address_does_not_give_a_free_word() {
        // Bing sometimes glues the site's address to the title: "w3schools.comhttps://www.w3schools.com › postgresql ›
        // index.php". `index` is a file name there, not a word the page is about, and counting it saved that page
        // (2 words of 3, one of them borrowed from its own address) when the engines answered "postgres index not used".
        assert_eq!(
            clean_title("w3schools.comhttps://www.w3schools.com › postgresql › index.php"),
            ""
        );
        assert_eq!(
            clean_title("PostgreSQL Tutorial - W3Schools"),
            "PostgreSQL Tutorial - W3Schools"
        );
        // A title that merely mentions a link keeps its words: only a host glued to `http` is an address, not a title.
        assert_eq!(
            clean_title("see https://example.com for details"),
            "see https://example.com for details"
        );
        let analyzed = analyze("postgres index not used");
        let polluted = analyzed.relevance_weighted(
            "w3schools.comhttps://www.w3schools.com › postgresql › index.php",
            "PostgreSQL is an advanced, free, and open-source relational database system.",
            &WordWeights::default(),
        );
        assert!(
            polluted < RELEVANT_ENOUGH,
            "the address must not save the page: {polluted}"
        );
    }

    #[test]
    fn html_entities_are_decoded_before_counting() {
        // A snippet that writes the word with an entity must count as holding it.
        assert_eq!(fold("photosynth&#232;se"), "photosynthese");
        let analyzed = analyze("photosynthèse définition simple");
        let score = analyzed.relevance(
            "",
            "Qu'est-ce que la photosynth&#232;se - D&#233;finition, principe et formule",
        );
        // photosynthese + definition = 2 of 3, above the half.
        assert!(score >= RELEVANT_ENOUGH, "{score}");
    }

    #[test]
    fn a_page_must_hold_more_than_half_the_question() {
        // The other side of the rule. "How to undo a git merge, but keep history?" holds three of the six words,
        // exactly half: it answers a nearby question (undoing a merge, not the last commit), and half of a question is
        // not the question. Letting it in was tried and measured worse on the frozen pool (`needed` has the numbers).
        let analyzed = analyze("git undo last commit keep changes");
        let documents = [
            ("git commit", "How to write a commit message"),
            ("git log", "Reading the last commits of a branch"),
            ("git undo", "How to undo a git merge, but keep history?"),
            (
                "How to undo the last commit in git, but keep my changes as unstaged?",
                "git reset --soft HEAD~1 keeps the changes staged",
            ),
            ("GitHub", "Where the changes are pushed"),
            ("Git - Wikipedia", "Git is a version control system"),
        ];
        let weights = analyzed.weights(documents.iter().copied());
        let answer = analyzed.relevance_weighted(documents[3].0, documents[3].1, &weights);
        assert!(answer >= RELEVANT_ENOUGH, "the page that answers it: {answer}");
        assert!(
            !analyzed.covers_most(documents[2].0, documents[2].1),
            "half the question is held by the page about a merge"
        );
        let merge = analyzed.relevance_weighted(documents[2].0, documents[2].1, &weights);
        assert!(merge < RELEVANT_ENOUGH, "half of a long question: {merge}");
        let plain = analyzed.relevance_weighted("Git - Wikipedia", "Git is a version control system", &weights);
        assert!(plain < RELEVANT_ENOUGH, "the encyclopaedia page: {plain}");
    }

    #[test]
    fn a_short_question_keeps_its_strict_rule() {
        // One or two words name a thing and its qualifier: half of that is the wrong subject (`sqlite` alone for
        // `sqlite fts5`), so the whole question must be held — nothing here was relaxed on a guess.
        let two = analyze("sqlite fts5");
        assert!(
            two.covers_most("SQLite FTS5 extension", "the fts5 full-text index"),
            "both words"
        );
        assert!(
            !two.covers_most("SQLite tutorial", "a database for beginners"),
            "one word of two is not enough"
        );
        let one = analyze("photosynthèse");
        assert!(one.covers_most("Photosynthèse", "la conversion de la lumière"));
        assert!(!one.covers_most("Respiration", "l'échange de gaz"));
        // And the gate counts, it does not measure: three words need two, five need three.
        let three = analyze("postgres index used");
        assert!(three.covers_most("Is my PostgreSQL index used?", ""), "two of three");
        assert!(
            !three.covers_most("PostgreSQL tutorial", "a guide to databases"),
            "one of three"
        );
        let five = analyze("rust async http client timeout");
        assert!(
            five.covers_most("Rust async HTTP client", "timeouts on a request"),
            "three of five"
        );
        assert!(!five.covers_most("Rust client", "a tutorial"), "two of five");
    }
}
