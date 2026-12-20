//! Readers of voxstrata-studio: Zarr v3 and OME-Zarr, the voxstrata contracts, VTK, slides, DICOM
//! and NIfTI.
//!
//! [`zarr3`] reads Zarr v3 in pure Rust through a [`zarr3::Store`] (a directory, or HTTP in the
//! browser); [`result5`] reads the stores of the voxel engine (contract `result/5`): their images
//! as [`voxstrata_data::volume::BrickSource`]s, the vessels and the totals.

pub mod result5;
#[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
pub mod testing;
pub mod zarr3;

pub use voxstrata_data::DataError;

/// Why a store could not be read.
#[derive(Debug, thiserror::Error)]
pub enum IoError {
    /// Its data could not be read.
    #[error(transparent)]
    Data(#[from] DataError),
    /// It is of another contract, or breaks its own: what the contract says.
    #[error("{0}")]
    Contract(String),
}
