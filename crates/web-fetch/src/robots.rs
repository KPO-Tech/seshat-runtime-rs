//! `robots.txt`: what a site lets a crawler read, and which sitemaps it publishes.
//!
//! The rules are RFC 9309's: a group of `Allow` and `Disallow` lines applies to the agents it names (or to `*`); the
//! longest matching pattern decides, and `Allow` wins a tie. `*` matches any run of characters and a final `$` anchors
//! the pattern at the end of the path. `Sitemap` is read wherever it appears; `Crawl-delay` is honoured, up to five
//! seconds, since it is a request from the site and not a standard.

use std::time::Duration;

/// The longest `Crawl-delay` obeyed: a site may ask for minutes, a tool call cannot wait them.
const MAX_DELAY: Duration = Duration::from_secs(5);

/// The rules of one site, for one agent.
#[derive(Clone, Debug, Default)]
pub(crate) struct Robots {
    rules: Vec<Rule>,
    sitemaps: Vec<String>,
    crawl_delay: Option<Duration>,
}

#[derive(Clone, Debug)]
struct Rule {
    allow: bool,
    pattern: String,
}

impl Robots {
    /// The rules `text` states for `agent`. An agent name matches a group by prefix, so `seshat` covers
    /// `seshat-runtime-rs/1.0`; a file that names neither the agent nor `*` allows everything.
    #[must_use]
    pub(crate) fn parse(text: &str, agent: &str) -> Self {
        let agent = agent.to_ascii_lowercase();
        let mut robots = Self::default();
        let mut group: Vec<String> = Vec::new();
        let mut in_rules = false;
        let mut delay = 0.0_f64;
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            match key.as_str() {
                "user-agent" => {
                    // A `User-agent` after rules starts the next group; consecutive ones name the same group.
                    if in_rules {
                        group.clear();
                        in_rules = false;
                    }
                    group.push(value.to_ascii_lowercase());
                }
                "allow" | "disallow" => {
                    in_rules = true;
                    // An empty `Disallow` allows everything, and an empty `Allow` allows nothing: neither is a rule.
                    if value.is_empty() || !applies(&group, &agent) {
                        continue;
                    }
                    robots.rules.push(Rule {
                        allow: key == "allow",
                        pattern: value.to_owned(),
                    });
                }
                "crawl-delay" => {
                    in_rules = true;
                    if applies(&group, &agent)
                        && let Some(seconds) = delay_of(value)
                    {
                        delay = delay.max(seconds);
                    }
                }
                // `Sitemap` belongs to no group: it is the file speaking, wherever it stands.
                "sitemap" if value.starts_with("http://") || value.starts_with("https://") => {
                    robots.sitemaps.push(value.to_owned());
                }
                _ => {}
            }
        }
        if delay > 0.0 {
            // Guarded above: finite and positive, and capped here, so `from_secs_f64` cannot panic.
            robots.crawl_delay = Some(Duration::from_secs_f64(delay.min(MAX_DELAY.as_secs_f64())));
        }
        robots
    }

    /// Whether `url` may be read.
    #[must_use]
    pub(crate) fn allows(&self, url: &str) -> bool {
        let Ok(url) = reqwest::Url::parse(url) else {
            return true;
        };
        let mut path = url.path().to_owned();
        if let Some(query) = url.query() {
            path.push('?');
            path.push_str(query);
        }
        let mut best: Option<(usize, bool)> = None;
        for rule in &self.rules {
            if !pattern_matches(&rule.pattern, &path) {
                continue;
            }
            // The specificity is the pattern's length without its anchor: the longest rule decides.
            let length = rule.pattern.trim_end_matches('$').chars().count();
            let wins = match best {
                None => true,
                Some((longest, allow)) => length > longest || (length == longest && rule.allow && !allow),
            };
            if wins {
                best = Some((length, rule.allow));
            }
        }
        best.is_none_or(|(_, allow)| allow)
    }

    /// The sitemaps the file names, in its order.
    #[must_use]
    pub(crate) fn sitemaps(&self) -> &[String] {
        &self.sitemaps
    }

    /// How long the site asks a crawler to wait between two requests.
    #[must_use]
    pub(crate) fn crawl_delay(&self) -> Option<Duration> {
        self.crawl_delay
    }
}

/// The delay `value` states, when it is a positive number of seconds.
fn delay_of(value: &str) -> Option<f64> {
    let seconds = value.parse::<f64>().ok()?;
    (seconds.is_finite() && seconds > 0.0).then_some(seconds)
}

