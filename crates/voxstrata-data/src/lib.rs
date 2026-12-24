//! The dataset model of voxstrata-studio: typed arrays, multiscale grids, meshes, graphs, tile
//! pyramids, time axes, units and coordinate frames.

pub mod credential;
#[cfg(feature = "serde")]
pub mod exact;
pub mod mesh;
pub mod sbml;
pub mod schedule;
pub mod volume;

use std::future::Future;
use std::pin::Pin;

pub use contracts::{ImageKind, TagKind};
pub use credential::{Credential, Keyring};

/// A boxed future, `Send` off the web (browser futures hold JavaScript values).
#[cfg(not(target_arch = "wasm32"))]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// A boxed future, `Send` off the web (browser futures hold JavaScript values).
#[cfg(target_arch = "wasm32")]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Why data could not be read, by its cause: what Studio says of it, and what it advises, follow
/// from the cause.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DataError {
    /// The store could not be read (it did not answer: a disk, a network).
    #[error("cannot read {what}: {message}")]
    Store {
        /// What was being read.
        what: String,
        /// Why it failed.
        message: String,
    },
    /// Nothing at the address (or the directory) is a store: its root metadata is not there,
    /// though what holds it answers.
    #[error("there is no store at {at}: no zarr.json is there. Check the address.")]
    NoStore {
        /// Where it was looked for: a URL, or a directory.
        at: String,
    },
    /// The server of the store does not answer, or a browser does not let the page read what it
    /// answers.
    #[error("{0}")]
    Unreachable(String),
    /// The server of the store asks for a token (HTTP 401): none was given, or another.
    #[error("the server asks for its token to read {at}")]
    Locked {
        /// What was asked for.
        at: String,
    },
    /// The server of the store does not answer with a part of a file (HTTP 206), which every
    /// read of a store but its metadata asks for.
    #[error(
        "the server does not send parts of files (HTTP 206 to a Range request), which Studio \
         reads {at} by. Serve the store with voxstrata serve, or from object storage."
    )]
    NoRanges {
        /// What was asked for.
        at: String,
    },
    /// The store was made again: what was opened is gone, and the store in its place is opened
    /// anew. Its server said so (HTTP 410 at the address of the store before), or its metadata
    /// did.
    #[error("the store was made again: open it again")]
    MadeAgain,
    /// The store's data is damaged or not what the contract says: its metadata, or its chunks
    /// (which do not decode, or decode to the wrong size).
    #[error("{0}")]
    Metadata(String),
    /// What reads or makes the values for the window failed (a worker of the page's, the
    /// kernels): its words say what happened, and what to do where something can be done.
    #[error("{0}")]
    Failed(String),
    /// The time asked for is not written yet (a store that is still being written): no value,
    /// not a NaN one.
    #[error("Not written at this time.")]
    NotWritten,
}

/// An image of a dataset: a field over time, a property fixed over the run, the tags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    /// Its name in the store (`glucose`, a group under `fields/`).
    pub name: String,
    /// The name to show, in plain English.
    pub long_name: String,
    /// The units of its values ("mM"; empty: none).
    pub units: String,
    /// What it is.
    pub kind: ImageKind,
    /// What it shows, in a sentence or two (empty: not said).
    pub description: String,
    /// The names of its values where they are categories, value `k` the `k`-th (a state of
    /// the exclusive HCC model); empty for an image of measures.
    pub categories: Vec<String>,
}

impl ImageInfo {
    /// Whether its values are categories ([`ImageInfo::categories`]).
    pub fn is_categorical(&self) -> bool {
        !self.categories.is_empty()
    }

    /// A field over time named `name` with `units` and nothing more said about it.
    pub fn field(name: &str, units: &str) -> ImageInfo {
        ImageInfo {
            name: name.to_owned(),
            long_name: name.to_owned(),
            units: units.to_owned(),
            kind: ImageKind::Field,
            description: String::new(),
            categories: Vec::new(),
        }
    }
}
