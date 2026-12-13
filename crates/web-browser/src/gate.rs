//! What an action would really do, asked of the person before it is done (14.10a8).
//!
//! The permission policy names a tool and its arguments: for `browser_click` that is an element number, which says
//! nothing of the button behind it. A click on "Next page" and a click on "Pay now" are the same call to it. Here the
//! engine looks at the element it is about to act on — its role and name, whether it submits a form and what that form
//! sends — and at the site the page is on, and when the action may have an effect outside the browser it asks the person,
//! whatever the mode, with the action in words: `click "Pay now" (button) on https://shop.example.com`.
//!
//! This is a heuristic on a page the engine does not control, not a guarantee: a button named "Go" that pays is not
//! seen. It narrows what is asked about to what is likely to matter and puts the real target on the card; the policy's
//! own rule on the tool still applies before it. Without a person to ask (no `Human` in the call's context) such an
//! action is refused, never done.

use std::collections::HashSet;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{CallId, ToolContext};
use seshat_core_human::{Answer, ApprovalAsk, Ask, Decision, Human};

use super::session::Tab;
use super::tools::page_script;

/// What the engine is about to do to an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verb<'a> {
    /// A click.
    Click,
    /// Two clicks.
    DoubleClick,
    /// A key pressed where the focus is.
    Press(&'a str),
    /// Files handed to a file input.
    Upload,
}

/// The element as the page shows it just before the action.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub(super) struct Probe {
    pub(super) tag: String,
    pub(super) role: String,
    pub(super) name: String,
    /// Every word the element carries, whatever the accessibility tree keeps: its visible text, `aria-label`, `title`, `alt`,
    /// `value` and `name`. The page chooses its accessible name, so a button can be named "Learn more" and say "Pay now".
    #[serde(default)]
    pub(super) words: String,
    /// A control that sends its form: `input[type=submit|image]`, or a `button` of a form that is not `type=button`.
    pub(super) submit: bool,
    pub(super) textarea: bool,
    pub(super) form: Option<FormProbe>,
}

/// The form an element belongs to.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub(super) struct FormProbe {
    /// `method="post"`: the data is sent as a change, not as a search.
    pub(super) post: bool,
    /// The form holds a password field.
    pub(super) password: bool,
    /// Its action leaves the page's own site.
    pub(super) foreign: bool,
}

impl FormProbe {
    fn sends(&self) -> bool {
        self.post || self.password || self.foreign
    }
}

/// Reads the element (`Some(id)` of the last snapshot) or the one that has the focus (`None`).
const PROBE: &str = r#"(element) => {
__HELPERS__
  let node = null;
  if (element) {
    node = marked(element);
  } else {
    node = document.activeElement;
    for (let depth = 0; depth < 20 && node; depth++) {
      if (node.shadowRoot && node.shadowRoot.activeElement) node = node.shadowRoot.activeElement;
      else if (node.tagName === "IFRAME" && node.contentDocument && node.contentDocument.activeElement) node = node.contentDocument.activeElement;
      else break;
    }
  }
  if (!node || !node.tagName) return null;
  const tag = node.tagName.toLowerCase();
  const type = (node.getAttribute("type") || "").toLowerCase();
  const form = node.form || (node.closest ? node.closest("form") : null);
  const submit = (tag === "input" && (type === "submit" || type === "image")) ||
    (tag === "button" && !!form && (type === "" || type === "submit"));
  let info = null;
  if (form) {
    let foreign = false;
    try { foreign = new URL(form.action || node.ownerDocument.location.href, node.ownerDocument.location.href).origin !== node.ownerDocument.location.origin; } catch (error) {}
    info = {
      post: String(form.method || "get").toLowerCase() === "post",
      password: !!form.querySelector('input[type="password"]'),
      foreign: foreign
    };
  }
  const words = [node.getAttribute("aria-label"), node.innerText, node.textContent, node.value, node.getAttribute("title"),
    node.getAttribute("alt"), node.getAttribute("name"), node.getAttribute("aria-labelledby") ? label(node) : ""]
    .filter((word) => typeof word === "string" && word.trim()).join(" | ");
  return { tag: tag, role: roleOf(node), name: normalize(label(node), 120), words: normalize(words, 300), submit: submit, textarea: tag === "textarea", form: info };
}"#;

