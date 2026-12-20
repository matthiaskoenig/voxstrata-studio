//! Pressure lines: the iso-lines of a field on a slice at round levels of its range.

use voxstrata_data::TagKind;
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

/// The outlines of the boundary tags on a slice, by tag (bit `k`: `kinds[k]`), in the world
/// (um): where the field ends, between a voxel of `domain` (1) and one outside it (0, or past
/// the grid's side), the tag taken from the voxel on its own side (a
/// [`TagKind::BoundaryOutside`] from the voxel outside, a [`TagKind::BoundaryInside`] from the
/// one inside; the outside's first, then the lowest bit) among the bits of `shown`; marching
/// squares between the voxels' centres, as the pressure lines are. A region tag has none.
/// `tags` holds each voxel's bits on the same plane.
pub fn tag_outlines(
    tags: &SliceValues,
    domain: &SliceValues,
    kinds: &[TagKind],
    shown: u32,
) -> Vec<Vec<[[f32; 3]; 2]>> {
    let mut out = vec![Vec::new(); kinds.len()];
    let (w, h) = (domain.width as i64, domain.height as i64);
    if tags.width != domain.width || tags.height != domain.height {
        return out;
    }
    let of_kind = |kind: TagKind| {
        (0..kinds.len().min(32))
            .filter(|&k| kinds[k] == kind && shown & (1 << k) != 0)
            .fold(0u32, |m, k| m | 1 << k)
    };
    let (outside, inside) = (
        of_kind(TagKind::BoundaryOutside),
        of_kind(TagKind::BoundaryInside),
    );
    if outside | inside == 0 {
        return out;
    }
    // a voxel's domain and bits, past the grid's side outside the domain and of no tag
    let at = |i: i64, j: i64| -> (bool, u32) {
        if i < 0 || j < 0 || i >= w || j >= h {
            return (false, 0);
        }
        let n = (i + w * j) as usize;
        let d = domain.values[n];
        let t = tags.values[n];
        (
            d.is_finite() && d >= 0.5,
            if t.is_finite() { t as u32 } else { 0 },
        )
    };
    // the tag of the border between voxels `a` and `b` (one in the domain, the other not)
    let tag_of = |a: (bool, u32), b: (bool, u32)| -> Option<usize> {
        let (inner, outer) = if a.0 { (a.1, b.1) } else { (b.1, a.1) };
        let bits = if outer & outside != 0 {
            outer & outside
        } else {
            inner & inside
        };
        (bits != 0).then(|| bits.trailing_zeros() as usize)
    };
    let point = |x: f64, y: f64| slice_point(domain, x, y);
    // each square between four voxels' centres, a ring of squares past the grid's side too
    for j in -1..h {
        for i in -1..w {
            let c = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
            let corner = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            // the sides of the square the border crosses, at their middles, with their tags
            let mut crossings = Vec::new();
            for s in 0..4 {
                let (a, b) = (c[s], c[(s + 1) % 4]);
                if a.0 != b.0 {
                    let (p, q) = (corner[s], corner[(s + 1) % 4]);
                    let mid = (0.5 * (p.0 + q.0) as f64, 0.5 * (p.1 + q.1) as f64);
                    crossings.push((s, mid, tag_of(a, b)));
                }
            }
            // two crossings: one segment; four (a saddle): the domain's corners kept apart
            let pairs: Vec<(usize, usize)> = match crossings.len() {
                2 => vec![(0, 1)],
                4 if c[0].0 => vec![(0, 3), (1, 2)],
                4 => vec![(0, 1), (2, 3)],
                _ => Vec::new(),
            };
            for (m, n) in pairs {
                let (a, b) = (crossings[m], crossings[n]);
                // each half from a side's middle takes that side's tag
                let centre = (0.5 * (a.1.0 + b.1.0), 0.5 * (a.1.1 + b.1.1));
                for (end, tag) in [(a.1, a.2), (b.1, b.2)] {
                    if let Some(k) = tag {
                        out[k].push([point(end.0, end.1), point(centre.0, centre.1)]);
                    }
                }
            }
        }
    }
    out
}

/// The point at (`x`, `y`) voxels from the first voxel's centre of `slice`, in the world.
fn slice_point(slice: &SliceValues, x: f64, y: f64) -> [f32; 3] {
    slice.point(x, y).to_array()
}
