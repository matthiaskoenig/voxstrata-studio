//! The vessel pieces of a result store (`vessels/*`) and, in result/5, the concentrations in
//! their lumen.

use std::sync::Arc;

use voxstrata_data::DataError;

use super::movie::Axis;
use crate::IoError;
use crate::zarr3::{Array, Store, metadata_if_any};

/// The pieces of the vessel trees: a piece runs from `start` (towards its tree's root) to `end`,
/// in um.
pub struct Vessels {
    /// The end of each piece towards its tree's root in um.
    pub start: Vec<[f32; 3]>,
    /// The other end of each piece in um.
    pub end: Vec<[f32; 3]>,
    /// The radius of each piece in um.
    pub radius: Vec<f32>,
    /// The tree of each piece: an index into `trees`.
    pub tree: Vec<u16>,
    /// The flow into each piece from the side of its tree's root in um^3/s (negative towards the
    /// root; NaN where the run does not simulate the trees, and in result/4).
    pub flow: Vec<f32>,
    /// The letters of the trees (`A`, `P`, `V`, `B`).
    pub trees: Vec<String>,
    store: Arc<dyn Store>,
    /// The times of the store and how many are written, where the store keeps the flow and the
    /// concentrations in the lumen (result/5).
    axis: Option<Arc<Axis>>,
}

impl std::fmt::Debug for Vessels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vessels")
            .field("pieces", &self.radius.len())
            .field("trees", &self.trees)
            .finish()
    }
}

/// Every element of the array `name` of the group `vessels`, as `f64`.
async fn all(store: &dyn Store, name: &str) -> Result<Vec<f64>, DataError> {
    let array = Array::open(store, &format!("vessels/{name}")).await?;
    let shape = array.shape().to_vec();
    if shape.contains(&0) {
        return Ok(Vec::new());
    }
    array
        .read_region_f64(store, &vec![0; shape.len()], &shape)
        .await
}

fn points(values: &[f64]) -> Vec<[f32; 3]> {
    values
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| p.map(|v| v as f32))
        .collect()
}

impl Vessels {
    /// The vessels of `store`; `None` for a store without them. With the times `axis` of the
    /// store (result/5) the store keeps the flow and the concentrations in the lumen too.
    pub(crate) async fn open(
        store: Arc<dyn Store>,
        axis: Option<Arc<Axis>>,
    ) -> Result<Option<Vessels>, IoError> {
        let lumen = axis.is_some();
        let Some(group) = metadata_if_any(store.as_ref(), "vessels").await? else {
            return Ok(None);
        };
        let trees = group["attributes"]["trees"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|t| t.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let s = store.as_ref();
        let (start, end, radius, tree, flow) = futures_util::future::join5(
            all(s, "start"),
            all(s, "end"),
            all(s, "radius"),
            all(s, "tree"),
            async {
                if lumen {
                    all(s, "flow").await
                } else {
                    Ok(Vec::new())
                }
            },
        )
        .await;
        let radius = radius?;
        let flow = if lumen {
            flow?
        } else {
            vec![f64::NAN; radius.len()]
        };
        let vessels = Vessels {
            start: points(&start?),
            end: points(&end?),
            radius: radius.into_iter().map(|r| r as f32).collect(),
            tree: tree?.into_iter().map(|t| t as u16).collect(),
            flow: flow.into_iter().map(|f| f as f32).collect(),
            trees,
            store,
            axis,
        };
        let n = vessels.radius.len();
        if [
            vessels.start.len(),
            vessels.end.len(),
            vessels.tree.len(),
            vessels.flow.len(),
        ]
        .iter()
        .any(|&m| m != n)
        {
            return Err(IoError::Contract(format!(
                "the vessels: the arrays of the {n} pieces differ in length"
            )));
        }
        Ok(Some(vessels))
    }

    /// The concentration of field `field` in the lumen of each piece at time index `time`
    /// (result/5; a result/4 store keeps none). The store keeps them at its output times: at a
    /// movie time between two they are those of the output time before it.
    pub async fn lumen(&self, field: &str, time: u32) -> Result<Vec<f32>, IoError> {
        let Some(axis) = &self.axis else {
            return Err(IoError::Contract(
                "the store keeps no concentrations in the vessels".to_owned(),
            ));
        };
        let output = axis.mark(time).and_then(|mark| mark.output);
        let Some(time) = output.filter(|_| time < axis.written()) else {
            return Err(DataError::NotWritten.into());
        };
        let n = self.radius.len() as u64;
        if n == 0 {
            return Ok(Vec::new());
        }
        let s = self.store.as_ref();
        let array = Array::open(s, &format!("vessels/{field}")).await?;
        let t = u64::from(time);
        Ok(array.read_region(s, &[t, 0], &[t + 1, n]).await?)
    }
}
