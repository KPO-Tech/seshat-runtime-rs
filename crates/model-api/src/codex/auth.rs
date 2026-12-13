//! Signing in with a `ChatGPT` account: the device-code flow of `auth.openai.com`, token refresh, and a session that
//! gives the Codex model a valid token.
//!
//! The person runs [`ChatGptAuth::start`], opens [`DeviceCode::verification_url`] and types
//! [`DeviceCode::user_code`]; [`ChatGptAuth::finish`] waits for it and returns the [`Tokens`]. A host keeps them in a
//! [`TokenStore`] and gives the model a [`ChatGptSession`]. Tokens and codes are never logged nor put in an error.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::StatusCode;
use reqwest::header::{CONTENT_TYPE, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy, SendError};
use seshat_core_types::{Error, ErrorKind};

use super::{TokenFuture, TokenSource};
use crate::CancellationToken;

/// Where `ChatGPT` accounts sign in.
pub const ISSUER: &str = "https://auth.openai.com";

/// The OAuth client of `OpenAI`'s Codex, which the sign-in goes through.
pub const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";

/// How long a device code lasts.
const CODE_LIFETIME: Duration = Duration::from_mins(15);

/// A token is refreshed when less than this is left.
const REFRESH_MARGIN: u64 = 5 * 60;

/// Seconds since 1970, from the clock a host gives (the system's by default).
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs())
    })
}

/// What the person types to sign in.
#[derive(Clone)]
#[non_exhaustive]
pub struct DeviceCode {
    /// The code to type.
    pub user_code: String,
    /// Where to type it.
    pub verification_url: String,
    /// How often to ask whether it was typed.
    pub interval: Duration,
    device_auth_id: String,
}

impl std::fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceCode")
            .field("user_code", &self.user_code)
            .field("verification_url", &self.verification_url)
            .field("interval", &self.interval)
            .finish_non_exhaustive()
    }
}

/// The tokens of a signed-in account.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Tokens {
    /// Sent with each call.
    pub access_token: String,
    /// Gets a new access token.
    pub refresh_token: String,
    /// Who signed in, when the server sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    /// When the access token expires, in seconds since 1970.
    pub expires_at: u64,
}

impl Tokens {
    /// Tokens as given.
    #[must_use]
    pub fn new(access_token: impl Into<String>, refresh_token: impl Into<String>, expires_at: u64) -> Self {
        Self {
            access_token: access_token.into(),
            refresh_token: refresh_token.into(),
            id_token: None,
            expires_at,
        }
    }
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// The sign-in service.
#[derive(Clone)]
pub struct ChatGptAuth {
    issuer: String,
    client_id: String,
    http: EgressClient,
    clock: Clock,
}

impl std::fmt::Debug for ChatGptAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatGptAuth")
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

fn auth_error(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Auth, message)
}

fn unreachable_service(error: SendError) -> Error {
    match error {
        SendError::Denied(error) => error,
        other => Error::new(
            ErrorKind::Unavailable,
            format!("the sign-in service could not be reached: {other}"),
        ),
    }
}

/// `pairs` as a form body.
fn form(pairs: &[(&str, &str)]) -> String {
    let encode = |text: &str| -> String {
        text.bytes()
            .map(|byte| match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
                other => format!("%{other:02X}"),
            })
            .collect()
    };
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

impl ChatGptAuth {
    /// The service at [`ISSUER`], with requests checked against `egress`.
    ///
    /// # Errors
    ///
    /// When no HTTP client can be built.
    pub fn new(egress: Arc<EgressPolicy>) -> seshat_core_types::Result<Self> {
        Ok(Self {
            issuer: ISSUER.to_owned(),
            client_id: CLIENT_ID.to_owned(),
            http: EgressClient::new(egress, Duration::from_secs(10))?,
            clock: system_clock(),
        })
    }

    /// Sets the service's address (a test server).
    #[must_use]
    pub fn with_issuer(mut self, issuer: impl Into<String>) -> Self {
        issuer.into().trim_end_matches('/').clone_into(&mut self.issuer);
        self
    }

