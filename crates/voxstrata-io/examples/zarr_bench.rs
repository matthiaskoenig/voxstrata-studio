//! The pure-Rust Zarr reader against zarrs on a result store (spike c): every brick of one level
//! and time must match bit for bit; then the time to cut them, on one thread and on all.
//!
//! `cargo run --release -p voxstrata-io --example zarr_bench -- <store> <field> [--level L]
//! [--time T]`

use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;
use voxstrata_data::volume::BrickSource;
use voxstrata_io::result5::ResultStore;
use voxstrata_io::zarr3::FsStore;
use voxstrata_render::volume::BrickKey;

fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (store, field) = (args[0].clone(), args[1].clone());
    let flag = |name: &str, default: u32| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let (level, time) = (flag("--level", 0) as u8, flag("--time", 0));
    let result =
        pollster::block_on(ResultStore::open(Arc::new(FsStore::new(&store)))).expect("the store");
    let ours = pollster::block_on(result.field_zarr3(&field)).expect("the field");
    let zarrs = pollster::block_on(result.field(&field)).expect("the field");
    let g = ours.grid();
    let [bx, by, bz] = g.bricks(level.into());
    let keys: Vec<BrickKey> = (0..bz)
        .flat_map(|z| (0..by).flat_map(move |y| (0..bx).map(move |x| [x, y, z])))
        .map(|brick| BrickKey { time, level, brick })
        .collect();
    println!(
        "{store} {field}: level {level} ({:?} voxels), time {time}, {} bricks",
        g.level_dims(level.into()),
        keys.len()
    );
    let mismatches = keys
        .par_iter()
        .filter(|k| !same(&ours.brick(**k).unwrap(), &zarrs.brick(**k).unwrap()))
        .count();
    println!("bricks that differ: {mismatches}");
    let mib = keys.len() as f64; // a brick is 64^3 f32 = 1 MiB
    let measure = |name: &str, source: &dyn BrickSource, reset: &dyn Fn()| {
        reset();
        let t = Instant::now();
        for k in &keys {
            std::hint::black_box(source.brick(*k).unwrap());
        }
        let one = t.elapsed().as_secs_f64();
        reset();
        let t = Instant::now();
        keys.par_iter().for_each(|k| {
            std::hint::black_box(source.brick(*k).unwrap());
        });
        let all = t.elapsed().as_secs_f64();
        println!(
            "{name:>8}: {:6.2} ms/brick, {:7.0} MiB/s on one thread; {:7.0} MiB/s on {} threads",
            one * 1000.0 / keys.len() as f64,
            mib / one,
            mib / all,
            rayon::current_num_threads()
        );
    };
    // every measurement starts with an empty chunk cache
    let ours = ours.as_ref();
    let cache = |bytes: usize| move || ours.set_chunk_cache(bytes);
    for _ in 0..2 {
        measure(
            "ours",
            ours,
            &cache(voxstrata_io::zarr3::DEFAULT_CHUNK_CACHE),
        );
        measure("no cache", ours, &cache(0));
        measure("zarrs", zarrs.as_ref(), &|| {});
    }
}
