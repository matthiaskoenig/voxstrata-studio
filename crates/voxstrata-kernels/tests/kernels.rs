//! The kernels on the CPU and the GPU: brick statistics, log histograms, marching cubes and
//! contours.

use voxstrata_kernels::{
    BrickStats, Kernels, TriMesh, brick_stats, contour_lines, log_histogram, marching_cubes,
};
use voxstrata_render::Gpu;
use voxstrata_render::volume::BRICK;

/// A brick of `f(i, j, k)` at texel (i, j, k).
fn brick(f: impl Fn(u32, u32, u32) -> f32) -> Vec<f32> {
    let mut out = Vec::with_capacity((BRICK * BRICK * BRICK) as usize);
    for k in 0..BRICK {
        for j in 0..BRICK {
            for i in 0..BRICK {
                out.push(f(i, j, k));
            }
        }
    }
    out
}

fn gpu() -> Gpu {
    pollster::block_on(Gpu::headless()).expect("a GPU (llvmpipe in CI)")
}

#[test]
fn gpu_brick_stats_equal_the_cpu_ones() {
    let f = |i: u32, j: u32, k: u32| i as f32 - 0.25 * j as f32 + 1e-3 * k as f32;
    let ramp = brick(f);
    let empty = brick(|_, _, _| f32::NAN);
    let one = brick(|i, j, k| {
        if (i, j, k) == (40, 3, 63) {
            -7.5
        } else {
            f32::NAN
        }
    });
    let cpu: Vec<BrickStats> = [&ramp, &empty, &one]
        .iter()
        .map(|b| brick_stats(b))
        .collect();
    assert_eq!(cpu[0].finite, BRICK * BRICK * BRICK);
    assert_eq!(cpu[0].occupancy, [u64::MAX; 8]);
    assert_eq!((cpu[0].min, cpu[0].max), (f(0, 63, 0), f(63, 0, 63)));
    assert_eq!(cpu[1].finite, 0);
    assert_eq!(cpu[1].occupancy, [0; 8]);
    assert_eq!((cpu[2].min, cpu[2].max, cpu[2].finite), (-7.5, -7.5, 1));
    // block (5, 0, 7): bit 5 + 8 * (0 + 8 * 7) = 453, of word 7
    assert_eq!(cpu[2].occupancy, [0, 0, 0, 0, 0, 0, 0, 1 << (453 - 448)]);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let on_gpu = pollster::block_on(kernels.brick_stats(&gpu, &[&ramp, &empty, &one]));
    assert_eq!(on_gpu, cpu);
}

/// The triangles of `mesh`, each as its three corners, in the mesh's order (the GPU emits them in
/// the CPU's order: sorting would let corners a rounding apart swap neighbouring triangles).
fn triangles(mesh: &TriMesh) -> Vec<[[f32; 3]; 3]> {
    mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [0, 1, 2].map(|c| mesh.positions[t[c] as usize]))
        .collect()
}

#[test]
fn iso_of_a_linear_field_is_its_plane() {
    let field = brick(|i, _, _| i as f32);
    let mesh = marching_cubes(&field, [0.0; 3], 1.0, 10.5);
    assert!(
        mesh.positions.iter().all(|p| (p[0] - 10.5).abs() < 1e-5),
        "every vertex on the plane"
    );
    // the core's cells: those from texel 1 to 62 along each axis
    assert_eq!(mesh.indices.len() / 3, 2 * 62 * 62);
    assert_eq!(mesh.normals.len(), mesh.positions.len());
    for n in &mesh.normals {
        assert!((n[0] + 1.0).abs() < 1e-5, "against the gradient: {n:?}");
    }
    // in world units
    let mesh = marching_cubes(&field, [100.0, 0.0, -5.0], 2.0, 10.5);
    assert!(mesh.positions.iter().all(|p| (p[0] - 121.0).abs() < 1e-4));
}

#[test]
fn no_iso_surface_crosses_voxels_without_tissue() {
    // a sphere of radius 20 about (32, 32, 32), no tissue at z > 32
    let field = brick(|i, j, k| {
        if k > 32 {
            f32::NAN
        } else {
            let d = [i, j, k].map(|c| c as f32 - 32.0);
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        }
    });
    let mesh = marching_cubes(&field, [0.0; 3], 1.0, 20.0);
    assert!(!mesh.indices.is_empty());
    assert!(
        mesh.positions.iter().all(|p| p[2] <= 32.0),
        "none in the NaN half"
    );
    for p in &mesh.positions {
        let r = p.map(|c| c - 32.0);
        let r = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
        assert!((r - 20.0).abs() < 0.1, "on the sphere: {r}");
    }
}

