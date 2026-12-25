//! The point sets of a geometry store: `points/<id>/position`, the labels `points/<id>/label`
//! (codes, their names in `label_names`) and a value per point of every other array.

use super::{Listing, check_shape, names, whole_f64, whole_u64};
use crate::IoError;
use crate::zarr3::Store;

/// The values of one datum of a point set.
#[derive(Clone, Debug, PartialEq)]
pub struct PointData {
    /// Its name (`pressure`).
    pub name: String,
    /// The units of its values.
    pub units: String,
    /// A value per point.
    pub values: Vec<f64>,
}

/// A set of points (the terminals of a vessel source), um.
#[derive(Clone, Debug, PartialEq)]
pub struct PointSet {
    /// Its id (`<source>.terminals`).
    pub id: String,
    /// The id of the source it was imported from.
    pub source: String,
    /// The position of each point, um.
    pub positions: Vec<[f64; 3]>,
    /// The data of the points, by name in order.
    pub values: Vec<PointData>,
    /// The label of each point: an index into `label_names` (none: the set has no labels).
    pub labels: Vec<u32>,
    /// The names of the labels, sorted.
    pub label_names: Vec<String>,
}

/// The array of the labels beside the positions.
const LABEL: &str = "label";
/// The array of the positions.
const POSITION: &str = "position";

/// The point set `id` of the listing.
pub(super) async fn read(
    store: &dyn Store,
    listing: &Listing,
    id: &str,
) -> Result<PointSet, IoError> {
    let group = format!("points/{id}");
    let source = listing.attributes(&group)?["source"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let position = format!("{group}/{POSITION}");
    let (shape, positions) = whole_f64(store, listing, &position).await?;
    check_shape(&position, &shape, &[None, Some(3)])?;
    let n = shape[0];
    let arrays = listing.arrays(&group);
    let (labels, label_names) = if arrays.iter().any(|a| a == LABEL) {
        let path = format!("{group}/{LABEL}");
        let (shape, codes) = whole_u64(store, listing, &path).await?;
        check_shape(&path, &shape, &[Some(n)])?;
        let names = names(listing, &path, "label_names", &codes)?;
        (codes.into_iter().map(|c| c as u32).collect(), names)
    } else {
        (Vec::new(), Vec::new())
    };
    let data: Vec<String> = arrays
        .into_iter()
        .filter(|a| a != LABEL && a != POSITION)
        .collect();
    let read = futures_util::future::join_all(data.iter().map(|name| {
        let path = format!("{group}/{name}");
        async move { (whole_f64(store, listing, &path).await, path) }
    }))
    .await;
    let mut values = Vec::with_capacity(data.len());
    for (name, (read, path)) in data.into_iter().zip(read) {
        let (shape, v) = read?;
        check_shape(&path, &shape, &[Some(n)])?;
        values.push(PointData {
            units: listing.units(&path),
            name,
            values: v,
        });
    }
    Ok(PointSet {
        id: id.to_owned(),
        source,
        positions: positions.as_chunks::<3>().0.to_vec(),
        values,
        labels,
        label_names,
    })
}
