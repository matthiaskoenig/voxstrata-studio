//! Pressure lines: the iso-lines of a field on a slice at round levels of its range.

use voxstrata_kernels::contour_lines;

use crate::slice::SliceValues;

/// About this many levels are drawn.
pub const PRESSURE_LEVELS: usize = 10;

/// Within this share of a range's span a level counts as on its bound (and is left out).
const TOL: f64 = 1e-6;

/// The multiples of a power of ten a step may be.
const NICE: [f64; 4] = [1.0, 2.0, 2.5, 5.0];

/// About [`PRESSURE_LEVELS`] round levels strictly inside `lo` to `hi` and their step: the
/// multiples of a step of 1, 2, 2.5 or 5 times a power of ten, the one whose count of levels is
/// nearest (the fewer on a tie); none for a range of one value (voxstrata-viewer's
/// `niceLevels`).
pub fn pressure_levels(lo: f64, hi: f64) -> (f64, Vec<f64>) {
    let span = hi - lo;
    if (span.is_nan() || span <= 0.0) || !span.is_finite() {
        return (0.0, Vec::new());
    }
    let n = PRESSURE_LEVELS as f64;
    let tol = TOL * span;
    let decade = 10f64.powf((span / n).log10().floor());
    let mut best: Option<(f64, Vec<f64>)> = None;
    for scale in [decade / 10.0, decade, decade * 10.0] {
        for nice in NICE {
            let step = round12(nice * scale);
            let mut levels = Vec::new();
            let mut k = ((lo + tol) / step).ceil();
            while k * step < hi - tol {
                let level = round12(k * step);
                if level > lo + tol {
                    levels.push(level);
                }
                k += 1.0;
            }
            let off = (levels.len() as f64 - n).abs();
            let better = match &best {
                None => true,
                Some((_, b)) => {
                    let best_off = (b.len() as f64 - n).abs();
                    off < best_off || (off == best_off && levels.len() < b.len())
                }
            };
            if better {
                best = Some((step, levels));
            }
        }
    }
    best.unwrap_or((span, Vec::new()))
}

/// `v` to 12 significant digits (a level of 0.1 steps is 0.3, not 0.30000000000000004).
fn round12(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let digits = 11 - v.abs().log10().floor() as i32;
    let f = 10f64.powi(digits);
    (v * f).round() / f
}

/// The segments of the lines of `slice` at `levels`, in the world (um), on its plane: marching
/// squares between the voxels' centres; none in a square with a voxel without a value beside it,
/// none inside a region of one value.
pub fn lines_on_slice(slice: &SliceValues, levels: &[f64]) -> Vec<[[f32; 3]; 2]> {
    let levels: Vec<f32> = levels.iter().map(|&l| l as f32).collect();
    contour_lines(&slice.values, slice.width, slice.height, &levels)
        .into_iter()
        .map(|[a, b]| [a, b].map(|p| slice.point(f64::from(p[0]), f64::from(p[1])).to_array()))
        .collect()
}
