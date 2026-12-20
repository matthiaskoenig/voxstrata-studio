//! A GPU renderer for large scientific data over wgpu: volumes, meshes, lines, slides and images
//! in one frame, interactive and headless.
//!
//! The renderer knows no UI toolkit, no file format and no voxstrata type. A host builds a
//! [`RenderScene`] (a plain value) and asks the [`Renderer`] for a view's image: the renderer
//! draws it into a texture it owns, which the host shows (egui registers it as a native texture
//! on the same device, so nothing is copied) or reads back ([`Renderer::capture`]).

mod budgets;
mod camera;
mod colormap_tables;
mod context;
mod cutaway;
mod fem;
mod glyphs;
mod mesh;
mod pick;
mod renderer;
mod scene;
mod slice;
mod tubes;
pub mod volume;

pub use budgets::Budgets;
pub use camera::{Camera, Projection};
pub use context::{AdapterClass, Caps, Gpu, GpuError};
pub use fem::FemError;
pub use pick::{Hit, PickFuture};
pub use renderer::{COLOR_FORMAT, DISPLAY_FORMAT, RenderedView, Renderer};
pub use scene::{
    Arrow, Axis, BoxLayer, Clip, Colormap, CutawayLayer, EDGE_MIN_PX, EdgeStyle, FEM_TAGS,
    FemGeometry, FemId, FemLayer, FemValues, GlyphLayer, Layer, LayerId, LayerKind, LineColour,
    LinesLayer, MAX_TREES, MeshId, MeshLayer, Plane, RenderScene, Scale, Segment, Side, SliceLayer,
    TriMesh, Tube, TubeColour, TubeStyle, TubesId, TubesLayer, View, ViewId, VolumeId, VolumeLayer,
    VolumeMode,
};
pub use slice::plane_bricks;
