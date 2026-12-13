//! The small text helpers the search readers share: a JSON field as text, a snippet's markup removed, HTML entities
//! decoded. One copy, so an engine's answer and a page's metadata read the same way.

use serde_json::Value;

/// `value[field]` as trimmed text; empty when the field is missing or is not a string.
pub fn field(value: &Value, field: &str) -> String {
    value
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// Decodes the HTML entities a search engine leaves in titles and snippets (`&#232;`, `&amp;`), so that a word written
/// with an entity (`photosynth&#232;se`) is the same word as one written with the letter (`photosynthèse`). An unknown
/// or unfinished entity is left as written.
#[must_use]
pub fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let decoded = after.find(';').filter(|&end| end <= 10).and_then(|end| {
            let name = &after[1..end];
            let c = match name {
                "quot" => Some('"'),
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                    .and_then(char::from_u32),
            }?;
            Some((c, end))
        });
        if let Some((c, end)) = decoded {
            out.push(c);
            rest = &after[end + 1..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

/// `text` without HTML tags, its entities decoded (the ones the sources use, and every numeric one), its blank runs
/// made one space.
#[must_use]
pub fn plain(text: &str) -> String {
    let mut untagged = String::with_capacity(text.len());
    let mut inside = false;
    for c in text.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => untagged.push(c),
            _ => {}
        }
    }
    decode_entities(&untagged)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The seconds since 1970-01-01 now (0 if the clock is before it).
#[must_use]
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// `seconds` since the epoch as `2026-12-02T09:30:00Z` (civil date from days: Howard Hinnant's public-domain algorithm).
#[must_use]
pub fn rfc3339(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or(0) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let rest = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The longest passage `find` shows whole; a longer one is cut (its start is where the words most often are).
const PASSAGE_CHARS: usize = 1500;

/// The passages of `content` (paragraphs of Markdown, split at blank lines) that hold the words of `find`, in page order,
/// each marked with the character it starts at, within `budget` characters. When no passage holds every word, those
/// holding the most are shown and it is said. Words are compared folded (case, accents), so `Ecole` finds `école`.
#[must_use]
pub fn passages(content: &str, find: &str, budget: usize) -> String {
    use std::fmt::Write as _;
    let mut words: Vec<String> = Vec::new();
    for word in crate::query::fold(find).split(|c: char| !c.is_alphanumeric()) {
        if word.chars().count() >= 2 && !words.iter().any(|known| known == word) {
            words.push(word.to_owned());
        }
    }
    if words.is_empty() {
        return "[`find` holds no word to look for]".to_owned();
    }
    let mut found: Vec<(usize, usize, &str)> = Vec::new();
    let mut at = 0_usize;
    for paragraph in content.split("\n\n") {
        let folded = crate::query::fold(paragraph);
        let held = words.iter().filter(|word| folded.contains(word.as_str())).count();
        if held > 0 {
            found.push((at, held, paragraph));
        }
        at += paragraph.chars().count() + 2;
    }
    let Some(best) = found.iter().map(|(_, held, _)| *held).max() else {
        return format!("[No passage of the page holds {}]", words.join(", "));
    };
    let mut out = if best == words.len() {
        String::new()
    } else {
        format!(
            "[No passage holds all of {}; these hold {best} of the {}]\n\n",
            words.join(", "),
            words.len()
        )
    };
    let mut left = budget;
    let mut shown = 0_usize;
    let best_ones: Vec<_> = found.iter().filter(|(_, held, _)| *held == best).collect();
    for (at, _, paragraph) in &best_ones {
        let paragraph = paragraph.trim();
        let cut: String = paragraph.chars().take(PASSAGE_CHARS.min(left)).collect();
        if cut.is_empty() {
            break;
        }
        let _ = write!(out, "[at character {at}]\n{cut}");
        if cut.chars().count() < paragraph.chars().count() {
            out.push('…');
        }
        out.push_str("\n\n");
        left = left.saturating_sub(cut.chars().count());
        shown += 1;
    }
    if shown < best_ones.len() {
        let _ = write!(
            out,
            "[... {} more passages; ask again with a narrower `find` or a larger max_chars]",
            best_ones.len() - shown
        );
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{decode_entities, field, passages, plain, rfc3339};
    use serde_json::json;

    #[test]
    fn tags_go_and_entities_are_decoded() {
        assert_eq!(plain("A <strong>bold</strong> word"), "A bold word");
        assert_eq!(
            plain("Rust <span class=\"searchmatch\">async</span> &quot;HTTP&quot; &amp; more"),
            "Rust async \"HTTP\" & more"
        );
        assert_eq!(
            plain("d&#039;assimilation l&#x27;eau AT&T"),
            "d'assimilation l'eau AT&T"
        );
    }

    #[test]
    fn an_orphan_or_unknown_entity_is_left_as_written() {
        assert_eq!(
            decode_entities("fish & chips &unknown; &#xZZ; &"),
            "fish & chips &unknown; &#xZZ; &"
        );
        assert_eq!(decode_entities("&#x1F600;"), "\u{1F600}");
    }

    #[test]
    fn a_time_is_written_as_utc() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_782_898_200), "2026-07-01T09:30:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
    }

    const PAGE: &str = "# Title

Intro about nothing.

The École fee is 40 euros.

The fee for the library is 10 euros per year.

End.";

    #[test]
    fn find_gives_the_passages_with_where_they_start() {
        let text = passages(PAGE, "ecole fee", 1000);
        assert!(text.contains("The École fee is 40 euros."), "{text}");
        assert!(text.contains("[at character 31]"), "{text}");
        // Only the passage that holds both words, not the one that holds fee alone.
        assert!(!text.contains("library"), "{text}");
    }

    #[test]
    fn find_says_when_no_passage_holds_every_word() {
        let text = passages(PAGE, "library euros zebra", 1000);
        assert!(text.contains("No passage holds all of"), "{text}");
        assert!(text.contains("library"), "{text}");
        assert!(passages(PAGE, "zebra", 1000).contains("No passage of the page holds zebra"));
        assert!(passages(PAGE, "? !", 1000).contains("no word to look for"));
    }

    #[test]
    fn find_stays_within_its_budget() {
        let long = ["fee one fee"; 40].join(
            "

",
        );
        let text = passages(&long, "fee", 60);
        assert!(text.contains("more passages"), "{text}");
        assert!(text.chars().count() < 400, "{}", text.chars().count());
    }

    #[test]
    fn a_field_is_trimmed_text_or_empty() {
        let value = json!({"a": "  hi ", "b": 3});
        assert_eq!(field(&value, "a"), "hi");
        assert_eq!(field(&value, "b"), "");
        assert_eq!(field(&value, "c"), "");
    }
}
