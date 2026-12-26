//! The scene a host hands the renderer each frame: a plain value.

use glam::Vec3;

use crate::Camera;

/// The id of a view, chosen by the host.
pub type ViewId = u64;
/// The id of a layer, chosen by the host.
pub type LayerId = u64;

/// Everything the renderer draws: views and the layers they show.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RenderScene {
    /// The views.
    pub views: Vec<View>,
    /// The layers, shared by the views that list them.
    pub layers: Vec<Layer>,
    /// The bricks of the atlas the rays of each volume may ask for: past them they draw it from
    /// coarser levels ([`crate::Renderer::volumes_coarser`]). None: as many as the atlas holds.
    pub volume_bricks: Option<u32>,
}

/// One view: a camera, a background and the layers it shows.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum LayerKind {
    /// The outline of an axis-aligned box (bounds, hull).
    Box(BoxLayer),
    /// A volume ray marched from its bricks.
    Volume(VolumeLayer),
    /// A plane across a volume, its voxels drawn from the bricks.
    Slice(SliceLayer),
    /// The faces of the part of a volume's grid a clip keeps, coloured by their voxels.
    Cutaway(CutawayLayer),
    /// A mesh of triangles in one colour (an iso-surface).
    Mesh(MeshLayer),
    /// Tubes of their radius, or lines (vessel trees).
    Tubes(TubesLayer),
    /// Arrows of a vector field (flow arrows), coloured by their speed.
    Glyphs(GlyphLayer),
    /// Segments of a given width in pixels (pressure lines, flow lines).
    Lines(LinesLayer),
    /// The surface of a mesh or a cut of it, coloured by its values (FEM results).
    Fem(FemLayer),
    /// Points as spheres of a size on the screen (the terminals of vessel trees).
    Points(PointsLayer),
    /// The tiles of a slide's pyramid on the plane z = 0, under what else is drawn.
    Slide(SlideLayer),
}

/// A slide ([`crate::Renderer::add_slide`]) as one layer: its tiles on the plane z = 0 of the
/// world, the level whose pixel is about a device pixel, under everything else in a 2D view
/// (an orthographic camera along z) and a plane behind what lies on z = 0 in others. Its
/// colours as stored are changed by `brightness` (added) and `contrast` (about the middle
/// grey), then drawn at `opacity`. Never picked.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SlideLayer {
    /// The slide.
    pub slide: crate::SlideId,
    /// Added to its colours, -1 to 1 (0: as stored).
    pub brightness: f32,
    /// Its colours' distance from the middle grey scaled, 0 up (1: as stored).
    pub contrast: f32,
    /// Its opacity, 0 to 1.
    pub opacity: f32,
}

/// The id of a set of points the host added to the renderer.
pub type PointsId = u64;

/// A point of a set: where it is, its label and its value.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Point {
    /// Where it is.
    pub at: Vec3,
    /// Its label: an index into the colours of [`PointColour::Label`].
    pub label: u32,
    /// Its value (NaN: none), which [`PointColour::Value`] colours it by.
    pub value: f32,
}

/// What colours points.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PointColour {
    /// The colour of their label (linear RGBA, by label; a label past the list, or past 32, is
    /// grey).
    Label(Vec<[f32; 4]>),
    /// Their value in a colour map; a point without a value is grey.
    Value {
        /// The scale of the values.
        scale: Scale,
        /// The colour map.
        colormap: Colormap,
    },
    /// One colour (linear RGBA).
    One([f32; 4]),
}

/// Points ([`crate::Renderer::add_points`]) as one layer: sphere impostors `radius_px` pixels in
/// radius at any distance, lit by the light at the camera, depth tested as spheres; those on the
/// side a clip cuts away are not drawn. See-through below an opacity of 1.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PointsLayer {
    /// The points.
    pub points: PointsId,
    /// Their radius on the screen, px.
    pub radius_px: f32,
    /// What colours them.
    pub colour: PointColour,
    /// The labels whose points are drawn, a bit each (a label past 31 is always drawn).
    pub labels_shown: u32,
    /// Their opacity, 0 to 1.
    pub opacity: f32,
    /// The cut; none draws them all.
    pub clip: Option<Clip>,
}

