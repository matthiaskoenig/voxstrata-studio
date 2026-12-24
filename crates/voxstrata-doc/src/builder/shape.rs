//! What a scene looks like before anything is run: the box of avascular tissue and the outlines of
//! 2D lobules, worked out here, and the shapes that a study names in them.
//!
//! [`shape`] is of any scene, also of one no check has seen: what cannot be drawn is a
//! [`Shape::None`] that says why. Its work has a bound. A box is never gone through voxel by voxel,
//! and lobules whose outlines have more than [`MAX_LOBULE_POINTS`] points are not made.

use std::f64::consts::TAU;

use contracts::{LobuleSpec, MAX_LOBULE_RINGS, MeshSource, Scene, grid_dims};
use serde_json::{Value, json};

use super::check::tags;
use super::facts::Facts;
use crate::command::{At, Part};

/// The most points the outlines of lobules may have to be drawn.
pub const MAX_LOBULE_POINTS: usize = 200_000;

/// How far from the origin something may be to be drawn, um (10 km): a picture holds no more.
const MAX_UM: f64 = 1e10;

/// How far from the origin a box may be to be drawn, in its diagonals. A picture is of 32 bit
/// numbers: at this distance they are still a quarter of a pixel apart where the box fills a view
/// of a thousand.
const MAX_AWAY: f64 = 1000.0;

/// The most shapes a study names that are drawn.
const MAX_MARKS: usize = 500;

/// What of a scene is drawn before a run.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A box of voxels.
    Box(BoxShape),
    /// The outlines of 2D lobules.
    Lobules(LobuleShape),
    /// Nothing, and why, as a sentence.
    None(String),
}

/// A box of voxels.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxShape {
    /// Its lower and its upper corner, um.
    pub bounds: [[f64; 3]; 2],
    /// The edge of a voxel, um.
    pub voxel_um: f64,
    /// The voxels along x, y and z.
    pub dims: [u32; 3],
    /// Its six faces, each with the tag a boundary names it by; none names those of the box around
    /// vessels.
    pub faces: Vec<(Option<String>, Face)>,
}

/// A face of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Face {
    /// The axis it is across: 0 is x, 1 y and 2 z.
    pub axis: usize,
    /// Whether it is at the upper end of the axis.
    pub high: bool,
}

/// The six faces, in the order of the contract's names (`x_min` to `z_max`).
const FACES: [Face; 6] = {
    let mut faces = [Face {
        axis: 0,
        high: false,
    }; 6];
    let mut i = 0;
    while i < 6 {
        faces[i] = Face {
            axis: i / 2,
            high: i % 2 == 1,
        };
        i += 1;
    }
    faces
};

/// The outlines of 2D lobules.
#[derive(Clone, Debug, PartialEq)]
pub struct LobuleShape {
    /// The walls of the veins and the pieces of the outer border: the tag of each and its points in
    /// order, um. A closed one ends where it starts.
    pub chains: Vec<(String, Vec<[f64; 2]>)>,
    /// The lower and the upper corner of all of it, um.
    pub bounds: [[f64; 2]; 2],
}

/// What `scene` looks like, with the tags the boundaries of `study` name it by.
pub fn shape(scene: &Scene, study: &Value) -> Shape {
    let drawn = match &scene.mesh {
        MeshSource::Avascular {
            bounds_um,
            voxel_um,
        } => a_box(*bounds_um, *voxel_um, Some(study)).map(Shape::Box),
        MeshSource::Lobules(spec) if scene.dimension == 2 => outlines(spec).map(Shape::Lobules),
        MeshSource::Lobules(_) => {
            Err("Lobules in 3D are drawn from their mesh. Build the mesh to see them.".into())
        }
        MeshSource::Voxels(spec) => a_box(spec.bounds_um, spec.voxel_um, None).map(Shape::Box),
        MeshSource::Gmsh { .. } | MeshSource::Polygons { .. } | MeshSource::Vessels(_) => {
            Err("This scene is drawn from its mesh. Build the mesh to see it.".into())
        }
    };
    drawn.unwrap_or_else(Shape::None)
}

