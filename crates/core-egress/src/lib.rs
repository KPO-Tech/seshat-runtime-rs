//! Egress control for the Seshat agent library: [`EgressClient`] is the one HTTP client of the workspace, and every
//! request it sends, redirects included, is first checked against an [`EgressPolicy`].
//!
//! `clippy.toml` bans building a `reqwest` client anywhere else, so a new HTTP path that skips the policy fails the
//! build.
//!
//! ```
//! use seshat_core_egress::EgressPolicy;
//!
//! let policy = EgressPolicy::deny_all().allow("api.openai.com").allow("*.example.com").deny("evil.example.com");
//! assert!(policy.check("https://api.openai.com/v1/chat/completions").is_ok());
//! assert!(policy.check("https://docs.example.com/x").is_ok());
//! assert!(policy.check("https://evil.example.com/x").is_err());
//! assert!(policy.check("https://example.com/x").is_err(), "`*.` is for subdomains");
//! assert!(policy.check("ftp://api.openai.com/").is_err());
//! ```

mod local;

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, RequestBuilder, Response, Url};
use seshat_core_types::{Error, ErrorKind};

/// Whether `ip` is reachable on the public internet: not loopback, private, link-local (the cloud metadata address is
/// one), shared, documentation, benchmarking, reserved, multicast, broadcast or unspecified. What a proxy that lets a
/// sandbox out checks on every address a name resolves to.
#[must_use]
pub fn is_public_address(ip: std::net::IpAddr) -> bool {
    local::is_public(ip)
}

/// Where outbound requests may go: rules on the destination, then a default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EgressPolicy {
    allow_by_default: bool,
    rules: Vec<(Pattern, bool)>,
}

impl Default for EgressPolicy {
    /// Everything is allowed: what a library user gets until the host sets a policy.
    fn default() -> Self {
        Self::allow_all()
    }
}

impl EgressPolicy {
    /// Allows every destination not denied by a rule.
    #[must_use]
    pub fn allow_all() -> Self {
        Self {
            allow_by_default: true,
            rules: Vec::new(),
        }
    }

    /// Denies every destination not allowed by a rule.
    #[must_use]
    pub fn deny_all() -> Self {
        Self {
            allow_by_default: false,
            rules: Vec::new(),
        }
    }

    /// Allows `pattern`: `host`, `*.domain` (its subdomains, not itself), `host:port`, or `*`.
    #[must_use]
    pub fn allow(mut self, pattern: &str) -> Self {
        self.rules.push((Pattern::parse(pattern), true));
        self
    }

    /// Denies `pattern`; a deny rule wins over every allow rule.
    #[must_use]
    pub fn deny(mut self, pattern: &str) -> Self {
        self.rules.push((Pattern::parse(pattern), false));
        self
    }

    /// Whether a request to `url` may leave.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::Denied`] error saying why: not a URL, a scheme other than `http` and `https`, no host, a deny
    /// rule, or no allow rule under [`EgressPolicy::deny_all`].
    pub fn check(&self, url: &str) -> seshat_core_types::Result<()> {
        let parsed = Url::parse(url).map_err(|_| denied(format!("`{url}` is not a URL")))?;
        self.check_url(&parsed)
    }

    fn check_url(&self, url: &Url) -> seshat_core_types::Result<()> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(denied(format!("the scheme `{}` is not allowed", url.scheme())));
        }
        let Some(host) = url.host_str() else {
            return Err(denied("a URL with no host".to_owned()));
        };
        let host = host.to_ascii_lowercase();
        let port = url.port_or_known_default();
        let matching = |allow: bool| {
            self.rules
                .iter()
                .find(|(pattern, rule)| *rule == allow && pattern.matches(&host, port))
        };
        if let Some((pattern, _)) = matching(false) {
            return Err(denied(format!(
                "the egress policy denies `{host}` (rule `{}`)",
                pattern.text
            )));
        }
        if matching(true).is_some() || self.allow_by_default {
            return Ok(());
        }
        Err(denied(format!("the egress policy does not allow `{host}`")))
    }
}

fn denied(message: String) -> Error {
    Error::new(ErrorKind::Denied, message)
}

/// One destination rule.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pattern {
    text: String,
    host: String,
    port: Option<u16>,
}

impl Pattern {
    fn parse(text: &str) -> Self {
        let text = text.trim().to_ascii_lowercase();
        // `host:port`, but not an IPv6 literal's own colons (`[::1]`, `[::1]:8080`).
        let (host, port) = match text.rsplit_once(':') {
            Some((host, port)) if !host.ends_with(':') && (!host.contains(':') || host.ends_with(']')) => {
                match port.parse() {
                    Ok(port) => (host.to_owned(), Some(port)),
                    Err(_) => (text.clone(), None),
                }
            }
            _ => (text.clone(), None),
        };
        Self { text, host, port }
    }