/// An arrow of a vector field: centred on `at`, along `dir` (of length 1), `length` world units
/// long, of the speed `speed` (its colour). Its head is two strokes from its tip, back a third of
/// its length and a fifth aside.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Arrow {
    /// Its centre.
    pub at: Vec3,
    /// Its direction.
    pub dir: Vec3,
    /// Its length.
    pub length: f32,
    /// The speed it is coloured by.
    pub speed: f32,
    /// The normal of the plane it lies on (its head opens in it).
    pub normal: Vec3,
}

impl Arrow {
    /// The arrow's strokes: its shaft and the two of its head.
    pub fn strokes(&self) -> [[Vec3; 2]; 3] {
        let half = self.dir * (0.5 * self.length);
        let (tail, tip) = (self.at - half, self.at + half);
        let side = self.normal.cross(self.dir).normalize_or_zero();
        let back = tip - self.dir * (0.35 * self.length);
        let aside = side * (0.2 * self.length);
        [[tail, tip], [tip, back + aside], [tip, back - aside]]
    }
}

/// Arrows, drawn as strokes a pixel and a half wide, coloured by their speed on `scale` in
/// `colormap` from `from` (0 to 1) of the map on (magma from 0.4: no dark arrow on a dark
/// background), over what is opaque.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GlyphLayer {
    /// The arrows.
    pub arrows: std::sync::Arc<[Arrow]>,
    /// The scale of their speeds.
    pub scale: Scale,
    /// The colour map.
    pub colormap: Colormap,
    /// Where on the map the scale's low end is (0 to 1).
    pub from: f32,
    /// Their opacity, 0 to 1 (0 draws none).
    pub opacity: f32,
}

/// A segment with a value (what colours it by value; never NaN, which would make a scene unequal
/// to itself and redraw its view each frame).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Segment {
    /// One end.
    pub a: Vec3,
    /// The other.
    pub b: Vec3,
    /// Its value (its colour by value).
    pub value: f32,
    /// The normal of the surface it lies on (0: on none): it is drawn over that surface over its
    /// whole width, also where the surface is seen at an angle.
    pub normal: Vec3,
}

/// What colours lines.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum LineColour {
    /// One colour (linear RGBA, not premultiplied).
    Fixed([f32; 4]),
    /// Their values on `scale` in `colormap` from `from` of the map on.
    Value {
        /// The scale of the values.
        scale: Scale,
        /// The colour map.
        colormap: Colormap,
        /// Where on the map the scale's low end is (0 to 1).
        from: f32,
    },
}

/// Segments `width_px` pixels wide (antialiased), over a halo (a colour, a width in pixels)
/// beneath them; depth tested against what is opaque, drawn just in front of a surface they lie
/// on (a slice's plane, a cut face). Those `on_top` are drawn over everything else instead.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct LinesLayer {
    /// The segments.
    pub segments: std::sync::Arc<[Segment]>,
    /// Their colour.
    pub colour: LineColour,
    /// Their width.
    pub width_px: f32,
    /// The halo beneath them: its colour (linear RGBA) and width.
    pub halo: Option<([f32; 4], f32)>,
    /// Their opacity, 0 to 1.
    pub opacity: f32,
    /// Whether they are drawn last and whole, also where something is in front of them.
    #[cfg_attr(feature = "serde", serde(default))]
    pub on_top: bool,
}

/// The id of a set of tubes the host added to the renderer.
pub type TubesId = u64;

/// The most trees tubes are drawn of: a tree from this index on is not drawn.
pub const MAX_TREES: u16 = 32;

