//! The title a session gets before a small model names it.
//!
//! Three layers, from best to last resort: the small local model (`title_model`), the chat's own model asked once for a
//! few words (`chat_title`), and the first words of the first message cleaned of their politeness (`initial_title`).

use std::sync::Arc;
use std::time::Duration;

use seshat_core_types::{ErrorKind, Message};
use seshat_model_api::{CancellationToken, Model, ModelOptions, ModelRequest, Reasoning, complete};

const MAX_WORDS: usize = 6;
const MAX_CHARS: usize = 48;

/// A title written by a model has at most this many words.
const MODEL_TITLE_WORDS: usize = 5;

/// How long the chat model may take to name a session: a title is never worth a wait.
const CHAT_TITLE_WAIT: Duration = Duration::from_secs(25);

/// How much of the message the chat model reads to name the session.
const CHAT_TITLE_INPUT_CHARS: usize = 1_500;

/// Openings that say nothing about the subject, longest first: a title beginning with them is noise. Compared word by word,
/// lower case, without punctuation, and dropped one after the other while something else follows.
const WEAK_LEADS: &[&[&str]] = &[
    &["s", "il", "te", "plait"],
    &["s", "il", "vous", "plait"],
    &["i", "would", "like", "you", "to"],
    &["i", "want", "you", "to"],
    &["i", "would", "like", "to"],
    &["i", "want", "to"],
    &["i", "need", "you", "to"],
    &["i", "need", "to"],
    &["i", "need"],
    &["help", "me", "to"],
    &["help", "me"],
    &["can", "you"],
    &["could", "you"],
    &["would", "you"],
    &["will", "you"],
    &["peux", "tu"],
    &["peut", "tu"],
    &["pourrais", "tu"],
    &["pouvez", "vous"],
    &["pourriez", "vous"],
    &["j", "aimerais"],
    &["je", "voudrais"],
    &["je", "veux"],
    &["aide", "moi", "a"],
    &["aide", "moi"],
    &["please"],
    &["hello"],
    &["hey"],
    &["hi"],
    &["bonjour"],
    &["bonsoir"],
    &["salut"],
    &["ok"],
    &["okay"],
    &["so"],
    &["alors"],
    &["svp"],
];

/// A title from the first message when no model could name it: links dropped, the first line, the opening politeness
/// dropped, cut at the first end of sentence, a few words, a capital first letter, an ellipsis when long. `None` when nothing
/// is left (an empty message, or only a link or a greeting).
#[must_use]
pub(crate) fn initial_title(prompt: &str) -> Option<String> {
    let line = prompt.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut words: Vec<&str> = line.split_whitespace().filter(|w| !is_url(w)).collect();
    drop_weak_leads(&mut words);
    if words.is_empty() {
        return None;
    }
    // The first sentence says what it is about; the rest is detail. Kept only when it leaves at least two words.
    if let Some(end) = words.iter().position(|w| ends_sentence(w))
        && end >= 1
    {
        words.truncate(end + 1);
    }
    let mut title = words.iter().take(MAX_WORDS).copied().collect::<Vec<_>>().join(" ");
    title = title
        .trim_matches(|c: char| c.is_ascii_punctuation() && c != '(' && c != '"')
        .trim()
        .to_owned();
    if title.is_empty() {
        return None;
    }
    if words.len() > MAX_WORDS || title.chars().count() > MAX_CHARS {
        let cut: String = title.chars().take(MAX_CHARS - 1).collect();
        title = format!(
            "{}…",
            cut.trim_end().trim_end_matches(|c: char| c.is_ascii_punctuation())
        );
    }
    Some(capitalise(&title))
}

/// What asking the chat's model for a title came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ChatTitle {
    /// A title to use.
    Title(String),
    /// Nothing usable: the call failed, took too long or answered no title (the caller keeps what it had).
    Nothing,
    /// The provider is rate limited or overloaded: it should not be asked for titles again, they cost the turn its own call.
    Limited,
}

/// Whether the provider is known to allow little parallelism, so that a title asked beside the turn would take the turn's own place: Z.AI
/// (and its coding plans) and the free models of `OpenRouter`.
pub(crate) fn limits_parallelism(provider: &str, model: &str) -> bool {
    matches!(provider, "zai" | "zhipuai" | "zai-coding-plan" | "zhipuai-coding-plan") || model.ends_with(":free")
}

/// A title for the session from the chat's own model, asked once and briefly: at most five words in the language of the
/// message.
pub(crate) async fn chat_title(model: &Arc<dyn Model>, text: &str) -> ChatTitle {
    let input: String = text.chars().take(CHAT_TITLE_INPUT_CHARS).collect();
    let mut options = ModelOptions::default();
    options.max_tokens = Some(64);
    // A title needs no thinking: as little reasoning as the provider allows, which also leaves the room to the text.
    options.reasoning = Reasoning::Minimal;
    let request = ModelRequest::new(vec![Message::user(input)])
        .with_system(
            "Name the conversation that begins with the user's message below. Reply with a title of at most five words, \
             in the language of the message, that says what it is about. The title only: no quotes, no final period, no \
             prefix. Do not answer the message.",
        )
        .with_options(options);
    let cancel = CancellationToken::new();
    let call = complete(model.as_ref(), &request, cancel.clone());
    let completion = match tokio::time::timeout(CHAT_TITLE_WAIT, call).await {
        Ok(Ok(completion)) => completion,
        Ok(Err(error)) => {
            return if matches!(error.kind(), ErrorKind::Unavailable | ErrorKind::CircuitOpen) {
                ChatTitle::Limited
            } else {
                ChatTitle::Nothing
            };
        }
        Err(_) => {
            cancel.cancel();
            return ChatTitle::Nothing;
        }
    };
    clean_model_title(&completion.message.text()).map_or(ChatTitle::Nothing, ChatTitle::Title)
}

