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
use voxstrata_doc::present::{
    MeshKept, NOT_WRITTEN, PointsRead, PointsWant, make_brick, mesh_grid, read_points,
};
#[cfg(not(target_arch = "wasm32"))]
use voxstrata_pipeline::mesh::MeshInput;
use voxstrata_pipeline::mesh::MeshMaker;
use voxstrata_render::volume::{Brick, BrickKey, VolumeGrid};

use crate::mesh_worker::RemoteMesh;

/// The volumes of a mesh where the mesh is held (the mesh worker's, or this side's): the
/// locator of its cells (made once, by the first brick or value that needs it, off the
/// window's thread) and the values kept for its pieces. The one place a brick is resampled and
/// a value read, wherever the mesh is held.
pub struct MeshVolumes {
    source: Arc<dyn MeshSource>,
    locator: OnceLock<Locator>,
    kept: Arc<MeshKept>,
}

impl MeshVolumes {
    /// The volumes of the mesh of `source`, with the values kept in `kept` (shared with its
    /// surfaces': a variable read for one is not read again for the other).
    pub fn new(source: Arc<dyn MeshSource>, kept: Arc<MeshKept>) -> MeshVolumes {
        MeshVolumes {
            source,
            locator: OnceLock::new(),
            kept,
        }
    }

    /// The values kept for the mesh's pieces.
    pub fn kept(&self) -> Arc<MeshKept> {
        self.kept.clone()
    }

    fn locator(&self) -> &Locator {
        self.locator
            .get_or_init(|| Locator::new(&self.source.mesh()))
    }

    /// Brick `key` of the volume on `grid` of the variable of key `var`, resampled by `maker`
    /// ([`voxstrata_doc::present::make_brick`]).
    pub async fn brick(
        &self,
        maker: &MeshMaker,
        var: &str,
        grid: &VolumeGrid,
        key: BrickKey,
    ) -> Result<Vec<f32>, String> {
        let buckets = self.locator().grid();
        let source = self.source.as_ref();
        make_brick(maker, buckets, source, &self.kept, var, grid, key).await
    }

    /// What the store holds at the points of `want` ([`voxstrata_doc::present::read_points`]):
    /// the CPU's, no device's.
    pub async fn read_points(&self, want: &PointsWant) -> Result<PointsRead, String> {
        read_points(self.locator(), self.source.as_ref(), want).await
    }
}

/// The mesh held on this side for its volumes ([`MeshVolumes`]), with the maker of its pieces
/// on the CPU, made once off the window's thread (natively; the page draws the volume of a
/// mesh only where its mesh worker holds it).
#[cfg(not(target_arch = "wasm32"))]
pub struct MeshVolume {
    volumes: MeshVolumes,
    maker: OnceLock<Arc<MeshMaker>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl MeshVolume {
    /// The volumes of the mesh of `source`, nothing made yet.
    pub fn new(source: Arc<dyn MeshSource>) -> Arc<MeshVolume> {
        Arc::new(MeshVolume {
            volumes: MeshVolumes::new(source, Arc::new(MeshKept::new())),
            maker: OnceLock::new(),
        })
    }

    /// The maker of the pieces of the mesh (on the CPU), made here once.
    pub fn maker(&self) -> Arc<MeshMaker> {
        self.maker
            .get_or_init(|| {
                Arc::new(MeshMaker::new(Arc::new(MeshInput::new(
                    &self.volumes.source.mesh(),
                ))))
            })
            .clone()
    }

    /// The values kept for the mesh's pieces: shared with the surfaces'.
    pub fn kept(&self) -> Arc<MeshKept> {
        self.volumes.kept()
    }

    async fn brick(&self, var: &str, grid: &VolumeGrid, key: BrickKey) -> Result<Vec<f32>, String> {
        self.volumes.brick(&self.maker(), var, grid, key).await
    }
}

/// Where the mesh is held: where the bricks of its volume are made and its values at points
/// read.
#[derive(Clone)]
pub enum Resampler {
    /// Here: on the thread reading them (a brick-fetch thread of the loader's, a read's).
    #[cfg(not(target_arch = "wasm32"))]
    Here(Arc<MeshVolume>),
    /// In the mesh worker holding the store.
    Worker(Arc<RemoteMesh>),
}

impl Resampler {
    /// What the store holds at the points of `want`, read where the mesh is held
    /// ([`voxstrata_doc::present::read_points`]).
    pub async fn read_points(&self, want: &PointsWant) -> Result<PointsRead, String> {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Resampler::Here(volume) => volume.volumes.read_points(want).await,
            Resampler::Worker(remote) => remote.read_points(want).await,
        }
    }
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
            match &self.resampler {
                // its guide is made by the reader (a loader's thread)
                #[cfg(not(target_arch = "wasm32"))]
                Resampler::Here(volume) if key.time < self.written() => volume
                    .brick(&self.key, &self.grid, key)
                    .await
                    .map_err(failed),
                _ => self.brick_made(key).await.map(|b| b.texels),
            }
        })
    }

    /// The brick with its guide, both made where the mesh is held: on this thread (a loader's)
    /// or in the mesh worker.
    fn brick_made(&self, key: BrickKey) -> BoxFuture<'_, Result<Brick, DataError>> {
        Box::pin(async move {
            if key.time >= self.written() {
                return Err(DataError::NotWritten);
            }
            match &self.resampler {
                #[cfg(not(target_arch = "wasm32"))]
                Resampler::Here(volume) => volume
                    .brick(&self.key, &self.grid, key)
                    .await
                    .map(Brick::new),
                Resampler::Worker(remote) => remote.brick(&self.key, self.grid, key).await,
            }
            .map_err(failed)
        })
    }

    /// The value at the voxel's centre ([`BrickSource::sample_at`] there).
    fn sample(
        &self,
        time: u32,
        level: u8,
        voxel: [u32; 3],
    ) -> BoxFuture<'_, Result<Option<f32>, DataError>> {
        let size = f64::from(self.grid.voxel_size_at(level.into()));
        let o = self.grid.origin;
        let p = [0, 1, 2].map(|a| f64::from(o[a]) + (f64::from(voxel[a]) + 0.5) * size);
        self.sample_at(time, level, voxel, p)
    }

    /// The value the store holds at the point itself, not the voxel's resampled one
    /// ([`MeshVolumes::read_points`]).
    fn sample_at(
        &self,
        time: u32,
        _level: u8,
        _voxel: [u32; 3],
        point: [f64; 3],
    ) -> BoxFuture<'_, Result<Option<f32>, DataError>> {
        Box::pin(async move {
            if time >= self.written() {
                return Err(DataError::NotWritten);
            }
            let want = PointsWant {
                vars: vec![self.key.clone()],
                time,
                points: vec![point],
                velocity: false,
                picked: false,
            };
            let read = self.resampler.read_points(&want).await.map_err(failed)?;
            let values = read
                .values
                .into_iter()
                .next()
                .unwrap_or(Ok(Vec::new()))
                .map_err(failed)?;
            Ok(values.first().copied().flatten().map(|v| v as f32))
        })
    }
}
