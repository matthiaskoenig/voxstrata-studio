//! The scene a host hands the renderer each frame: a plain value.

use glam::Vec3;

use crate::Camera;

/// The id of a view, chosen by the host.
pub type ViewId = u64;
/// The id of a layer, chosen by the host.
pub type LayerId = u64;

/// Everything the renderer draws: views and the layers they show.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RenderScene {
    /// The views.
    pub views: Vec<View>,
    /// The layers, shared by the views that list them.
    pub layers: Vec<Layer>,
}

/// One view: a camera, a background and the layers it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// Its id.
    pub id: ViewId,
    /// Its camera.
    pub camera: Camera,
    /// The background (linear RGBA).
    pub background: [f32; 4],
    /// The layers it shows, in order.
    pub layers: Vec<LayerId>,
    /// The resolution volumes are ray marched at, relative to the view (1 full, 0.5 half per
    /// axis): the host lowers it while the camera moves and restores it when it rests.
    pub volume_scale: f32,
}

/// One layer of the scene.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// Its id.
    pub id: LayerId,
    /// Whether it is drawn.
    pub visible: bool,
    /// What it is.
    pub kind: LayerKind,
}

/// The kinds of layers.
#[derive(Debug, Clone, PartialEq)]
pub enum LayerKind {
    /// The outline of an axis-aligned box (bounds, hull).
    Box(BoxLayer),
    /// A volume ray marched from its bricks.
    Volume(VolumeLayer),
}

/// The id of a volume registered with [`crate::Renderer::add_volume`].
pub type VolumeId = u64;

/// The colour maps of the renderer (perceptually uniform, sRGB).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colormap {
    /// viridis
    Viridis,
    /// magma
    Magma,
    /// grey, black to white
    Grey,
}

/// A volume drawn by ray marching.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VolumeLayer {
    /// The volume.
    pub volume: VolumeId,
    /// The output time shown (index).
    pub time: u32,
    /// The values mapped to the ends of the colour map.
    pub range: [f32; 2],
    /// The colour map.
    pub colormap: Colormap,
    /// Opacity per level-0 voxel at full transfer-function opacity.
    pub density: f32,
    /// The opacity ramp over the normalized value: transparent below `opacity[0]`, opaque from
    /// `opacity[1]`.
    pub opacity: [f32; 2],
}

/// The outline of an axis-aligned box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxLayer {
    /// The lower corner.
    pub min: Vec3,
    /// The upper corner.
    pub max: Vec3,
    /// The line colour (linear RGBA).
    pub color: [f32; 4],
}
