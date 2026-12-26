//! The mesh `voxstrata mesh` writes (`mesh.json`): triangles or tetrahedra with their tags.
//!
//! Every count and every index is checked before it is used, so what is read can be drawn as it
//! is. The fields that are not known here are passed over: a later simulator may write more.

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

use serde::de::{Deserialize, Deserializer, Error as _, IgnoredAny, MapAccess, SeqAccess, Visitor};
use voxstrata_data::mesh::{FemMesh, NO_INDEX};

use crate::IoError;

/// The largest file that is read, in bytes. A mesh of ten million tetrahedra is about 400 MB.
pub const MAX_BYTES: usize = 512 << 20;

/// The most cells, facets or vertices of a mesh that is read, of each.
pub const MAX_ITEMS: usize = 20_000_000;

/// The most tags: a cell and a facet name theirs with 16 bits.
const MAX_TAGS: usize = 1 << 16;

/// The most characters a message repeats of what it found.
const MAX_QUOTED: usize = 120;

/// The farthest a coordinate may be from 0, um: what is made of it for drawing, the squares of
/// lengths among it, is finite in single precision.
const FARTHEST: f64 = 1e15;

/// A list that ends at `MAX` items: one with more is refused while it is read, before there is
/// room made for the rest.
struct List<T, const MAX: usize>(Vec<T>);

impl<'de, T: Deserialize<'de>, const MAX: usize> Deserialize<'de> for List<T, MAX> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Items<T, const MAX: usize>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>, const MAX: usize> Visitor<'de> for Items<T, MAX> {
            type Value = Vec<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a list of at most {MAX} items")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    if items.len() == MAX {
                        return Err(A::Error::custom(format_args!(
                            "a list has more than {MAX} items, the most Studio reads"
                        )));
                    }
                    items.push(item);
                }
                Ok(items)
            }
        }
        from.deserialize_seq(Items::<T, MAX>(PhantomData)).map(List)
    }
}

/// A vertex of two or three coordinates; the third of two is 0.
struct Vertex {
    at: [f64; 3],
    coordinates: u8,
}

impl<'de> Deserialize<'de> for Vertex {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Coordinates;
        impl<'de> Visitor<'de> for Coordinates {
            type Value = Vertex;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a vertex of two or three coordinates")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vertex, A::Error> {
                let mut at = [0.0; 3];
                let mut coordinates = 0;
                while let Some(value) = seq.next_element::<f64>()? {
                    let Some(place) = at.get_mut(usize::from(coordinates)) else {
                        return Err(A::Error::invalid_length(4, &self));
                    };
                    *place = value;
                    coordinates += 1;
                }
                if coordinates < 2 {
                    return Err(A::Error::invalid_length(coordinates.into(), &self));
                }
                Ok(Vertex { at, coordinates })
            }
        }
        from.deserialize_seq(Coordinates)
    }
}

#[derive(serde::Deserialize)]
struct Tag {
    name: String,
    dim: u8,
    /// The number of its label. (It is for the simulator alone.)
    value: Option<Whole>,
}

/// What stands for the number of a label: that, where it is a whole number of 32 bits. Another
/// number, or anything else, is passed over as it is read.
struct Whole(Option<i32>);

impl<'de> Deserialize<'de> for Whole {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Whole;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a value")
            }
            fn visit_i64<E>(self, value: i64) -> Result<Whole, E> {
                Ok(Whole(value.try_into().ok()))
            }
            fn visit_u64<E>(self, value: u64) -> Result<Whole, E> {
                Ok(Whole(value.try_into().ok()))
            }
            // (1.0 is 1 to the simulator in a browser, which gets what JavaScript made of it)
            fn visit_f64<E>(self, value: f64) -> Result<Whole, E> {
                let whole = value as i32;
                Ok(Whole((f64::from(whole) == value).then_some(whole)))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Whole, E> {
                Ok(Whole(None))
            }
            fn visit_str<E>(self, _: &str) -> Result<Whole, E> {
                Ok(Whole(None))
            }
            fn visit_unit<E>(self) -> Result<Whole, E> {
                Ok(Whole(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Whole, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Whole(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Whole, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Whole(None))
            }
        }
        from.deserialize_any(Any)
    }
}

/// A list whose items are read, each let go again.
struct Passed<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Passed<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Items<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Items<T> {
            type Value = Passed<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Passed<T>, A::Error> {
                while seq.next_element::<T>()?.is_some() {}
                Ok(Passed(PhantomData))
            }
        }
        from.deserialize_seq(Items(PhantomData))
    }
}

