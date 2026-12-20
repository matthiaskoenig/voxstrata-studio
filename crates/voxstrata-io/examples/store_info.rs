//! Print what a result/5 store holds: its images, written times, vessels and totals.
//!
//! `cargo run --release -p voxstrata-io --example store_info -- <result.zarr>`

use std::sync::Arc;

use voxstrata_io::result5::ResultStore;
use voxstrata_io::zarr3::FsStore;

fn main() {
    let path = std::env::args().nth(1).expect("a store");
    let store = match pollster::block_on(ResultStore::open(Arc::new(FsStore::new(&path)))) {
        Ok(s) => s,
        Err(e) => {
            println!("{path}: {e}");
            return;
        }
    };
    let meta = store.meta();
    println!(
        "{path}: {:?} voxels of {} um, {} of {} times written",
        meta.grid.dims,
        meta.grid.voxel_um,
        store.written(),
        meta.times.len()
    );
    for image in store.images() {
        println!(
            "  {:?} {} ({}) [{}]",
            image.kind, image.name, image.long_name, image.units
        );
    }
    if let Some(v) = store.vessels() {
        println!(
            "  vessels: {} pieces of trees {:?}",
            v.radius.len(),
            v.trees
        );
    }
    match pollster::block_on(store.totals()) {
        Ok(Some(t)) => println!(
            "  totals: {} courses at {} times",
            t.series.len(),
            t.time.len()
        ),
        Ok(None) => println!("  no totals"),
        Err(e) => println!("  totals: {e}"),
    }
    match (store.provenance_json(), &meta.provenance) {
        (None, _) => println!("  record: none"),
        (Some(_), Some(_)) => println!("  record: read"),
        (Some(json), None) => {
            let e = serde_json::from_value::<contracts::Provenance>(json.clone()).unwrap_err();
            println!("  record: not read as the contract's: {e}");
        }
    }
}
