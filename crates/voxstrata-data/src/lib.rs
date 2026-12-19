//! The dataset model of voxstrata-studio: typed arrays, multiscale grids, meshes, graphs, tile
//! pyramids, time axes, units and coordinate frames.

pub mod volume;
pub mod zarr3;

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
}
