//! The colour range of a layer: its mode (this time, all times, fixed), linear or log, and what
//! the legend says of it.

use voxstrata_kernels::log_histogram;
use voxstrata_pipeline::range::{
    RangeChoice, RangeMode, RangeStats, Resolved, choices, open_in_log, resolve,
};
use voxstrata_render::Scale;

fn stats(all: [f64; 2], this: [f64; 2], least: Option<f64>) -> RangeStats {
    RangeStats {
        all_times: Some(all),
        this_time: Some(this),
        least_positive_this_time: least,
        histogram: None,
    }
}

fn log_ends(r: &Resolved) -> [f32; 2] {
    match r.scale {
        Scale::Log { lo, hi } => [lo, hi],
        Scale::Linear { .. } => panic!("log: {r:?}"),
    }
}

#[test]
fn log_on_a_range_from_0_starts_by_the_rule_of_its_mode() {
    let s = stats([0.0, 50.0], [0.0, 20.0], Some(0.004));
    // this time: from its least value above 0
    let r = resolve(&RangeMode::ThisTime, true, &s);
    assert_eq!(log_ends(&r), [0.004, 20.0]);
    assert_eq!(r.note.as_deref(), Some("log from the least value above 0"));
    // all times and fixed: six decades below the high end, whatever time is shown
    let r = resolve(&RangeMode::AllTimes, true, &s);
    assert_eq!(log_ends(&r), [50e-6, 50.0]);
    assert_eq!(r.note.as_deref(), Some("log over 6 decades"));
    let r = resolve(&RangeMode::Fixed { lo: -1.0, hi: 2.0 }, true, &s);
    assert_eq!(log_ends(&r), [2e-6, 2.0]);
    assert_eq!(r.note.as_deref(), Some("log over 6 decades"));
    // this time without a least value above 0: six decades too
    let r = resolve(
        &RangeMode::ThisTime,
        true,
        &stats([0.0, 50.0], [0.0, 20.0], None),
    );
    assert_eq!(log_ends(&r), [20e-6, 20.0]);
    // a range above 0 is its own
    let r = resolve(&RangeMode::Fixed { lo: 0.1, hi: 10.0 }, true, &s);
    assert_eq!(log_ends(&r), [0.1, 10.0]);
    assert_eq!(r.note.as_deref(), Some("log"));
    // linear says nothing of log
    let r = resolve(&RangeMode::AllTimes, false, &s);
    assert_eq!(r.scale, Scale::Linear { lo: 0.0, hi: 50.0 });
    assert_eq!(r.note, None);
    // no value above 0: linear, and said
    let r = resolve(&RangeMode::Fixed { lo: -3.0, hi: 0.0 }, true, &s);
    assert_eq!(r.scale, Scale::Linear { lo: -3.0, hi: 0.0 });
    assert_eq!(r.note.as_deref(), Some("linear: no value above 0 for log"));
}

#[test]
fn a_log_range_never_spans_more_than_30_decades() {
    let s = stats([1e-40, 1.0], [0.0, 1.0], Some(1e-38));
    for mode in [
        RangeMode::AllTimes,
        RangeMode::ThisTime,
        RangeMode::Fixed { lo: 1e-35, hi: 1.0 },
    ] {
        let r = resolve(&mode, true, &s);
        let [lo, hi] = log_ends(&r);
        assert_eq!(hi, 1.0);
        assert!((lo / 1e-30 - 1.0).abs() < 1e-5, "{mode:?}: {lo}");
        assert_eq!(r.note.as_deref(), Some("log over 30 decades"));
    }
}

#[test]
fn a_nearly_flat_range_in_log_is_coloured_as_in_linear() {
    let s = stats([100.0, 100.05], [100.0, 100.05], None);
    let r = resolve(&RangeMode::AllTimes, true, &s);
    assert_eq!(
        r.scale,
        Scale::Linear {
            lo: 100.0,
            hi: 100.05
        }
    );
    assert_eq!(
        r.note.as_deref(),
        Some("linear: the range is too narrow for log")
    );
}

#[test]
fn a_steady_property_offers_auto_and_fixed() {
    let labels = |steady| -> Vec<(RangeChoice, &str)> { choices(steady).to_vec() };
    assert_eq!(
        labels(false),
        [
            (RangeChoice::ThisTime, "Auto, this time"),
            (RangeChoice::AllTimes, "Auto, all times"),
            (RangeChoice::Fixed, "Fixed"),
        ]
    );
    assert_eq!(
        labels(true),
        [
            (RangeChoice::AllTimes, "Auto"),
            (RangeChoice::Fixed, "Fixed")
        ]
    );
    assert_eq!(
        RangeChoice::of(&RangeMode::Fixed { lo: 0.0, hi: 1.0 }),
        RangeChoice::Fixed
    );
}

#[test]
fn a_sample_over_more_than_three_decades_opens_in_log() {
    let wide: Vec<f32> = (0..1000)
        .map(|i| 10f32.powf(-6.0 + 6.0 * i as f32 / 999.0))
        .collect();
    assert!(open_in_log(&log_histogram(&wide, 10)));
    let narrow: Vec<f32> = (0..1000).map(|i| 1.0 + i as f32 / 10.0).collect();
    assert!(!open_in_log(&log_histogram(&narrow, 10)));
    // mostly zeros: linear
    let mut zeros = vec![0.0f32; 2000];
    zeros.extend(&wide);
    assert!(!open_in_log(&log_histogram(&zeros, 10)));
    assert!(!open_in_log(&log_histogram(&[], 10)));
}

#[test]
fn log_on_a_range_from_0_starts_at_the_low_end_of_most_values() {
    // a hundredth of the values far below the rest: they do not set the low end
    let mut values = vec![1e-9f32; 5];
    values.extend((0..995).map(|i| 10f32.powf(-3.0 + 4.0 * i as f32 / 994.0)));
    let mut s = stats([0.0, 10.0], [0.0, 10.0], None);
    s.histogram = Some(log_histogram(&values, 10));
    for mode in [RangeMode::AllTimes, RangeMode::ThisTime] {
        let r = resolve(&mode, true, &s);
        let [lo, hi] = log_ends(&r);
        assert!(
            (5e-4..=2e-3).contains(&lo) && hi == 10.0,
            "{mode:?}: {lo} {hi}"
        );
        assert_eq!(
            r.note.as_deref(),
            Some("log from the low end of most values")
        );
    }
}
