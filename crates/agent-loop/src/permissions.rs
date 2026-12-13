//! What the agent may run: a [`Policy`] of rules and a [`Mode`], checked before every tool call.
//!
//! A guard against mistakes and model drift, not a sandbox: a rule sees the call's arguments, not what the tool does
//! with them.
//!
//! ```
//! use seshat_agent_loop::permissions::{Decision, Mode, Policy};
//! use serde_json::json;
//!
//! let policy = Policy::new(Mode::AskForWrites).allow("bash(git status*)").deny("write_file(secrets/*)");
//! assert_eq!(policy.decide("bash", &json!({"command": "git status --short"}), false).0, Decision::Allow);
//! assert_eq!(policy.decide("bash", &json!({"command": "git status; rm -rf x"}), false).0, Decision::Ask);
//! assert_eq!(policy.decide("write_file", &json!({"path": "./secrets/../secrets/key"}), false).0, Decision::Deny);
//! assert_eq!(policy.decide("read_file", &json!({"path": "a.txt"}), true).0, Decision::Allow);
//! ```

use serde_json::Value;
use seshat_agent_tools::Switch;

use crate::danger::Guard;

/// What happens to a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Decision {
    /// It runs.
    Allow,
    /// A human must approve it first.
    Ask,
    /// A human must approve it, every time: "always" is not offered and is not kept (a danger of
    /// [`crate::danger`], phase 27).
    AskEach,
    /// It does not run; the model is told why.
    Deny,
}

/// What happens to a call no rule matches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mode {
    /// Read-only tools run; the others are denied.
    ReadOnly,
    /// Read-only tools run; the others are asked.
    #[default]
    AskForWrites,
    /// Everything runs.
    Auto,
}

/// What [`Policy::smart`] lets through: the file tools (confined to the working directory), the checks, local git, and the
/// everyday commands of a project.
const SMART_ALLOW: &[&str] = &[
    "write_file",
    "edit_file",
    "write_xlsx",
    "write_docx",
    "notebook_write",
    "notebook_edit",
    "apply_patch",
    "run_checks",
    "git_commit",
    "git_branch",
    "enter_worktree",
    // The engine's own browser (`seshat-web-fetch`): every address a page asks for goes through the egress policy, and what may have
    // an effect outside the browser (a click, a key, an upload) is asked about by the tool itself, on the real element and site
    // (14.10a8), whatever the mode. `browser_set_network_policy` is not here: it changes what pages may load, the person's
    // setting. Nor are the Playwright server's tools, which no such gate covers.
    "browser_open",
    "browser_navigate",
    "browser_select_page",
    "browser_close_page",
    "browser_type",
    "browser_hover",
    "browser_scroll",
    "browser_dialog",
    "browser_click",
    "browser_double_click",
    "browser_press",
    "browser_upload",
    "bash(pwd)",
    "bash(cd *)",
    "bash(ls*)",
    "bash(cat *)",
    "bash(head*)",
    "bash(tail*)",
    "bash(wc*)",
    "bash(echo *)",
    "bash(which *)",
    "bash(rg *)",
    "bash(grep *)",
    "bash(mkdir *)",
    "bash(git status*)",
    "bash(git diff*)",
    "bash(git log*)",
    "bash(git show*)",
    "bash(cargo check*)",
    "bash(cargo build*)",
    "bash(cargo test*)",
    "bash(cargo clippy*)",
    "bash(cargo fmt*)",
    "bash(cargo doc*)",
    "bash(npm test*)",
    "bash(npm run test*)",
    "bash(npm run build*)",
    "bash(npm run lint*)",
    "bash(pnpm test*)",
    "bash(pnpm build*)",
    "bash(yarn test*)",
    "bash(yarn build*)",
    "bash(npx tsc*)",
    "bash(npx vitest*)",
    "bash(tsc*)",
    "bash(vitest*)",
    "bash(go build*)",
    "bash(go test*)",
    "bash(go vet*)",
    "bash(pytest*)",
    "bash(python -m pytest*)",
];

/// Paths that [`Policy::smart`] never writes without asking: secrets and git's own files.
const SMART_PROTECTED: &[&str] = &[
    ".env*",
    "*/.env*",
    ".git/*",
    "*/.git/*",
    "*.pem",
    "*.key",
    "*id_rsa*",
    "*id_ed25519*",
];

/// Commands that look like the allowed ones and are not: asked even where an allow rule would match.
const SMART_ASK: &[&str] = &["bash(*--force*)", "bash(*--hard*)"];