/// Words (their beginnings) that name an act with an effect outside the page, in English and French.
const WEIGHTY: &[&str] = &[
    "pay",
    "paie",
    "buy",
    "purchas",
    "order",
    "checkout",
    "delet",
    "remov",
    "eras",
    "send",
    "post",
    "publish",
    "submit",
    "confirm",
    "transfer",
    "withdraw",
    "subscri",
    "unsubscri",
    "acheter",
    "achat",
    "commander",
    "supprim",
    "effac",
    "retir",
    "envoy",
    "publi",
    "soumet",
    "valid",
    "transf",
    "virement",
    "abonn",
    "resili",
    "résili",
];

/// Whether a name says an act that may pay, send, publish, delete or confirm.
fn weighty(name: &str) -> bool {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .any(|word| WEIGHTY.iter().any(|stem| word.starts_with(stem)))
}

/// Why `verb` on `probe` may have an effect outside the browser, as the kind of reason (what "always" remembers) and
/// the words for the person; `None` when it is only looking or moving about the page.
pub(super) fn effect(verb: Verb<'_>, probe: &Probe) -> Option<(&'static str, String)> {
    match verb {
        Verb::Upload => Some(("upload", "hands files of this machine to the site".to_owned())),
        Verb::Click | Verb::DoubleClick => by_element(probe, false),
        Verb::Press(key) => {
            let key = key.trim().to_lowercase();
            if key != "enter" && key != "return" && key != "space" && key != " " {
                return None;
            }
            // Enter in a text area is a new line; Space types a space except on a control.
            if probe.textarea
                || (key.starts_with(' ') || key == "space") && !matches!(probe.tag.as_str(), "button" | "a")
            {
                return None;
            }
            by_element(probe, true)
        }
    }
}

/// `typing` is a key pressed in a field: Enter there sends the form, where a click on the field does not.
fn by_element(probe: &Probe, typing: bool) -> Option<(&'static str, String)> {
    if let Some(form) = probe.form.as_ref().filter(|form| form.sends())
        && (probe.submit || (typing && probe.tag == "input"))
    {
        let how = if form.password {
            "a form with a password"
        } else if form.foreign {
            "a form that goes to another site"
        } else {
            "a form that sends data (POST)"
        };
        return Some(("form", format!("sends {how}")));
    }
    let can_act = matches!(probe.tag.as_str(), "button" | "a" | "input" | "summary") || !probe.role.is_empty();
    if can_act
        && (weighty(&probe.name) || weighty(&probe.words))
        && probe.tag != "textarea"
        && !probe.role.starts_with("input:text")
    {
        return Some((
            "word",
            "its name or its words say it may pay, send, publish, delete or confirm something".to_owned(),
        ));
    }
    None
}

/// The site a page is on (`https://shop.example.com`), or its address when it has none.
fn site_of(url: &str) -> String {
    reqwest::Url::parse(url).map_or_else(|_| url.to_owned(), |url| url.origin().ascii_serialization())
}

/// What the person has allowed for the rest of the conversation: a kind of action on a site.
#[derive(Default)]
pub(crate) struct Trusted(std::sync::Mutex<HashSet<String>>);

impl Trusted {
    fn has(&self, key: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(key)
    }

    fn add(&self, key: String) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key);
    }
}

