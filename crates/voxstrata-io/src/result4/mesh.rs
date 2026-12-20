//! The mesh of a result/4 store: `mesh/vertices`, `mesh/cells`, `mesh/element` and the tags
//! `mesh/tags/<name>` (cells) and `mesh/facets/<name>` (facets), and the arrays read whole.

use contracts::ResultMeta;
use voxstrata_data::mesh::{FemMesh, NO_INDEX};

use crate::IoError;
use crate::zarr3::{Array, Store, metadata};

/// An array read whole: its shape and its elements, C order.
pub(super) struct Whole<T> {
    pub shape: Vec<u64>,
    pub values: Vec<T>,
}

/// The array at `path` of `store`, read whole as `f64`, with its metadata.
pub(super) async fn whole_f64(
    store: &dyn Store,
    path: &str,
) -> Result<(Whole<f64>, serde_json::Value), IoError> {
    let meta = metadata(store, path).await?;
    let array = Array::from_metadata(path, &meta)?;
    let shape = array.shape().to_vec();
    let values = if shape.contains(&0) {
        Vec::new()
    } else {
        array
            .read_region_f64(store, &vec![0; shape.len()], &shape)
            .await?
    };
    Ok((Whole { shape, values }, meta))
}

/// The array of unsigned integers at `path` of `store`, read whole.
pub(super) async fn whole_u64(store: &dyn Store, path: &str) -> Result<Whole<u64>, IoError> {
    let array = Array::open(store, path).await?;
    let shape = array.shape().to_vec();
    let values = if shape.contains(&0) {
        Vec::new()
    } else {
        array
            .read_region_u64(store, &vec![0; shape.len()], &shape)
            .await?
    };
    Ok(Whole { shape, values })
}

/// `what` is not of the shape the contract gives it.
pub(super) fn bad_shape(what: &str, shape: &[u64], expected: &str) -> IoError {
    IoError::Contract(format!(
        "{what} has the shape {shape:?}; result/4 gives it {expected}"
    ))
}

/// Check that `whole` at `what` has `rows` rows (any number where `None`) of `columns` each
/// (one dimension where `None`).
pub(super) fn check_shape<T>(
    what: &str,
    whole: &Whole<T>,
    rows: Option<u64>,
    columns: Option<u64>,
) -> Result<(), IoError> {
    let ok = match columns {
        None => whole.shape.len() == 1,
        Some(c) => whole.shape.len() == 2 && whole.shape[1] == c,
    } && rows.is_none_or(|r| whole.shape[0] == r);
    if ok {
        return Ok(());
    }
    let rows = rows.map_or("k".to_owned(), |r| r.to_string());
    let expected = match columns {
        None => format!("[{rows}]"),
        Some(c) => format!("[{rows}, {c}]"),
    };
    Err(bad_shape(what, &whole.shape, &expected))
}

/// The indices of `values` as `u32`, each below `bound` (what they index: `of`).
fn indices(what: &str, values: Vec<u64>, bound: u64, of: &str) -> Result<Vec<u32>, IoError> {
    if let Some(bad) = values.iter().find(|&&v| v >= bound) {
        return Err(IoError::Contract(format!(
            "{what} holds {bad}, past its {bound} {of}"
        )));
    }
    Ok(values.into_iter().map(|v| v as u32).collect())
}

/// Every `n` values of `flat`, padded to `K` with [`NO_INDEX`].
fn padded<const K: usize>(flat: &[u32], n: usize) -> Vec<[u32; K]> {
    flat.chunks_exact(n)
        .map(|c| {
            let mut out = [NO_INDEX; K];
            out[..n].copy_from_slice(c);
            out
        })
        .collect()
}

/// The mesh of the store `meta` describes, with its tags.
pub(super) async fn read(store: &dyn Store, meta: &ResultMeta) -> Result<FemMesh, IoError> {
    let dim = u64::from(meta.dimension);
    let cell_tags: Vec<&str> = meta
        .tags
        .iter()
        .filter(|t| u64::from(t.dim) == dim)
        .map(|t| t.name.as_str())
        .collect();
    let facet_tags: Vec<&str> = meta
        .tags
        .iter()
        .filter(|t| u64::from(t.dim) + 1 == dim)
        .map(|t| t.name.as_str())
        .collect();
    let tag_paths: Vec<String> = cell_tags.iter().map(|n| format!("mesh/tags/{n}")).collect();
    let facet_paths: Vec<String> = facet_tags
        .iter()
        .map(|n| format!("mesh/facets/{n}"))
        .collect();
    let (vertices, cells, element, tags, facets) = futures_util::future::join5(
        whole_f64(store, "mesh/vertices"),
        whole_u64(store, "mesh/cells"),
        whole_u64(store, "mesh/element"),
        futures_util::future::join_all(tag_paths.iter().map(|p| whole_u64(store, p))),
        futures_util::future::join_all(facet_paths.iter().map(|p| whole_u64(store, p))),
    )
    .await;
    let (vertices, _) = vertices?;
    check_shape("mesh/vertices", &vertices, None, Some(dim))?;
    if let Some(i) = vertices.values.iter().position(|x| !x.is_finite()) {
        return Err(IoError::Contract(format!(
            "mesh/vertices: vertex {} has a coordinate that is not a finite number",
            i / dim as usize
        )));
    }
    let v = vertices.shape[0];
    let cells = cells?;
    check_shape("mesh/cells", &cells, None, Some(dim + 1))?;
    let n = cells.shape[0];
    let element = element?;
    check_shape("mesh/element", &element, Some(n), None)?;
    let cells = indices("mesh/cells", cells.values, v, "vertices")?;
    let mut cell_tags_read = Vec::with_capacity(cell_tags.len());
    for ((name, path), tag) in cell_tags.iter().zip(&tag_paths).zip(tags) {
        let tag = tag?;
        check_shape(path, &tag, None, None)?;
        cell_tags_read.push(((*name).to_owned(), indices(path, tag.values, n, "cells")?));
    }
    let mut facet_tags_read = Vec::with_capacity(facet_tags.len());
    for ((name, path), facet) in facet_tags.iter().zip(&facet_paths).zip(facets) {
        let facet = facet?;
        check_shape(path, &facet, None, Some(dim))?;
        let flat = indices(path, facet.values, v, "vertices")?;
        facet_tags_read.push(((*name).to_owned(), padded::<3>(&flat, dim as usize)));
    }
    let d = dim as usize;
    Ok(FemMesh {
        dim: meta.dimension as u8,
        vertices: vertices
            .values
            .chunks_exact(d)
            .map(|p| [p[0], p[1], if d == 3 { p[2] } else { 0.0 }])
            .collect(),
        cells: padded::<4>(&cells, d + 1),
        element: element.values,
        cell_tags: cell_tags_read,
        facet_tags: facet_tags_read,
    })
}