/// Whether the group's agents include `agent`.
fn applies(group: &[String], agent: &str) -> bool {
    group
        .iter()
        .any(|name| name == "*" || (!name.is_empty() && agent.starts_with(name.as_str())))
}

/// Whether `path` matches a `robots.txt` pattern: a prefix, with `*` for any run of characters, unless the pattern ends
/// with `$`, which anchors it at the end.
fn pattern_matches(pattern: &str, path: &str) -> bool {
    let anchored = pattern.ends_with('$');
    let pattern = pattern.strip_suffix('$').unwrap_or(pattern);
    let pattern: Vec<char> = pattern.chars().collect();
    let path: Vec<char> = path.chars().collect();
    let (mut pi, mut si) = (0, 0);
    // Where the last `*` was, and how much of the path it has swallowed so far: the classic wildcard walk, so that a
    // pattern never costs exponential time on a hostile `robots.txt`.
    let mut star: Option<(usize, usize)> = None;
    while si < path.len() {
        if pi >= pattern.len() {
            // The pattern is a prefix: what remains of the path is not its business, unless it is anchored.
            return !anchored;
        }
        if pattern[pi] == '*' {
            star = Some((pi, si));
            pi += 1;
        } else if pattern[pi] == path[si] {
            pi += 1;
            si += 1;
        } else if let Some((star_pi, star_si)) = star {
            pi = star_pi + 1;
            si = star_si + 1;
            star = Some((star_pi, star_si + 1));
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::{Robots, pattern_matches};
    use std::time::Duration;

    const FILE: &str = "\
# a comment
User-agent: *
Disallow: /private
Allow: /private/public
Disallow: /*.pdf$
Crawl-delay: 0.5

User-agent: otherbot
Disallow: /

Sitemap: https://site.test/sitemap.xml
Sitemap: /relative-sitemap.xml
";

    #[test]
    fn the_longest_rule_decides_and_allow_wins_a_tie() {
        let robots = Robots::parse(FILE, "seshat-runtime-rs/1.0");
        assert!(robots.allows("https://site.test/"));
        assert!(!robots.allows("https://site.test/private/page"));
        assert!(
            robots.allows("https://site.test/private/public/page"),
            "the longer Allow wins"
        );
        assert!(!robots.allows("https://site.test/report.pdf"));
        assert!(robots.allows("https://site.test/report.pdfx"));
        assert!(robots.allows("https://site.test/public.pdf?x=1"));
    }

    #[test]
    fn a_group_only_applies_to_the_agents_it_names() {
        // The `otherbot` group blocks everything, and must not block us.
        let robots = Robots::parse(FILE, "Seshat-Runtime-RS/0.1");
        assert!(robots.allows("https://site.test/anything"));
        let other = Robots::parse(FILE, "otherbot/2.0");
        assert!(!other.allows("https://site.test/anything"));
        // Nothing matches us: everything is allowed.
        let named = Robots::parse("User-agent: googlebot\nDisallow: /\n", "seshat");
        assert!(named.allows("https://site.test/page"));
    }

    #[test]
    fn sitemaps_are_read_wherever_they_stand_and_delays_are_capped() {
        let robots = Robots::parse(FILE, "seshat");
        assert_eq!(robots.sitemaps(), ["https://site.test/sitemap.xml"]);
        assert_eq!(robots.crawl_delay(), Some(Duration::from_millis(500)));
        let slow = Robots::parse("User-agent: *\nCrawl-delay: 600\n", "seshat");
        assert_eq!(slow.crawl_delay(), Some(Duration::from_secs(5)));
        assert_eq!(Robots::default().crawl_delay(), None);
    }

    #[test]
    fn patterns_are_prefixes_with_wildcards_and_an_optional_anchor() {
        assert!(pattern_matches("/a", "/a/b"));
        assert!(!pattern_matches("/a$", "/a/b"));
        assert!(pattern_matches("/a$", "/a"));
        assert!(pattern_matches("/*.pdf$", "/x/y.pdf"));
        assert!(!pattern_matches("/*.pdf$", "/x/y.pdf.html"));
        assert!(pattern_matches("/*/edit", "/x/y/edit"));
        assert!(pattern_matches("/", "/anything"));
        assert!(!pattern_matches("/x", "/y"));
    }

    #[test]
    fn an_empty_file_allows_everything() {
        let robots = Robots::parse("", "seshat");
        assert!(robots.allows("https://site.test/private"));
        assert!(Robots::parse("User-agent: *\nDisallow:\n", "seshat").allows("https://site.test/x"));
    }
}