/// Asks the person before a page is opened in their own signed-in session (14.10d4b): the sites they are signed in to will
/// take the agent for them. The answer holds for the rest of the conversation when it is "always", and not beyond it. Without
/// a person to ask, nothing is lent.
///
/// # Errors
///
/// The words for the model: the person refused, or nobody could be asked.
pub(super) async fn lend_session(ctx: &ToolContext, trusted: &Trusted, url: Option<&str>) -> Result<(), String> {
    const KEY: &str = "the person's signed-in session";
    if trusted.has(KEY) {
        return Ok(());
    }
    let Some(human) = ctx.extension::<Arc<dyn Human>>() else {
        return Err("the person's signed-in session is theirs to lend, and nobody is there to ask".to_owned());
    };
    let id = ctx
        .extension::<CallId>()
        .map_or_else(|| seshat_core_types::ToolUseId::new("browser"), |call| call.0.clone());
    let site = url.map_or_else(|| "a blank page".to_owned(), site_of);
    let what = format!("opens {site} in your own signed-in browser session");
    let input = json!({"action": what, "site": site, "session": "signed_in"});
    let reason = format!(
        "{what}: every site you are signed in to will take the agent for you, not only this one, until the conversation ends"
    );
    let ask = Ask::Approval(ApprovalAsk::new(id, "browser_open", input, reason));
    match human.ask(&ask).await {
        Answer::Decision(Decision::Once) => Ok(()),
        Answer::Decision(Decision::Always) => {
            trusted.add(KEY.to_owned());
            Ok(())
        }
        Answer::Decision(Decision::Deny { reason }) => Err(format!(
            "the person did not lend their signed-in session ({reason}): use the clean one, or tell them what needs it"
        )),
        _ => Err("the person did not answer: their signed-in session was not lent".to_owned()),
    }
}