    /// Sets the clock.
    #[must_use]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }

    async fn post(
        &self,
        path: &str,
        content_type: &'static str,
        body: String,
    ) -> seshat_core_types::Result<(StatusCode, Vec<u8>)> {
        let response = self
            .http
            .post(&format!("{}{path}", self.issuer))
            .header(CONTENT_TYPE, HeaderValue::from_static(content_type))
            .body(body)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(unreachable_service)?;
        let status = response.status();
        let body = response
            .bytes()
            .await
            .map_err(|error| Error::new(ErrorKind::Unavailable, format!("the sign-in answer was cut: {error}")))?;
        Ok((status, body.to_vec()))
    }

    /// Asks for a device code.
    ///
    /// # Errors
    ///
    /// The service cannot be reached or refuses.
    pub async fn start(&self) -> seshat_core_types::Result<DeviceCode> {
        let body = json!({"client_id": self.client_id}).to_string();
        let (status, answer) = self
            .post("/api/accounts/deviceauth/usercode", "application/json", body)
            .await?;
        if !status.is_success() {
            return Err(auth_error(format!("the sign-in service refused to start ({status})")));
        }
        let answer: Value =
            serde_json::from_slice(&answer).map_err(|_| auth_error("the sign-in service sent no code"))?;
        let text = |field: &str| answer.get(field).and_then(Value::as_str).unwrap_or_default().to_owned();
        let (device_auth_id, user_code) = (text("device_auth_id"), text("user_code"));
        if device_auth_id.is_empty() || user_code.is_empty() {
            return Err(auth_error("the sign-in service sent no code"));
        }
        // The interval comes as a string ("5"), sometimes as a number.
        let interval = answer
            .get("interval")
            .and_then(|value| value.as_u64().or_else(|| value.as_str()?.trim().parse().ok()))
            .unwrap_or(5)
            .max(1);
        Ok(DeviceCode {
            user_code,
            verification_url: format!("{}/codex/device", self.issuer),
            interval: Duration::from_secs(interval),
            device_auth_id,
        })
    }