/// One rule: a tool (or `*`), an optional pattern on the call's subject, and what to do.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    text: String,
    tool: String,
    pattern: Option<String>,
    decision: Decision,
}

impl Rule {
    fn parse(text: &str, decision: Decision) -> Self {
        let text = text.trim();
        let (tool, pattern) = match text.split_once('(') {
            Some((tool, rest)) if rest.ends_with(')') => (tool.trim(), Some(rest[..rest.len() - 1].to_owned())),
            _ => (text, None),
        };
        Self {
            text: text.to_owned(),
            tool: tool.to_owned(),
            pattern,
            decision,
        }
    }

    fn names(&self, tool: &str) -> bool {
        self.tool == "*" || self.tool == tool
    }
}

/// The rules and the mode an agent's tool calls are checked against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    mode: Mode,
    rules: Vec<Rule>,
    /// While it is on, only read-only tools run (plan mode).
    read_only_while: Option<Switch>,
    /// Tools that still run while `read_only_while` is on: they change nothing of the files or the machine.
    still_run: Vec<String>,
    /// The dangers asked about each time, in whatever the mode.
    guard: Option<Guard>,
}

impl Policy {
    /// A policy with no rule: `mode` decides every call.
    #[must_use]
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            rules: Vec::new(),
            read_only_while: None,
            still_run: Vec::new(),
            guard: None,
        }
    }

    /// Asks each time about what `guard` finds dangerous in a call (a command, a protected place), unless a deny rule
    /// already refuses it.
    #[must_use]
    pub fn guarded(mut self, guard: Guard) -> Self {
        self.guard = Some(guard);
        self
    }

    /// Everything runs, unless a rule says otherwise.
    #[must_use]
    pub fn auto() -> Self {
        Self::new(Mode::Auto)
    }

    /// Only read-only tools run, unless a rule says otherwise.
    #[must_use]
    pub fn read_only() -> Self {
        Self::new(Mode::ReadOnly)
    }

    /// The "smart" policy: what a careful developer would let an agent do without asking, and a question for the rest. Reads run;
    /// files of the working directory are written and edited (the tools cannot leave it) except secrets and git's own files;
    /// the checks, local commits and branches, and the everyday commands of a project (looking, building, testing) run. A
    /// command that is not on the list, or chains another, redirects or substitutes, is asked, and so is deleting a file,
    /// the engine's own browser tools run (the ones with an effect outside the browser ask about the real element themselves), but a change of its network policy, the Playwright server's tools and any tool of a connected server. It is rules, not a model: a call it cannot place is asked.
    ///
    /// ```
    /// use seshat_agent_loop::permissions::{Decision, Policy};
    /// use serde_json::json;
    ///
    /// let policy = Policy::smart();
    /// assert_eq!(policy.decide("edit_file", &json!({"path": "src/main.rs"}), false).0, Decision::Allow);
    /// assert_eq!(policy.decide("edit_file", &json!({"path": ".env"}), false).0, Decision::Ask);
    /// assert_eq!(policy.decide("bash", &json!({"command": "cargo test 2>&1 | tail -20"}), false).0, Decision::Allow);
    /// assert_eq!(policy.decide("bash", &json!({"command": "rm -rf target"}), false).0, Decision::Ask);
    /// ```
    #[must_use]
    pub fn smart() -> Self {
        let mut policy = Self::new(Mode::AskForWrites);
        for rule in SMART_ALLOW {
            policy = policy.allow(rule);
        }
        // An ask rule wins over an allow rule: secrets and git's own files are written only with the person's say.
        for tool in [
            "write_file",
            "edit_file",
            "write_xlsx",
            "write_docx",
            "notebook_write",
            "notebook_edit",
        ] {
            for path in SMART_PROTECTED {
                policy = policy.ask(&format!("{tool}({path})"));
            }
        }
        for path in SMART_PROTECTED {
            // A patch names its files inside its text, so the whole input is matched.
            policy = policy.ask(&format!("apply_patch(*{path}*)"));
        }
        for rule in SMART_ASK {
            policy = policy.ask(rule);
        }
        policy
    }

    /// Allows the calls `rule` matches (`"tool"`, `"*"`, or `"tool(pattern)"`).
    #[must_use]
    pub fn allow(self, rule: &str) -> Self {
        self.with(rule, Decision::Allow)
    }

    /// Asks for the calls `rule` matches.
    #[must_use]
    pub fn ask(self, rule: &str) -> Self {
        self.with(rule, Decision::Ask)
    }

    /// Denies the calls `rule` matches. A deny rule wins over every other rule.
    #[must_use]
    pub fn deny(self, rule: &str) -> Self {
        self.with(rule, Decision::Deny)
    }

    fn with(mut self, rule: &str, decision: Decision) -> Self {
        self.rules.push(Rule::parse(rule, decision));
        self
    }

    /// While `switch` is on, only read-only tools run, whatever the rules and the mode say: any other call is denied. It is
    /// how plan mode works: the switch is flipped in the middle of a run, and the next call obeys. An agent started under
    /// this one is held by it too, since every call is checked against the whole chain.
    #[must_use]
    pub fn read_only_while(mut self, switch: &Switch) -> Self {
        self.read_only_while = Some(switch.clone());
        self
    }

    /// Lets the tools named in `tools` run while the read-only switch is on, as a read-only tool would (the rules and the
    /// mode still decide them). For what changes nothing of the files or the machine but is not reading either: a role of a
    /// team that is read only still talks to its team (29.4).
    #[must_use]
    pub fn still_running<I, S>(mut self, tools: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.still_run.extend(tools.into_iter().map(Into::into));
        self
    }

    /// The mode.
    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// What happens to a call of `tool` with `input`, and why. `read_only` is the tool's own claim.
    ///
    /// A matching deny rule wins, then an ask rule, then an allow rule, then the mode.
    #[must_use]
    pub fn decide(&self, tool: &str, input: &Value, read_only: bool) -> (Decision, String) {
        if !read_only
            && self.read_only_while.as_ref().is_some_and(Switch::is_on)
            && !self.still_run.iter().any(|name| name == tool)
        {
            return (
                Decision::Deny,
                "plan mode: only read-only tools run until the plan is approved".to_owned(),
            );
        }
        let subject = Subject::of(input);
        for decision in [Decision::Deny, Decision::Ask, Decision::Allow] {
            if decision == Decision::Ask
                && let Some(danger) = self
                    .guard
                    .as_ref()
                    .and_then(|guard| guard.check(tool, input, read_only))
            {
                return (Decision::AskEach, danger.why);
            }
            // A command is allowed when every part of it is allowed by some rule (a rule need not cover the whole line:
            // `cargo test | tail` is allowed by the two rules for `cargo test` and `tail`), never when it substitutes or redirects.
            if decision == Decision::Allow
                && let Subject::Command { parts, risky, .. } = &subject
            {
                let allowing = |part: &String| {
                    self.rules.iter().find(|rule| {
                        rule.decision == Decision::Allow
                            && rule.names(tool)
                            && rule.pattern.as_deref().is_none_or(|pattern| wildcard(pattern, part))
                    })
                };
                if !risky && !parts.is_empty() && parts.iter().all(|part| allowing(part).is_some()) {
                    let text = parts.first().and_then(allowing).map_or("", |rule| rule.text.as_str());
                    return (Decision::Allow, format!("the rule `{text}`"));
                }
                continue;
            }
            let found = self
                .rules
                .iter()
                .filter(|rule| rule.decision == decision && rule.names(tool))
                .find(|rule| subject.matches(rule.pattern.as_deref(), decision));
            if let Some(rule) = found {
                return (decision, format!("the rule `{}`", rule.text));
            }
        }
        match (self.mode, read_only) {
            (Mode::Auto, _) | (_, true) => (Decision::Allow, "the mode".to_owned()),
            (Mode::AskForWrites, false) => (
                Decision::Ask,
                "the mode asks before tools that change things".to_owned(),
            ),
            (Mode::ReadOnly, false) => (Decision::Deny, "read-only mode: this tool can change things".to_owned()),
        }
    }
}

