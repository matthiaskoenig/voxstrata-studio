//! The mesh store shown: what its panels want made (its surface, cuts, values and
//! iso-surfaces), made off the frame, and what the presenter draws put on the stage.
//!
//! Natively the pieces are made by a few threads of a pool ([`MAKERS`]) by the kernels' CPU
//! paths; in the browser by the page's mesh worker, which holds the store
//! ([`crate::mesh_worker`]), the kernels on its own device. The mesh's own copy for the kernels
//! is made off the frame too: a large store opens without holding one. A piece made wakes the
//! window ([`MeshJobs::new`]'s `wake`): it does not repaint while it waits.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use glam::Vec3;
use voxstrata_data::mesh::{MeshSource, MeshSummary};
use voxstrata_doc::present::{MeshKept, MeshMade, MeshUpdate, MeshWant, Presenter, TAG_COLOURS};
#[cfg(target_arch = "wasm32")]
use voxstrata_pipeline::mesh::MeshInput;
use voxstrata_pipeline::mesh::MeshMaker;
use voxstrata_render::Gpu;
use voxstrata_render::volume::VolumeGrid;

use crate::bridge::{FemData, SourceSpec};
use crate::dataset::{Dataset, Shown};
#[cfg(not(target_arch = "wasm32"))]
use crate::mesh_bricks::MeshVolume;
use crate::mesh_bricks::{MeshBricks, Resampler};
use crate::mesh_worker::RemoteMesh;
use crate::stage::Stage;

/// A piece made, or why it could not be.
type Made = (MeshWant, Result<MeshMade, String>);

/// What wakes the window: a piece was made.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The threads making the pieces of a mesh natively: a few, however many are asked for (a
/// dragged slider asks for one at a time; a document of many panels for several).
pub const MAKERS: usize = 3;

/// The makers of the pieces of the mesh shown and the pieces asked for and not yet back.
pub struct MeshJobs {
    source: Arc<dyn MeshSource>,
    /// The mesh worker holding the store, which makes the pieces (in the browser).
    remote: Option<Arc<RemoteMesh>>,
    /// The maker, once the mesh's copy for the kernels is made.
    maker: Option<Arc<MeshMaker>>,
    /// The mesh's volumes, made here (natively: their maker and values are the pieces').
    #[cfg(not(target_arch = "wasm32"))]
    volume: Option<Arc<MeshVolume>>,
    makers: Receiver<Arc<MeshMaker>>,
    /// The pieces made which a want names (natively; the mesh worker keeps its own).
    kept: Arc<MeshKept>,
    /// The wants taken before the maker was there.
    waiting: Vec<MeshWant>,
    sender: Sender<Made>,
    results: Receiver<Made>,
    wake: Wake,
    #[cfg(not(target_arch = "wasm32"))]
    pool: pool::Pool,
    in_flight: usize,
    /// Whether pieces arrived at the last update (the next frame draws them).
    arrived: bool,
}

