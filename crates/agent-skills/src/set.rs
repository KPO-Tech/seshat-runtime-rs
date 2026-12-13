//! Skills found in folders: their headers, and what went wrong while looking.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::header::{self, Value};

/// The file that makes a folder a skill.
pub const SKILL_FILE: &str = "SKILL.md";

/// How deep under a root a `SKILL.md` is looked for.
const MAX_DEPTH: usize = 3;

/// A skill, as its header describes it. Its instructions are read only when it is started.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Skill {
    /// Its name: lowercase letters, digits and hyphens.
    pub name: String,
    /// What it is for and when to use it; the model chooses from this.
    pub description: String,
    /// The folder holding it.
    pub dir: PathBuf,
    /// The tools it may use without asking, as written (`Read`, `Bash(git status:*)`...).
    pub allowed_tools: Vec<String>,
    /// Whether the model may start it; `disable-model-invocation: true` leaves it to the host.
    pub model_invocable: bool,
    /// The other keys of the header, as text.
    pub metadata: BTreeMap<String, String>,
    /// What the host puts before the instructions (the environment it prepared for the skill), if anything.
    pub preamble: Option<String>,
}

impl Skill {
    /// The path of its `SKILL.md`.
    #[must_use]
    pub fn file(&self) -> PathBuf {
        self.dir.join(SKILL_FILE)
    }

    /// Its instructions: the body of its `SKILL.md`, read now.
    ///
    /// # Errors
    ///
    /// The file cannot be read any more, or lost its header.
    pub fn instructions(&self) -> Result<String, Problem> {
        let file = self.file();
        let content = std::fs::read_to_string(&file).map_err(|error| Problem::new(&file, error.to_string()))?;
        let (_, body) = header::split(&content).ok_or_else(|| Problem::new(&file, "no `---` header".to_owned()))?;
        Ok(match &self.preamble {
            Some(preamble) => format!(
                "{}

{}",
                preamble.trim(),
                body.trim()
            ),
            None => body.trim().to_owned(),
        })
    }
}

/// Something wrong with one skill: it is left out.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Problem {
    /// The file or folder.
    pub path: PathBuf,
    /// What is wrong.
    pub message: String,
}

impl Problem {
    fn new(path: &Path, message: String) -> Self {
        Self {
            path: path.to_path_buf(),
            message,
        }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.message)
    }
}

/// The skills found, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillSet {
    skills: BTreeMap<String, Skill>,
}

impl SkillSet {
    /// Every skill under `roots`, and the problems met. A `SKILL.md` is looked for in each root and up to three
    /// levels under it, hidden folders skipped. A name found again is kept from the earlier root.
    #[must_use]
    pub fn discover(roots: &[impl AsRef<Path>]) -> (Self, Vec<Problem>) {
        let mut set = Self::default();
        let mut problems = Vec::new();
        for root in roots {
            let mut files = Vec::new();
            find(root.as_ref(), 0, &mut files);
            for file in files {
                match read(&file) {
                    Ok(skill) => match set.skills.get(&skill.name) {
                        Some(first) => problems.push(Problem::new(
                            &file,
                            format!("the name `{}` is taken by {}", skill.name, first.file().display()),
                        )),
                        None => {
                            set.skills.insert(skill.name.clone(), skill);
                        }
                    },
                    Err(problem) => problems.push(problem),
                }
            }
        }
        (set, problems)
    }

    /// The set without the skills called `names`: a host's way to turn some off.
    #[must_use]
    pub fn without<S: AsRef<str>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        for name in names {
            self.skills.remove(name.as_ref());
        }
        self
    }

    /// The set with only the skills called `names`: a host's way to give an agent the skills it is allowed and no others.
    /// A name that is not in the set is ignored.
    #[must_use]
    pub fn only<S: AsRef<str>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        let keep: Vec<String> = names.into_iter().map(|name| name.as_ref().to_owned()).collect();
        self.skills.retain(|name, _| keep.contains(name));
        self
    }

    /// The set with `preamble` put before the instructions of the skill `name` (nothing when there is none): a host's
    /// way to tell the agent what it prepared for a skill, such as the Python its scripts must use.
    #[must_use]
    pub fn with_preamble(mut self, name: &str, preamble: impl Into<String>) -> Self {
        if let Some(skill) = self.skills.get_mut(name) {
            skill.preamble = Some(preamble.into());
        }
        self
    }

    /// The skill `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Skill> {
        self.skills.get(name)
    }

    /// Every skill, by name.
    pub fn iter(&self) -> impl Iterator<Item = &Skill> {
        self.skills.values()
    }

    /// How many skills there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.skills.len()
    }

    /// Whether there is none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty()
    }

    /// The text that tells the model which skills it may start, for the system prompt; empty when there is none.
    #[must_use]
    pub fn catalog(&self) -> String {
        let lines: Vec<String> = self
            .iter()
            .filter(|skill| skill.model_invocable)
            .map(|skill| format!("- {}: {}", skill.name, skill.description))
            .collect();
        if lines.is_empty() {
            return String::new();
        }
        format!(
            "# Skills\n\nSkills hold instructions for particular tasks. When a task matches one, start it with the `skill` \
             tool before anything else, and follow what it says. Do not start one the task does not need, and do not \
             list the skills to the person unless they ask.\n\n{}",
            lines.join("\n")
        )
    }
}

