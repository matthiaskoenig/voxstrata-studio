//! The messages between the window and the render worker of the web build, as bytes
//! (postcard over `postMessage`).
//!
//! The window keeps the document, the interface and the presenter; it sends the worker what to
//! draw: the volumes (and where their bricks are read), the meshes and tubes, and each frame the
//! scenes of the panels with the bricks they wish for. The worker owns the device, the renderer
//! and the brick loader (its reads go to the decode workers); it draws each panel into the
//! panel's canvas on its own frame clock, and sends back what the window shows about it: which
//! bricks the atlas holds, what failed, whether it rests, the picks, its frame times.

use std::sync::Arc;
use voxstrata_data::Credential;

use serde::{Deserialize, Serialize};
/// Why a read failed, as it crosses between the page's workers (encoded as their messages are).
pub use voxstrata_data::DataError;
use voxstrata_render::volume::{BrickGuide, BrickKey, VolumeGrid, VolumeRefused};
use voxstrata_render::{
    FemGeometry, FemId, FemValues, Hit, LayerId, MeshId, Point, PointsId, RenderScene, SlideId,
    SlidePyramid, TileKey, TriMesh, Tube, ViewId, VolumeId,
};

/// Where a slide's tiles are read, so that another wasm instance (a decode worker, the render
/// worker) opens the same slide.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SlideSpec {
    /// The slide store's address (a URL; natively also a directory).
    pub url: String,
    /// The token of its server, where one was given for it.
    pub token: Option<Credential>,
}

/// Why the device which draws does not show a slide the window opened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlideRefusal {
    /// Where it draws, the slide could not be opened (or nothing says where it is): why.
    Unopened(String),
    /// Its tiles of `tile` pixels (`[rows, cols]`) do not fit the textures of the GPU, of at
    /// most `most` pixels a side.
    TooLarge {
        /// The tile's pixels, `[rows, cols]`.
        tile: [u32; 2],
        /// The most pixels a side of a tile the GPU takes.
        most: u32,
    },
}

/// Where the bricks of a source come from, so that another wasm instance (a decode worker)
/// opens the same source.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SourceSpec {
    /// The analytic field ([`voxstrata_data::volume::Synthetic`]).
    Synthetic {
        /// Voxels per axis.
        edge: u32,
        /// Levels.
        levels: u32,
        /// Output times.
        times: u32,
    },
    /// A field of a result store over HTTP.
    Store {
        /// The store's address.
        url: String,
        /// The token of its server, where one was given for it.
        token: Option<Credential>,
        /// The field.
        field: String,
    },
    /// A raster of a geometry store over HTTP.
    Raster {
        /// The store's address.
        url: String,
        /// The token of its server, where one was given for it.
        token: Option<Credential>,
        /// The raster's id.
        raster: String,
    },
    /// The volume of a variable of the mesh the page's mesh worker holds
    /// ([`crate::mesh_bricks`]): its bricks are made there.
    Mesh {
        /// The variable's key.
        var: String,
    },
    /// A field of the voxel store of the page's run, which the page holds in its memory as
    /// the run writes it ([`crate::live_voxels`]): its bricks are read by the mesh worker,
    /// which asks the page for its keys.
    Live {
        /// The page's run.
        run: u32,
        /// The field.
        field: String,
    },
}

impl SourceSpec {
    /// Whether a decode worker reads its bricks (a mesh's are made by the mesh worker, a
    /// run's in the page read by it).
    pub fn decoded(&self) -> bool {
        !matches!(self, SourceSpec::Mesh { .. } | SourceSpec::Live { .. })
    }
}

/// A source as a reader elsewhere sees it: where it is read and what the loader needs of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceDesc {
    /// Where its bricks are read.
    pub spec: SourceSpec,
    /// Its grid.
    pub grid: VolumeGrid,
    /// Its output times.
    pub times: u32,
    /// The leading times written.
    pub written: u32,
    /// The values it takes.
    pub value_range: [f32; 2],
}

