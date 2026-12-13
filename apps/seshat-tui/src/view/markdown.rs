//! Markdown to lines: what a terminal can hold of it, and no more.
//!
//! Headings, bold and italic, inline code, lists, links (their target in parentheses after the text), rules and fenced
//! code. Tables are flattened by the reader itself; images are not fetched.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::view::{BASE, ORANGE, accent, dim};

/// The lines of a Markdown text, styled but not wrapped (the caller's paragraph wraps them).
pub(crate) fn lines(text: &str) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut style = Style::default();
    let mut in_code = false;
    let mut depth: usize = 0;
    let mut links: Vec<String> = Vec::new();
    for event in Parser::new_ext(text, Options::empty()) {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                flush(&mut out, &mut spans);
                style = accent(BASE).add_modifier(Modifier::BOLD);
            }
            Event::End(TagEnd::Heading(_) | TagEnd::Paragraph) => {
                flush(&mut out, &mut spans);
                out.push(Line::default());
            }
            Event::Start(Tag::Strong) => style = style.add_modifier(Modifier::BOLD),
            Event::End(TagEnd::Strong) => style = style.remove_modifier(Modifier::BOLD),
            Event::Start(Tag::Emphasis) => style = style.add_modifier(Modifier::ITALIC),
            Event::End(TagEnd::Emphasis) => style = style.remove_modifier(Modifier::ITALIC),
            Event::Start(Tag::CodeBlock(_)) => {
                flush(&mut out, &mut spans);
                in_code = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                in_code = false;
                out.push(Line::default());
            }
            Event::Start(Tag::List(_)) => depth += 1,
            Event::End(TagEnd::List(_)) => depth = depth.saturating_sub(1),
            Event::Start(Tag::Item) => {
                flush(&mut out, &mut spans);
                let indent = "  ".repeat(depth.saturating_sub(1));
                spans.push(Span::raw(format!("{indent}• ")));
            }

            Event::Start(Tag::Link { dest_url, .. }) => {
                links.push(dest_url.to_string());
                style = style.add_modifier(Modifier::UNDERLINED);
            }
            Event::End(TagEnd::Link) => {
                style = style.remove_modifier(Modifier::UNDERLINED);
                if let Some(target) = links.pop() {
                    spans.push(Span::styled(format!(" ({target})"), dim()));
                }
            }
            Event::Text(text) => {
                if in_code {
                    for line in text.lines() {
                        out.push(Line::from(Span::styled(format!("  {line}"), dim())));
                    }
                } else {
                    spans.push(Span::styled(text.to_string(), style));
                }
            }
            Event::Code(text) => spans.push(Span::styled(text.to_string(), accent(ORANGE))),
            Event::End(TagEnd::Item) | Event::Start(Tag::Paragraph) | Event::SoftBreak | Event::HardBreak => {
                flush(&mut out, &mut spans);
            }
            Event::Rule => {
                flush(&mut out, &mut spans);
                out.push(Line::from(Span::styled("─".repeat(20), dim())));
            }
            _ => {}
        }
    }
    flush(&mut out, &mut spans);
    out
}

/// Ends the line being built, if it has anything.
fn flush(out: &mut Vec<Line<'static>>, spans: &mut Vec<Span<'static>>) {
    if !spans.is_empty() {
        out.push(Line::from(std::mem::take(spans)));
    }
}
