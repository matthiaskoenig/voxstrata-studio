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
    /// A plane across a volume, its voxels drawn from the bricks.
    Slice(SliceLayer),
}

/// An axis of the grid: a slice's normal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Axis {
    /// The first axis.
    X,
    /// The second axis.
    Y,
    /// The third axis (up in the 3D view).
    #[default]
    Z,
}

impl Axis {
    /// The axes in order.
    pub const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    /// 0, 1 or 2.
    pub fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }

    /// The two others in increasing order: the picture's axes on a slice across this one.
    pub fn in_plane(self) -> [usize; 2] {
        match self {
            Axis::X => [1, 2],
            Axis::Y => [0, 2],
            Axis::Z => [0, 1],
        }
    }

    /// "x", "y" or "z".
    pub fn label(self) -> &'static str {
        ["x", "y", "z"][self.index()]
    }
}

/// A plane across a volume at `position` along `axis` (world units), its voxels drawn flat in
/// their colours: from the bricks of `level` (about one voxel a pixel, or coarser where the
/// budget holds no finer), from coarser ones where those are missing; no value (NaN) and the
/// outside of the grid draw nothing. A plane at the grid's upper bound shows its last layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceLayer {
    /// The volume cut.
    pub volume: VolumeId,
    /// The output time shown.
    pub time: u32,
    /// The plane's normal.
    pub axis: Axis,
    /// The plane's place along `axis`, world units (clamped to the grid's bounds).
    pub position: f32,
    /// The finest level drawn.
    pub level: u8,
    /// How values map onto the colour map.
    pub scale: Scale,
    /// The colour map.
    pub colormap: Colormap,
    /// The voxels' edges at the level drawn, where its voxels are [`EDGE_MIN_PX`] px or more.
    pub edges: bool,
    /// The opacity of the slice's colours (the tissue's opacity).
    pub opacity: f32,
}

/// The least width of a voxel on the screen, px, whose edges a slice draws (voxstrata-viewer's
/// `EDGE_MIN_PX`): a grid finer than that would hide the values under it.
pub const EDGE_MIN_PX: f32 = 4.0;

/// The id of a volume registered with [`crate::Renderer::add_volume`].
pub type VolumeId = u64;

/// The colour maps of the renderer: 256-entry sRGB tables (those of voxstrata-viewer), sampled
/// linearly between their entries by every pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Colormap {
    /// viridis (matplotlib)
    #[default]
    Viridis,
    /// cividis (matplotlib)
    Cividis,
    /// magma (matplotlib)
    Magma,
    /// Moreland's cool to warm (matplotlib `coolwarm`, ParaView's default), about the middle
    Diverging,
    /// grey, black to white
    Grey,
}

/// A colour table: 256 sRGB entries.
type Table = [[u8; 3]; 256];

/// The table of 256 colours of `hex` (`rrggbb` each).
fn decode(hex: &str) -> Table {
    let bytes = hex.as_bytes();
    assert_eq!(bytes.len(), 256 * 6, "a colour table has 256 colours");
    let digit = |b: u8| (b as char).to_digit(16).expect("a hex digit") as u8;
    std::array::from_fn(|k| {
        std::array::from_fn(|c| 16 * digit(bytes[6 * k + 2 * c]) + digit(bytes[6 * k + 2 * c + 1]))
    })
}

/// The tables of the maps, in the order of [`Colormap::ALL`].
fn tables() -> &'static [Table; 5] {
    static TABLES: std::sync::OnceLock<[Table; 5]> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        use crate::colormap_tables::{CIVIDIS, DIVERGING, MAGMA, VIRIDIS};
        [
            decode(VIRIDIS),
            decode(CIVIDIS),
            decode(MAGMA),
            decode(DIVERGING),
            std::array::from_fn(|k| [k as u8; 3]),
        ]
    })
}

impl Colormap {
    /// Every colour map, in the order of their rows in the colour texture.
    pub const ALL: [Colormap; 5] = [
        Colormap::Viridis,
        Colormap::Cividis,
        Colormap::Magma,
        Colormap::Diverging,
        Colormap::Grey,
    ];

    /// The row of the map in the colour texture.
    pub fn row(self) -> usize {
        Colormap::ALL
            .iter()
            .position(|m| *m == self)
            .expect("every map is in ALL")
    }

    /// The map's 256 sRGB entries: entry k is the colour at k / 255.
    pub fn table(self) -> &'static [[u8; 3]; 256] {
        &tables()[self.row()]
    }

    /// The colour at `t` (clamped to 0..1) as sRGB in 0..1: entry k at k / 255, linear between
    /// the entries (as the texture's linear filter between texel centres).
    pub fn sample(self, t: f32) -> [f32; 3] {
        let x = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) } * 255.0;
        let k = (x.floor() as usize).min(254);
        let f = x - k as f32;
        let table = self.table();
        std::array::from_fn(|c| {
            let (a, b) = (f32::from(table[k][c]), f32::from(table[k + 1][c]));
            (a + (b - a) * f) / 255.0
        })
    }

    /// The name shown to users.
    pub fn label(self) -> &'static str {
        match self {
            Colormap::Viridis => "viridis",
            Colormap::Cividis => "cividis",
            Colormap::Magma => "magma",
            Colormap::Diverging => "diverging",
            Colormap::Grey => "grey",
        }
    }
}

/// How values map to the colour map: the place of a value, 0 at the low end and 1 at the high
/// end, clamped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scale {
    /// `(v - lo) / (hi - lo)`; a range of no width puts its value in the middle.
    Linear {
        /// The value of the first colour.
        lo: f32,
        /// The value of the last colour.
        hi: f32,
    },
    /// `ln(v / lo) / ln(hi / lo)`: decades evenly; a value at or below `lo` (or at or below 0)
    /// takes the first colour. `lo` is above 0 and below `hi`.
    Log {
        /// The value of the first colour (above 0).
        lo: f32,
        /// The value of the last colour.
        hi: f32,
    },
}

impl Default for Scale {
    fn default() -> Scale {
        Scale::Linear { lo: 0.0, hi: 1.0 }
    }
}

impl Scale {
    /// The values of the first and the last colour.
    pub fn ends(self) -> [f32; 2] {
        match self {
            Scale::Linear { lo, hi } | Scale::Log { lo, hi } => [lo, hi],
        }
    }

    /// Whether the scale is log.
    pub fn is_log(self) -> bool {
        matches!(self, Scale::Log { .. })
    }

    /// The place of `v` in the colour map, 0 to 1; none for NaN (no value).
    pub fn map(self, v: f32) -> Option<f32> {
        if v.is_nan() {
            return None;
        }
        let t = match self {
            Scale::Linear { lo, hi } => {
                let width = hi - lo;
                if width == 0.0 {
                    if v > lo {
                        1.0
                    } else if v < lo {
                        0.0
                    } else {
                        0.5
                    }
                } else {
                    (v - lo) / width
                }
            }
            Scale::Log { lo, hi } => {
                if v <= lo {
                    0.0
                } else {
                    ((f64::from(v) / f64::from(lo)).ln() / (f64::from(hi) / f64::from(lo)).ln())
                        as f32
                }
            }
        };
        Some(t.clamp(0.0, 1.0))
    }
}

/// A volume drawn by ray marching.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VolumeLayer {
    /// The volume.
    pub volume: VolumeId,
    /// The output time shown (index).
    pub time: u32,
    /// How values map to the colour map.
    pub scale: Scale,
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
