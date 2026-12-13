//! The rich answers (14.16b): how the agent writes the components the app draws from a fenced `seshat-ui` block.
//!
//! The catalog of components comes from the app itself (`apps/seshat-studio`, `npm run ui-catalog`), so the agent is
//! taught only what the app can draw; the texts around it are the Go backend's of `SeshatOS`. Five families cost the
//! most and serve fewer answers; every one is taught unless the person turned it off.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;

use serde::Deserialize;

/// The catalog the app writes.
const CATALOG: &str = include_str!("../catalog/rich_ui.json");

macro_rules! rich {
    ($name:literal) => {
        include_str!(concat!("../prompts/rich/", $name, ".md"))
    };
}

const HEAD: &str = rich!("head");
const MEDIUM: &str = rich!("medium");
const VARIETY: &str = rich!("variety");
const SHAPE_ARCHITECTURE: &str = rich!("shape_architecture");
const SHAPE_CHARTS: &str = rich!("shape_charts");
const SHAPE_FORMS: &str = rich!("shape_forms");
const SHAPE_DESIGN: &str = rich!("shape_design");
const SHAPE_DIAGRAMS: &str = rich!("shape_diagrams");
const SHAPE_INTERACTION: &str = rich!("shape_interaction");
const FORMAT: &str = rich!("format");
const NOTE_ARCHITECTURE: &str = rich!("note_architecture");
const NOTE_CHARTS: &str = rich!("note_charts");
const NOTE_FORMS: &str = rich!("note_forms");
const NOTE_DESIGN: &str = rich!("note_design");
const NOTE_DIAGRAMS: &str = rich!("note_diagrams");
const NOTE_TEXT: &str = rich!("note_text");
const NOTE_ACTION: &str = rich!("note_action");
const STYLE: &str = rich!("style");
const OFFER: &str = rich!("offer");

const FENCE: &str = "```";

/// The examples of the catalog the prompt leaves out (14.32): each repeats what another one shows, and the app still draws
/// them. Named by the first line of the example, so that a reordered catalog does not change which ones are left out.
const LEFT_OUT: &[&str] = &[
    "root = Stack([loss, matrix, errors])",
    "root = Browser([app], \"https://app.seshat.dev\", \"#ffffff\")",
    "root = Stack([score, advice, mail])",
    "root = Architecture([search, analyse, report], [Flow(\"search\", \"analyse\"), Flow(\"analyse\", \"report\")], \"Research workflow\")",
    "root = Architecture([top, middle, base], [Flow(\"top\", \"middle\", null, true), Flow(\"middle\", \"base\", null, true)], \"Platform layers\", \"column\", true)",
    "root = Stack([intro, sources])",
    "root = Steps([s1, s2, s3])",
    "root = Card([summary, plan], \"Migration status\", \"info\")",
    "root = Stack([plan, exercise])",
    "root = Stack([intro, line])",
];

/// The families of components the person may turn off; every other group of the catalog is always taught.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools)] // Five switches the person sets one by one.
pub struct RichFamilies {
    /// Drawings of an architecture, with the icons they take.
    pub architecture: bool,
    /// Charts, and plots of formulas.
    pub charts: bool,
    /// Forms, quizzes, flashcards, drafts, sheets.
    pub forms: bool,
    /// Sketches of a site, a screen or a dashboard.
    pub design: bool,
    /// Shapes that say an idea: a cycle, a pyramid, a quadrant, a tree...
    pub diagrams: bool,
}

impl Default for RichFamilies {
    /// Every family: a model that is not told a component exists reaches for an HTML page instead.
    fn default() -> Self {
        Self::all()
    }
}

impl RichFamilies {
    /// Every family.
    #[must_use]
    pub fn all() -> Self {
        Self {
            architecture: true,
            charts: true,
            forms: true,
            design: true,
            diagrams: true,
        }
    }

    /// No family: only the core components.
    #[must_use]
    pub fn none() -> Self {
        Self {
            architecture: false,
            charts: false,
            forms: false,
            design: false,
            diagrams: false,
        }
    }

