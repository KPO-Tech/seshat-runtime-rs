//! One output stream, kept within a byte limit: its start and its end, with the middle announced as omitted.

use std::collections::VecDeque;
use std::fmt::Write as _;

/// The kept bytes of one stream.
#[derive(Debug)]
pub struct Capture {
    head: Vec<u8>,
    head_limit: usize,
    tail: VecDeque<u8>,
    tail_limit: usize,
    total: u64,
}

impl Capture {
    /// Keeps at most `limit` bytes: the first half and the last half of the stream.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        let tail_limit = limit / 2;
        let head_limit = limit - tail_limit;
        Self {
            head: Vec::new(),
            head_limit,
            tail: VecDeque::new(),
            tail_limit,
            total: 0,
        }
    }

    /// Adds the next bytes of the stream.
    pub fn push(&mut self, mut bytes: &[u8]) {
        self.total = self.total.saturating_add(bytes.len() as u64);
        let room = self.head_limit - self.head.len();
        if room > 0 {
            let taken = room.min(bytes.len());
            self.head.extend_from_slice(&bytes[..taken]);
            bytes = &bytes[taken..];
        }
        if bytes.len() >= self.tail_limit {
            self.tail.clear();
            self.tail.extend(&bytes[bytes.len() - self.tail_limit..]);
        } else {
            let overflow = (self.tail.len() + bytes.len()).saturating_sub(self.tail_limit);
            self.tail.drain(..overflow);
            self.tail.extend(bytes);
        }
    }

    /// The bytes dropped from the middle.
    #[must_use]
    pub fn omitted(&self) -> u64 {
        self.total - (self.head.len() + self.tail.len()) as u64
    }

    /// The kept text, invalid UTF-8 replaced, with a marker where bytes were dropped.
    #[must_use]
    pub fn into_text(self) -> (String, u64) {
        let omitted = self.omitted();
        let (front, back) = self.tail.as_slices();
        let mut tail = Vec::with_capacity(front.len() + back.len());
        tail.extend_from_slice(front);
        tail.extend_from_slice(back);
        let mut text = String::from_utf8_lossy(&self.head).into_owned();
        if omitted > 0 {
            // Writing to a `String` cannot fail.
            let _ = write!(text, "\n[... {omitted} bytes omitted ...]\n");
        }
        text.push_str(&String::from_utf8_lossy(&tail));
        (text, omitted)
    }
}

#[cfg(test)]
mod tests {
    use super::Capture;

    fn capture(limit: usize, pieces: &[&[u8]]) -> (String, u64) {
        let mut capture = Capture::new(limit);
        for piece in pieces {
            capture.push(piece);
        }
        capture.into_text()
    }

    #[test]
    fn short_output_is_kept_whole() {
        assert_eq!(capture(10, &[b"hello", b" you"]), ("hello you".to_owned(), 0));
        assert_eq!(capture(10, &[b"0123456789"]), ("0123456789".to_owned(), 0));
    }

    #[test]
    fn long_output_keeps_both_ends_and_says_how_much_was_dropped() {
        let (text, omitted) = capture(6, &[b"abcdefghij"]);
        assert_eq!(omitted, 4);
        assert_eq!(text, "abc\n[... 4 bytes omitted ...]\nhij");
    }

    #[test]
    fn the_result_does_not_depend_on_how_the_stream_was_split() {
        let data: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
        let whole = capture(100, &[&data]);
        for size in [1, 3, 49, 50, 51, 999] {
            let pieces: Vec<&[u8]> = data.chunks(size).collect();
            assert_eq!(capture(100, &pieces), whole, "pieces of {size}");
        }
        assert_eq!(whole.1, 4900);
    }

    #[test]
    fn a_zero_limit_keeps_nothing() {
        assert_eq!(capture(0, &[b"abc"]), ("\n[... 3 bytes omitted ...]\n".to_owned(), 3));
    }
}
