//! The volume of a mesh as bricks: a variable of a mesh of tetrahedra resampled into the bricks
//! of the grid over its box ([`voxstrata_doc::present::mesh_grid`]), read by the loader as a
//! voxel store's are, so that the volume mode draws a mesh through the voxels' passes (their
//! residency, their levels, their half resolution while the view moves).
//!
//! Each brick is made where the mesh is held: natively on the loader's brick-fetch threads
//! ([`Resampler::Here`]), never the window's; in the browser by the page's mesh worker
//! ([`Resampler::Worker`]), which sends it to the render worker, holding no frame of the page.
//! A brick made is kept in the atlas as any brick is: it is made again only once evicted.

use std::sync::{Arc, OnceLock};

use voxstrata_data::mesh::{Locator, MeshSource, MeshVar};
use voxstrata_data::volume::BrickSource;
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_doc::present::{MeshKept, NOT_WRITTEN, make_brick, mesh_grid, sample_voxel};
use voxstrata_pipeline::mesh::{MeshInput, MeshMaker};
use voxstrata_render::volume::{BrickKey, VolumeGrid};

use crate::mesh_worker::RemoteMesh;

/// The mesh held on this side for its volumes: its copy for the kernels with their maker, the
/// locator of its cells (each made once, by the first brick or value that needs it, off the
/// window's thread), and the values kept for them.
pub struct MeshVolume {
    source: Arc<dyn MeshSource>,
    maker: OnceLock<Arc<MeshMaker>>,
    locator: OnceLock<Locator>,
    kept: Arc<MeshKept>,
}

impl MeshVolume {
    /// The volumes of the mesh of `source`, nothing made yet.
    pub fn new(source: Arc<dyn MeshSource>) -> Arc<MeshVolume> {
        Arc::new(MeshVolume {
            source,
            maker: OnceLock::new(),
            locator: OnceLock::new(),
            kept: Arc::new(MeshKept::new()),
        })
    }

    /// The maker of the pieces of the mesh (on the CPU), made here once.
    pub fn maker(&self) -> Arc<MeshMaker> {
        self.maker
            .get_or_init(|| {
                Arc::new(MeshMaker::new(Arc::new(MeshInput::new(
                    &self.source.mesh(),
                ))))
            })
            .clone()
    }

    /// The values kept for the mesh's pieces: shared with the surfaces' (a variable read for
    /// one is not read again for the other).
    pub fn kept(&self) -> Arc<MeshKept> {
        self.kept.clone()
    }

    fn locator(&self) -> &Locator {
        self.locator
            .get_or_init(|| Locator::new(&self.source.mesh()))
    }

    async fn brick(&self, var: &str, grid: &VolumeGrid, key: BrickKey) -> Result<Vec<f32>, String> {
        let maker = self.maker();
        let buckets = self.locator().grid();
        make_brick(
            &maker,
            buckets,
            self.source.as_ref(),
            &self.kept,
            var,
            grid,
            key,
        )
        .await
    }

    async fn sample(
        &self,
        var: &str,
        grid: &VolumeGrid,
        time: u32,
        level: u8,
        voxel: [u32; 3],
    ) -> Result<Option<f64>, String> {
        let maker = self.maker();
        let source = self.source.as_ref();
        let locator = self.locator();
        sample_voxel(
            &maker, locator, source, &self.kept, var, grid, time, level, voxel,
        )
        .await
    }
}

/// Where the bricks of a mesh's volume are made.
#[derive(Clone)]
pub enum Resampler {
    /// Here: on the thread reading them (natively, a brick-fetch thread of the loader's).
    Here(Arc<MeshVolume>),
    /// In the mesh worker holding the store.
    Worker(Arc<RemoteMesh>),
}

/// A variable of a mesh of tetrahedra as the bricks of its volume.
pub struct MeshBricks {
    key: String,
    units: String,
    /// Whether its values change with time.
    timed: bool,
    grid: VolumeGrid,
    source: Arc<dyn MeshSource>,
    resampler: Resampler,
}

impl MeshBricks {
    /// The bricks of `var` of `source`, made by `resampler`; none for a mesh of triangles.
    pub fn new(
        source: Arc<dyn MeshSource>,
        var: &MeshVar,
        resampler: Resampler,
    ) -> Option<MeshBricks> {
        let grid = mesh_grid(&source.summary())?;
        Some(MeshBricks {
            key: var.key(),
            units: var.units.clone(),
            timed: var.timed(),
            grid,
            source,
            resampler,
        })
    }
}

/// A message of the mesh's as the loader's error.
pub(crate) fn failed(why: String) -> DataError {
    if why == NOT_WRITTEN {
        DataError::NotWritten
    } else {
        DataError::Metadata(why)
    }
}

impl BrickSource for MeshBricks {
    fn grid(&self) -> VolumeGrid {
        self.grid
    }

    fn times(&self) -> u32 {
        u32::try_from(self.source.times().len()).unwrap_or(u32::MAX)
    }

    fn written(&self) -> u32 {
        self.source.written()
    }

    fn extent_at(&self, time: u32) -> Option<[f32; 2]> {
        let time = self.timed.then_some(time);
        self.source
            .extent(&self.key, time)
            .map(|e| e.map(|v| v as f32))
    }

    fn time_values(&self) -> Vec<f64> {
        self.source.times()
    }

    fn time_unit(&self) -> String {
        self.source.time_unit()
    }

    fn units(&self) -> String {
        self.units.clone()
    }

    fn resampled(&self) -> bool {
        true
    }

    fn value_range(&self) -> [f32; 2] {
        self.source
            .extent(&self.key, None)
            .map_or([f32::NAN; 2], |e| e.map(|v| v as f32))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        pollster::block_on(self.brick_async(key))
    }

    /// Unread: in the browser a brick is read without blocking ([`BrickSource::brick_async`]).
    #[cfg(target_arch = "wasm32")]
    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, DataError> {
        Err(DataError::Metadata(
            "the bricks of a mesh are made without blocking".to_owned(),
        ))
    }

    fn brick_async(&self, key: BrickKey) -> BoxFuture<'_, Result<Vec<f32>, DataError>> {
        Box::pin(async move {
            if key.time >= self.written() {
                return Err(DataError::NotWritten);
            }
            match &self.resampler {
                Resampler::Here(volume) => volume.brick(&self.key, &self.grid, key).await,
                Resampler::Worker(remote) => remote.brick(&self.key, self.grid, key).await,
            }
            .map_err(failed)
        })
    }

    /// The field at the voxel's centre, as its brick holds it but not rounded to half floats
    /// ([`voxstrata_doc::present::sample_voxel`]).
    fn sample(
        &self,
        time: u32,
        level: u8,
        voxel: [u32; 3],
    ) -> BoxFuture<'_, Result<Option<f32>, DataError>> {
        Box::pin(async move {
            if time >= self.written() {
                return Err(DataError::NotWritten);
            }
            let read = match &self.resampler {
                Resampler::Here(volume) => {
                    volume
                        .sample(&self.key, &self.grid, time, level, voxel)
                        .await
                }
                Resampler::Worker(remote) => {
                    remote
                        .sample(&self.key, self.grid, time, level, voxel)
                        .await
                }
            };
            read.map(|v| v.map(|v| v as f32)).map_err(failed)
        })
    }
}
