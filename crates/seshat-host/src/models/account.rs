//! The `ChatGPT` account: signing in by device code, keeping the tokens, giving the model a valid token.
//!
//! The flow has two steps because a person is in the middle of it: [`ChatGptAccount::start`] returns the address and
//! the code to show, [`ChatGptAccount::finish`] waits until they were typed and keeps the tokens. The tokens are a
//! secret of the host (`chatgpt`), in its [`Secrets`] like the other keys (the credential store in Studio), never in
//! the settings (14.9f3b). An older `chatgpt.json` is moved in on the first read.

use std::path::PathBuf;
use std::sync::Arc;

use seshat_core_egress::EgressPolicy;
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::CancellationToken;
use seshat_model_api::codex::TokenSource;
use seshat_model_api::codex::auth::{
    ChatGptAuth, ChatGptSession, DeviceCode, FileTokenStore, StoreFuture, TokenStore, Tokens,
};

use crate::store::secrets::Secrets;

/// The secret that holds the account's tokens.
pub(crate) const TOKENS_SECRET: &str = "chatgpt";

/// The account's tokens in the host's secrets, as JSON; an older file of them is moved in on the first read.
struct SecretsTokenStore {
    secrets: Arc<dyn Secrets>,
    old_file: PathBuf,
}

impl SecretsTokenStore {
    fn write(&self, tokens: &Tokens) -> seshat_core_types::Result<()> {
        let text = serde_json::to_string(tokens)
            .map_err(|_| Error::new(ErrorKind::Storage, "the tokens could not be written"))?;
        self.secrets.set(TOKENS_SECRET, &text)
    }

    fn read(&self) -> seshat_core_types::Result<Option<Tokens>> {
        let Some(text) = self.secrets.get(TOKENS_SECRET)? else {
            return Ok(None);
        };
        // The message never quotes the text: it is the tokens.
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| Error::new(ErrorKind::Storage, "the kept ChatGPT tokens could not be read"))
    }

    /// Moves the tokens of an older `chatgpt.json` into the secrets: kept, read back the same, and only then is the
    /// file removed.
    async fn migrate(&self) -> seshat_core_types::Result<Option<Tokens>> {
        let old = FileTokenStore::new(&self.old_file);
        let Some(tokens) = old.load().await? else {
            return Ok(None);
        };
        self.write(&tokens)?;
        if self.read()?.as_ref() != Some(&tokens) {
            return Err(Error::new(
                ErrorKind::Storage,
                "the ChatGPT tokens could not be moved into the secrets",
            ));
        }
        old.clear().await?;
        Ok(Some(tokens))
    }
}

impl TokenStore for SecretsTokenStore {
    fn load(&self) -> StoreFuture<'_, Option<Tokens>> {
        Box::pin(async move {
            match self.read()? {
                Some(tokens) => Ok(Some(tokens)),
                None => self.migrate().await,
            }
        })
    }

    fn save<'a>(&'a self, tokens: &'a Tokens) -> StoreFuture<'a, ()> {
        Box::pin(async move { self.write(tokens) })
    }

    fn clear(&self) -> StoreFuture<'_, ()> {
        Box::pin(async move {
            self.secrets.delete(TOKENS_SECRET)?;
            FileTokenStore::new(&self.old_file).clear().await
        })
    }
}

/// The `ChatGPT` account of a host.
#[derive(Clone)]
pub struct ChatGptAccount {
    tokens: Arc<SecretsTokenStore>,
    issuer: Option<String>,
}

impl std::fmt::Debug for ChatGptAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatGptAccount")
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

impl ChatGptAccount {
    /// The account whose tokens are in `secrets`; `old_file` is where older versions kept them.
    pub(crate) fn new(secrets: Arc<dyn Secrets>, old_file: impl Into<PathBuf>, issuer: Option<String>) -> Self {
        Self {
            tokens: Arc::new(SecretsTokenStore {
                secrets,
                old_file: old_file.into(),
            }),
            issuer,
        }
    }

    fn auth(&self, egress: Arc<EgressPolicy>) -> seshat_core_types::Result<ChatGptAuth> {
        let auth = ChatGptAuth::new(egress)?;
        Ok(match &self.issuer {
            Some(issuer) => auth.with_issuer(issuer),
            None => auth,
        })
    }

    /// Asks for a device code: show [`DeviceCode::verification_url`] and [`DeviceCode::user_code`] to the person.
    ///
    /// # Errors
    /// The service cannot be reached or refuses, or the egress policy blocks it.
    pub async fn start(&self, egress: Arc<EgressPolicy>) -> seshat_core_types::Result<DeviceCode> {
        self.auth(egress)?.start().await
    }

    /// Waits until the person typed the code, then keeps the tokens. Cancelling ends the wait.
    ///
    /// # Errors
    /// Cancelled, the code expired or was refused (`Auth`), the service cannot be reached, or the tokens cannot be kept.
    pub async fn finish(
        &self,
        egress: Arc<EgressPolicy>,
        code: &DeviceCode,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<()> {
        let tokens = self.auth(egress)?.finish(code, cancel).await?;
        self.tokens.save(&tokens).await
    }

    /// Whether tokens are kept (they may still need a refresh, which the first call does).
    ///
    /// # Errors
    /// The secrets cannot be read, or an older file of tokens cannot be moved in.
    pub async fn is_signed_in(&self) -> seshat_core_types::Result<bool> {
        Ok(self.tokens.load().await?.is_some())
    }

    /// Forgets the tokens.
    ///
    /// # Errors
    /// The secret or an older file of tokens cannot be removed.
    pub async fn sign_out(&self) -> seshat_core_types::Result<()> {
        self.tokens.clear().await
    }

    /// The token source a model uses: it refreshes the token when it is about to expire and keeps the new one.
    ///
    /// # Errors
    /// The sign-in client cannot be built.
    pub fn token_source(&self, egress: Arc<EgressPolicy>) -> seshat_core_types::Result<Arc<dyn TokenSource>> {
        let store: Arc<dyn TokenStore> = Arc::clone(&self.tokens) as _;
        Ok(Arc::new(ChatGptSession::new(self.auth(egress)?, store)))
    }
}
