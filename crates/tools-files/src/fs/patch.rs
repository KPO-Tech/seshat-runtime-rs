//! `apply_patch`: changes across files in one call, in the `*** Begin Patch` format; applied whole or not at all.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::Deserialize;

use super::text::{FileStates, Text, not_found, write_atomic};
use crate::paths::{Target, blocking};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// Arguments of `apply_patch`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApplyPatchArgs {
    /// The patch, from `*** Begin Patch` to `*** End Patch`.
    pub patch: String,
}

/// Applies a patch over one or several files: every file is checked and computed before any is written, and if a
/// write fails the files already written are put back.
#[derive(Clone, Debug, Default)]
pub struct ApplyPatch {
    states: FileStates,
}

impl ApplyPatch {
    /// The tool, sharing `states` with the other file tools.
    #[must_use]
    pub fn with_states(states: FileStates) -> Self {
        Self { states }
    }
}

impl TypedTool for ApplyPatch {
    type Args = ApplyPatchArgs;

    fn name(&self) -> &'static str {
        "apply_patch"
    }

    fn description(&self) -> &'static str {
        "Change several files at once with a patch, applied whole or not at all. Format:\n\
         *** Begin Patch\n\
         *** Add File: path/new.txt\n\
         +each line of the new file, after a plus\n\
         *** Delete File: path/old.txt\n\
         *** Update File: path/file.rs\n\
         *** Move to: path/renamed.rs   (optional)\n\
         @@ a line just above the change, such as a fn line (optional)\n\
         \u{20}a line kept, after a space\n\
         -a line removed\n\
         +a line added\n\
         *** End Patch\n\
         Give about three lines kept around each change; paths are relative to the working directory."
    }

    async fn run(&self, args: ApplyPatchArgs, ctx: &ToolContext) -> ToolOutput {
        let ops = match parse(&args.patch) {
            Ok(ops) => ops,
            Err(problem) => return ToolOutput::error(format!("the patch could not be read: {problem}")),
        };
        // The files the patch leaves, for their diagnostics (14.10g5): added, or updated at their new path.
        let written: Vec<String> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Add { path, .. } => Some(path.clone()),
                Op::Update { path, move_to, .. } => Some(move_to.clone().unwrap_or_else(|| path.clone())),
                Op::Delete { .. } => None,
            })
            .collect();
        // Every place it changes, asked for at once.
        let wanted = ops
            .iter()
            .flat_map(|op| {
                let moved = match op {
                    Op::Update { move_to, .. } => move_to.as_deref(),
                    _ => None,
                };
                std::iter::once(op.path()).chain(moved)
            })
            .map(|path| (path.to_owned(), true))
            .collect();
        if let Err(refused) = self.states.ask_for(ctx, wanted).await {
            return refused;
        }
        let root = ctx.working_dir.clone();
        let states = self.states.clone();
        let applied = blocking(move || apply(&root, &ops, &states)).await;
        self.states.after_write(ctx.working_dir.clone(), written, applied).await
    }
}

