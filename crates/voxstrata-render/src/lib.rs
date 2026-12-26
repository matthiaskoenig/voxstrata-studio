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
mod points;
mod renderer;
mod scene;
mod slice;
pub mod slide;
mod tubes;
pub mod volume;
#[cfg(feature = "serde")]
mod whole;

pub use budgets::Budgets;
pub use camera::{Camera, Projection};
pub use context::{AdapterClass, Caps, Gpu, GpuError, GpuErrorHook, set_gpu_error_hook};
pub use fem::{FemError, FemLayout};
pub use pick::{Hit, PickFuture};
pub use points::{MAX_LABELS, PointCloud, PointsDrawn};
pub use renderer::{COLOR_FORMAT, DISPLAY_FORMAT, RenderedView, Renderer};
pub use scene::{
    Arrow, Axis, BoxFill, BoxLayer, CATEGORIES, CATEGORY_COLOURS, Clip, Colormap, CutawayLayer,
    EDGE_MIN_PX, EdgeStyle, FEM_TAGS, FemGeometry, FemId, FemLayer, FemValues, GlyphLayer, Layer,
    LayerId, LayerKind, LineColour, LinesLayer, MAX_TREES, MeshId, MeshLayer, Plane, Point,
    PointColour, PointsId, PointsLayer, RenderScene, Scale, Segment, Side, SliceLayer, SlideLayer,
    TriMesh, Tube, TubeColour, TubeStyle, TubesId, TubesLayer, View, ViewId, VolumeId, VolumeLayer,
    VolumeMode,
};
pub use slice::plane_bricks;
pub use slide::{Rgba8Tile, SlideId, SlideLevel, SlidePyramid, TileKey};
pub use tubes::TubesDrawn;

/// The WGSL of the renderer's shaders by name, as its pipelines are made of them (for the
/// tests of the shaders: Chrome's WebGPU refuses some which naga takes).
pub fn shader_sources() -> Vec<(&'static str, String)> {
    [
        ("blit", include_str!("shaders/blit.wgsl")),
        ("cutaway", include_str!("shaders/cutaway.wgsl")),
        ("depth_probe", include_str!("shaders/depth_probe.wgsl")),
        ("fem", include_str!("shaders/fem.wgsl")),
        ("glyphs", include_str!("shaders/glyphs.wgsl")),
        ("lines", include_str!("shaders/lines.wgsl")),
        ("mesh", include_str!("shaders/mesh.wgsl")),
        ("points", include_str!("shaders/points.wgsl")),
        ("slice", include_str!("shaders/slice.wgsl")),
        ("slide", include_str!("shaders/slide.wgsl")),
        ("tubes", include_str!("shaders/tubes.wgsl")),
        ("volume", include_str!("shaders/volume.wgsl")),
    ]
    .into_iter()
    .map(|(name, source)| (name, source.to_owned()))
    .collect()
}
