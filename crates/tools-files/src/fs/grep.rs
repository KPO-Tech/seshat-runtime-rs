//! `grep` (feature `search`): a regular expression over the files of the working directory.

use std::fmt::Write as _;

use globset::GlobBuilder;
use regex::RegexBuilder;
use schemars::JsonSchema;
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use super::text::FileStates;
use crate::paths::{Target, blocking, shown, walk};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

/// Arguments of `grep`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GrepArgs {
    /// A regular expression (Rust `regex` syntax), matched against each line.
    pub pattern: String,
    /// A directory or a file, relative to the working directory. Default: the working directory.
    pub path: Option<String>,
    /// Only files whose path relative to `path` matches this glob, such as `**/*.rs`.
    pub glob: Option<String>,
    /// Match without regard to case. Default: false.
    #[serde(default)]
    pub case_insensitive: bool,
}

/// Searches file contents with a regular expression.
#[derive(Clone, Debug)]
pub struct Grep {
    /// The most matching lines one call returns.
    pub max_matches: usize,
    /// Longer lines are cut.
    pub max_line_chars: usize,
    /// Larger files are skipped.
    pub max_file_bytes: u64,
    states: FileStates,
}

impl Default for Grep {
    fn default() -> Self {
        Self {
            max_matches: 100,
            max_line_chars: 300,
            max_file_bytes: 10 * 1024 * 1024,
            states: FileStates::default(),
        }
    }
}

impl Grep {
    /// The tool, leaving out the folders `states` keeps out of reach.
    #[must_use]
    pub fn with_states(mut self, states: FileStates) -> Self {
        self.states = states;
        self
    }
}

impl TypedTool for Grep {
    type Args = GrepArgs;

    fn name(&self) -> &'static str {
        "grep"
    }

    fn read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &'static str {
        "Search the files of the working directory for lines matching a regular expression. Results come as \
         `path:line: text`, sorted by path. Files ignored by .gitignore, binary files and the .git directory are \
         skipped."
    }

    async fn run(&self, args: GrepArgs, ctx: &ToolContext) -> ToolOutput {
        let wanted = args.path.iter().map(|path| (path.clone(), false)).collect();
        if let Err(refused) = self.states.ask_for(ctx, wanted).await {
            return refused;
        }
        let tool = self.clone();
        let root = ctx.working_dir.clone();
        let cancel = ctx.cancel.clone();
        blocking(
            move || match tool.states.resolve(&root, args.path.as_deref().unwrap_or("."), false) {
                Ok(target) => match tool.states.reach(&target.root, &target.path, &target.shown()) {
                    Ok(()) => tool.grep(&target, &args, &cancel),
                    Err(refused) => ToolOutput::error(refused),
                },
                Err(message) => ToolOutput::error(message),
            },
        )
        .await
    }
}

impl Grep {
    fn grep(&self, target: &Target, args: &GrepArgs, cancel: &CancellationToken) -> ToolOutput {
        let regex = match RegexBuilder::new(&args.pattern)
            .case_insensitive(args.case_insensitive)
            .build()
        {
            Ok(regex) => regex,
            Err(error) => {
                return ToolOutput::error(format!("`{}` is not a valid regular expression: {error}", args.pattern));
            }
        };
        let filter = match args
            .glob
            .as_deref()
            .map(|glob| GlobBuilder::new(glob).literal_separator(true).build())
        {
            Some(Ok(glob)) => Some(glob.compile_matcher()),
            Some(Err(error)) => return ToolOutput::error(format!("the glob is not valid: {error}")),
            None => None,
        };
        let files: Vec<_> = if target.path.is_file() {
            vec![target.path.clone()]
        } else if target.path.is_dir() {
            walk(&target.path, self.states.out_of_reach(&target.root))
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
                .map(ignore::DirEntry::into_path)
                .filter(|path| {
                    filter.as_ref().is_none_or(|filter| {
                        path.strip_prefix(&target.path)
                            .is_ok_and(|relative| filter.is_match(relative))
                    })
                })
                .collect()
        } else {
            return ToolOutput::error(format!("`{}` does not exist", target.shown()));
        };

        let mut out = String::new();
        let mut matches = 0;
        for file in files {
            if cancel.is_cancelled() {
                return ToolOutput::error("the search was cancelled");
            }
            if std::fs::metadata(&file).map_or(true, |meta| meta.len() > self.max_file_bytes) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&file) else { continue };
            if bytes[..bytes.len().min(8192)].contains(&0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let name = shown(&target.root, &file);
            for (index, line) in text.lines().enumerate() {
                if !regex.is_match(line) {
                    continue;
                }
                if matches == self.max_matches {
                    let _ = write!(
                        out,
                        "[more matches not shown; narrow the pattern, the path or the glob]"
                    );
                    return ToolOutput::text(out);
                }
                matches += 1;
                let cut = line
                    .char_indices()
                    .nth(self.max_line_chars)
                    .map_or(line, |(end, _)| &line[..end]);
                let more = if cut.len() < line.len() { "..." } else { "" };
                let _ = writeln!(out, "{name}:{}: {cut}{more}", index + 1);
            }
        }
        if matches == 0 {
            return ToolOutput::text(format!("no line matches `{}`", args.pattern));
        }
        ToolOutput::text(out.trim_end().to_owned())
    }
}
