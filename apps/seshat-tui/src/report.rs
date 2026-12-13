//! A key report that a Windows console delivered as text.
//!
//! `Shift+Enter` has no legacy encoding, so a terminal can only report it as a `CSI … u` sequence. Windows Terminal
//! does that once it is told to (`{"action": "sendInput", "input": "\u{1b}[13;2u"}` bound to the key), but the console
//! host in front of this process does not read that report: it queues its characters as key presses, and the escape
//! byte — which names no virtual key — never arrives. What reaches the client is `[13;2u`, and without this buffer it is
//! typed into the composer, six characters nobody pressed.
//!
//! The characters of one report arrive together, so they are held for [`BURST`] and only typed if the burst was simply
//! typing. A paste is never seen here: it arrives as one bracketed-paste event.

use std::time::{Duration, Instant};

/// How long the characters of a report may keep arriving; past it they are typing.
const BURST: Duration = Duration::from_millis(150);

/// The longest text that can still be the start of a report; a report is eight characters at most.
const LIMIT: usize = 16;

/// The code a report names for the return key.
const ENTER: u32 = 13;

/// What the buffer did with a character.
pub(crate) enum Taken {
    /// Still could be a report: nothing is typed yet.
    Waiting,
    /// Typing, to be put in the composer.
    Typed(String),
    /// `Enter` with a modifier held: a new line, not a sent message.
    Newline,
    /// A report for a key this client has nothing to do with.
    Ignored,
}

/// The text received since the last thing that was plainly typing, and when its first character arrived.
#[derive(Default)]
pub(crate) struct Buffer {
    text: String,
    since: Option<Instant>,
}

impl Buffer {
    /// Adds a typed character and answers what the text received so far turned out to be.
    pub(crate) fn push(&mut self, character: char, now: Instant) -> Taken {
        if self.text.is_empty() {
            self.since = Some(now);
        }
        self.text.push(character);
        match fate(&self.text) {
            Fate::Prefix if self.text.len() < LIMIT => Taken::Waiting,
            Fate::Prefix | Fate::Typing => self.typed(),
            Fate::Report { code, modifiers } => {
                self.forget();
                if code == ENTER && modifiers != 0 {
                    Taken::Newline
                } else {
                    Taken::Ignored
                }
            }
        }
    }

    /// What waited too long to still be a report, taken out to be typed.
    pub(crate) fn stale(&mut self, now: Instant) -> Option<String> {
        match self.since {
            Some(since) if now.duration_since(since) >= BURST => self.taken(),
            _ => None,
        }
    }

    /// Everything waiting, taken out: another key means the burst was not a report.
    pub(crate) fn take(&mut self) -> Option<String> {
        self.taken()
    }

    /// The waiting text as typing.
    fn typed(&mut self) -> Taken {
        Taken::Typed(self.take_text())
    }

    fn taken(&mut self) -> Option<String> {
        let text = self.take_text();
        (!text.is_empty()).then_some(text)
    }

    fn take_text(&mut self) -> String {
        self.since = None;
        std::mem::take(&mut self.text)
    }

    fn forget(&mut self) {
        self.since = None;
        self.text.clear();
    }
}

/// What a piece of received text is.
enum Fate {
    /// The start of a report that is still arriving.
    Prefix,
    /// A whole report: the key it names, with its modifiers as the protocol's bit mask.
    Report { code: u32, modifiers: u32 },
    /// Typing.
    Typing,
}

