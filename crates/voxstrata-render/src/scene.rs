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

impl Colormap {
    /// Every colour map.
    pub const ALL: [Colormap; 3] = [Colormap::Viridis, Colormap::Magma, Colormap::Grey];

    /// The colour at `t` (0..1) as sRGB in 0..1: viridis and magma from Matt Zucker's polynomial
    /// fits of the matplotlib maps.
    // the coefficients are the published fits, digit for digit
    #[allow(clippy::excessive_precision)]
    pub fn sample(self, t: f32) -> [f32; 3] {
        const VIRIDIS: [[f32; 3]; 7] = [
            [0.277_727_33, 0.005_407_344_5, 0.334_099_8],
            [0.105_093_04, 1.404_613_5, 1.384_590_2],
            [-0.330_861_83, 0.214_847_56, 0.095_095_16],
            [-4.634_230_6, -5.799_101, -19.332_441],
            [6.228_27, 14.179_933, 56.690_553],
            [4.776_385, -13.745_146, -65.353_035],
            [-5.435_456, 4.645_852_6, 26.312_435],
        ];
        const MAGMA: [[f32; 3]; 7] = [
            [-0.002_136_485, -0.000_749_655, -0.005_386_128],
            [0.251_660_54, 0.677_523_2, 2.494_026_6],
            [8.353_717, -3.577_719_4, 0.314_467_9],
            [-27.668_733, 14.264_731, -13.649_213],
            [52.176_14, -27.943_606, 12.944_169],
            [-50.768_524, 29.046_583, 4.234_153],
            [18.655_705, -11.489_774, -5.601_961_5],
        ];
        let t = t.clamp(0.0, 1.0);
        let poly = |c: &[[f32; 3]; 7]| {
            [0, 1, 2].map(|k| {
                c.iter()
                    .rev()
                    .fold(0.0, |acc, row| acc * t + row[k])
                    .clamp(0.0, 1.0)
            })
        };
        match self {
            Colormap::Viridis => poly(&VIRIDIS),
            Colormap::Magma => poly(&MAGMA),
            Colormap::Grey => [t; 3],
        }
    }

    /// The name shown to users.
    pub fn label(self) -> &'static str {
        match self {
            Colormap::Viridis => "viridis",
            Colormap::Magma => "magma",
            Colormap::Grey => "grey",
        }
    }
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
    /// How samples along a ray combine.
    pub mode: VolumeMode,
    /// The distance between samples in voxels of the level sampled (0.5 is fine, 1 is fast).
    pub step: f32,
}

/// How the samples along a ray combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VolumeMode {
    /// Front-to-back compositing through the transfer function.
    #[default]
    Composite,
    /// The largest value along the ray (maximum intensity projection).
    Mip,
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