    fn matches(&self, host: &str, port: Option<u16>) -> bool {
        if self.port.is_some() && self.port != port {
            return false;
        }
        match self.host.strip_prefix("*.") {
            _ if self.host == "*" => true,
            Some(domain) => host.strip_suffix(domain).is_some_and(|head| head.ends_with('.')),
            None => self.host == host,
        }
    }
}

/// The one HTTP client: each request, and each redirect it follows, is checked against the policy first. Cheap to
/// clone.
#[derive(Clone, Debug)]
pub struct EgressClient {
    http: reqwest::Client,
    policy: Arc<EgressPolicy>,
    public_only: bool,
    connect_timeout: Duration,
    follow: bool,
}

/// The marker a refused redirect carries through `reqwest`.
#[derive(Debug)]
struct RedirectDenied(String);

impl std::fmt::Display for RedirectDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RedirectDenied {}

impl EgressClient {
    /// A client checked against `policy`, opening connections within `connect_timeout`, following at most 10
    /// redirects.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::Unavailable`] error when no client can be built (no TLS trust store).
    pub fn new(policy: Arc<EgressPolicy>, connect_timeout: Duration) -> seshat_core_types::Result<Self> {
        Self::build(policy, connect_timeout, false, true, false)
    }

    /// A client like [`EgressClient::new`] that reaches public addresses only: a name is resolved by a resolver that
    /// drops loopback, private, link-local and other local addresses, and an address written in a URL (redirects
    /// included) is checked the same way. For URLs a model chose: they cannot reach `localhost`, the local network or a
    /// cloud metadata address, even through a public name that resolves there.
    ///
    /// # Errors
    ///
    /// As [`EgressClient::new`].
    pub fn public_only(policy: Arc<EgressPolicy>, connect_timeout: Duration) -> seshat_core_types::Result<Self> {
        Self::build(policy, connect_timeout, true, true, false)
    }

    /// The same client, but a redirect is handed back as it came instead of being followed: for a caller that follows
    /// redirects itself and needs each answer's own headers (a browser, whose next request is checked again, and which
    /// must see the cookies a redirect sets).
    ///
    /// # Errors
    ///
    /// As [`EgressClient::new`].
    pub fn without_redirects(&self) -> seshat_core_types::Result<Self> {
        Self::build(
            Arc::clone(&self.policy),
            self.connect_timeout,
            self.public_only,
            false,
            false,
        )
    }

    /// The same client, speaking HTTP/1.1 only: for a request that a server answers in a way the HTTP/2 library refuses
    /// (a stream reset with `PROTOCOL_ERROR`, as the watch page of a video site does for a recent Chrome), which the same request
    /// over HTTP/1.1 gets answered normally. It keeps the policy, the local-address guard and the redirect behaviour.
    ///
    /// # Errors
    ///
    /// As [`EgressClient::new`].
    pub fn http1_only(&self) -> seshat_core_types::Result<Self> {
        Self::build(
            Arc::clone(&self.policy),
            self.connect_timeout,
            self.public_only,
            self.follow,
            true,
        )
    }

    fn build(
        policy: Arc<EgressPolicy>,
        connect_timeout: Duration,
        public_only: bool,
        follow: bool,
        http1: bool,
    ) -> seshat_core_types::Result<Self> {
        let checker = Arc::clone(&policy);
        let redirects = if follow {
            reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= 10 {
                    return attempt.error(RedirectDenied("more than 10 redirects".to_owned()));
                }
                let verdict = checker.check_url(attempt.url()).and_then(|()| {
                    if public_only {
                        local::check_literal(attempt.url())
                    } else {
                        Ok(())
                    }
                });
                match verdict {
                    Ok(()) => attempt.follow(),
                    Err(error) => attempt.error(RedirectDenied(format!("a redirect: {}", error.message()))),
                }
            })
        } else {
            reqwest::redirect::Policy::none()
        };
        // The one place a `reqwest` client is built (see `clippy.toml`): every request goes through `send` below.
        #[allow(clippy::disallowed_methods)]
        let mut builder = reqwest::Client::builder()
            .connect_timeout(connect_timeout)
            .redirect(redirects);
        if public_only {
            builder = builder.dns_resolver(Arc::new(local::PublicResolver));
        }
        if http1 {
            builder = builder.http1_only();
        }
        // The same one place: the builder above, finished.
        #[allow(clippy::disallowed_methods)]
        let http = builder.build().map_err(|error| {
            Error::new(ErrorKind::Unavailable, "the HTTP client could not be built").with_source(error)
        })?;
        Ok(Self {
            http,
            policy,
            public_only,
            connect_timeout,
            follow,
        })
    }

    /// The policy it checks.
    #[must_use]
    pub fn policy(&self) -> &EgressPolicy {
        &self.policy
    }

    /// A `POST` to `url`.
    #[must_use]
    pub fn post(&self, url: &str) -> EgressRequest {
        self.request(Method::POST, url)
    }

    /// A `GET` of `url`.
    #[must_use]
    pub fn get(&self, url: &str) -> EgressRequest {
        self.request(Method::GET, url)
    }

    /// A request with `method` to `url`.
    #[must_use]
    pub fn request(&self, method: Method, url: &str) -> EgressRequest {
        let public_only = self.public_only;
        EgressRequest {
            checked: self.policy.check(url).and_then(|()| {
                if public_only {
                    Url::parse(url).map_or(Ok(()), |parsed| local::check_literal(&parsed))
                } else {
                    Ok(())
                }
            }),
            builder: self.http.request(method, url),
        }
    }
}