/// Reads `text` as the report it might be.
///
/// `CSI code ; modifiers u` is the shape; the `CSI` itself is missing, which is the whole point of this module.
fn fate(text: &str) -> Fate {
    let Some(rest) = text.strip_prefix('[') else {
        return Fate::Typing;
    };
    let (body, closed) = match rest.strip_suffix('u') {
        Some(body) => (body, true),
        None => (rest, false),
    };
    let mut fields = body.split(';');
    let code = fields.next().unwrap_or_default();
    let modifiers = fields.next();
    if fields.next().is_some()
        || !code.chars().all(|character| character.is_ascii_digit())
        || modifiers.is_some_and(|field| !field.chars().all(|character| character.is_ascii_digit()))
    {
        return Fate::Typing;
    }
    // An empty field is not a report yet: the digits are still arriving.
    if !closed || code.is_empty() || modifiers.is_some_and(str::is_empty) {
        return Fate::Prefix;
    }
    let Ok(code) = code.parse() else {
        return Fate::Typing;
    };
    let modifiers = modifiers.map_or(0, |field| field.parse().unwrap_or_default());
    Fate::Report { code, modifiers }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Buffer, Taken};

    /// A moment `step` tenths of a second after the start, so a burst's timing is the test's own.
    fn at(moment: u32) -> Instant {
        Instant::now() + Duration::from_millis(u64::from(moment) * 100)
    }

    /// Types `text` as one burst and gives back everything that was taken out as typing, joined.
    fn typed(buffer: &mut Buffer, text: &str) -> (String, Taken) {
        let mut typed = String::new();
        let mut last = Taken::Waiting;
        for (index, character) in text.chars().enumerate() {
            last = buffer.push(character, at(u32::try_from(index).unwrap_or_default()));
            if let Taken::Typed(text) = &last {
                typed.push_str(text);
            }
        }
        (typed, last)
    }

    #[test]
    fn a_shift_return_report_is_a_new_line() {
        assert!(matches!(typed(&mut Buffer::default(), "[13;2u").1, Taken::Newline));
        assert!(matches!(typed(&mut Buffer::default(), "[13;5u").1, Taken::Newline));
    }

    #[test]
    fn a_report_names_its_key_and_nothing_is_typed() {
        let mut buffer = Buffer::default();
        let (typed, taken) = typed(&mut buffer, "[13;2u");
        assert!(matches!(taken, Taken::Newline));
        assert!(typed.is_empty(), "{typed:?}");
        assert!(buffer.take().is_none());
    }

    #[test]
    fn a_plain_return_report_is_ignored() {
        // `CSI 13 u`: the return key with no modifier, which is what an ordinary `Enter` already is.
        assert!(matches!(typed(&mut Buffer::default(), "[13u").1, Taken::Ignored));
        // A key this client has nothing to do with: `Ctrl+Tab`.
        assert!(matches!(typed(&mut Buffer::default(), "[9;5u").1, Taken::Ignored));
    }

    #[test]
    fn typing_is_typed() {
        let mut buffer = Buffer::default();
        let (typed, _) = typed(&mut buffer, "hello");
        assert_eq!(typed, "hello");
    }

    #[test]
    fn a_bracket_that_becomes_a_word_is_typing() {
        let mut buffer = Buffer::default();
        let (typed, _) = typed(&mut buffer, "[hello]");
        assert_eq!(typed, "[hello]");
        assert!(buffer.take().is_none());
    }

    #[test]
    fn a_bracket_alone_waits_then_is_typed() {
        let mut buffer = Buffer::default();
        assert!(matches!(buffer.push('[', at(0)), Taken::Waiting));
        assert_eq!(buffer.stale(at(1)), None);
        assert_eq!(buffer.stale(at(2)).as_deref(), Some("["));
        assert!(buffer.stale(at(3)).is_none());
    }

    #[test]
    fn another_key_ends_a_burst() {
        let mut buffer = Buffer::default();
        assert!(matches!(buffer.push('[', at(0)), Taken::Waiting));
        assert!(matches!(buffer.push('1', at(1)), Taken::Waiting));
        assert_eq!(buffer.take().as_deref(), Some("[1"));
        // The half that arrived first is typing, and the whole burst is still one message.
        assert!(matches!(buffer.push('[', at(2)), Taken::Waiting));
        assert!(matches!(buffer.push('1', at(3)), Taken::Waiting));
        assert_eq!(buffer.stale(at(20)).as_deref(), Some("[1"));
    }
}