/// The fields over the cells of a file for the simulator: names, each with its numbers.
#[derive(serde::Deserialize)]
struct CellFields {
    #[serde(rename = "cell_fields")]
    _fields: Passed<(String, Passed<f64>)>,
}

/// The file, of either dimension.
#[derive(serde::Deserialize)]
struct File {
    tags: List<Tag, MAX_TAGS>,
    vertices: List<Vertex, MAX_ITEMS>,
    triangles: Option<List<[u32; 3], MAX_ITEMS>>,
    triangle_tags: Option<List<u16, MAX_ITEMS>>,
    edges: Option<List<[u32; 2], MAX_ITEMS>>,
    edge_tags: Option<List<u16, MAX_ITEMS>>,
    tetrahedra: Option<List<[u32; 4], MAX_ITEMS>>,
    tetrahedron_tags: Option<List<u16, MAX_ITEMS>>,
    faces: Option<List<[u32; 3], MAX_ITEMS>>,
    face_tags: Option<List<u16, MAX_ITEMS>>,
}

/// What the cells or the facets of a mesh are called.
struct Kind {
    one: &'static str,
    many: &'static str,
}

const TRIANGLE: Kind = Kind {
    one: "Triangle",
    many: "triangles",
};
const TETRAHEDRON: Kind = Kind {
    one: "Tetrahedron",
    many: "tetrahedra",
};
const EDGE: Kind = Kind {
    one: "Edge",
    many: "edges",
};
const FACE: Kind = Kind {
    one: "Face",
    many: "faces",
};

/// The mesh of the `mesh.json` in `bytes`.
///
/// Refused in a sentence are a file above [`MAX_BYTES`], lists above [`MAX_ITEMS`], an index past
/// what it names, a list of tags of another length than what it is of, a tag of the wrong
/// dimension, a cell that names a vertex twice or is flat, a coordinate that is not finite or too
/// far away to draw, and a mesh without a cell.
pub fn read(bytes: &[u8]) -> Result<FemMesh, IoError> {
    mesh(bytes, None).map_err(|why| IoError::Contract(format!("The mesh cannot be read. {why}")))
}

/// The mesh of the `mesh.json` in `bytes` for the simulator to run a scene of `dimension` on.
///
/// The simulator takes less than [`read`] does, and this refuses what it refuses, each in a
/// sentence: a mesh of another dimension, a field it does not know or one that is not there, a tag
/// it cannot label, a cell that is turned over, corners in another order than its own, a facet that
/// is on no cell, and a vertex that no cell has.
pub fn read_to_run(bytes: &[u8], dimension: u64) -> Result<FemMesh, IoError> {
    let mesh = mesh(bytes, Some(dimension));
    mesh.map_err(|why| IoError::Contract(format!("The simulator cannot run on it. {why}")))
}

/// The mesh, of any use or for the simulator to run a scene of the dimension `to_run` on.
fn mesh(bytes: &[u8], to_run: Option<u64>) -> Result<FemMesh, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!(
            "It is larger than {} MiB, the most Studio reads of a mesh.",
            MAX_BYTES >> 20
        ));
    }
    let file: File = serde_json::from_slice(bytes)
        .map_err(|e| format!("It is not the JSON of a mesh: {}.", quoted(&e.to_string())))?;
    if let Some(dimension) = to_run {
        let own = match (&file.triangles, &file.tetrahedra) {
            (Some(_), None) => Some((2, FIELDS_2D)),
            (None, Some(_)) => Some((3, FIELDS_3D)),
            _ => None,
        };
        if let Some((own, fields)) = own {
            if own != dimension {
                return Err(format!(
                    "It is a mesh in {own}D, and the scene is in {dimension}D."
                ));
            }
            known_fields(bytes, own, &fields)?;
        }
        file.tags.0.iter().try_for_each(labels)?;
    }
    let strict = to_run.is_some();
    let (tags, vertices) = (file.tags.0, file.vertices.0);
    match (file.triangles, file.tetrahedra) {
        (Some(cells), None) => {
            let cells = (&TRIANGLE, cells, file.triangle_tags);
            built(
                2,
                &tags,
                vertices,
                cells,
                (&EDGE, file.edges, file.edge_tags),
                strict,
            )
        }
        (None, Some(cells)) => {
            let cells = (&TETRAHEDRON, cells, file.tetrahedron_tags);
            built(
                3,
                &tags,
                vertices,
                cells,
                (&FACE, file.faces, file.face_tags),
                strict,
            )
        }
        (Some(_), Some(_)) => Err("It has both triangles and tetrahedra.".into()),
        (None, None) => Err("It has neither triangles nor tetrahedra.".into()),
    }
}