/// Why what is within `bounds` is not drawn: a sentence of `what`.
fn too_far(what: &str, bounds: [&[f64]; 2]) -> Option<String> {
    let all = || bounds.into_iter().flatten();
    if !all().all(|v| v.abs() <= MAX_UM) {
        let why = format!("{what} is too far from the origin, or too large, to be drawn.");
        return Some(why);
    }
    let size: f64 = bounds[0]
        .iter()
        .zip(bounds[1])
        .map(|(lo, hi)| (hi - lo).powi(2))
        .sum();
    let furthest = all().fold(0.0, |far: f64, v| v.abs().max(far));
    (furthest > MAX_AWAY * size.sqrt())
        .then(|| format!("{what} is too far from the origin for its size to be drawn."))
}

/// Why a map whose pixels are within `bounds`, um, is not drawn; none for one that is.
pub fn map_not_drawn(bounds: [[f64; 2]; 2]) -> Option<String> {
    too_far("The map", [&bounds[0], &bounds[1]])
}

/// The box of voxels; its faces have the names that the boundaries of a `study` give them.
fn a_box(bounds: [[f64; 3]; 2], voxel_um: f64, study: Option<&Value>) -> Result<BoxShape, String> {
    let counts = grid_dims(bounds, voxel_um).map_err(|error| format!("{error}."))?;
    let mut dims = [0; 3];
    for (k, axis) in ["x", "y", "z"].into_iter().enumerate() {
        // (the contract's own words for a count that is past its index)
        dims[k] = u32::try_from(counts[k]).map_err(|_| {
            format!(
                "bounds_um on {axis} span {} um, {} voxels of voxel_um {voxel_um}, more than a \
                 voxel index can count.",
                bounds[1][k] - bounds[0][k],
                counts[k],
            )
        })?;
    }
    if let Some(why) = too_far("The box", [&bounds[0], &bounds[1]]) {
        return Err(why);
    }
    let names = study.map(|study| {
        let mesh = json!({"mesh": {"format": "avascular"}});
        tags(&mesh, study, &Facts::default()).names
    });
    // (all six are the one bath, or each has a name)
    let name = |i: usize| {
        let names = names.as_ref()?;
        Some(names.get(i).or(names.first()).cloned().unwrap_or_default())
    };
    let faces = FACES.into_iter().enumerate();
    Ok(BoxShape {
        bounds,
        voxel_um,
        dims,
        faces: faces.map(|(i, face)| (name(i), face)).collect(),
    })
}

/// At most how many points the outlines of `spec` have: each vein's circle, and the ends of the
/// border's pieces.
fn most_points(spec: &LobuleSpec) -> f64 {
    let rings = f64::from(spec.rings);
    let lobules = 1.0 + 3.0 * rings * (rings + 1.0);
    let circle = |radius: f64| (TAU * radius / spec.size.wall_um).ceil().max(12.0) + 2.0;
    // (a lobule alone has six corners, and further ones share them)
    lobules * (circle(spec.centre.radius_um) + 6.0 * (circle(spec.corner.radius_um) + 2.0))
}

fn outlines(spec: &LobuleSpec) -> Result<LobuleShape, String> {
    if spec.rings > MAX_LOBULE_RINGS {
        return Err(format!(
            "rings is {}, and lobules have at most {MAX_LOBULE_RINGS}.",
            spec.rings
        ));
    }
    // (a size that is no number is not below it either)
    let bounded = most_points(spec) <= 3.0 * MAX_LOBULE_POINTS as f64;
    if !bounded {
        return Err(TOO_FINE.into());
    }
    if spec.lobule_radius_um.abs() > MAX_UM / 10.0 {
        return Err("The lobules are too large to be drawn.".into());
    }
    let lobules = lobules::Lobules::new(spec).map_err(|error| format!("{error}."))?;
    let edges = lobules.polygons().edges.iter();
    let chains: Vec<_> = edges.map(|e| (e.tag.clone(), e.points.clone())).collect();
    if chains.iter().map(|(_, points)| points.len()).sum::<usize>() > MAX_LOBULE_POINTS {
        return Err(TOO_FINE.into());
    }
    let mut bounds = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    for point in chains.iter().flat_map(|(_, points)| points) {
        for k in 0..2 {
            bounds[0][k] = bounds[0][k].min(point[k]);
            bounds[1][k] = bounds[1][k].max(point[k]);
        }
    }
    if bounds.iter().flatten().any(|v| !v.is_finite()) {
        return Err("The lobules have no outline.".into());
    }
    Ok(LobuleShape { chains, bounds })
}