/// One section of an update: the lines it expects and the lines it leaves.
#[derive(Debug, Default, PartialEq, Eq)]
struct Chunk {
    /// A line to find first (after `@@`), from where the search starts.
    anchor: Option<String>,
    old: Vec<String>,
    new: Vec<String>,
    /// The section ends the file (`*** End of File`).
    at_end: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Op {
    Add {
        path: String,
        lines: Vec<String>,
    },
    Delete {
        path: String,
    },
    Update {
        path: String,
        move_to: Option<String>,
        chunks: Vec<Chunk>,
    },
}

impl Op {
    fn path(&self) -> &str {
        match self {
            Self::Add { path, .. } | Self::Delete { path } | Self::Update { path, .. } => path,
        }
    }
}

fn parse(patch: &str) -> Result<Vec<Op>, String> {
    let lines: Vec<&str> = patch
        .lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let start = lines
        .iter()
        .position(|line| line.trim() == "*** Begin Patch")
        .ok_or("it must start with `*** Begin Patch`")?;
    let end = lines
        .iter()
        .rposition(|line| line.trim() == "*** End Patch")
        .filter(|end| *end > start)
        .ok_or("it must end with `*** End Patch`")?;
    let mut ops: Vec<Op> = Vec::new();
    for (index, &line) in lines.iter().enumerate().take(end).skip(start + 1) {
        let number = index + 1;
        if let Some(path) = line.strip_prefix("*** Add File: ") {
            ops.push(Op::Add {
                path: path.trim().to_owned(),
                lines: Vec::new(),
            });
        } else if let Some(path) = line.strip_prefix("*** Delete File: ") {
            ops.push(Op::Delete {
                path: path.trim().to_owned(),
            });
        } else if let Some(path) = line.strip_prefix("*** Update File: ") {
            ops.push(Op::Update {
                path: path.trim().to_owned(),
                move_to: None,
                chunks: Vec::new(),
            });
        } else if let Some(to) = line.strip_prefix("*** Move to: ") {
            match ops.last_mut() {
                Some(Op::Update { move_to, chunks, .. }) if move_to.is_none() && chunks.is_empty() => {
                    *move_to = Some(to.trim().to_owned());
                }
                _ => return Err(format!("line {number}: `*** Move to:` must follow `*** Update File:`")),
            }
        } else if line.trim() == "*** End of File" {
            match ops.last_mut() {
                Some(Op::Update { chunks, .. }) if !chunks.is_empty() => {
                    if let Some(last) = chunks.last_mut() {
                        last.at_end = true;
                    }
                }
                _ => {
                    return Err(format!(
                        "line {number}: `*** End of File` must end a section of an update"
                    ));
                }
            }
        } else {
            match ops.last_mut() {
                Some(Op::Add { lines, .. }) => match line.strip_prefix('+') {
                    Some(text) => lines.push(text.to_owned()),
                    None => return Err(format!("line {number}: a line of an added file must start with `+`")),
                },
                Some(Op::Update { chunks, .. }) => update_line(chunks, line, number)?,
                Some(Op::Delete { .. }) => {
                    if !line.trim().is_empty() {
                        return Err(format!("line {number}: nothing may follow `*** Delete File:`"));
                    }
                }
                None => {
                    if !line.trim().is_empty() {
                        return Err(format!(
                            "line {number}: expected `*** Add File:`, `*** Delete File:` or `*** Update File:`"
                        ));
                    }
                }
            }
        }
    }
    if ops.is_empty() {
        return Err("it changes no file".to_owned());
    }
    for op in &ops {
        if let Op::Update { path, chunks, move_to } = op
            && chunks.is_empty()
            && move_to.is_none()
        {
            return Err(format!("the update of `{path}` has no change"));
        }
    }
    Ok(ops)
}

fn update_line(chunks: &mut Vec<Chunk>, line: &str, number: usize) -> Result<(), String> {
    if let Some(rest) = line.strip_prefix("@@") {
        let anchor = rest.trim();
        chunks.push(Chunk {
            anchor: (!anchor.is_empty()).then(|| anchor.to_owned()),
            ..Chunk::default()
        });
        return Ok(());
    }
    if chunks.is_empty() || chunks.last().is_some_and(|last| last.at_end) {
        chunks.push(Chunk::default());
    }
    let Some(chunk) = chunks.last_mut() else {
        return Ok(());
    };
    match line.chars().next() {
        Some('+') => chunk.new.push(line[1..].to_owned()),
        Some('-') => chunk.old.push(line[1..].to_owned()),
        Some(' ') => {
            chunk.old.push(line[1..].to_owned());
            chunk.new.push(line[1..].to_owned());
        }
        // An empty line: a kept empty line whose leading space was lost.
        None => {
            chunk.old.push(String::new());
            chunk.new.push(String::new());
        }
        Some(_) => {
            return Err(format!(
                "line {number}: a line of an update must start with ` `, `-` or `+` (or be `@@`)"
            ));
        }
    }
    Ok(())
}

/// Where `wanted` is in `lines`, from `from`: exactly, then with trailing spaces ignored, then with all spacing at
/// the ends ignored. With `at_end`, a match ending the file is preferred.
fn seek(lines: &[String], wanted: &[String], from: usize, at_end: bool) -> Option<usize> {
    if wanted.len() > lines.len() {
        return None;
    }
    let keys: [fn(&str) -> &str; 3] = [|s| s, str::trim_end, str::trim];
    for key in keys {
        let matches = |at: usize| {
            lines[at..at + wanted.len()]
                .iter()
                .zip(wanted)
                .all(|(have, want)| key(have) == key(want))
        };
        let last = lines.len() - wanted.len();
        if at_end && last >= from && matches(last) {
            return Some(last);
        }
        if let Some(at) = (from..=last).find(|&at| matches(at)) {
            return Some(at);
        }
    }
    None
}

/// `body` with `chunks` applied.
fn update(body: &str, chunks: &[Chunk], shown: &str) -> Result<String, String> {
    let ends_with_newline = body.ends_with('\n') || body.is_empty();
    let mut lines: Vec<String> = body.lines().map(str::to_owned).collect();
    let mut cursor = 0;
    for (index, chunk) in chunks.iter().enumerate() {
        let which = || format!("section {} of `{shown}`", index + 1);
        if let Some(anchor) = &chunk.anchor {
            let found = (cursor..lines.len())
                .find(|&at| lines[at].trim() == anchor.trim())
                .ok_or_else(|| format!("{}: the line `{anchor}` (after @@) was not found", which()))?;
            cursor = found + 1;
        }
        if chunk.old.is_empty() {
            let at = if chunk.at_end || chunk.anchor.is_none() {
                lines.len()
            } else {
                cursor
            };
            lines.splice(at..at, chunk.new.iter().cloned());
            cursor = at + chunk.new.len();
            continue;
        }
        let Some(at) = seek(&lines, &chunk.old, cursor, chunk.at_end) else {
            let mut message = format!("{}: these lines were not found", which());
            if cursor > 0 {
                let _ = write!(message, " after line {cursor}");
            }
            message.push(':');
            for line in chunk.old.iter().take(6) {
                let _ = write!(message, "\n{line}");
            }
            return Err(message);
        };
        lines.splice(at..at + chunk.old.len(), chunk.new.iter().cloned());
        cursor = at + chunk.new.len();
    }
    let mut out = lines.join("\n");
    if ends_with_newline && !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

/// What the patch does to one path, once computed.
struct Change {
    path: PathBuf,
    shown: String,
    /// The new content, or `None` to delete it.
    after: Option<Vec<u8>>,
    /// The content before, or `None` when the file did not exist: what a failed write puts back.
    before: Option<Vec<u8>>,
    mark: &'static str,
}

fn target(root: &Path, path: &str, states: &FileStates) -> Result<Target, String> {
    let target = states.resolve(root, path, true)?;
    states.reach(&target.root, &target.path, &target.shown())?;
    Ok(target)
}

fn read_existing(target: &Target, states: &FileStates) -> Result<(Vec<u8>, Text), String> {
    let shown = target.shown();
    let bytes = std::fs::read(&target.path).map_err(|error| not_found(&shown, &error).text_content())?;
    states.check(&target.path, &shown, &bytes)?;
    let text = Text::parse(&bytes).ok_or_else(|| format!("`{shown}` is not UTF-8 text"))?;
    Ok((bytes, text))
}

fn plan(root: &Path, ops: &[Op], states: &FileStates) -> Result<Vec<Change>, String> {
    let mut changes = Vec::new();
    let mut touched = HashSet::new();
    let mut claim = |target: &Target| {
        if touched.insert(target.path.clone()) {
            Ok(())
        } else {
            Err(format!("`{}` appears twice in the patch", target.shown()))
        }
    };
    for op in ops {
        let at = target(root, op.path(), states)?;
        claim(&at)?;
        let shown = at.shown();
        match op {
            Op::Add { lines, .. } => {
                if at.path.exists() {
                    return Err(format!("`{shown}` already exists; update it instead of adding it"));
                }
                let mut content = lines.join("\n");
                content.push('\n');
                changes.push(Change {
                    path: at.path,
                    shown,
                    after: Some(content.into_bytes()),
                    before: None,
                    mark: "A",
                });
            }
            Op::Delete { .. } => {
                if at.path.is_dir() {
                    return Err(format!("`{shown}` is a directory"));
                }
                let (bytes, _) = read_existing(&at, states)?;
                changes.push(Change {
                    path: at.path,
                    shown,
                    after: None,
                    before: Some(bytes),
                    mark: "D",
                });
            }
            Op::Update { chunks, move_to, .. } => {
                let (bytes, text) = read_existing(&at, states)?;
                let body = update(&text.body, chunks, &shown)?;
                let after = text.render(&body);
                match move_to {
                    None => changes.push(Change {
                        path: at.path,
                        shown,
                        after: Some(after),
                        before: Some(bytes),
                        mark: "M",
                    }),
                    Some(to) => {
                        let dest = target(root, to, states)?;
                        claim(&dest)?;
                        if dest.path.exists() {
                            return Err(format!("`{}` already exists; the move would replace it", dest.shown()));
                        }
                        let moved = format!("{shown} -> {}", dest.shown());
                        changes.push(Change {
                            path: dest.path,
                            shown: moved,
                            after: Some(after),
                            before: None,
                            mark: "R",
                        });
                        changes.push(Change {
                            path: at.path,
                            shown,
                            after: None,
                            before: Some(bytes),
                            mark: "",
                        });
                    }
                }
            }
        }
    }
    Ok(changes)
}

fn perform(change: &Change) -> std::io::Result<()> {
    match &change.after {
        Some(bytes) => {
            if let Some(parent) = change.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            write_atomic(&change.path, bytes)
        }
        None => std::fs::remove_file(&change.path),
    }
}

fn undo(change: &Change) {
    // Best effort: the error that made the patch fail is the one reported.
    let _ = match &change.before {
        Some(bytes) => write_atomic(&change.path, bytes),
        None => std::fs::remove_file(&change.path),
    };
}

fn apply(root: &Path, ops: &[Op], states: &FileStates) -> ToolOutput {
    let changes = match plan(root, ops, states) {
        Ok(changes) => changes,
        Err(problem) => return ToolOutput::error(format!("{problem}. Nothing was changed.")),
    };
    for (index, change) in changes.iter().enumerate() {
        if let Err(error) = perform(change) {
            for done in changes[..index].iter().rev() {
                undo(done);
            }
            return ToolOutput::error(format!(
                "`{}` could not be written: {error}. The files already changed were put back.",
                change.shown
            ));
        }
    }
    let mut text = format!(
        "applied the patch to {} file{}:",
        ops.len(),
        if ops.len() == 1 { "" } else { "s" }
    );
    for change in &changes {
        if let Some(bytes) = &change.after {
            states.saw(&change.path, bytes);
        }
        states.wrote(&change.path, change.after.as_deref());
        if !change.mark.is_empty() {
            let _ = write!(text, "\n{} {}", change.mark, change.shown);
        }
    }
    ToolOutput::text(text)
}

#[cfg(test)]
mod tests {
    use super::{Chunk, Op, parse, update};

    #[test]
    fn a_patch_is_read() {
        let ops = parse(
            "*** Begin Patch\n*** Add File: a.txt\n+one\n*** Delete File: b.txt\n*** Update File: c.rs\n*** Move to: \
             d.rs\n@@ fn main() {\n     keep\n-    old\n+    new\n*** End of File\n*** End Patch\n",
        )
        .unwrap();
        assert_eq!(
            ops,
            [
                Op::Add {
                    path: "a.txt".into(),
                    lines: vec!["one".into()]
                },
                Op::Delete { path: "b.txt".into() },
                Op::Update {
                    path: "c.rs".into(),
                    move_to: Some("d.rs".into()),
                    chunks: vec![Chunk {
                        anchor: Some("fn main() {".into()),
                        old: vec!["    keep".into(), "    old".into()],
                        new: vec!["    keep".into(), "    new".into()],
                        at_end: true,
                    }]
                },
            ]
        );
        for (bad, why) in [
            ("*** Add File: a\n+x\n*** End Patch", "Begin Patch"),
            ("*** Begin Patch\n*** Add File: a\n+x\n", "End Patch"),
            (
                "*** Begin Patch\n*** Add File: a\nx\n*** End Patch",
                "must start with `+`",
            ),
            ("*** Begin Patch\n*** Update File: a\n*** End Patch", "has no change"),
            ("*** Begin Patch\nhello\n*** End Patch", "expected `*** Add File:`"),
        ] {
            assert!(parse(bad).unwrap_err().contains(why), "{bad}");
        }
    }

    fn chunk(anchor: Option<&str>, old: &[&str], new: &[&str]) -> Chunk {
        Chunk {
            anchor: anchor.map(str::to_owned),
            old: old.iter().map(|line| (*line).to_owned()).collect(),
            new: new.iter().map(|line| (*line).to_owned()).collect(),
            at_end: false,
        }
    }

    #[test]
    fn sections_are_found_in_order_and_with_spacing_tolerated() {
        let body = "fn a() {\n    x();\n}\nfn b() {\n    x();\n}\n";
        let second = update(body, &[chunk(Some("fn b() {"), &["    x();"], &["    y();"])], "f").unwrap();
        assert_eq!(second, "fn a() {\n    x();\n}\nfn b() {\n    y();\n}\n");
        let loose = update(
            body,
            &[chunk(None, &["fn a() {  ", "x();"], &["fn a() {", "    z();"])],
            "f",
        )
        .unwrap();
        assert_eq!(loose, "fn a() {\n    z();\n}\nfn b() {\n    x();\n}\n");
        let missing = update(body, &[chunk(None, &["nothing"], &["x"])], "f").unwrap_err();
        assert!(
            missing.starts_with("section 1 of `f`: these lines were not found"),
            "{missing}"
        );
    }
}
