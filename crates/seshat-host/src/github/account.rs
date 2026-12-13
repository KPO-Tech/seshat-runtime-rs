//! The connected account: the device flow, a pasted token, the tokens kept as one secret and renewed before they end.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use seshat_model_api::CancellationToken;

use super::{Context, GitHubError};
use crate::util::now;

/// The secret that holds the account and its tokens.
pub(crate) const SECRET: &str = "github:account";
/// A token is renewed when less than this is left, in seconds.
const REFRESH_MARGIN: u64 = 5 * 60;
/// How long a code lasts when GitHub does not say, in seconds.
const CODE_LIFETIME: u64 = 15 * 60;
/// How much slower to ask after `slow_down`.
const SLOWER: Duration = Duration::from_secs(5);
/// The shortest wait between two questions, whatever the server says.
const SHORTEST_WAIT: Duration = Duration::from_millis(100);
/// How many questions in a row may fail to reach GitHub before the sign-in gives up.
const NETWORK_TRIES: u32 = 3;

/// How an account was connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GitHubSignIn {
    /// Through the GitHub App: its tokens are renewed, and reach what the app and the person both may.
    App,
    /// With a token the person made.
    Token,
}

/// The connected account. It holds no token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GitHubAccount {
    /// The login on GitHub.
    pub login: String,
    /// The name the person shows, when they gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The address of their picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    /// How it was connected.
    pub method: GitHubSignIn,
}

/// What the person types to authorize the app.
#[derive(Clone)]
#[non_exhaustive]
pub struct GitHubCode {
    /// The code to type.
    pub user_code: String,
    /// Where to type it.
    pub verification_url: String,
    /// When the code stops working, in seconds since 1970.
    pub expires_at: u64,
    /// How often to ask whether it was typed.
    interval: Duration,
    /// The host's side of the code: it gets the tokens.
    device_code: String,
    /// The account's generation when the sign-in started.
    generation: u64,
}

impl std::fmt::Debug for GitHubCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHubCode")
            .field("verification_url", &self.verification_url)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// What is kept as the secret. It has no `Debug`.
#[derive(Clone, Serialize, Deserialize)]
struct Record {
    account: GitHubAccount,
    access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
    /// When the access token ends, in seconds since 1970; none for a token that does not end by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh_expires_at: Option<u64>,
}

impl Record {
    /// Whether the access token should be renewed.
    fn stale(&self, now: u64) -> bool {
        self.expires_at
            .is_some_and(|end| now.saturating_add(REFRESH_MARGIN) >= end)
    }

    /// Whether the access token still works.
    fn usable(&self, now: u64) -> bool {
        self.expires_at.is_none_or(|end| now < end)
    }
}

/// A token to ask GitHub with. It has no `Debug`.
pub(super) struct Access {
    pub(super) token: String,
    pub(super) generation: u64,
    pub(super) method: GitHubSignIn,
}

impl Access {
    fn of(record: Record, generation: u64) -> Self {
        Self {
            token: record.access_token,
            generation,
            method: record.account.method,
        }
    }
}

/// An answer of the sign-in addresses.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Answer {
    device_code: Option<String>,
    user_code: Option<String>,
    verification_uri: Option<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    refresh_token_expires_in: Option<u64>,
    interval: Option<u64>,
    error: Option<String>,
    error_description: Option<String>,
}

impl Answer {
    /// The answer in `body`; an empty one when it is not JSON.
    fn read(body: &[u8]) -> Self {
        serde_json::from_slice(body).unwrap_or_default()
    }

    /// The record of the tokens this answer grants.
    fn record(self, account: GitHubAccount, access_token: String) -> Record {
        let now = now();
        Record {
            account,
            access_token,
            refresh_token: self.refresh_token.filter(|token| !token.is_empty()),
            expires_at: self.expires_in.map(|seconds| now.saturating_add(seconds)),
            refresh_expires_at: self.refresh_token_expires_in.map(|seconds| now.saturating_add(seconds)),
        }
    }
}

#[derive(Deserialize)]
struct User {
    login: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    avatar_url: Option<String>,
}

fn expired() -> GitHubError {
    GitHubError::SignIn("the code expired before it was typed: connect again".to_owned())
}

impl Context {
    /// What is kept, and the account's generation, read together.
    fn record(&self) -> Result<(Option<Record>, u64), GitHubError> {
        let memory = self.memory();
        let record = match self.secrets.get(SECRET)? {
            // The message never quotes the text: it is the tokens.
            Some(text) => Some(serde_json::from_str(&text).map_err(|_| {
                GitHubError::Storage("the kept GitHub connection could not be read: connect again".to_owned())
            })?),
            None => None,
        };
        Ok((record, memory.generation))
    }