/// A piece of a tree: a capsule from `a` to `b` of radius `radius` (world units).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Tube {
    /// The end towards its tree's root.
    pub a: Vec3,
    /// The other end.
    pub b: Vec3,
    /// Its radius.
    pub radius: f32,
    /// Its tree (below [`MAX_TREES`] to be drawn).
    pub tree: u16,
    /// The value colouring it by [`TubeColour::Value`] (NaN: none).
    pub value: f32,
}

/// How tubes are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TubeStyle {
    /// As capsules of their radius, lit by the light at the camera.
    #[default]
    Tubes,
    /// As lines of a pixel from end to end.
    Lines,
}

/// What colours tubes.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TubeColour {
    /// The colour of their tree (linear RGBA, by tree; a tree past the list is grey).
    Tree(Vec<[f32; 4]>),
    /// Their value in a colour map; a piece without a value (NaN) in its tree's colour.
    Value {
        /// The scale of the values.
        scale: Scale,
        /// The colour map.
        colormap: Colormap,
        /// The trees' colours (linear RGBA, by tree; a tree past the list is grey).
        trees: Vec<[f32; 4]>,
    },
}

/// Tubes ([`crate::Renderer::add_tubes`]) as one layer: cut by a clip and a box with caps on the
/// cut faces, depth tested against what is opaque, see-through below an opacity of 1.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TubesLayer {
    /// The tubes.
    pub tubes: TubesId,
    /// Capsules or lines.
    pub style: TubeStyle,
    /// What colours them.
    pub colour: TubeColour,
    /// Their opacity, 0 to 1.
    pub opacity: f32,
    /// The trees drawn, a bit per tree (bit `t` for tree `t`).
    pub visible_trees: u32,
    /// The cut; none draws them whole.
    pub clip: Option<Clip>,
    /// The box they are cut to (`min`, `max`); a box past them draws them whole.
    pub bounds: (Vec3, Vec3),
}

/// The id of a mesh the host added to the renderer.
pub type MeshId = u64;

/// A mesh of triangles.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TriMesh {
    /// The vertices' positions.
    pub positions: Vec<[f32; 3]>,
    /// Their normals, of length 1 (0 where there is none).
    pub normals: Vec<[f32; 3]>,
    /// Three vertices per triangle.
    pub indices: Vec<u32>,
}

impl TriMesh {
    /// The number of triangles.
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

/// A mesh drawn in one colour, lit by the light at the camera on either side (so its shape
/// reads; a face turned to the camera shows the colour whole), cut by a clip.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MeshLayer {
    /// The mesh ([`crate::Renderer::add_mesh`]).
    pub mesh: MeshId,
    /// Its colour (linear RGBA; alpha below 1 draws it see-through).
    pub colour: [f32; 4],
    /// The cut; none draws it whole.
    pub clip: Option<Clip>,
    /// Whether the light at the camera shades it (else flat).
    pub lit: bool,
}

/// The id of a FEM surface the host added to the renderer.
pub type FemId = u64;

/// The tags a triangle of a FEM surface carries, as the bits of a u32.
pub const FEM_TAGS: u32 = 32;

/// The triangles of a FEM surface: a mesh's boundary with its walls inside, or a cut of it.
/// Its fields are those of the kernels' surfaces and cuts, so that either converts as it is.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FemGeometry {
    /// The points the triangles span (a mesh's vertices, or a cut's points), world units.
    #[cfg_attr(feature = "serde", serde(with = "crate::whole"))]
    pub positions: Vec<[f32; 3]>,
    /// The triangles, indices into `positions`, wound counterclockwise seen from the side they
    /// face.
    #[cfg_attr(feature = "serde", serde(with = "crate::whole"))]
    pub triangles: Vec<[u32; 3]>,
    /// The mesh cell of each triangle: what its cell value is and what a pick names.
    #[cfg_attr(feature = "serde", serde(with = "crate::whole"))]
    pub cell_of: Vec<u32>,
    /// The tags of each triangle: bit `k` for the wall of tag `k` (below [`FEM_TAGS`]).
    #[cfg_attr(feature = "serde", serde(with = "crate::whole"))]
    pub tags: Vec<u32>,
    /// The triangles of the boundary: the first `boundary` of `triangles`, always drawn. Those
    /// after it are walls inside the mesh, each face twice (wound out of the cell on each of its
    /// sides): drawn from the side each faces, and only while one of its tags is shown. A cut is
    /// all boundary.
    pub boundary: u32,
    /// The edges [`EdgeStyle::Boundary`] draws, each a pair of indices into `positions` which
    /// is a side of a triangle: a surface's feature edges, a cut's outline.
    #[cfg_attr(feature = "serde", serde(with = "crate::whole"))]
    pub edges: Vec<[u32; 2]>,
}

