//! The dataset model of voxstrata-studio: typed arrays, multiscale grids, meshes, graphs, tile
//! pyramids, time axes, units and coordinate frames.

pub mod mesh;
pub mod schedule;
pub mod volume;

use std::future::Future;
use std::pin::Pin;

pub use contracts::{ImageKind, TagKind};

/// A boxed future, `Send` off the web (browser futures hold JavaScript values).
#[cfg(not(target_arch = "wasm32"))]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// A boxed future, `Send` off the web (browser futures hold JavaScript values).
#[cfg(target_arch = "wasm32")]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Why data could not be read.
#[derive(Debug, thiserror::Error)]
pub enum DataError {
    /// The store could not be read.
    #[error("cannot read {what}: {message}")]
    Store {
        /// What was being read.
        what: String,
        /// Why it failed.
        message: String,
    },
    /// The store's metadata is not what the contract says.
    #[error("{0}")]
    Metadata(String),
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
}

impl ImageInfo {
    /// A field over time named `name` with `units` and nothing more said about it.
    pub fn field(name: &str, units: &str) -> ImageInfo {
        ImageInfo {
            name: name.to_owned(),
            long_name: name.to_owned(),
            units: units.to_owned(),
            kind: ImageKind::Field,
            description: String::new(),
        }
    }
}