    fn write(&self, record: &Record) -> Result<(), GitHubError> {
        let text = serde_json::to_string(record)
            .map_err(|_| GitHubError::Storage("the GitHub connection could not be written".to_owned()))?;
        Ok(self.secrets.set(SECRET, &text)?)
    }

    /// Keeps a new connection. With `started`, only if the account did not change since that generation.
    fn keep(&self, record: &Record, started: Option<u64>) -> Result<(), GitHubError> {
        let mut memory = self.memory();
        if started.is_some_and(|generation| generation != memory.generation) {
            return Err(GitHubError::Cancelled);
        }
        self.write(record)?;
        memory.generation += 1;
        memory.cache.clear();
        memory.limited_until = 0;
        Ok(())
    }

    /// Forgets the connection of `generation` (any, with none); whether there was one.
    fn forget(&self, generation: Option<u64>) -> Result<bool, GitHubError> {
        let mut memory = self.memory();
        if generation.is_some_and(|generation| generation != memory.generation) {
            return Ok(false);
        }
        memory.generation += 1;
        memory.cache.clear();
        memory.limited_until = 0;
        Ok(self.secrets.delete(SECRET)?)
    }

    pub(super) fn account(&self) -> Result<Option<GitHubAccount>, GitHubError> {
        Ok(self.record()?.0.map(|record| record.account))
    }

    pub(super) fn sign_out(&self) -> Result<bool, GitHubError> {
        self.forget(None)
    }

    /// Who `token` belongs to.
    async fn user(
        &self,
        token: &str,
        method: GitHubSignIn,
        cancel: &CancellationToken,
    ) -> Result<GitHubAccount, GitHubError> {
        let user: User = self.get_json(token, "/user", None, cancel).await?;
        Ok(GitHubAccount {
            login: user.login,
            name: user.name.filter(|name| !name.is_empty()),
            avatar_url: user.avatar_url,
            method,
        })
    }

    pub(super) async fn sign_in_with_token(&self, token: &str) -> Result<GitHubAccount, GitHubError> {
        let token = token.trim();
        if token.is_empty() || !token.chars().all(|c| c.is_ascii_graphic()) {
            return Err(GitHubError::Invalid("paste a GitHub token".to_owned()));
        }
        let account = self.user(token, GitHubSignIn::Token, &CancellationToken::new()).await?;
        let record = Record {
            account: account.clone(),
            access_token: token.to_owned(),
            refresh_token: None,
            expires_at: None,
            refresh_expires_at: None,
        };
        self.keep(&record, None)?;
        Ok(account)
    }

    pub(super) async fn start_sign_in(&self) -> Result<GitHubCode, GitHubError> {
        let app = self.config.app.as_ref().ok_or(GitHubError::NotConfigured)?;
        let generation = self.memory().generation;
        let raw = self
            .post_form(
                "/login/device/code",
                &[("client_id", &app.client_id)],
                &CancellationToken::new(),
            )
            .await?;
        let status = raw.status;
        let answer = Answer::read(&raw.body);
        let (Some(device_code), Some(user_code), Some(address)) =
            (answer.device_code, answer.user_code, answer.verification_uri)
        else {
            let why = answer.error_description.or(answer.error).unwrap_or_default();
            return Err(GitHubError::SignIn(match status.as_u16() {
                404 => "GitHub does not know this app: check its client id".to_owned(),
                _ => format!("GitHub did not start the sign-in ({status}) {why}")
                    .trim_end()
                    .to_owned(),
            }));
        };
        // The page the person is sent to is GitHub's own.
        let own = reqwest::Url::parse(&self.config.web).ok().map(|url| url.origin());
        if reqwest::Url::parse(&address).ok().map(|url| url.origin()) != own {
            return Err(GitHubError::SignIn(
                "GitHub sent an address that is not its own".to_owned(),
            ));
        }
        Ok(GitHubCode {
            user_code,
            verification_url: address,
            expires_at: now().saturating_add(answer.expires_in.unwrap_or(CODE_LIFETIME)),
            interval: Duration::from_secs(answer.interval.unwrap_or(5)).max(SHORTEST_WAIT),
            device_code,
            generation,
        })
    }