impl MeshJobs {
    /// Jobs for the mesh of `source`, made by the mesh worker `remote` where it holds the
    /// store; else its copy for the kernels is made at once, off the frame (in the browser the
    /// kernels run on `gpu`). `wake` is called when the copy or a piece is made.
    pub fn new(
        source: Arc<dyn MeshSource>,
        remote: Option<Arc<RemoteMesh>>,
        gpu: &Gpu,
        wake: Wake,
    ) -> MeshJobs {
        let (made_maker, makers) = channel();
        #[cfg(not(target_arch = "wasm32"))]
        let pool = pool::Pool::new(MAKERS);
        #[cfg(not(target_arch = "wasm32"))]
        let volume = remote.is_none().then(|| MeshVolume::new(source.clone()));
        #[cfg(not(target_arch = "wasm32"))]
        let kept = volume
            .as_ref()
            .map_or_else(|| Arc::new(MeshKept::new()), |v| v.kept());
        #[cfg(target_arch = "wasm32")]
        let kept = Arc::new(MeshKept::new());
        // the maker of the pieces, where no mesh worker makes them: natively the volumes' (its
        // values kept for both), shared with them
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(volume) = &volume {
            let _ = gpu;
            let (volume, wake) = (volume.clone(), wake.clone());
            pool.run(Box::new(move || {
                let _ = made_maker.send(volume.maker());
                wake();
            }));
        }
        // where the page has no mesh worker, on its own thread
        #[cfg(target_arch = "wasm32")]
        if remote.is_none() {
            let mesh = source.mesh();
            let (gpu, wake) = (gpu.clone(), wake.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let kernels = Arc::new(voxstrata_kernels::Kernels::new(&gpu));
                let input = Arc::new(MeshInput::new(&mesh));
                let _ = made_maker.send(Arc::new(MeshMaker::with_gpu(input, gpu, kernels)));
                wake();
            });
        }
        let (sender, results) = channel();
        MeshJobs {
            source,
            remote,
            maker: None,
            #[cfg(not(target_arch = "wasm32"))]
            volume,
            makers,
            kept,
            waiting: Vec::new(),
            sender,
            results,
            wake,
            #[cfg(not(target_arch = "wasm32"))]
            pool,
            in_flight: 0,
            arrived: false,
        }
    }

    /// The maker of the pieces, once the mesh's copy for the kernels is made (an export
    /// makes its pieces with it too).
    pub fn maker(&self) -> Option<Arc<MeshMaker>> {
        self.maker.clone()
    }

    /// The volumes of the mesh, where they are made here (none: by the mesh worker).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn volume(&self) -> Option<Arc<MeshVolume>> {
        self.volume.clone()
    }

    /// Whether a piece (or the mesh's copy) is being made, or arrived and is not drawn yet.
    pub fn busy(&self) -> bool {
        (self.maker.is_none() && self.remote.is_none())
            || self.in_flight > 0
            || !self.waiting.is_empty()
            || self.arrived
    }

    /// Whether the window draws a frame for the jobs: pieces arrived and are not drawn yet
    /// (what is being made wakes it when it is).
    pub fn needs_frame(&self) -> bool {
        self.arrived
    }

    /// The pieces being made now.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// Give the presenter the pieces made since the last frame and start those its panels
    /// want.
    pub fn update(&mut self, presenter: &mut Presenter) {
        if self.maker.is_none() {
            self.maker = self.makers.try_recv().ok();
        }
        self.arrived = false;
        for (want, made) in self.results.try_iter() {
            self.in_flight -= 1;
            self.arrived = true;
            presenter.set_mesh_made(&want, made);
        }
        self.waiting.extend(presenter.take_mesh_wants());
        if let Some(remote) = &self.remote {
            for want in std::mem::take(&mut self.waiting) {
                self.in_flight += 1;
                let remote = remote.clone();
                let (sender, wake) = (self.sender.clone(), self.wake.clone());
                let made = async move {
                    let made = remote.make(&want).await;
                    let _ = sender.send((want, made));
                    wake();
                };
                #[cfg(target_arch = "wasm32")]
                wasm_bindgen_futures::spawn_local(made);
                #[cfg(not(target_arch = "wasm32"))]
                self.pool.run(Box::new(move || pollster::block_on(made)));
            }
            return;
        }
        let Some(maker) = &self.maker else {
            return;
        };
        for want in std::mem::take(&mut self.waiting) {
            self.in_flight += 1;
            let (maker, source, kept) = (maker.clone(), self.source.clone(), self.kept.clone());
            let (sender, wake) = (self.sender.clone(), self.wake.clone());
            #[cfg(not(target_arch = "wasm32"))]
            self.pool.run(Box::new(move || {
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    pollster::block_on(voxstrata_doc::present::make(
                        &maker,
                        source.as_ref(),
                        &kept,
                        &want,
                    ))
                }))
                .unwrap_or_else(|panic| Err(failed_by(&want, panic.as_ref())));
                let _ = sender.send((want, made));
                wake();
            }));
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(async move {
                let made =
                    voxstrata_doc::present::make(&maker, source.as_ref(), &kept, &want).await;
                let _ = sender.send((want, made));
                wake();
            });
        }
    }
}

/// What a panel says of `want` whose making panicked with `panic`.
#[cfg(not(target_arch = "wasm32"))]
fn failed_by(want: &MeshWant, panic: &(dyn std::any::Any + Send)) -> String {
    let why = panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "an unknown fault".to_owned());
    let what = match want {
        MeshWant::Geometry(_) => "the cut",
        MeshWant::Values { .. } | MeshWant::OnGeometry { .. } => "the values",
        MeshWant::Iso { .. } => "the iso-surface",
        MeshWant::PressureLines { .. } => "the pressure lines",
        MeshWant::Arrows { .. } => "the flow arrows",
        MeshWant::FlowLines { .. } => "the flow lines",
    };
    format!("Studio could not make {what}: {why}.")
}

#[cfg(not(target_arch = "wasm32"))]
mod pool {
    //! A few threads running the jobs given them, the oldest first, until the pool is dropped.

    use std::collections::VecDeque;
    use std::sync::{Arc, Condvar, Mutex};

    type Task = Box<dyn FnOnce() + Send>;

    #[derive(Default)]
    struct Queue {
        tasks: VecDeque<Task>,
        closed: bool,
    }

    /// The threads and their queue.
    pub struct Pool {
        queue: Arc<(Mutex<Queue>, Condvar)>,
    }

