//! Drawing: what the screen shows, into a frame.
//!
//! The design is the owner's, taken from the Go terminal: a one-line header (`SESHAT`, the model, and the state of the
//! turn on the right), a landing page with the mark, the wordmark, the tagline, the keys
//! and the folder, a bordered composer with a placeholder, and a line of keys under it.

mod mark;
mod markdown;

use std::sync::OnceLock;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block as Boxed, BorderType, Clear, Padding, Paragraph, Wrap};

use crate::state::{Block, Panel, SECTIONS, Screen, Section, Status, tokens};

/// The brand's orange: the wordmark, the keys, whatever is the point.
pub(crate) const ORANGE: Color = Color::Rgb(0xe8, 0x63, 0x0a);
/// The near-white of body text.
pub(crate) const BASE: Color = Color::Rgb(0xf9, 0xfa, 0xfb);
/// Grey: what is there but is not the point.
pub(crate) const MUTED: Color = Color::Rgb(0x6b, 0x72, 0x80);
/// Darker grey: the folder under the landing, the context on the right.
const FAINT: Color = Color::Rgb(0x4b, 0x55, 0x63);
/// Green of `ready`, red of what no sandbox confines, amber of a turn in progress.
const SUCCESS: Color = Color::Rgb(0x10, 0xb9, 0x81);
const ERROR: Color = Color::Rgb(0xef, 0x44, 0x44);
const WARNING: Color = Color::Rgb(0xf5, 0x9e, 0x0b);
/// The thin line around the composer.
const LINE: Color = Color::Rgb(0x37, 0x41, 0x51);
/// The warm band under the row the settings panel's cursor is on, as the Go client draws a selected row.
const SELECTED: Color = Color::Rgb(0x3d, 0x1e, 0x00);

/// The keys the client answers to, as the landing and the footer say them.
const KEYS: [(&str, &str); 4] = [
    ("alt+enter", "newline"),
    ("esc", "stop"),
    ("ctrl+p", "settings"),
    ("ctrl+c", "quit"),
];

/// The keys of the settings panel's hub, in its box: the three it answers to there.
const HUB_KEYS: [(&str, &str); 3] = [("↓", "next"), ("enter", "open"), ("esc", "close")];

/// The key of one of its sections: `Esc` goes back to the hub.
const SECTION_KEYS: [(&str, &str); 1] = [("esc", "back")];

/// The key that leaves the panel, as the line under the composer shows it on the hub.
const PANEL_KEYS: [(&str, &str); 1] = [("esc", "close")];

/// The smallest main area that still holds the mark above the tagline and the keys.
const MARK_HEIGHT: u16 = 20;
/// The tallest the composer grows before it stops taking room from the conversation.
const COMPOSER_LINES: u16 = 6;
/// The settings panel's box: the Go client's card width, and one height for every section, so opening one never moves the
/// box and walking its sections never makes it jump. The height holds the hub's five sections, a blank line between them,
/// and the rule and keys pinned under them.
const PANEL_WIDTH: u16 = 86;
const PANEL_HEIGHT: u16 = 19;
/// The room a row's label takes, so the values of a page line up.
const LABEL_COLUMNS: usize = 12;
/// The right sidebar: what this run is and what limits one turn, beside the conversation. Its width, and the narrowest
/// window that still leaves the conversation room next to it.
const SIDEBAR_WIDTH: u16 = 32;
const SIDEBAR_MIN_WIDTH: u16 = 92;
/// The room a sidebar row's label takes.
const SIDE_LABEL: usize = 10;

