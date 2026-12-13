//! `write_file` and `edit_file`.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::matching::{self, Tolerance};
use super::text::{FileStates, Text, lf, not_found, write_atomic};
use crate::paths::{Target, blocking};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// Arguments of `write_file`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct WriteFileArgs {
    /// Path of the file, relative to the working directory. Missing directories are created.
    pub path: String,
    /// The new content of the file: all of it, or with `append` what is added at its end.
    pub content: String,
    /// Add `content` at the end of the file (created when missing) instead of replacing the file. Write a long document in
    /// several calls: the first creates it, the next ones append.
    #[serde(default)]
    pub append: bool,
}

/// Writes a whole file, creating it or replacing it. A file it replaces keeps its BOM and line ends.
#[derive(Clone, Debug, Default)]
pub struct WriteFile {
    states: FileStates,
}

impl WriteFile {
    /// The tool, sharing `states` with the other file tools.
    #[must_use]
    pub fn with_states(states: FileStates) -> Self {
        Self { states }
    }
}

impl TypedTool for WriteFile {
    type Args = WriteFileArgs;

    fn name(&self) -> &'static str {
        "write_file"
    }

    fn description(&self) -> &'static str {
        "Write a whole file of the working directory, creating it (and its directories) or replacing it. To change \
         part of an existing file, use edit_file. To write a long document, write its first part, then add the next \
         parts with `append: true`, a chapter at a time: one very long call can fail where several short ones do not. \
         A file that changed since you read it is not replaced."
    }

    async fn run(&self, args: WriteFileArgs, ctx: &ToolContext) -> ToolOutput {
        if let Err(refused) = self.states.ask_for(ctx, vec![(args.path.clone(), true)]).await {
            return refused;
        }
        let root = ctx.working_dir.clone();
        let states = self.states.clone();
        let path = args.path.clone();
        let written = blocking(move || match states.resolve(&root, &args.path, true) {
            Ok(target) => write(&target, &args.content, args.append, &states),
            Err(message) => ToolOutput::error(message),
        })
        .await;
        self.states
            .after_write(ctx.working_dir.clone(), vec![path], written)
            .await
    }
}

fn write(target: &Target, content: &str, append: bool, states: &FileStates) -> ToolOutput {
    let shown = target.shown();
    if let Err(refused) = states.reach(&target.root, &target.path, &shown) {
        return ToolOutput::error(refused);
    }
    if target.path.is_dir() {
        return ToolOutput::error(format!("`{shown}` is a directory"));
    }
    let bytes = match std::fs::read(&target.path) {
        Ok(old) => {
            if let Err(stale) = states.check(&target.path, &shown, &old) {
                return ToolOutput::error(stale);
            }
            // The file's BOM and line ends stay; a file that is not UTF-8 text is replaced as given.
            match Text::parse(&old) {
                Some(text) if append => text.render(&format!("{}{}", text.body, lf(content))),
                Some(text) => text.render(&lf(content)),
                None if append => {
                    return ToolOutput::error(format!("`{shown}` is not a text file: it cannot be added to"));
                }
                None => content.as_bytes().to_vec(),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => content.as_bytes().to_vec(),
        Err(error) => return ToolOutput::error(format!("`{shown}` could not be read: {error}")),
    };
    let existed = target.path.exists();
    if let Some(parent) = target.path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        return ToolOutput::error(format!("the directories of `{shown}` could not be created: {error}"));
    }
    match write_atomic(&target.path, &bytes) {
        Ok(()) => {
            states.saw(&target.path, &bytes);
            states.wrote(&target.path, Some(&bytes));
            ToolOutput::text(format!(
                "{} `{shown}` ({} bytes)",
                match (existed, append) {
                    (true, true) => "appended to",
                    (true, false) => "replaced",
                    (false, _) => "created",
                },
                bytes.len()
            ))
        }
        Err(error) => ToolOutput::error(format!("`{shown}` could not be written: {error}")),
    }
}

/// One replacement of `edit_file`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    /// The text to replace, as in the file, without the line numbers of `read_file`.
    pub old_string: String,
    /// The text to put instead.
    pub new_string: String,
    /// Replace every occurrence instead of requiring exactly one. Default: false.
    #[serde(default)]
    pub replace_all: bool,
}

/// Arguments of `edit_file`: one replacement (`old_string`, `new_string`), or several in `edits`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditFileArgs {
    /// Path of the file, relative to the working directory.
    pub path: String,
    /// The text to replace, as in the file (whitespace and indentation included), without the line numbers of
    /// `read_file`.
    pub old_string: Option<String>,
    /// The text to put instead.
    pub new_string: Option<String>,
    /// Replace every occurrence instead of requiring exactly one. Default: false.
    #[serde(default)]
    pub replace_all: bool,
    /// Several replacements instead, applied in order, each on the result of the one before; all or none.
    pub edits: Option<Vec<Edit>>,
}

/// Replaces text in a file: exactly, or with a tolerance for quotes, trailing spaces and indentation, which it
/// reports. The file keeps its BOM and line ends.
#[derive(Clone, Debug, Default)]
pub struct EditFile {
    states: FileStates,
}

impl EditFile {
    /// The tool, sharing `states` with the other file tools.
    #[must_use]
    pub fn with_states(states: FileStates) -> Self {
        Self { states }
    }
}

impl TypedTool for EditFile {
    type Args = EditFileArgs;