/// The values of a FEM surface at one time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FemValues<'a> {
    /// One value per position of the geometry (a P1 field; for a cut, interpolated to its
    /// points), interpolated linearly across each triangle.
    Nodal(&'a [f32]),
    /// One value per cell of the mesh, indexed by the triangles' `cell_of`: each triangle flat.
    PerCell(&'a [f32]),
}

/// Which edges of a FEM surface are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum EdgeStyle {
    /// None.
    #[default]
    Off,
    /// The geometry's `edges`: a surface's feature edges, a cut's outline.
    Boundary,
    /// Every side of every triangle.
    All,
}

/// A FEM surface ([`crate::Renderer::add_fem`]) coloured by its values
/// ([`crate::Renderer::set_fem_values`]): P1 values interpolated per pixel, cell values flat,
/// the scale (log too) applied per pixel. A value which is not finite is missing: drawn in
/// `missing`, or not at all where its alpha is 0; a triangle with a missing P1 value at a
/// corner is missing whole. Edges are drawn in the same pass from the triangles' barycentric
/// coordinates, a pixel wide and 0.3 black over the colours, their width fading out below
/// about 9 px of length (so a dense mesh is not dark). The clip keeps a point exactly on its
/// plane above it (as a cut of the mesh at the plane does), so that a face on the plane is
/// either the cut's or the boundary's, never both; a wall on the plane is the cut's on either
/// side.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FemLayer {
    /// The surface.
    pub fem: FemId,
    /// How values map to the colour map.
    pub scale: Scale,
    /// The colour map.
    pub colormap: Colormap,
    /// The edges drawn.
    pub edges: EdgeStyle,
    /// The tags shown, a bit per tag: a wall inside is drawn while one of its tags is.
    pub tags_shown: u32,
    /// Whether the faces of a tag shown are tinted: half its colour over the field.
    pub tag_tint: bool,
    /// The tags' colours (linear RGBA, by tag; a tag past the list is grey).
    pub tag_colours: Vec<[f32; 4]>,
    /// Whether the light at the camera shades it (else flat).
    pub lit: bool,
    /// Its opacity, 0 to 1 (below 1 see-through).
    pub opacity: f32,
    /// The cut; none draws it whole.
    pub clip: Option<Clip>,
    /// The colour of a missing value (linear RGBA, not premultiplied; alpha 0 draws nothing).
    pub missing: [f32; 4],
    /// Whether it lies on a surface drawn under it (a geometry's areas on a raster's plane or a
    /// result's surface): drawn just in front of it, as lines on a surface are, never through
    /// it; nothing moves it.
    pub on_surface: bool,
}

/// An axis of the grid: a slice's normal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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

/// A plane in world units: the points `p` with `normal · p = offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Plane {
    /// The normal (any length but zero).
    pub normal: Vec3,
    /// The plane's value of `normal · p`.
    pub offset: f32,
}

/// The side of a plane kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Side {
    /// The points with `normal · p <= offset` (below a plane across an axis).
    #[default]
    Below,
    /// The points with `normal · p >= offset` (above it).
    Above,
}

impl Side {
    /// The other side.
    pub fn flipped(self) -> Side {
        match self {
            Side::Below => Side::Above,
            Side::Above => Side::Below,
        }
    }
}

/// A cut through what a view draws: the part on the side `keep` of `plane` stays.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Clip {
    /// The cutting plane.
    pub plane: Plane,
    /// The side kept.
    pub keep: Side,
}