/// Draws `screen` over the whole frame: the header, the conversation (or the landing), the composer, the keys.
pub fn draw(frame: &mut Frame<'_>, screen: &Screen) {
    let area = frame.area();
    let composer = composer_height(screen);
    if area.height < composer.saturating_add(6) || area.width < 30 {
        frame.render_widget(Paragraph::new(Span::styled("the terminal is too small", dim())), area);
        return;
    }
    let [header, main, composer, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(composer),
        Constraint::Length(1),
    ])
    .areas(area);
    head(frame, header, screen);
    // The sidebar takes its columns from the conversation, and only from a window wide enough for both; the settings
    // panel has the stage to itself.
    let (body, side) = if main.width >= SIDEBAR_MIN_WIDTH && !screen.panel_open() {
        let [body, side] = Layout::horizontal([Constraint::Min(1), Constraint::Length(SIDEBAR_WIDTH)]).areas(main);
        (body, Some(side))
    } else {
        (main, None)
    };
    if !screen.blocks().is_empty() {
        conversation(frame, body, screen);
    } else if !screen.panel_open() {
        // An empty conversation leaves the panel a plain background, as the Go client's settings sit over.
        landing(frame, body, screen);
    }
    if let Some(side) = side {
        sidebar(frame, side, screen);
    }
    input(frame, composer, screen);
    footer(frame, keys, screen);
    if screen.panel_open() {
        panel(frame, main, screen);
    }
}

/// The header: `SESHAT`, the model, then the state of the turn, on the right. The sandbox is the sidebar's business: a
/// header that repeated it said the same thing twice on a wide terminal and took the only room for it on a narrow one.
fn head(frame: &mut Frame<'_>, area: Rect, screen: &Screen) {
    let state = screen.state_label();
    let right = format!("{state} ");
    let right_width = u16::try_from(right.chars().count())
        .unwrap_or(area.width)
        .min(area.width);
    let [left, right_area] = Layout::horizontal([Constraint::Min(1), Constraint::Length(right_width)]).areas(area);
    let mut spans = vec![
        Span::raw(" "),
        Span::styled("SESHAT", accent(ORANGE).add_modifier(Modifier::BOLD)),
    ];
    if !screen.model().is_empty() {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(screen.model().to_owned(), accent(MUTED)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), left);
    let state_style = match screen.status() {
        Status::Idle => accent(SUCCESS),
        Status::Running => accent(ORANGE).add_modifier(Modifier::BOLD),
        Status::Cancelling => accent(WARNING),
    };
    let line = Line::from(vec![Span::styled(state, state_style), Span::raw(" ")]);
    frame.render_widget(Paragraph::new(line).alignment(Alignment::Right), right_area);
}

/// The landing page: the mark, the wordmark, the tagline, the keys, the folder — centred.
fn landing(frame: &mut Frame<'_>, area: Rect, screen: &Screen) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    if area.height >= MARK_HEIGHT && area.width >= 40 {
        lines.extend(mark::lines());
        lines.push(Line::default());
    }
    lines.push(Line::from(Span::styled(
        "SESHAT",
        accent(ORANGE).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        "One runtime. Any LLM. Any language.",
        accent(MUTED),
    )));
    lines.push(Line::default());
    lines.push(Line::from(shortcuts(&KEYS, "  ")));
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(screen.folder().to_owned(), accent(FAINT))));
    let height = u16::try_from(lines.len()).unwrap_or(area.height).min(area.height);
    let [_, middle, _] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(height), Constraint::Fill(1)]).areas(area);
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), middle);
}

/// The keys, with their labels: `shift+enter newline`, `esc stop`, `ctrl+c quit`.
fn shortcuts(keys: &[(&'static str, &'static str)], separator: &'static str) -> Vec<Span<'static>> {
    let mut spans = Vec::with_capacity(keys.len() * 4);
    for (index, (key, label)) in keys.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(separator, accent(MUTED)));
        }
        spans.push(Span::styled(
            (*key).to_owned(),
            accent(ORANGE).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" "));
        spans.push(Span::styled((*label).to_owned(), accent(MUTED)));
    }
    spans
}

/// The conversation, following its end.
fn conversation(frame: &mut Frame<'_>, area: Rect, screen: &Screen) {
    let mut lines: Vec<Line<'static>> = vec![Line::default()];
    for block in screen.blocks() {
        block_lines(&mut lines, block, area.width);
    }
    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
    let total = paragraph.line_count(area.width);
    let scroll = total.saturating_sub(usize::from(area.height));
    let scroll = u16::try_from(scroll).unwrap_or(u16::MAX);
    frame.render_widget(paragraph.scroll((scroll, 0)), area);
}

/// How tall the composer has to be for the input it holds: its lines, its two borders.
fn composer_height(screen: &Screen) -> u16 {
    let lines = screen.input().split('\n').count().clamp(1, usize::from(COMPOSER_LINES));
    u16::try_from(lines).unwrap_or(1).saturating_add(2)
}

