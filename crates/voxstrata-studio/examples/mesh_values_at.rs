//! The values the native reader finds on a mesh at a point, per time: what the web build's E2E
//! (`cargo xtask web-e2e`) compares the probe and a pinned point's course on a mesh with.
//!
//! `mesh_values_at <store> <variable> <x> <y> <z> <error>` (the point in um, picked on the mesh
//! with the pick's error in um: read within it, as the probe reads it) prints a JSON array with
//! a value per output time written (null where there is none).

use std::sync::Arc;

use voxstrata_data::mesh::{Locator, MeshSource};
use voxstrata_doc::present::{PointsWant, read_points};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::zarr3::FsStore;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [store, variable, x, y, z, error] = args.as_slice() else {
        return Err("usage: mesh_values_at <store> <variable> <x> <y> <z> <error>".to_owned());
    };
    let at = [x, y, z].map(|v| v.parse::<f64>().unwrap_or(f64::NAN));
    let error = error
        .parse::<f64>()
        .map_err(|e| format!("the error {error}: {e}"))?;
    let source = pollster::block_on(Result4Store::open(Arc::new(FsStore::new(store))))
        .map_err(|e| format!("{store}: {e}"))?;
    let var = source
        .variables()
        .into_iter()
        .find(|v| v.name == *variable)
        .ok_or_else(|| format!("the store has no variable {variable}"))?;
    let locator = Locator::new(&source.mesh());
    let values: Vec<Option<f64>> = (0..source.written())
        .map(|time| {
            let want = PointsWant {
                vars: vec![var.key()],
                time,
                points: vec![at],
                velocity: false,
                picked: vec![Some(error)],
            };
            pollster::block_on(read_points(&locator, &source, &want))
                .ok()
                .and_then(|read| read.values.into_iter().next())
                .and_then(Result::ok)
                .and_then(|v| v.first().copied().flatten())
        })
        .collect();
    println!(
        "{}",
        serde_json::to_string(&values).map_err(|e| e.to_string())?
    );
    Ok(())
}