    /// Waits until the person typed the code, then returns the tokens.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Cancelled`], [`ErrorKind::Auth`] when the code expired or the service refused, or the service
    /// cannot be reached.
    pub async fn finish(&self, code: &DeviceCode, cancel: &CancellationToken) -> seshat_core_types::Result<Tokens> {
        let deadline = tokio::time::Instant::now() + CODE_LIFETIME;
        let body = json!({"device_auth_id": code.device_auth_id, "user_code": code.user_code}).to_string();
        loop {
            let (status, answer) = tokio::select! {
                () = cancel.cancelled() => return Err(Error::cancelled()),
                answer = self.post("/api/accounts/deviceauth/token", "application/json", body.clone()) => answer?,
            };
            // 403 and 404 mean the code was not typed yet.
            if !matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND) {
                if !status.is_success() {
                    return Err(auth_error(format!("the sign-in was refused ({status})")));
                }
                let answer: Value = serde_json::from_slice(&answer)
                    .map_err(|_| auth_error("the sign-in service sent no authorization"))?;
                let field = |name: &str| answer.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
                let (authorization, verifier) = (field("authorization_code"), field("code_verifier"));
                if authorization.is_empty() {
                    return Err(auth_error("the sign-in service sent no authorization"));
                }
                return self.exchange(&authorization, &verifier, cancel).await;
            }
            if tokio::time::Instant::now() + code.interval > deadline {
                return Err(auth_error("the code expired before it was typed: sign in again"));
            }
            tokio::select! {
                () = cancel.cancelled() => return Err(Error::cancelled()),
                () = tokio::time::sleep(code.interval) => {}
            }
        }
    }

    /// Trades the authorization code for tokens, retrying while the service has not caught up.
    async fn exchange(
        &self,
        code: &str,
        verifier: &str,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<Tokens> {
        let redirect = format!("{}/deviceauth/callback", self.issuer);
        let body = form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &redirect),
            ("client_id", &self.client_id),
            ("code_verifier", verifier),
        ]);
        let mut delay = Duration::from_secs(2);
        for attempt in 0..4 {
            let (status, answer) = self
                .post("/oauth/token", "application/x-www-form-urlencoded", body.clone())
                .await?;
            if status.is_success() {
                return self.tokens(&answer, None);
            }
            // The service sometimes answers this while the authorization propagates.
            let pending = status == StatusCode::BAD_REQUEST
                && String::from_utf8_lossy(&answer).contains("token_exchange_user_error");
            if !pending || attempt == 3 {
                return Err(auth_error(format!("the sign-in could not be completed ({status})")));
            }
            tokio::select! {
                () = cancel.cancelled() => return Err(Error::cancelled()),
                () = tokio::time::sleep(delay) => {}
            }
            delay *= 2;
        }
        Err(auth_error("the sign-in could not be completed"))
    }

    /// New tokens for `tokens`.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Auth`] when the service refuses (the person must sign in again), or it cannot be reached.
    pub async fn refresh(&self, tokens: &Tokens) -> seshat_core_types::Result<Tokens> {
        let body = form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &tokens.refresh_token),
            ("client_id", &self.client_id),
        ]);
        let (status, answer) = self
            .post("/oauth/token", "application/x-www-form-urlencoded", body)
            .await?;
        if !status.is_success() {
            return Err(auth_error(format!(
                "the ChatGPT sign-in could not be renewed ({status}): sign in again"
            )));
        }
        self.tokens(&answer, Some(tokens))
    }

    fn tokens(&self, answer: &[u8], previous: Option<&Tokens>) -> seshat_core_types::Result<Tokens> {
        let answer: TokenAnswer =
            serde_json::from_slice(answer).map_err(|_| auth_error("the sign-in service sent no token"))?;
        if answer.access_token.is_empty() {
            return Err(auth_error("the sign-in service sent no token"));
        }
        let refresh_token = answer
            .refresh_token
            .filter(|token| !token.is_empty())
            .or_else(|| previous.map(|tokens| tokens.refresh_token.clone()))
            .ok_or_else(|| auth_error("the sign-in service sent no refresh token"))?;
        Ok(Tokens {
            access_token: answer.access_token,
            refresh_token,
            id_token: answer
                .id_token
                .or_else(|| previous.and_then(|tokens| tokens.id_token.clone())),
            expires_at: self.now().saturating_add(answer.expires_in.unwrap_or(3600)),
        })
    }
}

/// A future a token store returns.
pub type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = seshat_core_types::Result<T>> + Send + 'a>>;

/// Where a host keeps the tokens: a file, the system keychain...
pub trait TokenStore: Send + Sync {
    /// The tokens, if signed in.
    fn load(&self) -> StoreFuture<'_, Option<Tokens>>;

    /// Keeps `tokens`, replacing any.
    fn save<'a>(&'a self, tokens: &'a Tokens) -> StoreFuture<'a, ()>;

    /// Forgets them.
    fn clear(&self) -> StoreFuture<'_, ()>;
}

/// Tokens kept in memory, gone with the process.
#[derive(Debug, Default)]
pub struct MemoryTokenStore(Mutex<Option<Tokens>>);

impl MemoryTokenStore {
    /// An empty store, or one holding `tokens`.
    #[must_use]
    pub fn new(tokens: Option<Tokens>) -> Self {
        Self(Mutex::new(tokens))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Tokens>> {
        // One assignment per update: a poisoned lock holds consistent data.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TokenStore for MemoryTokenStore {
    fn load(&self) -> StoreFuture<'_, Option<Tokens>> {
        Box::pin(std::future::ready(Ok(self.lock().clone())))
    }

    fn save<'a>(&'a self, tokens: &'a Tokens) -> StoreFuture<'a, ()> {
        *self.lock() = Some(tokens.clone());
        Box::pin(std::future::ready(Ok(())))
    }

    fn clear(&self) -> StoreFuture<'_, ()> {
        *self.lock() = None;
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A signed-in account, as a [`TokenSource`]: it refreshes the token when it is about to expire, and keeps the new
/// one.
pub struct ChatGptSession {
    auth: ChatGptAuth,
    store: Arc<dyn TokenStore>,
    // One refresh at a time: two calls at once must not spend the same refresh token twice.
    refreshing: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for ChatGptSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatGptSession")
            .field("auth", &self.auth)
            .finish_non_exhaustive()
    }
}

impl ChatGptSession {
    /// The account whose tokens `store` keeps.
    #[must_use]
    pub fn new(auth: ChatGptAuth, store: Arc<dyn TokenStore>) -> Self {
        Self {
            auth,
            store,
            refreshing: tokio::sync::Mutex::new(()),
        }
    }