/// The cells and the facets of a file: what they are, their corners and the tag of each.
type Cells<const N: usize> = (
    &'static Kind,
    List<[u32; N], MAX_ITEMS>,
    Option<List<u16, MAX_ITEMS>>,
);
type Facets<const N: usize> = (
    &'static Kind,
    Option<List<[u32; N], MAX_ITEMS>>,
    Option<List<u16, MAX_ITEMS>>,
);

fn built<const C: usize, const F: usize>(
    dim: u8,
    tags: &[Tag],
    vertices: Vec<Vertex>,
    (cell, cells, cell_tags): Cells<C>,
    (facet, facets, facet_tags): Facets<F>,
    strict: bool,
) -> Result<FemMesh, String> {
    let items = |list: Option<List<u16, MAX_ITEMS>>| list.map_or_else(Vec::new, |l| l.0);
    let (cells, cell_tags) = (cells.0, items(cell_tags));
    let facets = facets.map_or_else(Vec::new, |l| l.0);
    let facet_tags = items(facet_tags);
    if cells.is_empty() {
        return Err("It has no cell.".into());
    }
    for tag in tags {
        if tag.dim != dim && tag.dim != dim - 1 {
            return Err(format!(
                "The tag '{}' is of dimension {}, in a mesh of dimension {dim}.",
                quoted(&tag.name),
                tag.dim
            ));
        }
    }
    for (i, vertex) in vertices.iter().enumerate() {
        if vertex.coordinates != dim {
            return Err(format!(
                "Vertex {i} has {} coordinates, in a mesh of dimension {dim}.",
                vertex.coordinates
            ));
        }
        // (one that is not a number is not within either)
        if !vertex.at.iter().all(|x| x.abs() <= FARTHEST) {
            return Err(format!("Vertex {i} is farther away than Studio draws."));
        }
    }
    let vertices: Vec<[f64; 3]> = vertices.into_iter().map(|v| v.at).collect();
    check(cell, &cells, &cell_tags, vertices.len(), tags, dim)?;
    check(facet, &facets, &facet_tags, vertices.len(), tags, dim - 1)?;
    if let Some(i) = cells.iter().position(|c| is_flat(c, &vertices)) {
        let on = if dim == 2 { "on a line" } else { "in a plane" };
        return Err(format!("{} {i} is flat: its corners are {on}.", cell.one));
    }
    if strict {
        cells_run(cell, &cells, &vertices)?;
        facets_run((cell, &cells), (facet, &facets, &facet_tags))?;
    }
    let of_cells = by_tag(tags, dim, &cell_tags, |i| i as u32);
    let of_facets = by_tag(tags, dim - 1, &facet_tags, |i| {
        let mut corners = padded::<F, 3>(facets[i]);
        corners.sort_unstable();
        corners
    });
    Ok(FemMesh {
        dim,
        vertices,
        element: (0..cells.len() as u64).collect(),
        cells: cells.into_iter().map(padded::<C, 4>).collect(),
        cell_tags: of_cells,
        facet_tags: of_facets,
    })
}

/// Whether each of `items` has a tag of dimension `dim` and corners that are there.
fn check<const N: usize>(
    kind: &Kind,
    items: &[[u32; N]],
    item_tags: &[u16],
    vertices: usize,
    tags: &[Tag],
    dim: u8,
) -> Result<(), String> {
    let Kind { one, many } = kind;
    if items.len() != item_tags.len() {
        return Err(format!(
            "It has {} {many} and {} tags of them.",
            items.len(),
            item_tags.len()
        ));
    }
    for (i, (corners, &tag)) in items.iter().zip(item_tags).enumerate() {
        if let Some(bad) = corners.iter().find(|&&v| v as usize >= vertices) {
            return Err(format!(
                "{one} {i} names vertex {bad}, and the mesh has {vertices} vertices, counted from \
                 0."
            ));
        }
        if (1..N).any(|k| corners[..k].contains(&corners[k])) {
            return Err(format!("{one} {i} names a vertex twice."));
        }
        let Some(of) = tags.get(usize::from(tag)) else {
            return Err(format!(
                "{one} {i} names tag {tag}, and the mesh has {} tags, counted from 0.",
                tags.len()
            ));
        };
        if of.dim != dim {
            return Err(format!(
                "{one} {i} has the tag '{}', which is not one of {many}.",
                quoted(&of.name)
            ));
        }
    }
    Ok(())
}

