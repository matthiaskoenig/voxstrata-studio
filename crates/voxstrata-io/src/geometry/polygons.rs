//! The polygon sets of a geometry store: the areas (`polygons/<id>/areas/*`, rings of points with
//! their ends, a value and a tag per area) and the chains (`polygons/<id>/edges/*`, open lines of
//! points with a value and a tag each), um, on the plane z = 0.

use super::{Listing, check_shape, names, whole_f64, whole_u64};
use crate::IoError;
use crate::zarr3::Store;

/// An area: its outer boundary and its holes.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    /// Its rings, the first its outer boundary and the others its holes, each its points in
    /// order (the last joined to the first), um.
    pub rings: Vec<Vec<[f64; 2]>>,
    /// Its value.
    pub value: u32,
    /// Its tag: an index into the set's `area_tags`.
    pub tag: u32,
}

/// A chain: an open line (a wall, a border, a cut).
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    /// Its points in order, um.
    pub points: Vec<[f64; 2]>,
    /// Its value.
    pub value: u32,
    /// Its tag: an index into the set's `chain_tags`.
    pub tag: u32,
}

/// A polygon set: the areas and the chains of a source.
#[derive(Clone, Debug, PartialEq)]
pub struct Polygons {
    /// Its id.
    pub id: String,
    /// The id of the source it was imported from.
    pub source: String,
    /// The areas.
    pub areas: Vec<Area>,
    /// The names of the areas' tags, sorted.
    pub area_tags: Vec<String>,
    /// The chains.
    pub chains: Vec<Chain>,
    /// The names of the chains' tags, sorted.
    pub chain_tags: Vec<String>,
}

/// The parts of a concatenation by the end of each (`ends`, ascending, the last `total`).
fn parts(path: &str, ends: &[u64], total: usize) -> Result<Vec<std::ops::Range<usize>>, IoError> {
    let mut start = 0usize;
    let mut out = Vec::with_capacity(ends.len());
    for &end in ends {
        let end = end as usize;
        if end < start || end > total {
            return Err(IoError::Contract(format!(
                "The geometry store's array {path} holds the end {end}, which does not follow \
                 {start} within its {total} parts."
            )));
        }
        out.push(start..end);
        start = end;
    }
    if start != total {
        return Err(IoError::Contract(format!(
            "The geometry store's array {path} ends at {start}, not at its {total} parts."
        )));
    }
    Ok(out)
}

/// The points `[n, 2]` of array `path`.
async fn points_2d(
    store: &dyn Store,
    listing: &Listing,
    path: &str,
) -> Result<Vec<[f64; 2]>, IoError> {
    let (shape, values) = whole_f64(store, listing, path).await?;
    check_shape(path, &shape, &[None, Some(2)])?;
    Ok(values.as_chunks::<2>().0.to_vec())
}

/// The codes `[n]` of array `path` and the names of its attribute `key`.
async fn tags(
    store: &dyn Store,
    listing: &Listing,
    path: &str,
    n: u64,
) -> Result<(Vec<u32>, Vec<String>), IoError> {
    let (shape, codes) = whole_u64(store, listing, path).await?;
    check_shape(path, &shape, &[Some(n)])?;
    let names = names(listing, path, "tag_names", &codes)?;
    Ok((codes.into_iter().map(|c| c as u32).collect(), names))
}

/// The values `[n]` (u32) of array `path`.
async fn values(
    store: &dyn Store,
    listing: &Listing,
    path: &str,
    n: u64,
) -> Result<Vec<u32>, IoError> {
    let (shape, values) = whole_u64(store, listing, path).await?;
    check_shape(path, &shape, &[Some(n)])?;
    Ok(values.into_iter().map(|v| v as u32).collect())
}

/// The polygon set `id` of the listing.
pub(super) async fn read(
    store: &dyn Store,
    listing: &Listing,
    id: &str,
) -> Result<Polygons, IoError> {
    let group = format!("polygons/{id}");
    let source = listing.attributes(&group)?["source"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let path = |p: &str| format!("{group}/{p}");
    // the areas
    let points = points_2d(store, listing, &path("areas/points")).await?;
    let (shape, ring_ends) = whole_u64(store, listing, &path("areas/ring_ends")).await?;
    check_shape(&path("areas/ring_ends"), &shape, &[None])?;
    let rings = parts(&path("areas/ring_ends"), &ring_ends, points.len())?;
    let (shape, area_ends) = whole_u64(store, listing, &path("areas/ends")).await?;
    check_shape(&path("areas/ends"), &shape, &[None])?;
    let areas_of = parts(&path("areas/ends"), &area_ends, rings.len())?;
    let a = areas_of.len() as u64;
    let area_values = values(store, listing, &path("areas/value"), a).await?;
    let (area_codes, area_tags) = tags(store, listing, &path("areas/tag"), a).await?;
    let areas = areas_of
        .into_iter()
        .zip(area_values.into_iter().zip(area_codes))
        .map(|(of, (value, tag))| Area {
            rings: rings[of]
                .iter()
                .map(|r| points[r.clone()].to_vec())
                .collect(),
            value,
            tag,
        })
        .collect();
    // the chains
    let points = points_2d(store, listing, &path("edges/points")).await?;
    let (shape, chain_ends) = whole_u64(store, listing, &path("edges/ends")).await?;
    check_shape(&path("edges/ends"), &shape, &[None])?;
    let chains_of = parts(&path("edges/ends"), &chain_ends, points.len())?;
    let c = chains_of.len() as u64;
    let chain_values = values(store, listing, &path("edges/value"), c).await?;
    let (chain_codes, chain_tags) = tags(store, listing, &path("edges/tag"), c).await?;
    let chains = chains_of
        .into_iter()
        .zip(chain_values.into_iter().zip(chain_codes))
        .map(|(of, (value, tag))| Chain {
            points: points[of].to_vec(),
            value,
            tag,
        })
        .collect();
    Ok(Polygons {
        id: id.to_owned(),
        source,
        areas,
        area_tags,
        chains,
        chain_tags,
    })
}
