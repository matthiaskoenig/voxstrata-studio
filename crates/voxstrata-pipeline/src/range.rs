//! The colour range of a layer, as voxstrata-viewer resolves it (`src/ui/range.ts`): the range of
//! its mode (the time shown, all times written, or fixed), linear or log, and what the legend
//! says of a log scale. A log scale needs a low end above 0: a range from 0 or below starts at
//! the least value above 0 of the time shown where that is known ("Auto, this time"), else at
//! the low end of most values of an image a sample was taken of, else six decades below the high
//! end, the same whatever times were shown before; never more than 30 decades below it, and a
//! range nearer flat than 1.001 is drawn linear.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
pub use voxstrata_kernels::LogHistogram;
use voxstrata_kernels::log_histogram;
use voxstrata_render::Scale;
use voxstrata_render::volume::{BrickKey, CORE};

/// What the colour range spans.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RangeMode {
    /// The values at all output times (the default).
    #[default]
    AllTimes,
    /// The values at the time shown.
    ThisTime,
    /// A range given.
    Fixed {
        /// Its low end.
        lo: f64,
        /// Its high end.
        hi: f64,
    },
}

/// The kind of a [`RangeMode`], as a menu offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RangeChoice {
    /// [`RangeMode::ThisTime`].
    ThisTime,
    /// [`RangeMode::AllTimes`].
    AllTimes,
    /// [`RangeMode::Fixed`].
    Fixed,
}

impl RangeChoice {
    /// The choice of `mode`.
    pub fn of(mode: &RangeMode) -> RangeChoice {
        match mode {
            RangeMode::ThisTime => RangeChoice::ThisTime,
            RangeMode::AllTimes => RangeChoice::AllTimes,
            RangeMode::Fixed { .. } => RangeChoice::Fixed,
        }
    }
}

/// The range modes of an image changing in time.
const CHOICES: [(RangeChoice, &str); 3] = [
    (RangeChoice::ThisTime, "Auto, this time"),
    (RangeChoice::AllTimes, "Auto, all times"),
    (RangeChoice::Fixed, "Fixed"),
];

/// The range modes of a steady image (a property, the same at every time): auto or fixed.
const STEADY_CHOICES: [(RangeChoice, &str); 2] = [
    (RangeChoice::AllTimes, "Auto"),
    (RangeChoice::Fixed, "Fixed"),
];

/// The range modes a menu offers, with their labels: auto or fixed for a steady image.
pub fn choices(steady: bool) -> &'static [(RangeChoice, &'static str)] {
    if steady { &STEADY_CHOICES } else { &CHOICES }
}

/// The decades a log scale spans at most: its low end is at least its high end times 10^-30, so
/// that the ratio of its ends and the places of its values stay finite in the GPU's f32.
pub const LOG_DECADES: i32 = 30;

/// The decades a log scale of a range from 0 or below spans where no value of the time shown sets
/// its low end.
pub const LOG_RANGE_DECADES: i32 = 6;

/// The least ratio of the ends of a log scale drawn in log: a range nearer flat is drawn linear.
pub const LOG_FLAT: f64 = 1.001;

/// What a range is resolved from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RangeStats {
    /// The extent over all times written.
    pub all_times: Option<[f64; 2]>,
    /// The extent of the time shown.
    pub this_time: Option<[f64; 2]>,
    /// The least value above 0 of the time shown.
    pub least_positive_this_time: Option<f64>,
    /// A histogram of a sample of the values ([`Sample`]): the low end of most of them starts
    /// a log scale of a range from 0, whichever time is shown.
    pub histogram: Option<LogHistogram>,
}

/// The scale a layer is drawn in, and what the legend says of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    /// The scale.
    pub scale: Scale,
    /// In log, how its low end was set (`log`, `log from the least value above 0`, `log from the
    /// low end of most values`, `log over 6 decades`), or why it is drawn linear; none in linear.
    pub note: Option<String>,
}

/// The range of `mode` in linear: a fixed range where its ends are finite, else the extent of
/// the mode, else the other extent, else 0 to 1.
fn linear_range(mode: &RangeMode, stats: &RangeStats) -> [f64; 2] {
    let fallback = || [0.0, 1.0];
    match *mode {
        RangeMode::Fixed { lo, hi } if lo.is_finite() && hi.is_finite() => [lo, hi],
        RangeMode::AllTimes => stats.all_times.or(stats.this_time).unwrap_or_else(fallback),
        _ => stats.this_time.or(stats.all_times).unwrap_or_else(fallback),
    }
}

