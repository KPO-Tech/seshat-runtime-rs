//! Reasoning that a model writes inline, between `<think>` and `</think>`, in its ordinary text: local reasoning models
//! (`DeepSeek-R1`, `QwQ` and others) served through an OpenAI-compatible endpoint do it when the server has no field of its own for
//! it. The stream shows such a span as thinking, and the finished message keeps it as a thinking block, so the answer is the
//! answer and the reasoning is the reasoning.

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

/// Cuts streamed text into pieces of answer and pieces of reasoning. A tag may arrive split across chunks, as far as one byte at
/// a time: what could still become a tag is held back until the next chunk says.
#[derive(Debug, Default)]
pub(crate) struct ThinkSplitter {
    inside: bool,
    held: String,
}

impl ThinkSplitter {
    /// Feeds a chunk; returns the pieces ready to show, in order, each flagged `true` when it is reasoning.
    pub(crate) fn feed(&mut self, chunk: &str) -> Vec<(bool, String)> {
        let mut pieces = Vec::new();
        let mut buffer = std::mem::take(&mut self.held);
        buffer.push_str(chunk);
        loop {
            let tag = if self.inside { CLOSE } else { OPEN };
            if let Some(at) = buffer.find(tag) {
                push(&mut pieces, self.inside, &buffer[..at]);
                self.inside = !self.inside;
                buffer.drain(..at + tag.len());
                continue;
            }
            // No whole tag: what ends like the start of one waits for the next chunk.
            let keep = (1..tag.len())
                .rev()
                .find(|&n| {
                    buffer.len() >= n
                        && buffer.is_char_boundary(buffer.len() - n)
                        && tag.starts_with(&buffer[buffer.len() - n..])
                })
                .unwrap_or(0);
            let cut = buffer.len() - keep;
            push(&mut pieces, self.inside, &buffer[..cut]);
            buffer[cut..].clone_into(&mut self.held);
            return pieces;
        }
    }

    /// The stream ended: what was held back was never a tag.
    pub(crate) fn finish(&mut self) -> Vec<(bool, String)> {
        let mut pieces = Vec::new();
        let held = std::mem::take(&mut self.held);
        push(&mut pieces, self.inside, &held);
        pieces
    }
}

fn push(pieces: &mut Vec<(bool, String)>, thinking: bool, text: &str) {
    if !text.is_empty() {
        pieces.push((thinking, text.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::ThinkSplitter;

    /// Everything the splitter says about `chunks`, the two kinds joined.
    fn split(chunks: &[&str]) -> (String, String) {
        let mut splitter = ThinkSplitter::default();
        let (mut answer, mut thinking) = (String::new(), String::new());
        let mut take = |pieces: Vec<(bool, String)>| {
            for (is_thinking, text) in pieces {
                if is_thinking {
                    thinking.push_str(&text);
                } else {
                    answer.push_str(&text);
                }
            }
        };
        for chunk in chunks {
            take(splitter.feed(chunk));
        }
        take(splitter.finish());
        (answer, thinking)
    }

    #[test]
    fn a_span_between_the_tags_is_reasoning_and_the_rest_is_the_answer() {
        assert_eq!(
            split(&["<think>plan it</think>Hello"]),
            ("Hello".into(), "plan it".into())
        );
        assert_eq!(
            split(&["Hi <think>a</think> and <think>b</think>end"]),
            ("Hi  and end".into(), "ab".into())
        );
        assert_eq!(split(&["no tags at all"]), ("no tags at all".into(), String::new()));
    }

    #[test]
    fn a_tag_split_anywhere_is_still_a_tag_even_one_byte_at_a_time() {
        let text = "<think>why</think>because";
        let bytes: Vec<String> = text.chars().map(String::from).collect();
        let chunks: Vec<&str> = bytes.iter().map(String::as_str).collect();
        assert_eq!(split(&chunks), ("because".into(), "why".into()));
        assert_eq!(split(&["<thi", "nk>x</th", "ink>y"]), ("y".into(), "x".into()));
    }

    #[test]
    fn what_only_looks_like_a_tag_is_text_and_an_unclosed_span_stays_reasoning() {
        assert_eq!(split(&["a < b and <thin"]), ("a < b and <thin".into(), String::new()));
        assert_eq!(split(&["<think>never closed"]), (String::new(), "never closed".into()));
        assert_eq!(
            split(&["caf\u{e9} <think>\u{e9}t\u{e9}</think>fin"]),
            ("caf\u{e9} fin".into(), "\u{e9}t\u{e9}".into())
        );
    }
}