    fn name(&self) -> &'static str {
        "edit_file"
    }

    fn description(&self) -> &'static str {
        "Replace text in a file of the working directory. `old_string` should match the file exactly and occur once \
         (give a few lines around the change to make it unique), unless `replace_all` is set; straight or curly \
         quotes, spaces at line ends and indentation are tolerated, and the answer says so. For several changes in \
         one file, give `edits` instead: they are applied in order, all or none."
    }

    async fn run(&self, args: EditFileArgs, ctx: &ToolContext) -> ToolOutput {
        if let Err(refused) = self.states.ask_for(ctx, vec![(args.path.clone(), true)]).await {
            return refused;
        }
        let root = ctx.working_dir.clone();
        let states = self.states.clone();
        let path = args.path.clone();
        let edited = blocking(move || {
            let edits = match edits_of(args.old_string, args.new_string, args.replace_all, args.edits) {
                Ok(edits) => edits,
                Err(message) => return ToolOutput::error(message),
            };
            match states.resolve(&root, &args.path, true) {
                Ok(target) => edit(&target, &edits, &states),
                Err(message) => ToolOutput::error(message),
            }
        })
        .await;
        self.states
            .after_write(ctx.working_dir.clone(), vec![path], edited)
            .await
    }
}

fn edits_of(
    old: Option<String>,
    new: Option<String>,
    replace_all: bool,
    edits: Option<Vec<Edit>>,
) -> Result<Vec<Edit>, String> {
    match (old, new, edits) {
        (Some(old_string), Some(new_string), None) => Ok(vec![Edit {
            old_string,
            new_string,
            replace_all,
        }]),
        (None, None, Some(edits)) if !edits.is_empty() => Ok(edits),
        (None, None, Some(_)) => Err("`edits` is empty".to_owned()),
        (_, _, Some(_)) => Err("give either `old_string` and `new_string`, or `edits`, not both".to_owned()),
        _ => Err("give `old_string` and `new_string` (or `edits`)".to_owned()),
    }
}

/// What one edit did: the line it starts at in the file as it was, how many places, how it matched.
struct Done {
    line: usize,
    count: usize,
    tolerance: Option<Tolerance>,
}

fn apply_one(body: &str, edit: &Edit, shown: &str) -> Result<(String, Done), String> {
    let (old, new) = (lf(&edit.old_string), lf(&edit.new_string));
    if old.is_empty() {
        return Err("`old_string` is empty; to create a file, use write_file".to_owned());
    }
    if old == new {
        return Err("`old_string` and `new_string` are the same: there is nothing to change".to_owned());
    }
    let Some(found) = matching::find(body, &old, &new) else {
        let mut message = format!(
            "`old_string` was not found in `{shown}`, even with quotes, spaces at line ends and indentation \
             tolerated."
        );
        if let Some(closest) = matching::closest(body, &old) {
            message.push(' ');
            message.push_str(&closest);
        } else {
            message.push_str(" Read the file again and copy the text.");
        }
        return Err(message);
    };
    let count = found.ranges.len();
    if count > 1 && !edit.replace_all {
        let lines: Vec<String> = found
            .ranges
            .iter()
            .take(5)
            .map(|range| (body[..range.start].matches('\n').count() + 1).to_string())
            .collect();
        return Err(format!(
            "`old_string` occurs {count} times in `{shown}` (lines {}); include more of the lines around it to make \
             it unique, or set `replace_all` to change all of them",
            lines.join(", ")
        ));
    }
    let line = body[..found.ranges[0].start].matches('\n').count() + 1;
    let mut out = body.to_owned();
    for range in found.ranges.iter().rev() {
        out.replace_range(range.clone(), &found.replacement);
    }
    Ok((
        out,
        Done {
            line,
            count,
            tolerance: found.tolerance,
        },
    ))
}

fn edit(target: &Target, edits: &[Edit], states: &FileStates) -> ToolOutput {
    let shown = target.shown();
    if let Err(refused) = states.reach(&target.root, &target.path, &shown) {
        return ToolOutput::error(refused);
    }
    let bytes = match std::fs::read(&target.path) {
        Ok(bytes) => bytes,
        Err(error) => return not_found(&shown, &error),
    };
    if let Err(stale) = states.check(&target.path, &shown, &bytes) {
        return ToolOutput::error(stale);
    }
    let Some(text) = Text::parse(&bytes) else {
        return ToolOutput::error(format!("`{shown}` is not UTF-8 text; edit_file edits text"));
    };
    let mut body = text.body.clone();
    let mut done = Vec::with_capacity(edits.len());
    for (index, one) in edits.iter().enumerate() {
        match apply_one(&body, one, &shown) {
            Ok((next, what)) => {
                body = next;
                done.push(what);
            }
            Err(problem) if edits.len() == 1 => return ToolOutput::error(problem),
            Err(problem) => {
                return ToolOutput::error(format!(
                    "edit {} of {}: {problem} Nothing was changed.",
                    index + 1,
                    edits.len()
                ));
            }
        }
    }
    let written = text.render(&body);
    if let Err(error) = write_atomic(&target.path, &written) {
        return ToolOutput::error(format!("`{shown}` could not be written: {error}"));
    }
    states.saw(&target.path, &written);
    states.wrote(&target.path, Some(&written));
    ToolOutput::text(report(&shown, &done))
}

fn report(shown: &str, done: &[Done]) -> String {
    let places: usize = done.iter().map(|one| one.count).sum();
    let mut text = format!(
        "edited `{shown}`: {places} place{} changed",
        if places == 1 { "" } else { "s" }
    );
    for (index, one) in done.iter().enumerate() {
        let who = if done.len() == 1 {
            String::new()
        } else {
            format!("edit {}: ", index + 1)
        };
        let _ = write!(text, "\n{who}from line {}", one.line);
        if one.count > 1 {
            let _ = write!(text, ", {} occurrences", one.count);
        }
        if let Some(tolerance) = one.tolerance {
            let _ = write!(text, ", matched {}", tolerance.words());
        }
    }
    text
}