/// The scale of `mode`, linear or log (`log`), from `stats`.
pub fn resolve(mode: &RangeMode, log: bool, stats: &RangeStats) -> Resolved {
    let [lo, hi] = linear_range(mode, stats);
    let linear = |note: Option<&str>| Resolved {
        scale: Scale::Linear {
            lo: lo as f32,
            hi: hi as f32,
        },
        note: note.map(str::to_owned),
    };
    if !log {
        return linear(None);
    }
    // (NaN too)
    if hi.is_nan() || hi <= 0.0 {
        return linear(Some("linear: no value above 0 for log"));
    }
    let least = stats
        .least_positive_this_time
        .filter(|&l| *mode == RangeMode::ThisTime && l > 0.0 && l < hi);
    // the 1st percentile of a sample's values above 0
    let bulk = stats
        .histogram
        .as_ref()
        .filter(|h| h.counts.iter().any(|&c| c > 0))
        .map(|h| h.bulk_low(0.01))
        .filter(|&l| l >= hi / 10f64.powi(LOG_RANGE_DECADES) && l < hi);
    let (low, mut note) = if lo > 0.0 {
        (lo, "log".to_owned())
    } else if let Some(least) = least {
        (least, "log from the least value above 0".to_owned())
    } else if let Some(bulk) = bulk {
        (bulk, "log from the low end of most values".to_owned())
    } else {
        (
            hi / 10f64.powi(LOG_RANGE_DECADES),
            format!("log over {LOG_RANGE_DECADES} decades"),
        )
    };
    let floor = hi / 10f64.powi(LOG_DECADES);
    let low = if low < floor {
        note = format!("log over {LOG_DECADES} decades");
        floor
    } else {
        low
    };
    if hi / low <= LOG_FLAT {
        return linear(Some("linear: the range is too narrow for log"));
    }
    Resolved {
        scale: Scale::Log {
            lo: low as f32,
            hi: hi as f32,
        },
        note: Some(note),
    }
}

/// The bins per decade of a sample's histogram.
const SAMPLE_BINS: u32 = 10;

/// The bricks a sample reads at most.
const SAMPLE_BRICKS: usize = 27;

/// A sample of the values of an image being read: those of its coarsest level at the last time
/// written (so the same whichever time is shown), of bricks spread evenly over the level where
/// it has many. It keeps the bricks read, so that a read which failed goes on at its brick.
#[derive(Clone, Debug, Default)]
pub struct Sample {
    values: Vec<f32>,
    /// How many of its bricks were read.
    read: usize,
    /// The time sampled (none: nothing was read yet).
    time: Option<u32>,
}

impl Sample {
    /// How many of its bricks were read.
    pub fn bricks_read(&self) -> usize {
        self.read
    }

    /// Read the bricks of `source` left to read; the histogram of the sample's values. None
    /// where nothing is written yet.
    ///
    /// # Errors
    /// When a brick could not be read: read again, it goes on there.
    pub async fn read(
        &mut self,
        source: &dyn BrickSource,
    ) -> Result<Option<LogHistogram>, DataError> {
        let grid = source.grid();
        let last = source.written().checked_sub(1);
        let (Some(time), Some(level)) = (self.time.or(last), grid.levels.checked_sub(1)) else {
            return Ok(None);
        };
        self.time = Some(time);
        let n = grid.level_dims(level).map(|d| d.div_ceil(CORE));
        let count = n.iter().map(|&k| k as usize).product::<usize>();
        let taken = count.min(SAMPLE_BRICKS);
        while self.read < taken {
            let at = (self.read * count / taken) as u32;
            let key = BrickKey {
                time,
                level: level as u8,
                brick: [at % n[0], at / n[0] % n[1], at / (n[0] * n[1])],
            };
            self.values.extend(source.brick_async(key).await?);
            self.read += 1;
        }
        Ok(Some(log_histogram(&self.values, SAMPLE_BINS)))
    }
}

/// Whether an image opens in log, by a sample of its values: where at least half of them are
/// above 0 and their bulk (the 5th to the 95th percentile of those) spans more than three
/// decades.
pub fn open_in_log(h: &LogHistogram) -> bool {
    let positive: u64 = h.counts.iter().map(|&c| u64::from(c)).sum();
    if positive == 0 || positive < u64::from(h.zeros) {
        return false;
    }
    let (Some(p5), Some(p95)) = (h.quantile(0.05), h.quantile(0.95)) else {
        return false;
    };
    p5 > 0.0 && p95 / p5 > 1e3
}