impl Clip {
    /// The cut by the plane across `axis` at `position` (world units), keeping `keep`.
    pub fn across(axis: Axis, position: f32, keep: Side) -> Clip {
        let mut normal = Vec3::ZERO;
        normal[axis.index()] = 1.0;
        Clip {
            plane: Plane {
                normal,
                offset: position,
            },
            keep,
        }
    }

    /// The kept half-space as `m · p <= c`: `[m, c]`, `m` of unit length.
    pub fn half_space(&self) -> [f32; 4] {
        let length = self.plane.normal.length().max(1e-30);
        let sign = match self.keep {
            Side::Below => 1.0,
            Side::Above => -1.0,
        };
        let m = self.plane.normal * (sign / length);
        [m.x, m.y, m.z, self.plane.offset * sign / length]
    }

    /// Whether the clip keeps point `p`.
    pub fn keeps(&self, p: Vec3) -> bool {
        let [x, y, z, c] = self.half_space();
        Vec3::new(x, y, z).dot(p) <= c
    }
}

/// The surface of the part of a volume's grid that `clip` keeps (the whole grid's box without
/// one): the cut face unlit, its voxels' colours those of the slice there, and the grid's
/// boundary lit by a light at the camera. The faces are drawn at about a voxel a pixel, from
/// coarser bricks where finer ones are missing; the bricks the faces need are asked for as the
/// volume's rays ask for theirs. A voxel without a value (NaN) shows `lumen_grey` at the depth
/// of the first voxel with a value behind it (a vessel's lumen and its floor); with
/// `lumen_grey` transparent, the face is looked through to the field's surface behind it, lit
/// as the boundary is, or to nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CutawayLayer {
    /// The volume.
    pub volume: VolumeId,
    /// The output time shown.
    pub time: u32,
    /// The finest level the volume holds at `time` (a store may write its finest levels at
    /// some times only): no finer level is drawn or asked for.
    pub min_level: u8,
    /// The cut; none shows the whole grid's surface.
    pub clip: Option<Clip>,
    /// How values map to the colour map.
    pub scale: Scale,
    /// The colour map.
    pub colormap: Colormap,
    /// Whether the voxels' edges are drawn where a voxel is [`EDGE_MIN_PX`] or more.
    pub edges: bool,
    /// The colour of a voxel without a value (linear RGBA, as the background): opaque for a
    /// lumen, transparent to look through it.
    pub lumen_grey: [f32; 4],
    /// The faces' opacity: 1 draws the cutaway; less draws the boundary see-through, both its
    /// sides (of each side the face nearest the eye, the far side under the near one), over
    /// what lies inside, without the lumens.
    pub opacity: f32,
    /// Whether the cut face is drawn (the cutaway's); without it the part kept is a box seen
    /// into (the iso-surfaces' boundary).
    pub cut_face: bool,
}

/// A plane across a volume at `position` along `axis` (world units), its voxels drawn flat in
/// their colours: from the bricks of `level` (about one voxel a pixel, or coarser where the
/// budget holds no finer), from coarser ones where those are missing; no value (NaN) and the
/// outside of the grid draw nothing. A plane at the grid's upper bound shows its last layer.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
/// linearly between their entries by every pass. The categorical map is [`CATEGORIES`] blocks of
/// one colour each: value `k` of an image of categories falls in block `k` over the range
/// `[-0.5, CATEGORIES - 0.5]` ([`Colormap::categorical_range`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
    /// a colour for each category of an image of states, [`CATEGORIES`] of them
    Categorical,
}

/// The categories the categorical map tells apart: its blocks.
pub const CATEGORIES: usize = 8;

