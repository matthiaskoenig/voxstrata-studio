//! The geometry stores `voxstrata import` writes, contract `geometry/1` (voxstrata
//! `docs/contracts.md`): the vessel graphs (`graphs/*`), the point sets (`points/*`), the polygon
//! sets (`polygons/*`) and the rasters (`rasters/*`) of a model's sources, in um, in the frame of
//! the model.
//!
//! The root lists every node below it in Zarr v3 inline consolidated metadata, so that a reader
//! which cannot list a directory (a browser) finds the whole store in one read. A store whose
//! listing is missing or disagrees with its nodes is refused, naming the node: every listed node
//! is read and compared, and on this machine's disk the nodes the listing leaves out are found
//! too. Everything is read when the store opens: the graphs, points and polygons are small (up to
//! about a million edges), and a raster is read whole once for its range of values.

mod graphs;
mod points;
mod polygons;
mod rasters;

use std::collections::BTreeMap;
use std::sync::Arc;

use contracts::{GEOMETRY_VERSION, GeometryAttrs, Slide};
use serde_json::Value;

pub use graphs::Graph;
pub use points::{PointData, PointSet};
pub use polygons::{Area, Chain, Polygons};
pub use rasters::{Raster, RasterBricks};

use crate::IoError;
use crate::zarr3::{Array, Store, metadata, metadata_if_any};

/// What every refusal of a store changed after it was written ends with.
const AGAIN: &str = "It was changed after it was written: import it again with voxstrata import.";

/// The refusal of a store without a listing of its nodes.
pub const NO_LISTING: &str = "The geometry store does not list its nodes in its root (Zarr's \
     inline consolidated metadata), so it cannot be read over HTTP. Import it again with \
     voxstrata import.";

/// A geometry/1 store, read whole.
#[derive(Debug)]
pub struct GeometryStore {
    attrs: GeometryAttrs,
    graphs: Vec<Graph>,
    points: Vec<PointSet>,
    polygons: Vec<Polygons>,
    rasters: Vec<Raster>,
}

/// The nodes the root lists, by their paths (no leading `/`), each its `zarr.json`.
pub(crate) struct Listing {
    nodes: BTreeMap<String, Value>,
}

impl Listing {
    /// The listing of the root `root` (its `zarr.json`); refused where it has none.
    fn of(root: &Value) -> Result<Listing, IoError> {
        let listing = &root["consolidated_metadata"];
        let nodes = match (listing["kind"].as_str(), listing["metadata"].as_object()) {
            (Some("inline"), Some(nodes)) => nodes,
            _ => return Err(IoError::Contract(NO_LISTING.to_owned())),
        };
        Ok(Listing {
            nodes: nodes.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        })
    }

    /// The groups right below `parent` (`graphs`): their names, in order.
    fn children(&self, parent: &str) -> Vec<String> {
        let prefix = format!("{parent}/");
        self.nodes
            .iter()
            .filter(|(path, meta)| {
                path.strip_prefix(&prefix)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
                    && meta["node_type"].as_str() == Some("group")
            })
            .map(|(path, _)| path[prefix.len()..].to_owned())
            .collect()
    }

    /// The arrays right below `parent`: their names, in order.
    fn arrays(&self, parent: &str) -> Vec<String> {
        let prefix = format!("{parent}/");
        self.nodes
            .iter()
            .filter(|(path, meta)| {
                path.strip_prefix(&prefix)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
                    && meta["node_type"].as_str() == Some("array")
            })
            .map(|(path, _)| path[prefix.len()..].to_owned())
            .collect()
    }

    /// The `zarr.json` of node `path`, which must be listed.
    fn node(&self, path: &str) -> Result<&Value, IoError> {
        self.nodes.get(path).ok_or_else(|| {
            IoError::Contract(format!(
                "The geometry store has no node {path}, which geometry/1 requires."
            ))
        })
    }

    /// The attributes of node `path`.
    fn attributes(&self, path: &str) -> Result<&Value, IoError> {
        Ok(&self.node(path)?["attributes"])
    }

