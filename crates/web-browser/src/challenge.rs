//! A page that asks for a person (14.10a10): a CAPTCHA, a "verify you are human" wall, a search engine's "unusual traffic"
//! page.
//!
//! The engine does not solve them, and does not try to look like something that would not be asked. A check of this kind is
//! a site telling a program that only a person may go on; answering it for the person with a script, a model or a paid
//! service is going around the site's access control. What the engine does is *see* it, so the model stops instead of
//! looping on a page it cannot use, and say what to do: ask the person, who is shown this very page in the browser panel
//! and may answer the check there (the panel passes their clicks and keys to the page), then go on.

/// Pieces of an address that belong to a check, never to a page of content.
const ADDRESS: &[&str] = &[
    "/sorry/",
    "captcha",
    "/cdn-cgi/challenge",
    "challenges.cloudflare.com",
    "/recaptcha/",
];

/// Titles a check page is given, lowercase.
const TITLE: &[&str] = &[
    "just a moment",
    "attention required",
    "verify you are human",
    "verify you are a human",
    "are you a robot",
    "are you human",
    "captcha",
    "security check",
    "checking your browser",
    "vérification",
    "verification required",
    "access denied",
];

/// What to tell the model when a page is a check.
pub(super) const ADVICE: &str = "This page asks for a person (a CAPTCHA or a human check). Do not try to solve it, \
    click through it or find a way around it: tell the person with ask_user_question that the page needs them, they \
    answer it in the browser panel, then take a new browser_snapshot.";

/// The script that looks, in the page itself, for what an address and a title cannot say: the widget of a check placed in an
/// ordinary page (reCAPTCHA, hCaptcha, Turnstile: a frame from their service, or the element a site marks for it) and the
/// words a wall writes. It reads the page, never touches it, and says only whether such a thing is there.
pub(super) const LOOK: &str = r#"(() => {
  const frames = Array.from(document.querySelectorAll("iframe[src]")).map((frame) => String(frame.getAttribute("src")).toLowerCase());
  if (frames.some((src) => /recaptcha|hcaptcha|challenges\.cloudflare\.com|turnstile|captcha-delivery|geo\.captcha/.test(src))) return true;
  if (document.querySelector(".g-recaptcha, .h-captcha, .cf-turnstile, [data-sitekey], #px-captcha, #challenge-form")) return true;
  const text = document.body ? String(document.body.innerText || "").slice(0, 3000).toLowerCase() : "";
  return /verify (that )?you are (a )?human|confirm (that )?you are (a )?human|i'm not a robot|unusual traffic from your computer|are you a robot|vérifiez que vous êtes un humain|je ne suis pas un robot/.test(text);
})()"#;

/// Whether a page's address and title say it is a check for a person.
pub(super) fn is_human_check(url: &str, title: &str) -> bool {
    let url = url.to_lowercase();
    let title = title.to_lowercase();
    ADDRESS.iter().any(|piece| url.contains(piece)) || TITLE.iter().any(|piece| title.contains(piece))
}

#[cfg(test)]
mod tests {
    use super::{LOOK, is_human_check};

    #[test]
    fn the_look_is_one_expression_that_reads_and_changes_nothing() {
        assert!(LOOK.trim_start().starts_with("(() =>") && LOOK.trim_end().ends_with("})()"));
        for forbidden in ["click(", "submit(", "dispatchEvent", "fetch(", "location ="] {
            assert!(!LOOK.contains(forbidden), "{forbidden}");
        }
    }

    #[test]
    fn a_check_is_told_by_its_address_or_its_title() {
        for (url, title) in [
            (
                "https://www.google.com/sorry/index?continue=x",
                "https://www.google.com/sorry/index",
            ),
            ("https://site.example/cdn-cgi/challenge-platform/h/b", ""),
            ("https://site.example/page", "Just a moment..."),
            ("https://site.example/page", "Attention Required! | Cloudflare"),
            ("https://site.example/login/captcha", "Sign in"),
            ("https://site.example/", "Vérification de sécurité"),
        ] {
            assert!(is_human_check(url, title), "{url} {title}");
        }
    }

    #[test]
    fn an_ordinary_page_is_not_one() {
        for (url, title) in [
            ("https://example.com/", "Example Domain"),
            ("https://docs.example.com/security", "Security overview"),
            ("https://news.example.com/robots", "How robots learn"),
        ] {
            assert!(!is_human_check(url, title), "{url} {title}");
        }
    }
}