/// Every `SKILL.md` under `dir`, in name order.
fn find(dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    let file = dir.join(SKILL_FILE);
    if file.is_file() {
        files.push(file);
    }
    if depth == MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    for sub in dirs {
        find(&sub, depth + 1, files);
    }
}

/// The skill whose `SKILL.md` is `file`.
fn read(file: &Path) -> Result<Skill, Problem> {
    let problem = |message: String| Problem::new(file, message);
    let content = std::fs::read_to_string(file).map_err(|error| problem(error.to_string()))?;
    let (head, _) = header::split(&content).ok_or_else(|| problem("no `---` header".to_owned()))?;
    let entries = header::parse(head).map_err(|error| problem(format!("the header: {error}")))?;
    let dir = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    let mut name = None;
    let mut description = None;
    let mut allowed_tools = Vec::new();
    let mut model_invocable = true;
    let mut metadata = BTreeMap::new();
    for (key, value) in entries {
        match key.as_str() {
            "name" => name = Some(value.text()),
            "description" => description = Some(value.text()),
            "allowed-tools" => allowed_tools = tool_list(&value),
            "disable-model-invocation" => model_invocable = value.text() != "true",
            _ => {
                metadata.insert(key, value.text());
            }
        }
    }
    let name = name.filter(|name| !name.is_empty()).unwrap_or_else(|| {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(problem(format!(
            "the name `{name}` must be 1 to 64 lowercase letters, digits and hyphens"
        )));
    }
    let description = description
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| problem("no description".to_owned()))?;
    // The format's limit keeps the list of skills in the prompt short. A longer one (some published skills have three
    // times that) is cut at a word rather than the whole skill left out.
    let description = shorten(&description, DESCRIPTION_CHARS);
    Ok(Skill {
        name,
        description,
        dir,
        allowed_tools,
        model_invocable,
        metadata,
        preamble: None,
    })
}

/// The longest description a skill keeps, in characters (the Agent Skills format's limit).
const DESCRIPTION_CHARS: usize = 1024;

/// `text` within `limit` characters: cut at the last space before it, with an ellipsis, when it is longer.
fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let cut: String = text.chars().take(limit - 1).collect();
    let at = cut
        .rfind(char::is_whitespace)
        .filter(|&at| at > limit / 2)
        .unwrap_or(cut.len());
    format!("{}…", cut[..at].trim_end())
}

/// `allowed-tools` as entries: a list, or one text cut at commas and at spaces outside parentheses.
fn tool_list(value: &Value) -> Vec<String> {
    let items = match value {
        Value::List(items) => items.clone(),
        Value::Text(text) => {
            let mut items = Vec::new();
            let (mut current, mut depth) = (String::new(), 0_u32);
            for c in text.chars() {
                match c {
                    '(' => depth += 1,
                    ')' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                if depth == 0 && (c == ',' || c.is_whitespace()) {
                    items.push(std::mem::take(&mut current));
                } else {
                    current.push(c);
                }
            }
            items.push(current);
            items
        }
    };
    items
        .into_iter()
        .map(|item| item.trim().to_owned())
        .filter(|item| !item.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Value, tool_list};

    #[test]
    fn allowed_tools_are_cut_outside_parentheses() {
        let text = Value::Text("Read, Bash(git status:*) Grep".to_owned());
        assert_eq!(tool_list(&text), ["Read", "Bash(git status:*)", "Grep"]);
        let list = Value::List(vec!["Bash(npm run *)".to_owned(), " ".to_owned()]);
        assert_eq!(tool_list(&list), ["Bash(npm run *)"]);
    }
}