/// The composer, with its placeholder and the caret where the next character goes.
fn input(frame: &mut Frame<'_>, area: Rect, screen: &Screen) {
    let block = Boxed::bordered()
        .border_style(accent(LINE))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if screen.input().is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled("Ask Seshat...  /skill  \\command", accent(MUTED))),
            inner,
        );
        frame.set_cursor_position((inner.x, inner.y));
        return;
    }
    let text = screen.input().to_owned();
    let last = text.rsplit('\n').next().unwrap_or_default();
    let row = u16::try_from(text.split('\n').count().saturating_sub(1)).unwrap_or(0);
    let column = u16::try_from(last.chars().count())
        .unwrap_or(0)
        .min(inner.width.saturating_sub(1));
    frame.render_widget(Paragraph::new(Line::raw(text)).wrap(Wrap { trim: false }), inner);
    frame.set_cursor_position((
        inner.x.saturating_add(column),
        inner.y.saturating_add(row.min(inner.height.saturating_sub(1))),
    ));
}

/// The line under the composer: the keys, or what the run has to say, and how full the context is.
fn footer(frame: &mut Frame<'_>, area: Rect, screen: &Screen) {
    let context = screen.context_label();
    let right_width = context
        .as_ref()
        .map_or(1u16, |context| {
            u16::try_from(context.chars().count() + 1).unwrap_or(area.width)
        })
        .min(area.width);
    let [left, right_area] = Layout::horizontal([Constraint::Min(1), Constraint::Length(right_width)]).areas(area);
    let mut spans = vec![Span::raw(" ")];
    if let Some(note) = screen.note() {
        spans.push(Span::styled(
            shorten(note, usize::from(left.width.saturating_sub(2))),
            accent(WARNING),
        ));
    } else {
        let keys: &[(&str, &str)] = match screen.panel() {
            Some(panel) if panel.section().is_some() => &SECTION_KEYS,
            Some(_) => &PANEL_KEYS,
            None => &KEYS,
        };
        spans.extend(shortcuts(keys, " · "));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), left);
    if let Some(context) = context {
        frame.render_widget(
            Paragraph::new(Span::styled(format!("{context} "), accent(FAINT))).alignment(Alignment::Right),
            right_area,
        );
    }
}

/// The right sidebar: what this run is — provider, model, folder, sandbox, approvals, session — and what limits one turn,
/// read at a glance beside the conversation instead of behind a page of the settings hub.
fn sidebar(frame: &mut Frame<'_>, area: Rect, screen: &Screen) {
    let width = usize::from(area.width);
    let mut lines = vec![Line::default()];
    heading(&mut lines, "this run", width);
    for (label, value) in run_rows(screen) {
        let alert = label == "sandbox" && !screen.confined();
        lines.push(side_row(&label, &value, alert, width));
    }
    lines.push(Line::default());
    heading(&mut lines, "limits", width);
    for (label, value) in limit_rows(screen) {
        lines.push(side_row(&label, &value, false, width));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// A sidebar heading, with the thin rule under it that separates its rows from the ones above.
fn heading(lines: &mut Vec<Line<'static>>, name: &str, width: usize) {
    lines.push(Line::from(vec![
        Span::raw(" "),
        Span::styled(name.to_owned(), accent(ORANGE).add_modifier(Modifier::BOLD)),
    ]));
    lines.push(Line::from(vec![
        Span::raw(" "),
        Span::styled("─".repeat(width.saturating_sub(2)), accent(FAINT)),
    ]));
}

/// One row of the sidebar: its name, then its value in the columns that are left.
fn side_row(label: &str, value: &str, alert: bool, width: usize) -> Line<'static> {
    let value_style = if alert { accent(ERROR) } else { accent(BASE) };
    Line::from(vec![
        Span::raw(" "),
        Span::styled(format!("{:<SIDE_LABEL$}", shorten(label, SIDE_LABEL)), accent(MUTED)),
        Span::styled(shorten(value, width.saturating_sub(SIDE_LABEL + 1)), value_style),
    ])
}

/// What the run is, as the sidebar lists it: what the command line resolved, and where it works.
fn run_rows(screen: &Screen) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if let Some(run) = screen.run() {
        rows.push(("provider".to_owned(), run.provider.clone()));
        rows.push(("model".to_owned(), run.model.clone()));
    }
    rows.push(("folder".to_owned(), screen.folder().to_owned()));
    rows.push(("sandbox".to_owned(), screen.chip().to_owned()));
    if let Some(run) = screen.run() {
        rows.push(("approvals".to_owned(), run.approvals.clone()));
        rows.push(("session".to_owned(), run.session.clone()));
    }
    rows
}