/// What a pattern is matched against.
enum Subject {
    /// A shell command: the whole text and its parts.
    Command {
        whole: String,
        parts: Vec<String>,
        risky: bool,
    },
    /// Anything else, already normalized.
    Plain(String),
}

impl Subject {
    fn of(input: &Value) -> Self {
        let field = |name: &str| input.get(name).and_then(Value::as_str);
        if let Some(command) = field("command") {
            let command = &scrub_redirections(command);
            // Cut at every separator and grouping, substitutions included, so `x=$(rm -rf /)` has a part `rm -rf /`.
            let parts = command
                .split([';', '&', '|', '\n', '\r', '(', ')', '`', '{', '}'])
                .map(without_assignments)
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect();
            let risky =
                command.contains("$(") || command.contains('`') || command.contains('>') || command.contains('<');
            return Self::Command {
                whole: command.trim().to_owned(),
                parts,
                risky,
            };
        }
        if let Some(path) = field("path") {
            return Self::Plain(normalize_path(path));
        }
        match field("pattern").or_else(|| field("url")) {
            Some(text) => Self::Plain(text.to_owned()),
            None => Self::Plain(input.to_string()),
        }
    }

    /// Whether a rule with `pattern` (none: the whole tool) matches. A deny or ask rule matches a command when it
    /// matches any part of it. (An allow rule for a command is decided in [`Policy::decide`], part by part across the rules.)
    fn matches(&self, pattern: Option<&str>, decision: Decision) -> bool {
        let Some(pattern) = pattern else { return true };
        match self {
            Self::Plain(subject) => wildcard(pattern, subject),
            Self::Command { whole, parts, risky } => {
                if decision == Decision::Allow {
                    !risky && !parts.is_empty() && parts.iter().all(|part| wildcard(pattern, part))
                } else {
                    wildcard(pattern, whole) || parts.iter().any(|part| wildcard(pattern, part))
                }
            }
        }
    }
}