/// The fields a mesh of triangles has for the simulator, and may have.
type Fields = (&'static [&'static str], &'static [&'static str]);
const FIELDS_2D: Fields = (
    &[
        "tags",
        "vertices",
        "triangles",
        "triangle_tags",
        "edges",
        "edge_tags",
    ],
    &[],
);
/// The same of one of tetrahedra.
const FIELDS_3D: Fields = (
    &[
        "tags",
        "vertices",
        "tetrahedra",
        "tetrahedron_tags",
        "faces",
        "face_tags",
    ],
    &["cell_fields"],
);

/// Whether the fields of the file are those of the simulator's mesh of the dimension `dim`.
fn known_fields(bytes: &[u8], dim: u64, (needed, more): &Fields) -> Result<(), String> {
    let has: BTreeMap<String, IgnoredAny> = serde_json::from_slice(bytes)
        .map_err(|e| format!("It is not the JSON of a mesh: {}.", quoted(&e.to_string())))?;
    if let Some(lacks) = needed.iter().find(|name| !has.contains_key(**name)) {
        return Err(format!("It lacks the field '{lacks}'."));
    }
    if more.iter().any(|name| has.contains_key(*name))
        && serde_json::from_slice::<CellFields>(bytes).is_err()
    {
        return Err(
            "Its field 'cell_fields' is not a list of names, each with its numbers.".into(),
        );
    }
    let known = |name: &str| needed.contains(&name) || more.contains(&name);
    match has.keys().find(|name| !known(name)) {
        None => Ok(()),
        Some(name)
            if [FIELDS_2D, FIELDS_3D]
                .iter()
                .any(|(needed, more)| needed.contains(&&**name) || more.contains(&&**name)) =>
        {
            Err(format!(
                "It has the field '{name}', which no mesh in {dim}D has."
            ))
        }
        Some(name) => Err(format!(
            "It has the field '{}', which the simulator does not know.",
            quoted(name)
        )),
    }
}

/// Whether the simulator can make a label of `tag`.
fn labels(tag: &Tag) -> Result<(), String> {
    let name = quoted(&tag.name);
    if tag.name.is_empty() {
        return Err("A tag has no name.".into());
    }
    if tag.name.contains('/') {
        return Err(format!("The tag '{name}' has a / in its name."));
    }
    if contracts::check_tag_name(&tag.name).is_err() {
        return Err(format!(
            "The simulator keeps the name '{name}' for itself, so no tag has it."
        ));
    }
    match matches!(tag.value, Some(Whole(Some(_)))) {
        true => Ok(()),
        false => Err(format!(
            "The tag '{name}' has no whole number as its value."
        )),
    }
}

/// Whether the simulator can integrate over each of `cells`: it has them turned one way, in 3D from
/// their lowest vertices on.
fn cells_run<const N: usize>(
    Kind { one, .. }: &Kind,
    cells: &[[u32; N]],
    vertices: &[[f64; 3]],
) -> Result<(), String> {
    for (i, corners) in cells.iter().enumerate() {
        if content(corners, vertices) < 0.0 {
            let how = match N {
                4 => "inside out",
                _ => "over: its corners go clockwise",
            };
            return Err(format!("{one} {i} is turned {how}."));
        }
        // (one of three corners may begin with any)
        let lowest = |from: usize| corners[from..].iter().min() == corners.get(from);
        if N == 4 && !(lowest(0) && lowest(1)) {
            return Err(format!(
                "{one} {i} does not begin with the lowest of its vertices, followed by the next \
                 lowest."
            ));
        }
    }
    let mut on_none = vec![true; vertices.len()];
    for &corner in cells.iter().flatten() {
        on_none[corner as usize] = false;
    }
    match on_none.iter().position(|&on_none| on_none) {
        Some(lone) => Err(format!(
            "Vertex {lone} is on no {}.",
            one.to_ascii_lowercase()
        )),
        None => Ok(()),
    }
}