/// What limits one turn, as the sidebar lists it: the calls, the budget, and the context as the host last said it.
fn limit_rows(screen: &Screen) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if let Some(run) = screen.run() {
        rows.push(("calls".to_owned(), format!("{} per turn", run.max_turns)));
        rows.push(("budget".to_owned(), format!("{} tokens", tokens(run.budget))));
    }
    rows.push((
        "context".to_owned(),
        screen.context_share().unwrap_or_else(|| "not measured yet".to_owned()),
    ));
    rows
}

/// The settings panel (`Ctrl+P`), in a rounded box over the conversation, as the Go client draws it: the hub — a search
/// box, the sections and their keys — or the section it has open. Read-only until the settings overlay of 19.4 can change
/// the run, so it says what the command line resolved and nothing it made up.
fn panel(frame: &mut Frame<'_>, area: Rect, screen: &Screen) {
    let Some(panel) = screen.panel() else {
        return;
    };
    let width = PANEL_WIDTH.min(area.width);
    let height = PANEL_HEIGHT.min(area.height);
    let inner_width = usize::from(width.saturating_sub(2));
    let [_, middle, _] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(height), Constraint::Fill(1)]).areas(area);
    let [_, centre, _] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(width), Constraint::Fill(1)]).areas(middle);
    let block = Boxed::bordered()
        .border_type(BorderType::Rounded)
        .border_style(accent(ORANGE));
    let inner = block.inner(centre);
    frame.render_widget(Clear, centre);
    frame.render_widget(block, centre);

    let title = match panel.section() {
        None => "Settings".to_owned(),
        Some(section) => format!("Settings  ›  {}", section_name(section)),
    };
    let mut lines = vec![Line::from(vec![
        Span::raw("  "),
        Span::styled(title, accent(ORANGE).add_modifier(Modifier::BOLD)),
    ])];
    let mut cursor_row = None;
    if panel.section().is_none() {
        lines.push(search_line(panel));
        cursor_row = Some(u16::try_from(lines.len()).unwrap_or(1).saturating_sub(1));
    }
    lines.push(rule(inner_width));
    match panel.section() {
        None => {
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled("choose a section", accent(MUTED)),
            ]));
            lines.push(Line::default());
            let kept = panel.kept();
            if kept.is_empty() {
                lines.push(Line::from(vec![
                    Span::raw("    "),
                    Span::styled("nothing matches", accent(MUTED)),
                ]));
            }
            for (position, index) in kept.iter().enumerate() {
                let (_, name, description) = SECTIONS[*index];
                lines.push(section_line(
                    name,
                    description,
                    position == panel.selected(),
                    inner_width,
                ));
            }
        }
        Some(section) => {
            lines.push(Line::default());
            for (label, value) in page_rows(screen, section) {
                let alert = label == "sandbox" && !screen.confined();
                lines.push(entry_line(
                    &label,
                    &value,
                    alert,
                    section == Section::Commands,
                    inner_width,
                ));
            }
        }
    }
    // The box keeps its size: what a section does not fill leaves the rule and its keys at the bottom, not under the
    // content where they would move from one section to the next.
    let rows = usize::from(inner.height);
    while lines.len() + 3 < rows {
        lines.push(Line::default());
    }
    lines.push(Line::default());
    lines.push(rule(inner_width));
    let keys: &[(&str, &str)] = match panel.section() {
        None => &HUB_KEYS,
        Some(_) => &SECTION_KEYS,
    };
    lines.push(help_line(keys));
    frame.render_widget(Paragraph::new(lines), inner);
    if let Some(row) = cursor_row {
        // The caret of the search box, where the next character goes.
        let column = u16::try_from(4 + panel.query().chars().count())
            .unwrap_or(0)
            .min(inner.width.saturating_sub(1));
        frame.set_cursor_position((inner.x.saturating_add(column), inner.y.saturating_add(row)));
    }
}

