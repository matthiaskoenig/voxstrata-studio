//! The vessel graphs of a geometry store: `graphs/<source>.<tree>/nodes/position`,
//! `.../edges/nodes` and `.../edges/radius_um`.

use super::{Listing, check_shape, whole_f64, whole_u64};
use crate::IoError;
use crate::zarr3::Store;

/// A vessel graph (a tree): its nodes and the edges between them, um.
#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    /// Its id, `<source>.<tree>`.
    pub id: String,
    /// The id of the source it was imported from.
    pub source: String,
    /// The tree it is (`A`, `P`, `V` or `B`; none for a graph of no tree).
    pub tree: Option<String>,
    /// The position of each node, um.
    pub positions: Vec<[f64; 3]>,
    /// The two nodes of each edge.
    pub edges: Vec<[u32; 2]>,
    /// The lumen radius of each edge, um.
    pub radius_um: Vec<f64>,
}

/// The graph `id` of the listing.
pub(super) async fn read(store: &dyn Store, listing: &Listing, id: &str) -> Result<Graph, IoError> {
    let group = format!("graphs/{id}");
    let attributes = listing.attributes(&group)?;
    let source = attributes["source"].as_str().unwrap_or_default().to_owned();
    let tree = attributes["tree"].as_str().map(str::to_owned);
    let (position, nodes, radius) = (
        format!("{group}/nodes/position"),
        format!("{group}/edges/nodes"),
        format!("{group}/edges/radius_um"),
    );
    let (positions, edges, radius_um) = futures_util::future::join3(
        whole_f64(store, listing, &position),
        whole_u64(store, listing, &nodes),
        whole_f64(store, listing, &radius),
    )
    .await;
    let (shape, positions) = positions?;
    check_shape(&position, &shape, &[None, Some(3)])?;
    let n = shape[0];
    let (shape, edges) = edges?;
    check_shape(&nodes, &shape, &[None, Some(2)])?;
    let e = shape[0];
    let (shape, radius_um) = radius_um?;
    check_shape(&radius, &shape, &[Some(e)])?;
    if let Some(bad) = edges.iter().find(|&&v| v >= n) {
        return Err(IoError::Contract(format!(
            "The geometry store's array {nodes} holds the node {bad}, past its {n} nodes."
        )));
    }
    Ok(Graph {
        id: id.to_owned(),
        source,
        tree,
        positions: positions.as_chunks::<3>().0.to_vec(),
        edges: edges
            .as_chunks::<2>()
            .0
            .iter()
            .map(|e| [e[0] as u32, e[1] as u32])
            .collect(),
        radius_um,
    })
}