/// Whether the simulator finds each of `facets` on one of `cells`: it names their vertices in order,
/// and has the faces themselves in order too.
fn facets_run<const C: usize, const F: usize>(
    (cell, cells): (&Kind, &[[u32; C]]),
    (facet, facets, facet_tags): (&Kind, &[[u32; F]], &[u16]),
) -> Result<(), String> {
    let one = facet.one;
    if let Some(i) = facets.iter().position(|f| !f.is_sorted()) {
        return Err(format!(
            "{one} {i} does not name its vertices from the lowest to the highest."
        ));
    }
    let tagged = |i: usize| (facet_tags[i], facets[i]);
    if F == 3
        && let Some(i) = (1..facets.len()).find(|&i| tagged(i - 1) >= tagged(i))
    {
        return Err(format!(
            "{one} {i} is out of order: they go by their tags and their vertices, each once."
        ));
    }
    // each side of a cell is the cell without one of its corners
    let mut sides: Vec<[u32; F]> = Vec::with_capacity(cells.len() * C);
    for corners in cells {
        let mut corners = *corners;
        corners.sort_unstable();
        for without in 0..C {
            let mut rest = corners.iter().enumerate().filter(|(k, _)| *k != without);
            sides.push(std::array::from_fn(|_| {
                rest.next().map_or(NO_INDEX, |(_, &corner)| corner)
            }));
        }
    }
    sides.sort_unstable();
    match facets.iter().position(|f| sides.binary_search(f).is_err()) {
        Some(i) => Err(format!(
            "{one} {i} is on no {}.",
            cell.one.to_ascii_lowercase()
        )),
        None => Ok(()),
    }
}

/// The area (of a triangle in the plane) or the volume of the cell of `corners`, times 2 or 6: less
/// than 0 where it is turned over.
fn content<const N: usize>(corners: &[u32; N], vertices: &[[f64; 3]]) -> f64 {
    let at = |k: usize| glam::DVec3::from(vertices[corners[k] as usize]);
    let across = (at(1) - at(0)).cross(at(2) - at(0));
    match N {
        4 => across.dot(at(3) - at(0)),
        _ => across.z,
    }
}

/// Whether the cell of `corners` (each there) has no area or no volume.
fn is_flat<const N: usize>(corners: &[u32; N], vertices: &[[f64; 3]]) -> bool {
    content(corners, vertices) == 0.0
}

/// The items of each tag of dimension `dim` that has any, each once and in order: `item(i)` for
/// the item `i`. A name that stands for several values is one tag, as a scene and a study know
/// names alone.
fn by_tag<T: Ord>(
    tags: &[Tag],
    dim: u8,
    item_tags: &[u16],
    item: impl Fn(usize) -> T,
) -> Vec<(String, Vec<T>)> {
    let mut places = BTreeMap::new();
    let mut named: Vec<(String, Vec<T>)> = Vec::new();
    let place_of: Vec<usize> = tags
        .iter()
        .map(|tag| {
            if tag.dim != dim {
                return usize::MAX;
            }
            *places.entry(tag.name.as_str()).or_insert_with(|| {
                named.push((tag.name.clone(), Vec::new()));
                named.len() - 1
            })
        })
        .collect();
    for (i, &tag) in item_tags.iter().enumerate() {
        named[place_of[usize::from(tag)]].1.push(item(i));
    }
    named.retain(|(_, items)| !items.is_empty());
    for (_, items) in &mut named {
        items.sort_unstable();
        items.dedup();
    }
    named
}

/// `corners` with [`NO_INDEX`] in the places they lack.
fn padded<const N: usize, const M: usize>(corners: [u32; N]) -> [u32; M] {
    std::array::from_fn(|k| corners.get(k).copied().unwrap_or(NO_INDEX))
}

/// `text`, cut where it is long.
fn quoted(text: &str) -> String {
    match text.char_indices().nth(MAX_QUOTED) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_past_its_most_items_is_refused_while_it_is_read() {
        let read = |text| serde_json::from_str::<List<u32, 3>>(text).map(|list| list.0);
        assert_eq!(read("[1, 2, 3]").unwrap(), [1, 2, 3]);
        // (what follows the fourth is not looked at)
        let why = read("[1, 2, 3, 4, what follows").unwrap_err().to_string();
        assert!(why.starts_with("a list has more than 3 items"), "{why}");
    }

    #[test]
    fn a_file_past_the_most_bytes_is_refused() {
        // (blanks alone: zeroed memory that is never touched)
        let why = read(&vec![0; MAX_BYTES + 1]).unwrap_err().to_string();
        assert!(why.contains("larger than 512 MiB"), "{why}");
    }
}
