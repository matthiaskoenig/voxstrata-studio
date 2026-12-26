//! Readers of voxstrata-studio: Zarr v3 and OME-Zarr, the voxstrata contracts, VTK, slides, DICOM
//! and NIfTI.
//!
//! [`zarr3`] reads Zarr v3 in pure Rust through a [`zarr3::Store`] (a directory, HTTP, or keys in
//! memory); [`result5`] reads the stores of the voxel engine (contract `result/5`): their images
//! as [`voxstrata_data::volume::BrickSource`]s, the vessels and the totals; [`result4`] those of
//! the finite element engine (contract `result/4`): the mesh and its values as a
//! [`voxstrata_data::mesh::MeshSource`]; [`geometry`] those `voxstrata import` writes (contract
//! `geometry/1`): the vessel graphs, point sets, polygon sets and rasters of a model.
//! [`open_any`] opens any of them, by what the store says it is.
//!
//! [`map`] reads the maps a scene names, as tiles; [`sbml`] the names of an SBML cell model;
//! [`mesh_json`] the mesh `voxstrata mesh` writes.

use std::sync::Arc;

use contracts::GEOMETRY_VERSION;

pub mod geometry;
pub mod map;
pub mod mesh_json;
pub mod plain;
pub mod result4;
pub mod result5;
pub mod sbml;
pub mod slide;
#[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
pub mod testing;
pub mod zarr2;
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

/// The refusal of a store of a kind not read: `found` says what it is, and the message what is.
pub(crate) fn refused(found: impl std::fmt::Display) -> IoError {
    IoError::Contract(format!(
        "{found}. Studio reads result/4 (meshes), result/5 (voxels) and geometry/1 (the geometry \
         voxstrata import writes)."
    ))
}

/// A store opened by what it says it is, shared as its readers hold it.
#[derive(Debug)]
pub enum Opened {
    /// A store of the voxel engine (`result/5`).
    Voxels(Arc<result5::ResultStore>),
    /// A store of the finite element engine (`result/4`).
    Mesh(Arc<result4::Result4Store>),
    /// A store of the geometry of a model (`geometry/1`).
    Geometry(Arc<geometry::GeometryStore>),
}

/// What a store is by its root attributes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contract {
    /// A store of the voxel engine (`result/5`).
    Voxels,
    /// A store of the finite element engine (`result/4`).
    Mesh,
    /// A store of the geometry of a model (`geometry/1`).
    Geometry,
}

/// What the store whose root group is `root` (its `zarr.json`) is: a `result/5` store
/// (`voxstrata` with a `contract`), a `geometry/1` store (`voxstrata` with that `format`) or a
/// `result/4` store (a `version`). Any other store is refused, saying what it is and what is
/// read.
pub fn contract_of(root: &serde_json::Value) -> Result<Contract, IoError> {
    let attributes = &root["attributes"];
    match attributes.get("voxstrata") {
        Some(v) if v.get("contract").is_some() => Ok(Contract::Voxels),
        Some(v) if v["format"].as_str() == Some(GEOMETRY_VERSION) => Ok(Contract::Geometry),
        Some(v) if let Some(format) = v["format"].as_str() => {
            Err(refused(format!("the store is of the format {format}")))
        }
        Some(_) => Err(refused("the store names no contract")),
        None if attributes.get("version").is_some() || attributes.get("slidesim").is_some() => {
            Ok(Contract::Mesh)
        }
        None => Err(refused("the store names no contract")),
    }
}

/// Open `store` by its root attributes ([`contract_of`]).
pub async fn open_any(store: Arc<dyn zarr3::Store>) -> Result<Opened, IoError> {
    let root = zarr3::metadata(store.as_ref(), "").await?;
    open_with_root(store, &root).await
}

/// Open `store`, whose root group `root` was read, by what it says it is ([`contract_of`]).
pub async fn open_with_root(
    store: Arc<dyn zarr3::Store>,
    root: &serde_json::Value,
) -> Result<Opened, IoError> {
    Ok(match contract_of(root)? {
        Contract::Voxels => Opened::Voxels(Arc::new(
            result5::ResultStore::open_root(store, root).await?,
        )),
        Contract::Mesh => Opened::Mesh(Arc::new(
            result4::Result4Store::open_root(store, root).await?,
        )),
        Contract::Geometry => Opened::Geometry(Arc::new(
            geometry::GeometryStore::open_root(store, root).await?,
        )),
    })
}