    impl Pool {
        /// A pool of `threads` threads.
        pub fn new(threads: usize) -> Pool {
            let queue: Arc<(Mutex<Queue>, Condvar)> = Arc::default();
            for i in 0..threads.max(1) {
                let queue = queue.clone();
                std::thread::Builder::new()
                    .name(format!("mesh-{i}"))
                    .spawn(move || {
                        loop {
                            let task = {
                                let (lock, ready) = &*queue;
                                let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
                                loop {
                                    if let Some(task) = q.tasks.pop_front() {
                                        break task;
                                    }
                                    if q.closed {
                                        return;
                                    }
                                    q = ready.wait(q).unwrap_or_else(|e| e.into_inner());
                                }
                            };
                            task();
                        }
                    })
                    .expect("a thread for the mesh");
            }
            Pool { queue }
        }

        /// Run `task` on a thread of the pool when one is free.
        pub fn run(&self, task: Task) {
            let (lock, ready) = &*self.queue;
            lock.lock()
                .unwrap_or_else(|e| e.into_inner())
                .tasks
                .push_back(task);
            ready.notify_one();
        }
    }

    impl Drop for Pool {
        fn drop(&mut self) {
            let (lock, ready) = &*self.queue;
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            q.closed = true;
            q.tasks.clear();
            ready.notify_all();
        }
    }
}

/// Show the mesh of `dataset` (none: a voxel store) on `stage` through `presenter`: its values
/// cached on the host as far as the budgets of `gpu` allow, the stage ready to draw surfaces,
/// and the jobs making its pieces (waking the window by `wake`).
pub fn show(
    dataset: &Dataset,
    gpu: &Gpu,
    stage: &mut Stage,
    presenter: &mut Presenter,
    wake: Wake,
) -> Option<MeshJobs> {
    let mesh = dataset.mesh()?;
    if let Some(store) = &dataset.mesh_store {
        let budgets = voxstrata_render::Budgets::for_caps(&gpu.caps, cfg!(target_arch = "wasm32"));
        store.set_value_cache(usize::try_from(budgets.host_cache_bytes).unwrap_or(usize::MAX));
    }
    stage.prepare_fems();
    presenter.set_mesh(Some(mesh.clone()));
    Some(MeshJobs::new(mesh, dataset.remote_mesh.clone(), gpu, wake))
}

/// Where the bricks of the volumes of the mesh of `dataset` are made: by its mesh worker, else
/// natively here (by `jobs`); none in a page whose mesh worker did not start (its panels say so,
/// [`voxstrata_doc::present::NO_MESH_VOLUMES`]).
pub fn resampler(dataset: &Dataset, jobs: Option<&MeshJobs>) -> Option<Resampler> {
    if let Some(remote) = &dataset.remote_mesh {
        return Some(Resampler::Worker(remote.clone()));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        jobs.and_then(MeshJobs::volume).map(Resampler::Here)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = jobs;
        None
    }
}

/// Whether the volumes of the mesh of `dataset` are made at all: by its mesh worker, or
/// natively here.
pub fn volumes_made(dataset: &Dataset) -> bool {
    dataset.remote_mesh.is_some() || cfg!(not(target_arch = "wasm32"))
}

/// The volume of the variable `name` of the mesh of `dataset` as a source, its bricks made by
/// `resampler`, and where a render worker asks for them (the mesh worker); none for a mesh of
/// triangles, or a variable the presenter does not know.
pub fn volume_source(
    dataset: &Dataset,
    presenter: &Presenter,
    name: &str,
    resampler: Resampler,
) -> Option<(
    Arc<dyn voxstrata_data::volume::BrickSource>,
    Option<SourceSpec>,
)> {
    let source = dataset.mesh()?;
    let var = presenter.mesh_var(name)?;
    let spec = dataset
        .remote_mesh
        .as_ref()
        .map(|_| SourceSpec::Mesh { var: var.key() });
    let bricks = MeshBricks::new(source, var, resampler)?;
    Some((Arc::new(bricks), spec))
}

/// Put on `stage` what the presenter's mesh panels drew since the last call, and tell it the
/// surfaces the stage refused.
pub fn apply(presenter: &mut Presenter, stage: &mut Stage) {
    for update in presenter.take_mesh_updates() {
        match update {
            MeshUpdate::AddFem { id, shape } => stage.add_fem(id, &shape.geometry),
            MeshUpdate::FemValues {
                id,
                values,
                per_cell,
            } => {
                let values = if per_cell {
                    FemData::PerCell(values)
                } else {
                    FemData::Nodal(values)
                };
                stage.set_fem_values(id, values);
            }
            MeshUpdate::RemoveFem(id) => stage.remove_fem(id),
            MeshUpdate::AddMesh { id, mesh } => stage.add_mesh(id, &mesh),
            MeshUpdate::RemoveMesh(id) => stage.remove_mesh(id),
        }
    }
    for (id, why) in stage.take_fem_refusals() {
        presenter.fem_refused(id, why);
    }
}