    pub(super) async fn finish_sign_in(
        &self,
        code: &GitHubCode,
        cancel: &CancellationToken,
    ) -> Result<GitHubAccount, GitHubError> {
        let app = self.config.app.as_ref().ok_or(GitHubError::NotConfigured)?;
        let mut wait = code.interval;
        let mut unreached = 0;
        let (token, answer) = loop {
            if now() >= code.expires_at {
                return Err(expired());
            }
            tokio::select! {
                () = cancel.cancelled() => return Err(GitHubError::Cancelled),
                () = tokio::time::sleep(wait) => {}
            }
            let asked = self
                .post_form(
                    "/login/oauth/access_token",
                    &[
                        ("client_id", &app.client_id),
                        ("device_code", &code.device_code),
                        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ],
                    cancel,
                )
                .await;
            let raw = match asked {
                Ok(raw) => raw,
                Err(GitHubError::Network(_)) if unreached + 1 < NETWORK_TRIES => {
                    unreached += 1;
                    continue;
                }
                Err(error) => return Err(error),
            };
            unreached = 0;
            let mut answer = Answer::read(&raw.body);
            if let Some(token) = answer.access_token.take().filter(|token| !token.is_empty()) {
                break (token, answer);
            }
            match answer.error.as_deref() {
                Some("authorization_pending") => {}
                Some("slow_down") => {
                    let asked = answer.interval.map_or(Duration::ZERO, Duration::from_secs);
                    wait = asked.max(wait + SLOWER);
                }
                // GitHub's page names it both ways.
                Some("expired_token" | "token_expired") => return Err(expired()),
                Some("access_denied") => {
                    return Err(GitHubError::SignIn(
                        "the authorization was refused on GitHub".to_owned(),
                    ));
                }
                Some("device_flow_disabled") => {
                    return Err(GitHubError::SignIn(
                        "the device flow is not enabled for this GitHub App".to_owned(),
                    ));
                }
                other => {
                    return Err(GitHubError::SignIn(format!(
                        "GitHub did not give a token ({}): {}",
                        raw.status,
                        other.unwrap_or("no reason")
                    )));
                }
            }
        };
        let account = self.user(&token, GitHubSignIn::App, cancel).await?;
        self.keep(&answer.record(account.clone(), token), Some(code.generation))?;
        Ok(account)
    }

    /// A token that works now, renewed first when it is about to end.
    pub(super) async fn access(&self, cancel: &CancellationToken) -> Result<Access, GitHubError> {
        let (record, generation) = self.record()?;
        let record = record.ok_or(GitHubError::SignedOut)?;
        if !record.stale(now()) {
            return Ok(Access::of(record, generation));
        }
        // A refresh token is used once: a renewal that was sent must reach the store, so it runs on even if this call is
        // cancelled or dropped.
        let context = self.clone();
        let renewal = tokio::spawn(async move { context.renew().await });
        tokio::select! {
            () = cancel.cancelled() => Err(GitHubError::Cancelled),
            ended = renewal => ended
                .map_err(|_| GitHubError::Storage("the renewal of the GitHub connection stopped".to_owned()))?,
        }
    }

    async fn renew(&self) -> Result<Access, GitHubError> {
        let _one = self.shared.refreshing.lock().await;
        // Another call may have renewed it while this one waited.
        let (record, generation) = self.record()?;
        let record = record.ok_or(GitHubError::SignedOut)?;
        let at = now();
        if !record.stale(at) {
            return Ok(Access::of(record, generation));
        }
        let refresh = record
            .refresh_token
            .as_deref()
            .filter(|_| record.refresh_expires_at.is_none_or(|end| at < end));
        let Some(refresh) = refresh else {
            if record.usable(at) {
                return Ok(Access::of(record, generation));
            }
            self.forget(Some(generation))?;
            return Err(GitHubError::ConnectionEnded);
        };
        let app = self.config.app.as_ref().ok_or(GitHubError::NotConfigured)?;
        // After a device flow, a renewal needs no client secret.
        let asked = self
            .post_form(
                "/login/oauth/access_token",
                &[
                    ("client_id", &app.client_id),
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh),
                ],
                &CancellationToken::new(),
            )
            .await;
        let failure = match asked {
            Ok(raw) => {
                let mut answer = Answer::read(&raw.body);
                if let Some(token) = answer.access_token.take().filter(|token| !token.is_empty()) {
                    let renewed = answer.record(record.account.clone(), token);
                    let memory = self.memory();
                    // Signed out or connected anew meanwhile: nothing of the old account is written back.
                    if memory.generation != generation {
                        return Err(GitHubError::SignedOut);
                    }
                    self.write(&renewed)?;
                    return Ok(Access::of(renewed, generation));
                }
                if matches!(answer.error.as_deref(), Some("bad_refresh_token" | "invalid_grant")) {
                    self.forget(Some(generation))?;
                    return Err(GitHubError::ConnectionEnded);
                }
                GitHubError::Unexpected {
                    status: raw.status.as_u16(),
                    message: "the connection could not be renewed".to_owned(),
                }
            }
            Err(error) => error,
        };
        // The old token still serves while it lasts: the next call tries again.
        if record.usable(now()) {
            Ok(Access::of(record, generation))
        } else {
            Err(failure)
        }
    }
}