/// What a model answered, made a title: the first line, a label and quotes removed, a few words. `None` when it is empty
/// or reads as an answer rather than a title (too long).
fn clean_model_title(answer: &str) -> Option<String> {
    let line = answer.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line
        .trim_start_matches(|c: char| c == '#' || c == '*' || c.is_whitespace())
        .trim_start_matches("Title:")
        .trim_start_matches("Titre :")
        .trim_start_matches("Titre:")
        .trim();
    let line =
        line.trim_matches(|c: char| matches!(c, '"' | '\'' | '«' | '»' | '*' | '`' | '“' | '”') || c.is_whitespace());
    let line = line.trim_end_matches(['.', '!', '?', ':', ';', ',']).trim();
    // More than a dozen words is an answer, not a title; a few too many are cut at five.
    if line.is_empty() || line.split_whitespace().count() > 12 {
        return None;
    }
    let line = line
        .split_whitespace()
        .take(MODEL_TITLE_WORDS)
        .collect::<Vec<_>>()
        .join(" ");
    let line = line.trim_end_matches(['.', '!', '?', ':', ';', ',']).trim();
    let title: String = if line.chars().count() > MAX_CHARS {
        let cut: String = line.chars().take(MAX_CHARS - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        line.to_owned()
    };
    Some(capitalise(&title))
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn drop_weak_leads(words: &mut Vec<&str>) {
    'again: loop {
        for lead in WEAK_LEADS {
            if words.len() > lead_len(lead) && starts_with_lead(words, lead) {
                let drop = words_taken(words, lead);
                words.drain(..drop);
                continue 'again;
            }
        }
        return;
    }
}

/// How many written words a lead spans: "s'il" is one written word that normalises to two lead words.
fn lead_len(lead: &[&str]) -> usize {
    lead.len().min(1)
}

fn starts_with_lead(words: &[&str], lead: &[&str]) -> bool {
    let mut normalised = Vec::new();
    for word in words.iter().take(lead.len() + 1) {
        normalised.extend(normalise(word));
    }
    normalised.len() >= lead.len() && normalised.iter().zip(lead).all(|(a, b)| a == b)
}

/// How many written words the lead covers, counting the normalised pieces of each.
fn words_taken(words: &[&str], lead: &[&str]) -> usize {
    let (mut seen, mut taken) = (0, 0);
    for word in words {
        if seen >= lead.len() {
            break;
        }
        seen += normalise(word).len();
        taken += 1;
    }
    taken
}

/// A written word as the lower-case pieces of letters it holds: "S'il" is `s`, `il`; "peux-tu" is `peux`, `tu`.
fn normalise(word: &str) -> Vec<String> {
    word.to_lowercase()
        .replace(['é', 'è', 'ê'], "e")
        .replace('à', "a")
        .replace('î', "i")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|piece| !piece.is_empty())
        .map(str::to_owned)
        .collect()
}

fn ends_sentence(word: &str) -> bool {
    word.ends_with(['.', '?', '!', ':', ';'])
}

fn is_url(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    word.starts_with("http://") || word.starts_with("https://") || word.starts_with("www.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn politeness_is_dropped() {
        assert_eq!(
            initial_title("Peux-tu m'expliquer comment marche la compaction ?").as_deref(),
            Some("M'expliquer comment marche la compaction")
        );
        assert_eq!(
            initial_title("Hello, can you fix the login bug in auth.rs").as_deref(),
            Some("Fix the login bug in auth.rs")
        );
        assert_eq!(
            initial_title("S'il te plaît, résume ce document").as_deref(),
            Some("Résume ce document")
        );
    }

    #[test]
    fn the_first_sentence_is_kept() {
        assert_eq!(
            initial_title("Refactor the parser. Also add tests and update the docs afterwards").as_deref(),
            Some("Refactor the parser")
        );
    }

    #[test]
    fn long_messages_are_cut_with_an_ellipsis() {
        let title = initial_title("one two three four five six seven eight nine ten").unwrap();
        assert_eq!(title, "One two three four five six…");
    }

    #[test]
    fn nothing_left_is_none() {
        assert_eq!(initial_title("   "), None);
        assert_eq!(initial_title("https://example.com"), None);
        assert_eq!(initial_title("Bonjour").as_deref(), Some("Bonjour"));
    }

    #[test]
    fn a_model_answer_becomes_a_title() {
        assert_eq!(
            clean_model_title("\"Fixing the login bug.\"\n").as_deref(),
            Some("Fixing the login bug")
        );
        assert_eq!(
            clean_model_title("Titre : « Compaction du contexte »").as_deref(),
            Some("Compaction du contexte")
        );
        assert_eq!(clean_model_title("   \n"), None);
        assert_eq!(
            clean_model_title("Comparing mutexes and semaphores in detail today").as_deref(),
            Some("Comparing mutexes and semaphores in")
        );
        assert_eq!(
            clean_model_title(
                "Sure! Here is a long answer that is clearly not a title but a whole explanation of things"
            ),
            None
        );
    }

    #[test]
    fn providers_that_allow_little_parallelism_are_known() {
        assert!(limits_parallelism("zai", "glm-4.7-flash"));
        assert!(limits_parallelism("zai-coding-plan", "glm-5"));
        assert!(limits_parallelism(
            "openrouter",
            "nvidia/nemotron-3-ultra-550b-a55b:free"
        ));
        assert!(!limits_parallelism("openai", "gpt-5-mini"));
        assert!(!limits_parallelism("deepseek", "deepseek-chat"));
    }
}