/// The name the hub gives a section.
fn section_name(section: Section) -> &'static str {
    SECTIONS
        .iter()
        .find(|(held, ..)| *held == section)
        .map_or("settings", |(_, name, _)| *name)
}

/// The hub's search box: `>` and what is typed, or the placeholder.
fn search_line(panel: &Panel) -> Line<'static> {
    let mut spans = vec![Span::raw("  "), Span::styled("> ", accent(ORANGE))];
    if panel.query().is_empty() {
        spans.push(Span::styled("Search settings...", accent(MUTED)));
    } else {
        spans.push(Span::styled(panel.query().to_owned(), accent(BASE)));
    }
    Line::from(spans)
}

/// One row of the hub: the section's name, what it holds, and a warm band under the cursor's row.
fn section_line(name: &str, description: &str, selected: bool, width: usize) -> Line<'static> {
    const PREFIX: usize = 4;
    // Every name starts its description at the same column, so the hub reads as a table rather than as ragged lines.
    const NAME_COLUMNS: usize = 13;
    let mut spans = vec![
        Span::raw(" ".repeat(PREFIX)),
        Span::styled(
            format!("{:<NAME_COLUMNS$}", shorten(name, NAME_COLUMNS - 1)),
            accent(BASE).add_modifier(Modifier::BOLD),
        ),
    ];
    let room = width.saturating_sub(PREFIX + NAME_COLUMNS);
    if room > 2 {
        spans.push(Span::styled(shorten(description, room), accent(MUTED)));
    }
    let mut line = Line::from(spans);
    if selected {
        let held: usize = line.spans.iter().map(|span| span.content.chars().count()).sum();
        line.spans.push(Span::raw(" ".repeat(width.saturating_sub(held))));
        line = line.style(band());
    }
    line
}

/// The warm band of a selected row, or a reversal on a terminal asked for no colours at all.
fn band() -> Style {
    if no_colour() {
        Style::default().add_modifier(Modifier::REVERSED)
    } else {
        Style::default().bg(SELECTED)
    }
}

/// A row of a section: its name, then what the client knows, in red when it is bad news. A row with no name is a line of
/// its own (a list with nothing in it), so it starts where the values do.
fn entry_line(label: &str, value: &str, alert: bool, key: bool, width: usize) -> Line<'static> {
    if label.is_empty() {
        return Line::from(vec![
            Span::raw("    "),
            Span::styled(shorten(value, width.saturating_sub(4)), accent(MUTED)),
        ]);
    }
    let label_style = if key {
        accent(ORANGE).add_modifier(Modifier::BOLD)
    } else {
        accent(MUTED)
    };
    let value_style = if alert { accent(ERROR) } else { accent(BASE) };
    Line::from(vec![
        Span::raw("    "),
        Span::styled(
            format!("{:<LABEL_COLUMNS$}", shorten(label, LABEL_COLUMNS)),
            label_style,
        ),
        Span::styled(shorten(value, width.saturating_sub(4 + LABEL_COLUMNS)), value_style),
    ])
}

/// A thin rule across the box, as the Go client separates its parts.
fn rule(width: usize) -> Line<'static> {
    Line::from(Span::styled("─".repeat(width), accent(FAINT)))
}

/// The panel's own keys, at the bottom of its box.
fn help_line(keys: &[(&'static str, &'static str)]) -> Line<'static> {
    let mut spans = vec![Span::raw("  ")];
    spans.extend(shortcuts(keys, " · "));
    Line::from(spans)
}

/// The rows of one section, as a label and a value: what the client knows of this run, and nothing it made up.
fn page_rows(screen: &Screen, section: Section) -> Vec<(String, String)> {
    match section {
        Section::Commands => COMMANDS
            .iter()
            .map(|(key, what)| ((*key).to_owned(), (*what).to_owned()))
            .collect(),
        Section::Providers => listed(&screen.setup().providers, "no provider was resolved for this run"),
        Section::Web => listed(&screen.setup().web, "none set up for this run"),
        Section::Browser => listed(&screen.setup().browser, "none set up for this run"),
        Section::Mcp => listed(&screen.setup().mcp, "none set up for this run"),
        Section::Skills => listed(&screen.setup().skills, "none set up for this run"),
        Section::Environment => listed(&screen.setup().environment, "none set up for this run"),
    }
}