#[test]
fn every_edge_of_a_closed_surface_has_two_triangles() {
    // a sphere inside the core: closed, so watertight where the tables agree across faces
    let field = brick(|i, j, k| {
        let d = [i as f32 - 30.3, j as f32 - 31.7, k as f32 - 29.9];
        (d[0] * d[0] + d[1] * d[1] + 0.5 * d[2] * d[2]).sqrt() + 0.3 * (i as f32 * 0.7).sin()
    });
    let mesh = marching_cubes(&field, [0.0; 3], 1.0, 12.0);
    let key = |p: [f32; 3]| p.map(|c| (c * 1e4).round() as i64);
    let mut edges = std::collections::HashMap::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (
                key(mesh.positions[a as usize]),
                key(mesh.positions[b as usize]),
            );
            if a != b {
                *edges
                    .entry(if a < b { (a, b) } else { (b, a) })
                    .or_insert(0) += 1;
            }
        }
    }
    let open = edges.values().filter(|&&n| n != 2).count();
    assert_eq!(open, 0, "of {} edges", edges.len());
}

#[test]
fn gpu_marching_cubes_gives_the_cpu_triangles() {
    let field = brick(|i, j, k| {
        if i < 3 && j > 60 {
            f32::NAN
        } else {
            let d = [i as f32 - 20.0, j as f32 - 41.0, k as f32 - 33.0];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() + (j as f32 * 0.3).cos()
        }
    });
    let cpu = marching_cubes(&field, [5.0, 6.0, 7.0], 0.5, 15.5);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let on_gpu =
        pollster::block_on(kernels.marching_cubes(&gpu, &field, [5.0, 6.0, 7.0], 0.5, 15.5));
    let (a, b) = (triangles(&cpu), triangles(&on_gpu));
    assert!(!a.is_empty());
    assert_eq!(a.len(), b.len());
    for (s, t) in a.iter().zip(&b) {
        for c in 0..3 {
            for x in 0..3 {
                assert!((s[c][x] - t[c][x]).abs() < 1e-5, "{s:?} against {t:?}");
            }
        }
    }
}

#[test]
fn contours_of_a_ramp_are_straight_lines_at_their_levels() {
    let (w, h) = (20u32, 12u32);
    let values: Vec<f32> = (0..h).flat_map(|_| (0..w).map(|x| x as f32)).collect();
    let lines = contour_lines(&values, w, h, &[2.5, 7.25]);
    assert_eq!(
        lines.len() as u32,
        2 * (h - 1),
        "a segment per cell row and level"
    );
    for [a, b] in &lines {
        assert_eq!(a[0], b[0], "vertical");
        assert!(a[0] == 2.5 || a[0] == 7.25, "{a:?}");
        assert_eq!((a[1] - b[1]).abs(), 1.0, "a cell high");
    }
    // a cell with a NaN corner draws nothing
    let mut holed = values.clone();
    holed[(3 + w * 5) as usize] = f32::NAN;
    assert_eq!(contour_lines(&holed, w, h, &[2.5]).len() as u32, h - 1 - 2);
}

#[test]
fn the_bulk_low_end_ignores_a_far_outlier() {
    let n = 1_000_000;
    let mut values: Vec<f32> = (0..n).map(|i| 1.0 + 9.0 * i as f32 / n as f32).collect();
    values.push(2e-12);
    values.extend([0.0, -3.0, f32::NAN]);
    let h = log_histogram(&values, 10);
    assert_eq!((h.zeros, h.nan), (2, 1));
    assert_eq!(h.decades, [-12.0, 1.0]);
    assert_eq!(h.counts.len(), 130);
    assert_eq!(h.counts.iter().sum::<u32>(), n + 1);
    let low = h.bulk_low(0.01);
    assert!((1.0..1.3).contains(&low), "{low}");
}

#[test]
fn a_quantile_of_a_log_histogram_lies_where_its_values_are() {
    // 10^-6 to 10^0 evenly in log
    let values: Vec<f32> = (0..=6000)
        .map(|i| 10f32.powf(-6.0 + i as f32 / 1000.0))
        .collect();
    let h = log_histogram(&values, 10);
    for (q, want) in [(0.0, -6.0), (0.5, -3.0), (0.05, -5.7), (1.0, 0.0)] {
        let got = h.quantile(q).expect("a quantile").log10();
        assert!((got - want).abs() < 0.11, "{q}: {got} against {want}");
    }
    assert_eq!(log_histogram(&[0.0, f32::NAN], 10).quantile(0.5), None);
}
