//! How long the probe takes to find the cell under a point ([`Locator::locate`]): on the mesh of
//! a store, and on a mesh refined strongly towards a corner, where one bucket of the locator's
//! uniform grid holds very many cells. What `docs/results/m2-performance.md` records.
//!
//! `cargo run --release -p voxstrata-studio --example locate_time -- [<store> ...]` prints a line
//! of JSON per mesh: its cells, the time to make the locator, the most cells in a bucket, and
//! the time of a point at the middle of each of 20000 cells taken evenly, us.

use std::sync::Arc;
use std::time::Instant;

use voxstrata_data::mesh::{FemMesh, Locator, MeshSource};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::zarr3::FsStore;

/// How many points are located.
const POINTS: usize = 20_000;

/// A cube of 1 mm in `n`^3 boxes of six tetrahedra, their edges growing from the corner at 0 by
/// `ratio` from the first to the last.
fn refined(n: u32, ratio: f64) -> FemMesh {
    let q = ratio.powf(1.0 / f64::from(n - 1));
    let at = |i: u32| 1000.0 * (q.powi(i as i32) - 1.0) / (q.powi(n as i32) - 1.0);
    let index = |c: [u32; 3]| c[0] + (n + 1) * (c[1] + (n + 1) * c[2]);
    let mut vertices = Vec::new();
    let mut cells = Vec::new();
    let mut element = Vec::new();
    for k in 0..=n {
        for j in 0..=n {
            for i in 0..=n {
                vertices.push([at(i), at(j), at(k)]);
                if i == n || j == n || k == n {
                    continue;
                }
                for (path, turned) in [
                    ([0, 1, 2], false),
                    ([0, 2, 1], true),
                    ([1, 0, 2], true),
                    ([1, 2, 0], false),
                    ([2, 0, 1], false),
                    ([2, 1, 0], true),
                ] {
                    let mut c = [i, j, k];
                    let mut cell = [index(c); 4];
                    for (s, axis) in path.into_iter().enumerate() {
                        c[axis] += 1;
                        cell[s + 1] = index(c);
                    }
                    if turned {
                        cell.swap(2, 3);
                    }
                    cells.push(cell);
                    element.push(u64::from(i + n * (j + n * k)));
                }
            }
        }
    }
    FemMesh {
        dim: 3,
        vertices,
        cells,
        element,
        cell_tags: Vec::new(),
        facet_tags: Vec::new(),
    }
}

fn measure(name: &str, mesh: &FemMesh) {
    let start = Instant::now();
    let locator = Locator::new(mesh);
    let made = start.elapsed().as_secs_f64();
    let step = (mesh.cells.len() / POINTS).max(1);
    let (mut times, mut most) = (Vec::new(), 0);
    for (i, cell) in mesh.cells.iter().enumerate().step_by(step) {
        let corners = if mesh.dim == 3 { 4 } else { 3 };
        let mut p = [0.0; 3];
        for &v in &cell[..corners] {
            for (x, y) in p.iter_mut().zip(mesh.vertices[v as usize]) {
                *x += y / corners as f64;
            }
        }
        if let Some(bucket) = locator.grid().bucket(p) {
            most = most.max(locator.grid().cells_of(bucket).len());
        }
        let start = Instant::now();
        let found = locator.locate(p);
        times.push(start.elapsed().as_secs_f64() * 1e6);
        assert_eq!(found.map(|f| f.0), Some(i as u32), "{name}: the cell {i}");
    }
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
    println!(
        "{}",
        serde_json::json!({
            "mesh": name,
            "cells": mesh.cells.len(),
            "locator_s": made,
            "points": times.len(),
            "most_cells_in_a_bucket": most,
            "locate_us": { "p50": at(0.5), "p90": at(0.9), "p99": at(0.99), "max": at(1.0) },
        })
    );
}

fn main() -> Result<(), String> {
    for store in std::env::args().skip(1) {
        let source = pollster::block_on(Result4Store::open(Arc::new(FsStore::new(&store))))
            .map_err(|e| format!("{store}: {e}"))?;
        measure(&store, &source.mesh());
    }
    measure("uniform", &refined(45, 1.0 + 1e-9));
    measure("refined 100 : 1", &refined(45, 100.0));
    measure("refined 10000 : 1", &refined(45, 10_000.0));
    Ok(())
}
