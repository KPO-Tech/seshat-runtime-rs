//! Server-sent events: bytes in, `data:` payloads out.
//!
//! Only what the Chat Completions stream uses is kept: each `data:` line is one payload (the stream never spreads a
//! payload over several `data:` lines), comments and other fields are skipped, and `[DONE]` ends the stream.

/// One thing the decoder found in the bytes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SseItem {
    /// The text of a `data:` line.
    Data(String),
    /// `data: [DONE]`: the server has finished.
    Done,
}

/// Splits a byte stream into payloads. Bytes are kept until a whole line has arrived, so a chunk may end anywhere,
/// even inside a UTF-8 character.
#[derive(Debug, Default)]
pub(crate) struct SseDecoder {
    buffer: Vec<u8>,
    // Bytes of `buffer` already searched for a line end, so a long line split into many chunks is scanned once.
    scanned: usize,
}

impl SseDecoder {
    /// Adds `bytes` and appends the payloads of every line they complete to `out`.
    pub(crate) fn push(&mut self, bytes: &[u8], out: &mut Vec<SseItem>) {
        self.buffer.extend_from_slice(bytes);
        let mut start = 0;
        let mut search = self.scanned;
        while let Some(offset) = self.buffer[search..].iter().position(|&byte| byte == b'\n') {
            let end = search + offset;
            if let Some(item) = parse_line(&self.buffer[start..end]) {
                out.push(item);
            }
            start = end + 1;
            search = start;
        }
        self.buffer.drain(..start);
        self.scanned = self.buffer.len();
    }

    /// The stream ended: a last line without a line end still counts.
    pub(crate) fn finish(&mut self, out: &mut Vec<SseItem>) {
        let rest = std::mem::take(&mut self.buffer);
        self.scanned = 0;
        if let Some(item) = parse_line(&rest) {
            out.push(item);
        }
    }
}

fn parse_line(line: &[u8]) -> Option<SseItem> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let value = line.strip_prefix(b"data:")?;
    let value = value.strip_prefix(b" ").unwrap_or(value);
    // Invalid UTF-8 cannot be JSON: keep it visible, the JSON decoding reports the corrupt payload.
    let value = String::from_utf8_lossy(value);
    if value.trim() == "[DONE]" {
        return Some(SseItem::Done);
    }
    (!value.trim().is_empty()).then(|| SseItem::Data(value.into_owned()))
}

#[cfg(test)]
mod tests {
    use super::{SseDecoder, SseItem};

    fn decode_in_pieces(input: &[u8], piece: usize) -> Vec<SseItem> {
        let mut decoder = SseDecoder::default();
        let mut out = Vec::new();
        for chunk in input.chunks(piece) {
            decoder.push(chunk, &mut out);
        }
        decoder.finish(&mut out);
        out
    }

    #[test]
    fn payloads_and_done() {
        let input = b"data: {\"a\":1}\n\ndata:{\"b\":2}\n\ndata: [DONE]\n\n";
        assert_eq!(
            decode_in_pieces(input, input.len()),
            [
                SseItem::Data("{\"a\":1}".into()),
                SseItem::Data("{\"b\":2}".into()),
                SseItem::Done
            ]
        );
    }

    #[test]
    fn every_split_decodes_the_same() {
        let input = "data: {\"text\":\"caf\u{e9} \u{1f600}\"}\r\n\r\n: keep-alive\n\ndata: [DONE]\r\n".as_bytes();
        let whole = decode_in_pieces(input, input.len());
        assert_eq!(
            whole,
            [
                SseItem::Data("{\"text\":\"caf\u{e9} \u{1f600}\"}".into()),
                SseItem::Done
            ]
        );
        for piece in 1..input.len() {
            assert_eq!(decode_in_pieces(input, piece), whole, "split every {piece} bytes");
        }
    }

    #[test]
    fn comments_other_fields_and_blank_data_are_skipped() {
        let input = b": ping\nevent: message\nid: 7\nretry: 100\ndata:\ndata:   \nnot a field at all\ndata: x\n";
        assert_eq!(decode_in_pieces(input, 3), [SseItem::Data("x".into())]);
    }

    #[test]
    fn last_line_without_line_end() {
        assert_eq!(decode_in_pieces(b"data: {}", 2), [SseItem::Data("{}".into())]);
    }
}
