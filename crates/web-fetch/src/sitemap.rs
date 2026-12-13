//! Sitemaps: the addresses a site publishes for crawlers.
//!
//! Only what a sitemap states is read: each `<url>` block's `<loc>` and, when present, its `<lastmod>`; an index
//! (`<sitemapindex>`) gives the addresses of other sitemaps instead. No XML parser is needed for two fields, and the
//! scanners below keep the cost linear in the document.

use std::io::Read as _;

/// One entry of a sitemap: an address, and when it last changed if the sitemap says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// The address, its XML entities decoded.
    pub(crate) url: String,
    /// The `<lastmod>` the entry gives, as written.
    pub(crate) lastmod: Option<String>,
}

/// Whether `text` is an index of sitemaps rather than a list of pages.
#[must_use]
pub(crate) fn is_index(text: &str) -> bool {
    text.to_ascii_lowercase().contains("<sitemapindex")
}

/// The entries of `text`: the `<url>` blocks of a sitemap, or the `<sitemap>` blocks of an index.
#[must_use]
pub(crate) fn entries(text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (open, close) in [("<url>", "</url>"), ("<sitemap>", "</sitemap>")] {
        for block in blocks(text, open, close) {
            let Some(url) = field(block, "loc") else {
                continue;
            };
            entries.push(Entry {
                url,
                lastmod: field(block, "lastmod"),
            });
        }
    }
    entries
}

/// `bytes` as text, decompressed when they are a gzip stream (many sitemaps are served as `.xml.gz`); at most `limit`
/// bytes are decompressed, so a hostile archive cannot grow without end.
#[must_use]
pub(crate) fn decode(bytes: &[u8], limit: usize) -> Option<String> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut text = String::new();
        flate2::read::GzDecoder::new(bytes)
            .take(u64::try_from(limit).unwrap_or(u64::MAX))
            .read_to_string(&mut text)
            .ok()?;
        Some(text)
    } else {
        Some(String::from_utf8_lossy(&bytes[..bytes.len().min(limit)]).into_owned())
    }
}

/// The text of every `open`…`close` block of `text`, without the delimiters.
fn blocks<'a>(text: &'a str, open: &str, close: &str) -> Vec<&'a str> {
    // ASCII lower casing keeps byte offsets: the tags are ASCII, so an index in the copy is one in the original.
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = lower[from..].find(open) {
        let start = from + start + open.len();
        let Some(end) = lower[start..].find(close) else {
            break;
        };
        found.push(&text[start..start + end]);
        from = start + end + close.len();
    }
    found
}

/// The text of `name`'s element inside `block`, its entities decoded.
fn field(block: &str, name: &str) -> Option<String> {
    let lower = block.to_ascii_lowercase();
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = lower.find(&open)? + open.len();
    let end = start + lower[start..].find(&close)?;
    let value = crate::text::plain(&block[start..end]);
    let value = value.trim().to_owned();
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::{Entry, decode, entries, is_index};

    const SITEMAP: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
        <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
          <url><loc>https://site.test/a</loc><lastmod>2026-05-02</lastmod></url>
          <url><loc>https://site.test/b?x=1&amp;y=2</loc></url>
          <url><lastmod>2026-01-01</lastmod></url>
        </urlset>"#;

    const INDEX: &str = r"<sitemapindex>
          <sitemap><loc>https://site.test/sitemap-1.xml</loc></sitemap>
          <sitemap><loc>https://site.test/sitemap-2.xml.gz</loc><lastmod>2026-06-01</lastmod></sitemap>
        </sitemapindex>";

    #[test]
    fn a_sitemap_gives_its_addresses_with_their_dates() {
        assert!(!is_index(SITEMAP));
        assert_eq!(
            entries(SITEMAP),
            [
                Entry {
                    url: "https://site.test/a".to_owned(),
                    lastmod: Some("2026-05-02".to_owned()),
                },
                Entry {
                    url: "https://site.test/b?x=1&y=2".to_owned(),
                    lastmod: None,
                },
            ],
            "entities decoded, entries without an address skipped"
        );
    }

    #[test]
    fn an_index_gives_its_child_sitemaps() {
        assert!(is_index(INDEX));
        let entries = entries(INDEX);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].url, "https://site.test/sitemap-1.xml");
        assert_eq!(entries[1].lastmod.as_deref(), Some("2026-06-01"));
    }

    #[test]
    fn a_document_with_no_entry_gives_none() {
        assert!(entries("<html><body>Not a sitemap.</body></html>").is_empty());
        assert!(entries("").is_empty());
    }

    #[test]
    fn plain_text_is_kept_and_gzip_is_decompressed() {
        assert_eq!(decode(b"<urlset></urlset>", 100).as_deref(), Some("<urlset></urlset>"));
        assert_eq!(decode(b"short", 3).as_deref(), Some("sho"), "cut at the limit");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, b"<urlset><url><loc>https://a.test/</loc></url></urlset>").unwrap();
        let bytes = gz.finish().unwrap();
        assert_eq!(
            decode(&bytes, 10_000).as_deref(),
            Some("<urlset><url><loc>https://a.test/</loc></url></urlset>")
        );
    }
}