/// A brick a panel wishes for.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wish {
    /// The volume.
    pub volume: VolumeId,
    /// The brick.
    pub key: BrickKey,
    /// None: shown now; else for playback, the times nearer first.
    pub prefetch: Option<u8>,
}

/// A panel's picture of this frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewFrame {
    /// The panel's canvas.
    pub key: u64,
    /// The view of the scene it shows.
    pub view: ViewId,
    /// Its size in device pixels.
    pub size: [u32; 2],
    /// What it shows.
    pub scene: RenderScene,
}

/// What the window draws this frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerFrame {
    /// Counts the frames sent: [`Status::frame`] says which one the worker drew last.
    pub seq: u64,
    /// The panels shown.
    pub views: Vec<ViewFrame>,
    /// The bricks the panels wish for besides those the 3D views' rays ask for themselves.
    pub wishes: Vec<Wish>,
    /// The times written so far, by volume: a later time is not asked for.
    pub written: Vec<(VolumeId, u32)>,
    /// The panels (keys) whose rays ask for their bricks.
    pub three_d: Vec<u64>,
}

/// The values of a FEM surface at one time, as the bridge carries them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FemData {
    /// One per position of the surface's geometry.
    Nodal(Arc<[f32]>),
    /// One per cell of the mesh.
    PerCell(Arc<[f32]>),
}

impl FemData {
    /// The values as the renderer takes them.
    pub fn as_values(&self) -> FemValues<'_> {
        match self {
            FemData::Nodal(v) => FemValues::Nodal(v),
            FemData::PerCell(v) => FemValues::PerCell(v),
        }
    }
}

/// What a decode worker of the page is asked to read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Asked {
    /// A brick of a source.
    Brick(SourceSpec, BrickKey),
    /// A tile of a slide.
    Tile(SlideSpec, TileKey),
}

/// A message from the window to the render worker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToWorker {
    /// Forget every volume, mesh, FEM surface and tube: another store opens.
    Reset,
    /// A volume of the renderer and where its bricks are read.
    Volume {
        /// Its id.
        id: VolumeId,
        /// Its grid (with the values' scale on the GPU).
        grid: VolumeGrid,
        /// Its source.
        source: SourceDesc,
    },
    /// Read no more bricks of a volume.
    RemoveVolume {
        /// Its id.
        id: VolumeId,
    },
    /// A mesh (an iso-surface), replacing the one of its id.
    Mesh {
        /// Its id.
        id: MeshId,
        /// Its triangles.
        mesh: TriMesh,
    },
    /// Forget a mesh.
    RemoveMesh {
        /// Its id.
        id: MeshId,
    },
    /// A FEM surface (a mesh's surface or a cut of it), replacing the one of its id; a
    /// refusal comes back as [`FromWorker::FemRefused`].
    Fem {
        /// Its id.
        id: FemId,
        /// Its geometry.
        geometry: FemGeometry,
    },
    /// The values of a FEM surface at a time.
    FemValues {
        /// The surface's id.
        id: FemId,
        /// The values.
        values: FemData,
    },
    /// Forget a FEM surface.
    RemoveFem {
        /// Its id.
        id: FemId,
    },
    /// The tubes (vessel pieces) of a volume.
    Tubes {
        /// The volume's id.
        id: VolumeId,
        /// The pieces.
        tubes: Vec<Tube>,
    },
    /// New values of a volume's tubes.
    TubeValues {
        /// The volume's id.
        id: VolumeId,
        /// A value per piece.
        values: Vec<f32>,
    },
    /// Forget a volume's tubes.
    RemoveTubes {
        /// The volume's id.
        id: VolumeId,
    },
    /// A point set (a geometry's terminals), replacing the one of its id.
    Points {
        /// Its id.
        id: PointsId,
        /// The points.
        points: Vec<Point>,
    },
    /// Forget a point set.
    RemovePoints {
        /// Its id.
        id: PointsId,
    },
    /// Drop a volume's bricks of a time (written further since they were read).
    ForgetTime {
        /// The volume's id.
        id: VolumeId,
        /// The time.
        time: u32,
    },
    /// Ask again for the bricks that failed for good.
    RetryFailed,
    /// A slide of the renderer (its pyramid placed in the slide frame) and where its tiles are
    /// read, replacing the one of its id.
    Slide {
        /// Its id.
        id: SlideId,
        /// Which add of the window's it is (a refusal names it).
        generation: u64,
        /// Its levels.
        pyramid: SlidePyramid,
        /// Where its tiles are read.
        spec: SlideSpec,
    },
    /// Forget a slide and its tiles.
    RemoveSlide {
        /// Its id.
        id: SlideId,
    },
    /// Ask again for the slides' tiles that failed for good.
    RetrySlides,
    /// Only these views are open (the panels'): let go of the others' pictures.
    KeepViews {
        /// The views open.
        views: Vec<ViewId>,
    },
    /// Lose the device, as a browser does where a tab is put away or the driver resets (for the
    /// page's tests: the worker comes back on a new one).
    LoseDevice,
    /// Make the atlas of a budget of these bytes (none: the adapter's own), its bricks read
    /// again.
    AtlasBudget {
        /// The budget's bytes.
        bytes: Option<u64>,
    },
    /// What to draw.
    Frame(WorkerFrame),
    /// What is under a pixel of a view.
    Pick {
        /// Answered with this id.
        id: u64,
        /// The view.
        view: ViewId,
        /// The pixel (device pixels from the top left).
        pixel: [u32; 2],
        /// Only these layers (none: all).
        among: Option<Vec<LayerId>>,
    },
}

