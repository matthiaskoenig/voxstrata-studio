//! Statistics of bricks and of values: the range and occupancy of a brick, and a histogram over
//! decades for log scales.

use voxstrata_render::volume::BRICK;

/// The edge of an occupancy block in texels: a brick holds 8^3 of them.
pub const BLOCK: u32 = 8;

/// What a brick holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrickStats {
    /// The least finite value (+inf without one).
    pub min: f32,
    /// The greatest finite value (-inf without one).
    pub max: f32,
    /// The number of finite texels.
    pub finite: u32,
    /// A bit per block of 8^3 texels which holds a finite value: block (bx, by, bz) is bit
    /// `bx + 8 * (by + 8 * bz)`, bit `b % 64` of word `b / 64`.
    pub occupancy: [u64; 8],
}

impl BrickStats {
    /// The statistics of no value.
    pub fn empty() -> BrickStats {
        BrickStats {
            min: f32::INFINITY,
            max: f32::NEG_INFINITY,
            finite: 0,
            occupancy: [0; 8],
        }
    }
}

/// The statistics of a brick of [`BRICK`]^3 texels, x fastest.
pub fn brick_stats(texels: &[f32]) -> BrickStats {
    let mut s = BrickStats::empty();
    let blocks = BRICK / BLOCK;
    for (t, &v) in texels.iter().enumerate() {
        if !v.is_finite() {
            continue;
        }
        let t = t as u32;
        let [x, y, z] = [t % BRICK, (t / BRICK) % BRICK, t / (BRICK * BRICK)];
        let b = x / BLOCK + blocks * (y / BLOCK + blocks * (z / BLOCK));
        s.occupancy[(b / 64) as usize] |= 1 << (b % 64);
        s.min = s.min.min(v);
        s.max = s.max.max(v);
        s.finite += 1;
    }
    s
}

/// A histogram of positive values over decades.
#[derive(Clone, Debug, PartialEq)]
pub struct LogHistogram {
    /// The decades spanned, as powers of 10: from `10^decades[0]` to `10^decades[1]`.
    pub decades: [f64; 2],
    /// The values per bin, `bins_per_decade` bins of equal width in log10 per decade.
    pub counts: Vec<u32>,
    /// The values at or below 0, which a log scale cannot show.
    pub zeros: u32,
    /// The values which are not finite.
    pub nan: u32,
}

/// The histogram of `values` over the decades of its positive values, `bins_per_decade` (at
/// least 1) bins per decade.
pub fn log_histogram(values: &[f32], bins_per_decade: u32) -> LogHistogram {
    let bins_per_decade = bins_per_decade.max(1);
    let (mut zeros, mut nan) = (0, 0);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &v in values {
        if !v.is_finite() {
            nan += 1;
        } else if v <= 0.0 {
            zeros += 1;
        } else {
            let l = f64::from(v).log10();
            lo = lo.min(l);
            hi = hi.max(l);
        }
    }
    if lo > hi {
        return LogHistogram {
            decades: [0.0, 0.0],
            counts: Vec::new(),
            zeros,
            nan,
        };
    }
    let decades = [lo.floor(), hi.ceil().max(lo.floor() + 1.0)];
    let bins = ((decades[1] - decades[0]) as u32 * bins_per_decade) as usize;
    let mut counts = vec![0u32; bins];
    let per = f64::from(bins_per_decade);
    for &v in values {
        if v.is_finite() && v > 0.0 {
            let bin = ((f64::from(v).log10() - decades[0]) * per).floor() as usize;
            counts[bin.min(bins - 1)] += 1;
        }
    }
    LogHistogram {
        decades,
        counts,
        zeros,
        nan,
    }
}

impl LogHistogram {
    /// The value at fraction `q` (0 to 1) of the positive values, between the edges of its bin
    /// evenly in log; none without a positive value.
    pub fn quantile(&self, q: f64) -> Option<f64> {
        let total: u64 = self.counts.iter().map(|&c| u64::from(c)).sum();
        if total == 0 {
            return None;
        }
        let per = self.counts.len() as f64 / (self.decades[1] - self.decades[0]);
        let target = q.clamp(0.0, 1.0) * total as f64;
        let mut below = 0.0;
        for (i, &c) in self.counts.iter().enumerate() {
            let c = f64::from(c);
            if c > 0.0 && below + c >= target {
                let within = ((target - below) / c).clamp(0.0, 1.0);
                return Some(10f64.powf(self.decades[0] + (i as f64 + within) / per));
            }
            below += c;
        }
        Some(10f64.powf(self.decades[1]))
    }

    /// The low end of the bulk of the values: the lower edge of the first bin at which more than
    /// `fraction` of the positive values lie at or below it, so that a few far outliers do not
    /// set a log scale's low end. 1 without a positive value.
    pub fn bulk_low(&self, fraction: f64) -> f64 {
        let total: u64 = self.counts.iter().map(|&c| u64::from(c)).sum();
        if total == 0 {
            return 1.0;
        }
        let per = self.counts.len() as f64 / (self.decades[1] - self.decades[0]);
        let limit = fraction * total as f64;
        let mut below = 0u64;
        for (i, &c) in self.counts.iter().enumerate() {
            below += u64::from(c);
            if below as f64 > limit {
                return 10f64.powf(self.decades[0] + i as f64 / per);
            }
        }
        10f64.powf(self.decades[1])
    }
}