/// The colours of the categorical map's blocks, sRGB: hues told apart by most readers (Okabe
/// and Ito's), on light and dark grounds alike, the first a quiet one for the ground state.
pub const CATEGORY_COLOURS: [[u8; 3]; CATEGORIES] = [
    [0x9a, 0x8b, 0x7a],
    [0xe6, 0x9f, 0x00],
    [0x00, 0x72, 0xb2],
    [0xcc, 0x79, 0xa7],
    [0x56, 0xb4, 0xe9],
    [0x00, 0x9e, 0x73],
    [0xf0, 0xe4, 0x42],
    [0x6b, 0x6b, 0x6b],
];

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
fn tables() -> &'static [Table; 6] {
    static TABLES: std::sync::OnceLock<[Table; 6]> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        use crate::colormap_tables::{CIVIDIS, DIVERGING, MAGMA, VIRIDIS};
        [
            decode(VIRIDIS),
            decode(CIVIDIS),
            decode(MAGMA),
            decode(DIVERGING),
            std::array::from_fn(|k| [k as u8; 3]),
            std::array::from_fn(|k| CATEGORY_COLOURS[k * CATEGORIES / 256]),
        ]
    })
}

impl Colormap {
    /// Every colour map, in the order of their rows in the colour texture.
    pub const ALL: [Colormap; 6] = [
        Colormap::Viridis,
        Colormap::Cividis,
        Colormap::Magma,
        Colormap::Diverging,
        Colormap::Grey,
        Colormap::Categorical,
    ];

    /// The range of values over which category `k` takes block `k` of the categorical map: the
    /// middle of each block a whole number.
    pub fn categorical_range() -> [f32; 2] {
        [-0.5, CATEGORIES as f32 - 0.5]
    }

    /// The colour of category `k` (the last block's past it), sRGB in 0..1.
    pub fn category(k: usize) -> [f32; 3] {
        CATEGORY_COLOURS[k.min(CATEGORIES - 1)].map(|c| f32::from(c) / 255.0)
    }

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
            Colormap::Categorical => "categorical",
        }
    }
}

/// How values map to the colour map: the place of a value, 0 at the low end and 1 at the high
/// end, clamped.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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

    /// The place of `v` in the colour map, 0 to 1; none for NaN (no value). On a range of no
    /// width, linear or log, a value below it is at 0, one at it at 0.5, one above it at 1.
    pub fn map(self, v: f32) -> Option<f32> {
        if v.is_nan() {
            return None;
        }
        let [lo, hi] = self.ends();
        if lo == hi {
            // a range of no width (an auto range of a constant field), linear or log: its
            // value in the middle
            return Some(if v > lo {
                1.0
            } else if v < lo {
                0.0
            } else {
                0.5
            });
        }
        let t = match self {
            Scale::Linear { lo, hi } => (v - lo) / (hi - lo),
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
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct VolumeLayer {
    /// The volume.
    pub volume: VolumeId,
    /// The output time shown (index).
    pub time: u32,
    /// The finest level the volume holds at `time`: no finer level is drawn or asked for.
    pub min_level: u8,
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
    /// The cut; none marches the whole grid.
    pub clip: Option<Clip>,
}

/// How the samples along a ray combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum VolumeMode {
    /// Front-to-back compositing through the transfer function.
    #[default]
    Composite,
    /// The largest value along the ray (maximum intensity projection).
    Mip,
}

/// The outline of an axis-aligned box.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BoxLayer {
    /// The lower corner.
    pub min: Vec3,
    /// The upper corner.
    pub max: Vec3,
    /// The line colour (linear RGBA).
    pub color: [f32; 4],
    /// What fills the box: along it the outline is not drawn.
    #[cfg_attr(feature = "serde", serde(default))]
    pub fill: BoxFill,
}

/// What fills a box an outline is drawn of, opaque: the edges of the box are the edges of what
/// fills it there, and the outline is drawn where they are not (a line along an edge of a body
/// shows by turns, pixel by pixel, and as dots beside it).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum BoxFill {
    /// Nothing: all of the outline is drawn.
    #[default]
    Nothing,
    /// All of it: none of the outline is drawn.
    Whole,
    /// The side a clip keeps: the outline is drawn on the side it cuts away.
    Kept(Clip),
}