    async fn current(&self) -> seshat_core_types::Result<String> {
        let _one = self.refreshing.lock().await;
        let tokens = self
            .store
            .load()
            .await?
            .ok_or_else(|| auth_error("not signed in to ChatGPT: sign in first"))?;
        if tokens.expires_at > self.auth.now().saturating_add(REFRESH_MARGIN) {
            return Ok(tokens.access_token);
        }
        let renewed = self.auth.refresh(&tokens).await?;
        self.store.save(&renewed).await?;
        Ok(renewed.access_token)
    }
}

impl TokenSource for ChatGptSession {
    fn token(&self) -> TokenFuture<'_> {
        Box::pin(self.current())
    }
}

/// The tokens of a `ChatGPT` sign-in, in a file only its owner may read (on Unix; on Windows, the user's profile).
#[derive(Clone, Debug)]
pub struct FileTokenStore {
    path: std::path::PathBuf,
}

impl FileTokenStore {
    /// The store in `path`.
    #[must_use]
    pub fn new(path: impl Into<std::path::PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn storage(what: &str, error: &std::io::Error) -> Error {
        Error::new(ErrorKind::Storage, format!("{what}: {error}"))
    }

    fn write(&self, tokens: &Tokens) -> seshat_core_types::Result<()> {
        let text = serde_json::to_string(tokens)
            .map_err(|_| Error::new(ErrorKind::Storage, "the tokens could not be written"))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| Self::storage("the token folder could not be made", &error))?;
        }
        // Written beside, then moved over: a crash never leaves half a file.
        let next = self.path.with_extension("json.new");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options
            .open(&next)
            .map_err(|error| Self::storage("the tokens could not be written", &error))?;
        std::io::Write::write_all(&mut file, text.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|error| Self::storage("the tokens could not be written", &error))?;
        drop(file);
        std::fs::rename(&next, &self.path).map_err(|error| Self::storage("the tokens could not be written", &error))
    }
}

impl TokenStore for FileTokenStore {
    fn load(&self) -> StoreFuture<'_, Option<Tokens>> {
        let loaded = match std::fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str(&text).map(Some).map_err(|_| {
                Error::new(
                    ErrorKind::Storage,
                    "the saved ChatGPT sign-in is unreadable: sign in again",
                )
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Self::storage("the tokens could not be read", &error)),
        };
        Box::pin(std::future::ready(loaded))
    }

    fn save<'a>(&'a self, tokens: &'a Tokens) -> StoreFuture<'a, ()> {
        Box::pin(std::future::ready(self.write(tokens)))
    }

    fn clear(&self) -> StoreFuture<'_, ()> {
        let cleared = match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(Self::storage("the tokens could not be removed", &error)),
        };
        Box::pin(std::future::ready(cleared))
    }
}

#[cfg(test)]
mod tests {
    use super::{Tokens, form};

    #[test]
    fn forms_are_encoded_and_tokens_never_printed() {
        assert_eq!(
            form(&[("a b", "x/y=z&"), ("c", "~ok.-_")]),
            "a%20b=x%2Fy%3Dz%26&c=~ok.-_"
        );
        let printed = format!("{:?}", Tokens::new("secret-access", "secret-refresh", 9));
        assert!(!printed.contains("secret"), "{printed}");
    }
}