    /// Check every listed node against the store: each is there and as listed; on this
    /// machine's disk, no node is left out.
    async fn check(&self, store: &dyn Store) -> Result<(), IoError> {
        let read = futures_util::future::join_all(
            self.nodes.keys().map(|path| metadata_if_any(store, path)),
        )
        .await;
        for ((path, listed), node) in self.nodes.iter().zip(read) {
            match node? {
                None => {
                    return Err(IoError::Contract(format!(
                        "The geometry store's root lists the node {path}, which the store does \
                         not hold. {AGAIN}"
                    )));
                }
                Some(node) if node != *listed => {
                    return Err(IoError::Contract(format!(
                        "The geometry store's node {path} is not as its root lists it. {AGAIN}"
                    )));
                }
                Some(_) => {}
            }
        }
        if let Some(dir) = store.local_dir() {
            let mut found = Vec::new();
            nodes_below(dir, "", &mut found);
            found.sort();
            if let Some(path) = found.iter().find(|p| !self.nodes.contains_key(p.as_str())) {
                return Err(IoError::Contract(format!(
                    "The geometry store holds the node {path}, which its root does not list. \
                     {AGAIN}"
                )));
            }
        }
        Ok(())
    }

    /// The array `path` as listed.
    fn array(&self, path: &str) -> Result<Array, IoError> {
        Ok(Array::from_metadata(path, self.node(path)?)?)
    }

    /// The units of array `path` (empty without them).
    fn units(&self, path: &str) -> String {
        self.nodes
            .get(path)
            .and_then(|m| m["attributes"]["units"].as_str())
            .unwrap_or_default()
            .to_owned()
    }
}

/// The paths of the nodes (directories holding a `zarr.json`) below `dir`, relative to the
/// store's root (`at`, the path of `dir`).
fn nodes_below(dir: &std::path::Path, at: &str, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if at.is_empty() {
            name
        } else {
            format!("{at}/{name}")
        };
        if entry.path().join("zarr.json").is_file() {
            found.push(path.clone());
            nodes_below(&entry.path(), &path, found);
        }
    }
}

/// An array read whole: its shape and its elements as `f64`, C order.
pub(crate) async fn whole_f64(
    store: &dyn Store,
    listing: &Listing,
    path: &str,
) -> Result<(Vec<u64>, Vec<f64>), IoError> {
    let array = listing.array(path)?;
    let shape = array.shape().to_vec();
    if shape.contains(&0) {
        return Ok((shape, Vec::new()));
    }
    let values = array
        .read_region_f64(store, &vec![0; shape.len()], &shape)
        .await?;
    Ok((shape, values))
}

/// An array of unsigned integers read whole: its shape and its elements, C order.
pub(crate) async fn whole_u64(
    store: &dyn Store,
    listing: &Listing,
    path: &str,
) -> Result<(Vec<u64>, Vec<u64>), IoError> {
    let array = listing.array(path)?;
    let shape = array.shape().to_vec();
    if shape.contains(&0) {
        return Ok((shape, Vec::new()));
    }
    let values = array
        .read_region_u64(store, &vec![0; shape.len()], &shape)
        .await?;
    Ok((shape, values))
}

/// Refuse array `path` of shape `shape` unless it is `expected` (`None`: any length there).
pub(crate) fn check_shape(
    path: &str,
    shape: &[u64],
    expected: &[Option<u64>],
) -> Result<(), IoError> {
    let fits = shape.len() == expected.len()
        && shape
            .iter()
            .zip(expected)
            .all(|(s, e)| e.is_none_or(|e| *s == e));
    if fits {
        return Ok(());
    }
    let said: Vec<String> = expected
        .iter()
        .map(|e| e.map_or("n".to_owned(), |e| e.to_string()))
        .collect();
    Err(IoError::Contract(format!(
        "The geometry store's array {path} has the shape {shape:?}; geometry/1 gives it [{}].",
        said.join(", ")
    )))
}

/// The names a code array `path` indexes (its attribute `key`), each code below their number.
pub(crate) fn names(
    listing: &Listing,
    path: &str,
    key: &str,
    codes: &[u64],
) -> Result<Vec<String>, IoError> {
    let names: Vec<String> = listing.attributes(path)?[key]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| n.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if let Some(bad) = codes.iter().find(|&&c| c >= names.len() as u64) {
        return Err(IoError::Contract(format!(
            "The geometry store's array {path} holds the code {bad}, past its {} names.",
            names.len()
        )));
    }
    Ok(names)
}