/// Why outlines past [`MAX_LOBULE_POINTS`] are not drawn.
const TOO_FINE: &str = "size.wall_um is so small beside the veins that their outlines have too \
                        many points to be drawn.";

/// A shape a study names in its scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// Where the study names it.
    pub at: At,
    /// What it is called there; empty for one without a name.
    pub name: String,
    /// Its outline.
    pub outline: Outline,
}

/// The outline of a [`Mark`], um.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outline {
    /// A box along the axes (`voxel.regions`).
    Cuboid {
        /// The lower corner.
        min: [f64; 3],
        /// The upper corner.
        max: [f64; 3],
    },
    /// An ellipsoid (`voxel.initial_states` and `voxel.exclusive`).
    Ellipsoid {
        /// The middle.
        center: [f64; 3],
        /// The lengths of the semiaxes.
        semiaxes: [f64; 3],
        /// Their directions, each of length 1.
        axes: [[f64; 3]; 3],
        /// Whether the study gives it as one radius.
        sphere: bool,
    },
}

fn vector(value: &Value) -> Option<[f64; 3]> {
    let numbers = value.as_array().filter(|numbers| numbers.len() == 3)?;
    let mut out = [0.0; 3];
    for (out, number) in out.iter_mut().zip(numbers) {
        *out = number.as_f64().filter(|v| v.abs() <= MAX_UM)?;
    }
    Some(out)
}

/// The directions of the semiaxes turned by `deg` about x, then y, then z, as the contract turns
/// them.
fn turned(deg: [f64; 3]) -> [[f64; 3]; 3] {
    let [(sx, cx), (sy, cy), (sz, cz)] = deg.map(|deg| (deg % 360.0).to_radians().sin_cos());
    [
        [cz * cy, sz * cy, -sy],
        [cz * sy * sx - sz * cx, sz * sy * sx + cz * cx, cy * sx],
        [cz * sy * cx + sz * sx, sz * sy * cx - cz * sx, cy * cx],
    ]
}

fn ellipsoid(value: &Value) -> Option<Outline> {
    let radius = value["radius_um"].as_f64().filter(|r| *r <= MAX_UM);
    let semiaxes = vector(&value["semiaxes_um"]).or(radius.map(|r| [r; 3]))?;
    semiaxes.iter().all(|a| *a > 0.0).then_some(())?;
    let rotation = match &value["rotation_deg"] {
        Value::Null => [0.0; 3],
        given => vector(given)?,
    };
    Some(Outline::Ellipsoid {
        center: vector(&value["center_um"])?,
        semiaxes,
        axes: turned(rotation),
        sphere: value["semiaxes_um"].is_null(),
    })
}

fn cuboid(value: &Value) -> Option<Outline> {
    let (min, max) = (vector(&value["min_um"])?, vector(&value["max_um"])?);
    let is_box = min.iter().zip(&max).all(|(min, max)| min < max);
    is_box.then_some(Outline::Cuboid { min, max })
}

/// The shapes `study` names: the regions it observes, and where the states of its cells and its
/// exclusive cells start. One that is no shape yet, as while it is typed, is left out.
pub fn marks(study: &Value) -> Vec<Mark> {
    type Read = fn(&Value) -> Option<Outline>;
    let voxel = At::new(Part::Study, "/voxel");
    let lists: [(&str, Read); 2] = [("regions", cuboid), ("initial_states", ellipsoid)];
    let listed = lists.into_iter().flat_map(|(key, read)| {
        let list = voxel.child(key);
        let items = study["voxel"][key].as_array().into_iter().flatten();
        let items = items.enumerate();
        items.map(move |(i, value)| (list.child(i), value, read))
    });
    let exclusive = &study["voxel"]["exclusive"];
    let last = (voxel.child("exclusive"), exclusive, ellipsoid as Read);
    let marks = listed.chain([last]).filter_map(|(at, value, read)| {
        Some(Mark {
            outline: read(value)?,
            name: value["id"].as_str().unwrap_or_default().to_owned(),
            at,
        })
    });
    marks.take(MAX_MARKS).collect()
}
