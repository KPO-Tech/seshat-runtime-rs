//! A manual probe of the extraction: which block of a saved page is read as its content, and how much is left.
//!
//! ```sh
//! curl -fsSL https://docs.rs/ -o /tmp/docsrs.html
//! cargo run -p seshat-web-fetch --example extract_probe -- /tmp/docsrs.html
//! ```

#![allow(clippy::print_stdout, clippy::print_stderr)] // a probe prints what it measured

use seshat_web_fetch::{html_to_markdown, read_page};

fn main() {
    for path in std::env::args().skip(1) {
        let Ok(html) = std::fs::read_to_string(&path) else {
            eprintln!("cannot read {path}");
            continue;
        };
        let reading = read_page(&html, "https://example.test/");
        let markdown = html_to_markdown(&html);
        println!(
            "== {path}\n   page {} chars, main {} chars, main text {}, markdown {} chars, {} links",
            html.chars().count(),
            reading.main.chars().count(),
            text_chars(&reading.main),
            markdown.chars().count(),
            reading.links.len()
        );
        let head: String = reading.main.chars().take(300).collect();
        println!("   main starts: {}", head.replace('\n', " "));
        let title = reading.metadata.title.unwrap_or_default();
        if !title.is_empty() {
            println!("   title: {title}");
        }
    }
}

/// The characters of text in `html`, tags and attributes left out: the same rough measure the extractor scores with.
fn text_chars(html: &str) -> usize {
    let mut inside = false;
    let mut count = 0;
    for character in html.chars() {
        match character {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => count += 1,
            _ => {}
        }
    }
    count
}
