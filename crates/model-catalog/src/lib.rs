//! The models catalogue of the Seshat agent library: which providers exist, how each is called, and what each model can do
//! (its context window, its limits, what it accepts, its price), with default models chosen by family.
//!
//! The data is the public models.dev catalogue, embedded in this crate as a reviewed snapshot ([`Catalog::embedded`]).
//! Nothing here names a model by hand: a new model arrives with the next snapshot, and defaults are by family
//! ([`ModelPolicy`]). A catalogue fetched later (feature `refresh`) can add models and providers, but never moves a
//! provider's URL: see [`Catalog::merge`].
//!
//! ```
//! use seshat_model_catalog::{Catalog, ModelPolicy};
//!
//! # fn main() -> seshat_model_catalog::Result<()> {
//! let catalog = Catalog::load(None)?; // no network, no cache
//! let policy = ModelPolicy::new(); // the runtime's own table; a host passes what it changes
//! if let Some(model) = catalog.default_model("anthropic", &policy) {
//!     println!("{} has a window of {} tokens", model.name, model.context_window);
//! }
//! # Ok(())
//! # }
//! ```

mod cache;
mod catalog;
mod error;
mod model;
mod modelsdev;
mod overrides;
mod policy;
mod provider;
#[cfg(feature = "refresh")]
mod refresh;
mod snapshot;

pub use cache::{CACHE_FILE, cache_age};
pub use catalog::Catalog;
pub use error::{Error, Result};
pub use model::{Cost, Interleaved, Model, Status};
pub use modelsdev::MIN_PROVIDERS;
pub use policy::{ModelDefaults, ModelPolicy};
pub use provider::{Protocol, Provider};
#[cfg(feature = "refresh")]
pub use refresh::{DEFAULT_URL, REFRESH_INTERVAL, fetch, refresh, refresh_if_stale};

#[cfg(test)]
mod tests;