/// A request being built; nothing leaves before [`EgressRequest::send`], and only if the policy allows it.
#[derive(Debug)]
pub struct EgressRequest {
    checked: seshat_core_types::Result<()>,
    builder: RequestBuilder,
}

impl EgressRequest {
    /// Adds a header.
    #[must_use]
    pub fn header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.builder = self.builder.header(name, value);
        self
    }

    /// Adds headers.
    #[must_use]
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.builder = self.builder.headers(headers);
        self
    }

    /// Sets the body.
    #[must_use]
    pub fn body(mut self, body: impl Into<reqwest::Body>) -> Self {
        self.builder = self.builder.body(body);
        self
    }

    /// Sets a timeout for the whole request.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.builder = self.builder.timeout(timeout);
        self
    }

    /// Sends it, if the policy allows its destination.
    ///
    /// # Errors
    ///
    /// [`SendError::Denied`] when the policy blocks the destination or a redirect, [`SendError::Http`] when the
    /// request fails on the way.
    pub async fn send(self) -> Result<Response, SendError> {
        self.checked.map_err(SendError::Denied)?;
        self.builder.send().await.map_err(|error| {
            // A refusal deep in the chain (a redirect, a name resolving to a local address) is a denial, not a failure.
            let mut source = std::error::Error::source(&error);
            let mut refused = None;
            while let Some(current) = source {
                if let Some(denied) = current.downcast_ref::<RedirectDenied>() {
                    refused = Some(denied.to_string());
                    break;
                }
                if let Some(local) = current.downcast_ref::<local::LocalTarget>() {
                    refused = Some(local.to_string());
                    break;
                }
                source = current.source();
            }
            match refused {
                Some(reason) => SendError::Denied(denied(reason)),
                None => SendError::Http(error),
            }
        })
    }
}

/// Why a request did not get an answer.
#[derive(Debug)]
#[non_exhaustive]
pub enum SendError {
    /// The policy blocked it ([`ErrorKind::Denied`]); nothing was sent there.
    Denied(Error),
    /// The request failed on the way: connection, TLS, timeout.
    Http(reqwest::Error),
}

impl SendError {
    /// Whether the request failed inside the HTTP/2 layer (a reset stream, a protocol error), which a retry over
    /// [`EgressClient::http1_only`] may get past. Read from the error's own text: the types are in a library that is not
    /// a dependency here.
    #[must_use]
    pub fn is_http2_failure(&self) -> bool {
        matches!(self, Self::Http(error) if format!("{error:?}").contains("Http2"))
    }
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Denied(error) => write!(f, "{}", error.message()),
            Self::Http(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for SendError {}

#[cfg(test)]
mod tests {
    use super::{EgressPolicy, Pattern};

    #[test]
    fn patterns_read_hosts_ports_and_wildcards() {
        assert_eq!(Pattern::parse("Example.COM:8443").host, "example.com");
        assert_eq!(Pattern::parse("example.com:8443").port, Some(8443));
        assert_eq!(Pattern::parse("[::1]").port, None);
        assert_eq!(Pattern::parse("[::1]:8080").port, Some(8080));
        let wild = Pattern::parse("*.example.com");
        assert!(wild.matches("a.example.com", None) && wild.matches("a.b.example.com", None));
        assert!(!wild.matches("example.com", None) && !wild.matches("badexample.com", None));
        assert!(Pattern::parse("*").matches("anything", Some(1)));
    }

    #[test]
    fn deny_wins_then_allow_then_the_default() {
        let policy = EgressPolicy::allow_all().deny("tracker.test").allow("tracker.test");
        assert!(
            policy.check("https://tracker.test/").is_err(),
            "deny wins, whatever the order"
        );
        assert!(policy.check("https://other.test/").is_ok());
        let only_local = EgressPolicy::deny_all().allow("127.0.0.1:8080");
        assert!(only_local.check("http://127.0.0.1:8080/x").is_ok());
        assert!(only_local.check("http://127.0.0.1:9090/x").is_err(), "another port");
        assert!(only_local.check("https://127.0.0.1/").is_err(), "443 is not 8080");
        let ipv6 = EgressPolicy::deny_all().allow("[::1]");
        assert!(ipv6.check("http://[::1]:3000/").is_ok());
        let error = EgressPolicy::deny_all().check("https://Elsewhere.test/").unwrap_err();
        assert_eq!(error.message(), "the egress policy does not allow `elsewhere.test`");
        assert!(EgressPolicy::default().check("not a url").is_err());
        assert!(EgressPolicy::default().check("file:///etc/passwd").is_err());
    }
}