/// The grid the window keeps of `dataset`: its field's (with the values' scale on the GPU), or
/// a mesh's volume's ([`voxstrata_doc::present::mesh_grid`]; a mesh of triangles over its box
/// in voxels of about its cells' size, one voxel thick).
pub fn grid_of(dataset: &Dataset) -> VolumeGrid {
    match &dataset.source {
        Shown::Bricks(source) => source.grid().with_values(source.value_range()),
        // the box of the geometry in a voxel (until a raster shows)
        Shown::Geometry => {
            let Some(g) = &dataset.geometry else {
                return VolumeGrid::new([1, 1, 1], 1, 1.0, Vec3::ZERO);
            };
            let (lo, hi) = g.shown.bounds;
            let extent = hi - lo;
            let voxel = extent.max_element().max(1.0);
            let dims = [0, 1, 2].map(|a| {
                if a == 2 && !g.shown.three_d {
                    1
                } else {
                    (extent[a] / voxel).ceil().max(1.0) as u32
                }
            });
            VolumeGrid::new(dims, 1, voxel, lo)
        }
        Shown::Mesh(source) => {
            let mesh = source.summary();
            if let Some(grid) = voxstrata_doc::present::mesh_grid(&mesh) {
                return grid;
            }
            let [lo, hi] = mesh.bounds;
            let extent = [0, 1, 2].map(|a| (hi[a] - lo[a]).max(0.0));
            let cells = mesh.cells.max(1) as f64;
            let voxel = if mesh.dim == 3 {
                (extent.iter().product::<f64>() / cells).cbrt()
            } else {
                (extent[0] * extent[1] / cells).sqrt()
            };
            let voxel = if voxel.is_finite() && voxel > 0.0 {
                voxel
            } else {
                1.0
            };
            let dims = [0, 1, 2].map(|a| {
                if a == 2 && mesh.dim == 2 {
                    1
                } else {
                    (extent[a] / voxel).ceil().max(1.0) as u32
                }
            });
            let origin = Vec3::from(lo.map(|x| x as f32));
            VolumeGrid::new(dims, 1, voxel as f32, origin)
        }
    }
}

/// What the status bar says the device holds of `dataset`: a mesh's surfaces (their bytes) and
/// the bricks of its volume where it holds any, a volume's bricks.
pub fn held(stage: &Stage, dataset: &Dataset) -> String {
    if dataset.mesh().is_some() {
        let surfaces = format!("surfaces {}", crate::about::format_bytes(stage.fem_bytes()));
        match stage.atlas_used() {
            0 => surfaces,
            used => format!(
                "{surfaces} \u{00b7} atlas {used} / {} bricks",
                stage.atlas_slots()
            ),
        }
    } else {
        format!(
            "atlas {} / {} bricks",
            stage.atlas_used(),
            stage.atlas_slots()
        )
    }
}

/// What the status bar says while `jobs` make pieces of the mesh; none while they do not.
pub fn making(jobs: &MeshJobs) -> Option<String> {
    match jobs.in_flight() {
        0 => None,
        1 => Some("making 1 piece".to_owned()),
        n => Some(format!("making {n} pieces")),
    }
}

/// Show or hide (`visible`) the layers of `scene` of the store's data, as the Volume (Mesh)
/// switch does: a volume's, or everything of a `mesh` (its surfaces, the outlines of its tags
/// and its iso-surfaces), not the lines and arrows of its perfusion.
pub fn show_data(scene: &mut voxstrata_render::RenderScene, mesh: bool, visible: bool) {
    use voxstrata_render::LayerKind;
    for layer in &mut scene.layers {
        // the perfusion's lines are drawn over the data, not of it
        let of_the_data = match layer.kind {
            // the geometry over the data is shown on its own
            _ if voxstrata_doc::present::is_geometry_layer(layer.id) => false,
            LayerKind::Volume(_) | LayerKind::Cutaway(_) => true,
            LayerKind::Lines(_) if voxstrata_doc::present::is_flow_layer(layer.id) => false,
            LayerKind::Fem(_) | LayerKind::Lines(_) | LayerKind::Mesh(_) => mesh,
            _ => false,
        };
        if of_the_data {
            layer.visible = visible;
        }
    }
}

/// What the status bar says of a mesh: its vertices and cells.
pub fn describe(mesh: &MeshSummary) -> String {
    let cells = if mesh.dim == 3 {
        "tetrahedra"
    } else {
        "triangles"
    };
    format!("{} vertices \u{00b7} {} {cells}", mesh.vertices, mesh.cells)
}

/// The tags' colours on the views of `theme` (voxstrata-ui's tokens), linear RGBA as the
/// presenter takes them.
pub fn tag_colours(theme: &voxstrata_ui::Theme) -> [[f32; 4]; TAG_COLOURS] {
    theme.tag_colours().map(|c| egui::Rgba::from(c).to_array())
}