/// Asks the person before `verb` is done on `element` (or on what has the focus) of `tab`, when it may have an effect
/// outside the browser. `Ok` means the action may go on.
///
/// # Errors
///
/// The words for the model: the person refused, nobody could be asked, or the page could not be read.
pub(super) async fn confirm(
    ctx: &ToolContext,
    trusted: &Trusted,
    tool: &str,
    verb: Verb<'_>,
    tab: &Tab,
    element: Option<&str>,
    files: &[String],
) -> Result<(), String> {
    let script = format!(
        "({})({})",
        page_script(PROBE),
        serde_json::to_string(&element).unwrap_or_else(|_| "null".to_owned())
    );
    let probe: Probe = match tab.page.evaluate(&script).await? {
        Value::Null => Probe::default(),
        value => serde_json::from_value(value).map_err(|error| format!("the element could not be read: {error}"))?,
    };
    let Some((kind, why)) = effect(verb, &probe) else {
        return Ok(());
    };
    let site = site_of(&tab.url);
    let key = format!("{site}|{kind}");
    if trusted.has(&key) {
        return Ok(());
    }
    let Some(human) = ctx.extension::<Arc<dyn Human>>() else {
        return Err(format!(
            "this action may have an effect outside the browser ({why}) and needs the person's approval, and nobody is \
             there to give it"
        ));
    };
    let target = if probe.name.is_empty() {
        probe.tag.clone()
    } else {
        format!(
            "“{}” ({})",
            probe.name,
            if probe.role.is_empty() { &probe.tag } else { &probe.role }
        )
    };
    // What the page calls the element and what it says on it can differ: both are on the card.
    let target = if probe.words.is_empty() || probe.words == probe.name {
        target
    } else {
        format!("{target}, whose words are “{}”", probe.words)
    };
    let what = match verb {
        Verb::Click => format!("clicks {target}"),
        Verb::DoubleClick => format!("double-clicks {target}"),
        Verb::Press(key) => format!("presses {key} on {target}"),
        Verb::Upload => format!("uploads {}", files.join(", ")),
    };
    let id = ctx
        .extension::<CallId>()
        .map_or_else(|| seshat_core_types::ToolUseId::new("browser"), |call| call.0.clone());
    let input = json!({
        "action": what,
        "site": site,
        "page": tab.url,
        "element": {"role": probe.role, "name": probe.name},
        "files": files,
    });
    let reason = format!("{what} on {site}: it {why}");
    let ask = Ask::Approval(ApprovalAsk::new(id, tool, input, reason));
    match human.ask(&ask).await {
        Answer::Decision(Decision::Once) => Ok(()),
        Answer::Decision(Decision::Always) => {
            trusted.add(key);
            Ok(())
        }
        Answer::Decision(Decision::Deny { reason }) => Err(format!(
            "the person refused this action ({reason}): do not do it again or look for another way around it"
        )),
        _ => Err("the person did not answer: the action was not done".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(name: &str, form: Option<FormProbe>) -> Probe {
        Probe {
            tag: "button".into(),
            role: "button".into(),
            name: name.into(),
            words: name.into(),
            submit: form.is_some(),
            textarea: false,
            form,
        }
    }

    fn post() -> FormProbe {
        FormProbe {
            post: true,
            ..FormProbe::default()
        }
    }

    #[test]
    fn a_plain_button_is_only_moving_about() {
        assert!(effect(Verb::Click, &button("Next page", None)).is_none());
        assert!(effect(Verb::Click, &button("Open menu", None)).is_none());
    }

    #[test]
    fn a_button_that_sends_a_post_form_is_asked_about() {
        let (kind, _) = effect(Verb::Click, &button("Go", Some(post()))).unwrap();
        assert_eq!(kind, "form");
        let search = button("Search", Some(FormProbe::default()));
        assert!(effect(Verb::Click, &search).is_none(), "a GET form is a search");
        let login = button(
            "Next",
            Some(FormProbe {
                password: true,
                ..FormProbe::default()
            }),
        );
        assert_eq!(effect(Verb::Click, &login).unwrap().0, "form");
        let away = button(
            "Next",
            Some(FormProbe {
                foreign: true,
                ..FormProbe::default()
            }),
        );
        assert_eq!(effect(Verb::Click, &away).unwrap().0, "form");
    }

    #[test]
    fn a_name_that_says_pay_send_or_delete_is_asked_about() {
        for name in [
            "Pay now",
            "Payer",
            "Delete account",
            "Supprimer le compte",
            "Place order",
            "Envoyer",
            "Confirm",
            "Publish",
        ] {
            assert_eq!(
                effect(Verb::Click, &button(name, None)).map(|e| e.0),
                Some("word"),
                "{name}"
            );
        }
        assert!(effect(Verb::Click, &button("Display", None)).is_none());
        assert!(
            effect(Verb::Click, &button("Postal code help", None)).is_some(),
            "false positives are asked, not missed"
        );
    }

    #[test]
    fn enter_sends_a_form_but_not_in_a_text_area_or_a_search() {
        let field = Probe {
            tag: "input".into(),
            role: "input:text".into(),
            name: "Message".into(),
            words: "Message".into(),
            submit: false,
            textarea: false,
            form: Some(post()),
        };
        assert_eq!(effect(Verb::Press("Enter"), &field).unwrap().0, "form");
        let area = Probe {
            tag: "textarea".into(),
            textarea: true,
            ..field.clone()
        };
        assert!(effect(Verb::Press("Enter"), &area).is_none());
        let search = Probe {
            form: Some(FormProbe::default()),
            ..field
        };
        assert!(effect(Verb::Press("Enter"), &search).is_none());
        assert!(effect(Verb::Press("Tab"), &button("Pay", Some(post()))).is_none());
    }

    #[test]
    fn a_name_the_page_chose_cannot_hide_the_words_on_the_button() {
        let liar = Probe {
            name: "Learn more".into(),
            words: "Learn more | Pay now".into(),
            ..button("Learn more", None)
        };
        assert_eq!(effect(Verb::Click, &liar).map(|e| e.0), Some("word"));
        let honest = Probe {
            words: "Learn more".into(),
            ..button("Learn more", None)
        };
        assert!(effect(Verb::Click, &honest).is_none());
    }

    #[test]
    fn an_upload_is_always_asked_about() {
        assert_eq!(effect(Verb::Upload, &Probe::default()).unwrap().0, "upload");
    }

    #[test]
    fn the_site_is_the_origin() {
        assert_eq!(site_of("https://shop.example.com/cart?x=1"), "https://shop.example.com");
        assert_eq!(site_of("not a url"), "not a url");
    }

    #[test]
    fn what_is_allowed_for_a_site_is_remembered() {
        let trusted = Trusted::default();
        assert!(!trusted.has("https://a.test|form"));
        trusted.add("https://a.test|form".into());
        assert!(trusted.has("https://a.test|form"));
        assert!(!trusted.has("https://b.test|form"));
    }
}