/// The state of the worker's renderer and loader that the window shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// The last [`WorkerFrame::seq`] drawn.
    pub frame: u64,
    /// Whether every brick wished for arrived and was drawn, and the rays' feedback read.
    pub settled: bool,
    /// The bricks wished for and not arrived.
    pub pending: u32,
    /// The bricks that failed for good, with why.
    pub failed: Vec<(VolumeId, BrickKey, DataError)>,
    /// The bricks in the atlas.
    pub atlas_used: u32,
    /// The bricks the atlas holds.
    pub atlas_slots: u32,
    /// The bytes the FEM surfaces hold on the device (geometry and values).
    pub fem_bytes: u64,
    /// The bricks uploaded since the worker started.
    pub uploads: u64,
    /// How long until a retry or a timeout is due.
    pub next_due_ms: Option<u32>,
    /// The volumes their rays draw from coarser levels than a voxel a pixel, with how many
    /// levels coarser: their share of the atlas holds no more.
    pub coarser: Vec<(VolumeId, u8)>,
    /// Why it does not rest (for diagnostics).
    pub report: String,
    /// The bricks in the atlas by volume, when they changed.
    pub resident: Option<Vec<(VolumeId, Vec<BrickKey>)>>,
    /// The slides' tiles wished for and not arrived.
    pub tiles_pending: u32,
    /// The slides' tiles that failed for good, with why.
    pub tiles_failed: Vec<(SlideId, TileKey, DataError)>,
    /// The slides' tiles on the worker's device.
    pub tiles_resident: u32,
}

/// A frame the worker drew.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameTime {
    /// Its time on the worker's thread.
    pub cpu_ms: f32,
    /// The time since the frame before; none for the first frame after a rest (its time is not a
    /// frame's: no frame of the moving view came before it to time it from).
    pub interval_ms: Option<f32>,
}

