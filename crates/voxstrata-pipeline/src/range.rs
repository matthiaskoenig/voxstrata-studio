//! The colour range of a layer, as voxstrata-viewer resolves it (`src/ui/range.ts`): the range of
//! its mode (the time shown, all times written, or fixed), linear or log, and what the legend
//! says of a log scale. A log scale needs a low end above 0: a range from 0 or below starts at
//! the least value above 0 of the time shown ("Auto, this time"), else six decades below the high
//! end, the same whatever times were shown before; never more than 30 decades below it, and a
//! range nearer flat than 1.001 is drawn linear.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use voxstrata_kernels::LogHistogram;
use voxstrata_render::Scale;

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
    /// A histogram of a sample of the values (the time shown); its bulk's low end stands in for
    /// the least value above 0 where that is not known.
    pub histogram: Option<LogHistogram>,
}

/// The scale a layer is drawn in, and what the legend says of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    /// The scale.
    pub scale: Scale,
    /// In log, how its low end was set (`log`, `log from the least value above 0`, `log over 6
    /// decades`), or why it is drawn linear; none in linear.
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
    let least = (*mode == RangeMode::ThisTime)
        .then(|| {
            stats.least_positive_this_time.or_else(|| {
                let h = stats.histogram.as_ref()?;
                (!h.counts.is_empty()).then(|| h.bulk_low(0.01))
            })
        })
        .flatten()
        .filter(|&l| l > 0.0 && l < hi);
    let (low, mut note) = if lo > 0.0 {
        (lo, "log".to_owned())
    } else if let Some(least) = least {
        (least, "log from the least value above 0".to_owned())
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
