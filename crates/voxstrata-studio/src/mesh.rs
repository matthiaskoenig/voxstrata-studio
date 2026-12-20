//! The mesh store shown: what its panels want made (its surface, cuts, values and
//! iso-surfaces), made off the frame, and what the presenter draws put on the stage.
//!
//! Natively each piece is made on a thread of its own by the kernels' CPU paths; in the browser
//! as a task of its event loop by their GPU paths where the device holds the mesh. The mesh's
//! own copy for the kernels is made off the frame too: a large store opens without holding one.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use glam::Vec3;
use voxstrata_data::mesh::{FemMesh, MeshSource};
use voxstrata_doc::present::{MeshMade, MeshUpdate, MeshWant, Presenter, TAG_COLOURS};
use voxstrata_pipeline::mesh::{MeshInput, MeshMaker};
use voxstrata_render::Gpu;
use voxstrata_render::volume::VolumeGrid;

use crate::bridge::FemData;
use crate::dataset::{Dataset, Shown};
use crate::stage::Stage;

/// A piece made, or why it could not be.
type Made = (MeshWant, Result<MeshMade, String>);

/// The makers of the pieces of the mesh shown and the pieces asked for and not yet back.
pub struct MeshJobs {
    source: Arc<dyn MeshSource>,
    /// The maker, once the mesh's copy for the kernels is made.
    maker: Option<Arc<MeshMaker>>,
    makers: Receiver<Arc<MeshMaker>>,
    /// The wants taken before the maker was there.
    waiting: Vec<MeshWant>,
    sender: Sender<Made>,
    results: Receiver<Made>,
    in_flight: usize,
    /// Whether pieces arrived at the last update (the next frame draws them).
    arrived: bool,
}

impl MeshJobs {
    /// Jobs for the mesh of `source`; its copy for the kernels is made at once, off the frame.
    /// In the browser the kernels run on `gpu` where it holds the mesh.
    pub fn new(source: Arc<dyn MeshSource>, gpu: &Gpu) -> MeshJobs {
        let (made_maker, makers) = channel();
        let mesh = source.mesh();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = gpu;
            std::thread::Builder::new()
                .name("mesh".into())
                .spawn(move || {
                    let maker = MeshMaker::new(Arc::new(MeshInput::new(&mesh)));
                    let _ = made_maker.send(Arc::new(maker));
                })
                .expect("a thread for the mesh");
        }
        #[cfg(target_arch = "wasm32")]
        {
            let gpu = gpu.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let kernels = Arc::new(voxstrata_kernels::Kernels::new(&gpu));
                let input = Arc::new(MeshInput::new(&mesh));
                let _ = made_maker.send(Arc::new(MeshMaker::with_gpu(input, gpu, kernels)));
            });
        }
        let (sender, results) = channel();
        MeshJobs {
            source,
            maker: None,
            makers,
            waiting: Vec::new(),
            sender,
            results,
            in_flight: 0,
            arrived: false,
        }
    }

    /// Whether a piece (or the mesh's copy) is being made, or arrived and is not drawn yet.
    pub fn busy(&self) -> bool {
        self.maker.is_none() || self.in_flight > 0 || !self.waiting.is_empty() || self.arrived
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
        let Some(maker) = &self.maker else {
            return;
        };
        for want in std::mem::take(&mut self.waiting) {
            self.in_flight += 1;
            let (maker, source, sender) = (maker.clone(), self.source.clone(), self.sender.clone());
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::spawn(move || {
                let made = pollster::block_on(voxstrata_doc::present::make(
                    &maker,
                    source.as_ref(),
                    &want,
                ));
                let _ = sender.send((want, made));
            });
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(async move {
                let made = voxstrata_doc::present::make(&maker, source.as_ref(), &want).await;
                let _ = sender.send((want, made));
            });
        }
    }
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
                    FemData::PerCell(values.to_vec())
                } else {
                    FemData::Nodal(values.to_vec())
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
/// over a mesh's box in voxels of about its cells' size (a mesh of triangles one voxel thick).
pub fn grid_of(dataset: &Dataset) -> VolumeGrid {
    match &dataset.source {
        Shown::Bricks(source) => source.grid().with_values(source.value_range()),
        Shown::Mesh(source) => {
            let mesh = source.mesh();
            let [lo, hi] = mesh.bounds();
            let extent = [0, 1, 2].map(|a| (hi[a] - lo[a]).max(0.0));
            let cells = mesh.cells.len().max(1) as f64;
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

/// What the status bar says of a mesh: its vertices and cells.
pub fn describe(mesh: &FemMesh) -> String {
    let cells = if mesh.dim == 3 {
        "tetrahedra"
    } else {
        "triangles"
    };
    format!(
        "{} vertices \u{00b7} {} {cells}",
        mesh.vertices.len(),
        mesh.cells.len()
    )
}

/// Whether `background` is dark (the tags' colours on it are the bright ones).
pub fn is_dark(background: egui::Color32) -> bool {
    let [r, g, b, _] = egui::Rgba::from(background).to_array();
    0.2126 * r + 0.7152 * g + 0.0722 * b < 0.18
}

/// The tags' colours on a light or a `dark` background, linear RGBA as the presenter takes
/// them.
pub fn tag_colours(dark: bool) -> [[f32; 4]; TAG_COLOURS] {
    std::array::from_fn(|i| {
        let (light, on_dark) = voxstrata_ui::tokens::TAG_COLOURS[i];
        let c = if dark { on_dark } else { light };
        egui::Rgba::from(c).to_array()
    })
}
