//! What can go wrong reading, keeping or fetching a catalogue.

use std::io;

/// An error of this crate.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A gzip file could not be read or written.
    #[error("the catalogue file could not be read: {0}")]
    Read(#[source] io::Error),
    /// The JSON of a catalogue could not be understood.
    #[error("the catalogue could not be parsed: {0}")]
    Parse(#[source] serde_json::Error),
    /// A snapshot has a format version this crate does not read.
    #[error("unsupported catalogue version {0}")]
    UnsupportedVersion(u32),
    /// A catalogue with too few providers: an error page or a truncated file, not a catalogue.
    #[error("the catalogue has too few providers to be genuine ({0})")]
    TooSmall(usize),
    /// The snapshot built into this crate could not be read (a defect of the build).
    #[error("the embedded catalogue is damaged: {0}")]
    Embedded(String),
    /// A cache directory could not be written.
    #[error("the catalogue could not be kept: {0}")]
    Keep(#[source] io::Error),
    /// The catalogue could not be fetched.
    #[error("the catalogue could not be fetched: {0}")]
    Fetch(String),
}

/// The result of an operation of this crate.
pub type Result<T> = std::result::Result<T, Error>;