impl GeometryStore {
    /// Open the geometry/1 store `store`: its root attributes and its listing, checked against
    /// its nodes, then everything it holds.
    pub async fn open(store: Arc<dyn Store>) -> Result<GeometryStore, IoError> {
        let root = metadata(store.as_ref(), "").await?;
        GeometryStore::open_root(store, &root).await
    }

    /// The raster `id` of the geometry/1 store `store` and nothing else of it: its root (the
    /// attributes and the listing) and the raster's values. A worker which draws one raster of a
    /// store the window opened reads this, not the whole store again; the window checked the
    /// listing against the nodes.
    pub async fn open_raster(store: Arc<dyn Store>, id: &str) -> Result<Raster, IoError> {
        let root = metadata(store.as_ref(), "").await?;
        GeometryAttrs::from_value(root["attributes"]["voxstrata"].clone()).map_err(|e| {
            crate::refused(format!("the store is no {GEOMETRY_VERSION} store: {e}"))
        })?;
        let listing = Listing::of(&root)?;
        if listing.node(&format!("rasters/{id}")).is_err() {
            return Err(IoError::Contract(format!(
                "The geometry store has no raster {id}."
            )));
        }
        rasters::read(store.as_ref(), &listing, id).await
    }

    /// Open the geometry/1 store `store` whose root group `root` (its `zarr.json`) was read.
    pub(crate) async fn open_root(
        store: Arc<dyn Store>,
        root: &Value,
    ) -> Result<GeometryStore, IoError> {
        let attrs =
            GeometryAttrs::from_value(root["attributes"]["voxstrata"].clone()).map_err(|e| {
                crate::refused(format!("the store is no {GEOMETRY_VERSION} store: {e}"))
            })?;
        let listing = Listing::of(root)?;
        let s = store.as_ref();
        listing.check(s).await?;
        for group in ["graphs", "points", "polygons", "rasters"] {
            listing.node(group)?;
        }
        let graph_ids = listing.children("graphs");
        let point_ids = listing.children("points");
        let polygon_ids = listing.children("polygons");
        let raster_ids = listing.children("rasters");
        let (graphs, points, polygons, rasters) = futures_util::future::join4(
            futures_util::future::join_all(
                graph_ids.iter().map(|id| graphs::read(s, &listing, id)),
            ),
            futures_util::future::join_all(
                point_ids.iter().map(|id| points::read(s, &listing, id)),
            ),
            futures_util::future::join_all(
                polygon_ids.iter().map(|id| polygons::read(s, &listing, id)),
            ),
            futures_util::future::join_all(
                raster_ids.iter().map(|id| rasters::read(s, &listing, id)),
            ),
        )
        .await;
        Ok(GeometryStore {
            attrs,
            graphs: graphs.into_iter().collect::<Result<_, _>>()?,
            points: points.into_iter().collect::<Result<_, _>>()?,
            polygons: polygons.into_iter().collect::<Result<_, _>>()?,
            rasters: rasters.into_iter().collect::<Result<_, _>>()?,
        })
    }

    /// The root attributes.
    pub fn attrs(&self) -> &GeometryAttrs {
        &self.attrs
    }

    /// The dimension of the model the store was imported for (2 or 3).
    pub fn dimension(&self) -> u8 {
        self.attrs.dimension
    }

    /// The lower and upper corners of everything in the store, um (z 0 in 2D).
    pub fn bounds_um(&self) -> [[f64; 3]; 2] {
        self.attrs.bounds_um
    }

    /// The slide whose level-0 pixel frame times its `um_per_px` the store's um are (none: the
    /// model has no slide).
    pub fn frame_slide(&self) -> Option<&Slide> {
        self.attrs.frame.slide.as_ref()
    }

    /// The vessel graphs, by their ids (`<source>.<tree>`).
    pub fn graphs(&self) -> &[Graph] {
        &self.graphs
    }

    /// The point sets, by their ids.
    pub fn points(&self) -> &[PointSet] {
        &self.points
    }

    /// The polygon sets, by their ids.
    pub fn polygons(&self) -> &[Polygons] {
        &self.polygons
    }

    /// The rasters, by their ids.
    pub fn rasters(&self) -> &[Raster] {
        &self.rasters
    }

    /// The raster `id`.
    pub fn raster(&self, id: &str) -> Option<&Raster> {
        self.rasters.iter().find(|r| r.id == id)
    }
}