/// A message from the render worker to the window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FromWorker {
    /// The worker has its device and draws.
    Ready {
        /// Its adapter, as the status bar names it.
        adapter: String,
        /// The bricks its atlas holds.
        atlas_slots: u32,
    },
    /// The worker cannot draw (no WebGPU in workers): the window draws on its own thread.
    Failed {
        /// Why.
        why: String,
    },
    /// The renderer's and loader's state, when it changed.
    Status(Status),
    /// A pick's answer.
    Picked {
        /// The pick's id.
        id: u64,
        /// What it hit.
        hit: Option<Hit>,
    },
    /// The frames drawn since the last such message.
    Frames(Vec<FrameTime>),
    /// The renderer refused a volume's grid: the panels drawing it say why.
    VolumeRefused {
        /// The volume.
        id: VolumeId,
        /// Why.
        why: VolumeRefused,
    },
    /// The worker does not show a slide: the window lets it go and says why.
    SlideRefused {
        /// The slide.
        id: SlideId,
        /// The add refused ([`ToWorker::Slide`]'s).
        generation: u64,
        /// Why.
        why: SlideRefusal,
    },
    /// The renderer refused a FEM surface or its values.
    FemRefused {
        /// The surface's id.
        id: FemId,
        /// Why, as the panel says it.
        why: String,
    },
}

/// `message` as bytes.
pub fn encode<T: Serialize>(message: &T) -> Vec<u8> {
    postcard::to_allocvec(message).expect("a message of the bridge serializes")
}

/// Bytes that cross as they are, in one piece: a list of them is written one by one.
pub(crate) mod whole {
    use std::fmt;
    use std::sync::Arc;

    use serde::de::{Error, Visitor};
    use serde::{Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(bytes: &Arc<[u8]>, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_bytes(bytes)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Arc<[u8]>, D::Error> {
        struct Whole;
        impl Visitor<'_> for Whole {
            type Value = Arc<[u8]>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("bytes")
            }
            fn visit_bytes<E: Error>(self, bytes: &[u8]) -> Result<Arc<[u8]>, E> {
                Ok(bytes.into())
            }
        }
        from.deserialize_bytes(Whole)
    }
}

/// The message in `bytes`.
pub fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, String> {
    postcard::from_bytes(bytes).map_err(|e| format!("a message of the bridge: {e}"))
}

/// How a decode worker says a brick's guide beside its texels: its words (transferred as they
/// are), or the tag of a guide without words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideSaid<'a> {
    /// A guide without words: [`GUIDE_FULL`] or [`GUIDE_EMPTY`].
    Tag(&'static str),
    /// The guide's words.
    Words(&'a [u32]),
}

/// The tag of [`BrickGuide::Full`] beside a brick's texels.
pub const GUIDE_FULL: &str = "full";

/// The tag of [`BrickGuide::Empty`] beside a brick's texels.
pub const GUIDE_EMPTY: &str = "empty";

/// How `guide` is said beside its brick's texels ([`guide_heard`] reads it back).
pub fn guide_said(guide: &BrickGuide) -> GuideSaid<'_> {
    match guide {
        BrickGuide::Full => GuideSaid::Tag(GUIDE_FULL),
        BrickGuide::Empty => GuideSaid::Tag(GUIDE_EMPTY),
        BrickGuide::Words(words) => GuideSaid::Words(words),
    }
}

/// The guide said beside a brick's texels ([`guide_said`]): `words` where it came as words, else
/// its `tag`. An answer without a guide, or with a tag not known, is an error: never a guess.
pub fn guide_heard(tag: Option<&str>, words: Option<Vec<u32>>) -> Result<BrickGuide, String> {
    match (words, tag) {
        (Some(words), _) => Ok(BrickGuide::Words(words)),
        (None, Some(GUIDE_FULL)) => Ok(BrickGuide::Full),
        (None, Some(GUIDE_EMPTY)) => Ok(BrickGuide::Empty),
        (None, Some(tag)) => Err(format!(
            "a decode worker answered a brick with a guide not known ({tag})"
        )),
        (None, None) => Err("a decode worker answered a brick without the guide".to_owned()),
    }
}