/// The command without the redirections that only join or silence output (`2>&1`, `> /dev/null`), which no rule should take for
/// a write to a file: what is left is read as it is (a real `>` still makes an allow rule not match).
fn scrub_redirections(command: &str) -> String {
    let mut text = command.to_owned();
    for harmless in [
        "2>&1",
        "1>&2",
        "&>/dev/null",
        "> /dev/null",
        ">/dev/null",
        "2>/dev/null",
        "2> /dev/null",
    ] {
        text = text.replace(harmless, " ");
    }
    text
}

/// A command part without the `NAME=value` assignments in front of it and without a leading `$`, so `FOO=1 rm x` is
/// seen as `rm x`.
fn without_assignments(part: &str) -> &str {
    let mut rest = part.trim().trim_start_matches('$').trim_start();
    loop {
        let word_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let word = &rest[..word_end];
        let is_assignment = word.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        });
        if !is_assignment || word_end == rest.len() {
            return rest;
        }
        rest = rest[word_end..].trim_start();
    }
}

/// `path` with `/` separators and `.` and `..` resolved as text, so a rule sees the path a tool will use.
pub(crate) fn normalize_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute { format!("/{joined}") } else { joined }
}

/// Whether `text` matches `pattern`, where `*` stands for any run of characters.
fn wildcard(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_tool_named_to_still_run_runs_while_only_reading_and_no_other_does() {
        use super::{Decision, Policy, Switch};
        let on = Switch::new();
        on.set(true);
        let policy = Policy::auto().read_only_while(&on).still_running(["mailbox_send"]);
        let input = serde_json::json!({});
        assert_eq!(policy.decide("mailbox_send", &input, false).0, Decision::Allow);
        assert_eq!(policy.decide("write_file", &input, false).0, Decision::Deny);
        assert_eq!(policy.decide("read_file", &input, true).0, Decision::Allow);
        let denied = Policy::auto()
            .deny("mailbox_send")
            .read_only_while(&on)
            .still_running(["mailbox_send"]);
        assert_eq!(denied.decide("mailbox_send", &input, false).0, Decision::Deny);
    }

    use super::{normalize_path, wildcard};

    #[test]
    fn wildcards() {
        for (pattern, text, matches) in [
            ("git *", "git status", true),
            ("git *", "git", false),
            ("*", "", true),
            ("src/*", "src/a/b.rs", true),
            ("*.rs", "src/main.rs", true),
            ("a*b*c", "axxbyyc", true),
            ("a*b*c", "axxbyy", false),
            ("exact", "exact", true),
            ("exact", "exactly", false),
        ] {
            assert_eq!(wildcard(pattern, text), matches, "{pattern} {text}");
        }
    }

    #[test]
    fn paths_are_normalized_as_text() {
        assert_eq!(normalize_path("./secrets/../secrets/key"), "secrets/key");
        assert_eq!(normalize_path(r"secrets\key"), "secrets/key");
        assert_eq!(normalize_path("a/./b//c/"), "a/b/c");
        assert_eq!(normalize_path("../x"), "../x");
        assert_eq!(normalize_path("/etc/../etc/passwd"), "/etc/passwd");
    }
}