    /// The names of the families, as Settings keeps them (`rich_families`).
    pub const NAMES: [&'static str; 5] = ["architecture", "charts", "forms", "design", "diagrams"];

    /// Sets the family `name` on or off; an unknown name changes nothing.
    pub fn set(&mut self, name: &str, on: bool) {
        match name {
            "architecture" => self.architecture = on,
            "charts" => self.charts = on,
            "forms" => self.forms = on,
            "design" => self.design = on,
            "diagrams" => self.diagrams = on,
            _ => {}
        }
    }

    /// Whether the catalog's group `group` is taught: a family's group when the family is on, any other always.
    fn has(self, group: &str) -> bool {
        match group {
            "Architecture" => self.architecture,
            "Charts" => self.charts,
            "Forms" => self.forms,
            "Design" => self.design,
            "Diagrams" => self.diagrams,
            _ => true,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Catalog {
    components: Vec<Component>,
    icons: Icons,
    tones: Vec<String>,
    examples: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Component {
    name: String,
    group: String,
    signature: String,
    description: String,
}

#[derive(Debug, Deserialize)]
struct Icons {
    names: Vec<String>,
    brands: Vec<String>,
}

fn catalog() -> Option<&'static Catalog> {
    static PARSED: OnceLock<Option<Catalog>> = OnceLock::new();
    PARSED
        .get_or_init(|| {
            serde_json::from_str(CATALOG)
                .ok()
                .filter(|c: &Catalog| !c.components.is_empty())
        })
        .as_ref()
}

/// The block that teaches the components of `families`, as the Go backend wrote it; empty if the catalog cannot be read
/// (a defect the crate's tests catch).
#[must_use]
pub fn rich_answers_block(families: RichFamilies) -> String {
    let Some(catalog) = catalog() else {
        return String::new();
    };
    let mut b = String::new();
    b.push_str(HEAD);
    b.push_str(MEDIUM);
    b.push_str(VARIETY);
    for (on, text) in [
        (families.architecture, SHAPE_ARCHITECTURE),
        (families.charts, SHAPE_CHARTS),
        (families.forms, SHAPE_FORMS),
        (families.design, SHAPE_DESIGN),
        (families.diagrams, SHAPE_DIAGRAMS),
    ] {
        if on {
            b.push_str(text);
        }
    }
    b.push_str(SHAPE_INTERACTION);
    b.push_str(FORMAT);
    for (on, text) in [
        (families.architecture, NOTE_ARCHITECTURE),
        (families.charts, NOTE_CHARTS),
        (families.forms, NOTE_FORMS),
        (families.design, NOTE_DESIGN),
        (families.diagrams, NOTE_DIAGRAMS),
    ] {
        if on {
            b.push_str(text);
        }
    }
    b.push_str(NOTE_TEXT);
    b.push_str(NOTE_ACTION);
    b.push_str(STYLE);
    if families != RichFamilies::all() {
        b.push_str(OFFER);
    }

    b.push_str("\n\nComponents:\n");
    let mut left: Vec<&str> = Vec::new();
    for component in &catalog.components {
        if families.has(&component.group) {
            let _ = writeln!(b, "- {}: {}", component.signature, component.description);
        } else {
            left.push(&component.name);
        }
    }
    if families.architecture {
        if !catalog.icons.names.is_empty() {
            let _ = writeln!(b, "\nIcons, for the icon argument: {}.", catalog.icons.names.join(", "));
        }
        if !catalog.icons.brands.is_empty() {
            let _ = writeln!(
                b,
                "A technology or a service by its plain name ({}, aws lambda, azure, slack, openai, stripe, figma...) \
                 draws its logo as an icon when the app has it, and nothing otherwise.",
                catalog.icons.brands.join(", ")
            );
        }
    }
    if !catalog.tones.is_empty() {
        let _ = writeln!(b, "Tones, for every tone argument: {}.", catalog.tones.join(", "));
    }
    let mut first = true;
    for example in catalog
        .examples
        .iter()
        .filter(|e| !uses_any(e, &left) && !LEFT_OUT.contains(&e.lines().next().unwrap_or_default()))
    {
        if first {
            b.push_str("\nExamples:\n");
            first = false;
        }
        let _ = writeln!(b, "\n{FENCE}seshat-ui\n{example}\n{FENCE}");
    }
    b.trim_end_matches('\n').to_owned()
}

/// Whether `example` draws one of `names`: a name is a whole identifier followed by `(`, so `Item` is not found in
/// `CheckItem(`.
fn uses_any(example: &str, names: &[&str]) -> bool {
    names.iter().any(|name| {
        let pattern = format!("{name}(");
        example.match_indices(&pattern).any(|(at, _)| {
            at == 0
                || !example[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphabetic())
        })
    })
}

/// What each family adds to the prompt, in words: the figure Settings shows next to its switch.
#[must_use]
pub fn rich_family_words() -> BTreeMap<&'static str, usize> {
    static WORDS: OnceLock<BTreeMap<&'static str, usize>> = OnceLock::new();
    WORDS
        .get_or_init(|| {
            let count = |families: RichFamilies| rich_answers_block(families).split_whitespace().count();
            let core = count(RichFamilies::none());
            RichFamilies::NAMES
                .iter()
                .map(|&name| {
                    let mut one = RichFamilies::none();
                    one.set(name, true);
                    (name, count(one).saturating_sub(core))
                })
                .collect()
        })
        .clone()
}