/// The rows of a list the host or the command line gave (its servers, its skills, this run's provider), or the line that
/// says there is none, in the page's own words.
fn listed(rows: &[(String, String)], empty: &str) -> Vec<(String, String)> {
    if rows.is_empty() {
        return vec![(String::new(), empty.to_owned())];
    }
    rows.to_vec()
}

/// The keys the client answers to, and what each one does.
const COMMANDS: [(&str, &str); 6] = [
    ("enter", "send what is typed"),
    ("alt+enter", "a new line, as ctrl+enter and ctrl+j do"),
    ("esc", "stop the turn, or empty what is typed"),
    ("ctrl+p", "these settings"),
    ("ctrl+c", "stop the turn; twice leaves"),
    ("ctrl+d", "leave, when nothing is typed"),
];

/// Where the agent's words start: the Go client's `AssistantBlurred` padding.
const WORDS: &str = "   ";

/// The lines of one block, laid out as the Go client lays a conversation out: the person's message behind an orange bar
/// with two cells of margin, a rule under it across the width, and everything the agent says indented by three cells.
fn block_lines(lines: &mut Vec<Line<'static>>, block: &Block, width: u16) {
    match block {
        Block::You(text) => {
            for line in text.lines() {
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled("▌ ", accent(ORANGE)),
                    Span::styled(line.to_owned(), accent(BASE)),
                ]));
            }
            lines.push(Line::default());
            lines.push(Line::from(Span::styled("─".repeat(usize::from(width)), accent(LINE))));
            lines.push(Line::default());
        }
        Block::Answer(text) => {
            for line in markdown::lines(text) {
                lines.push(indented(line));
            }
            lines.push(Line::default());
        }
        Block::Thinking(text) => {
            let preview = text.lines().next().unwrap_or_default();
            lines.push(Line::from(vec![
                Span::raw(WORDS),
                Span::styled("thinking ", dim().add_modifier(Modifier::ITALIC)),
                Span::styled(shorten(preview, 90), dim().add_modifier(Modifier::ITALIC)),
            ]));
        }
        Block::Call {
            name, input, result, ..
        } => {
            lines.push(Line::from(vec![
                Span::raw(WORDS),
                Span::styled(format!("→ {name}"), accent(BASE).add_modifier(Modifier::BOLD)),
                Span::raw("  "),
                Span::styled(shorten(input, 80), accent(MUTED)),
            ]));
            if let Some(result) = result {
                let style = if result.is_error { accent(ERROR) } else { dim() };
                for (index, text) in result.text.lines().take(3).enumerate() {
                    let mark = if index == 0 { "← " } else { "  " };
                    lines.push(Line::from(vec![
                        Span::raw(WORDS),
                        Span::styled(mark.to_owned(), dim()),
                        Span::styled(shorten(text, 100), style),
                    ]));
                }
            }
            lines.push(Line::default());
        }
        Block::Note(text) => lines.push(Line::from(vec![
            Span::raw(WORDS),
            Span::styled(format!("· {text}"), dim().add_modifier(Modifier::ITALIC)),
        ])),
        Block::Turn(text) => {
            lines.push(Line::from(vec![
                Span::raw(WORDS),
                Span::styled(format!("— {text}"), dim()),
            ]));
            lines.push(Line::default());
        }
    }
}

/// A Markdown line, pushed right to where the agent's words start.
fn indented(mut line: Line<'static>) -> Line<'static> {
    line.spans.insert(0, Span::raw(WORDS));
    line
}

/// `text` cut to `max` characters, with an ellipsis.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// Dim: for what is there but not the point.
pub(crate) fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

/// A colour, unless the person asked for none (`NO_COLOR`).
pub(crate) fn accent(colour: Color) -> Style {
    if no_colour() {
        Style::default()
    } else {
        Style::default().fg(colour)
    }
}

/// Whether colours are off: `NO_COLOR` set, whatever its value, as the convention says.
fn no_colour() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| std::env::var_os("NO_COLOR").is_some())
}
