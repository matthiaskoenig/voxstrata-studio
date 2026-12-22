//! The axes of the studio's plots over time (the totals' lanes, the time courses): their grids
//! step by 1, 2 and 5 times a power of ten, every line up a value axis and every mark along the
//! time axis labelled at full strength, a few labels to an axis however long it is.

use egui::Rangef;
use egui_plot::{AxisHints, GridInput, GridMark, Plot};

/// The grid spacing set on every plot here, points: its least is what the plot's grid input
/// measures its base step by.
pub const GRID_SPACING: Rangef = Rangef {
    min: 8.0,
    max: 300.0,
};

/// The least spacing of the labels up a value axis, points: a label's height and room between
/// them.
pub const Y_LABEL_SPACING: f32 = 22.0;

/// The least spacing of the marks along a time axis, points: a label of four digits and room
/// on either side.
pub const X_LABEL_SPACING: f32 = 40.0;

/// The most labels along an axis, however long: a longer axis spaces them further apart.
pub const MOST_LABELS: usize = 8;

/// The room a plot leaves about its data, a fraction of its span on either side.
pub const MARGIN: f32 = 0.05;

/// The plot `plot` with the grid spacing its axes' grids measure by and the room about its data
/// its lanes' bounds count with.
pub fn with_grid(plot: Plot<'_>) -> Plot<'_> {
    plot.grid_spacing(GRID_SPACING)
        .set_margin_fraction(egui::Vec2::splat(MARGIN))
}

/// The hints of a value axis named `name`: each of its labels (a line of [`value_grid`]) drawn
/// at full strength.
pub fn y_axis(name: String) -> AxisHints<'static> {
    AxisHints::new_y()
        .label(name)
        .formatter(|m, _| crate::app::axis_label(m.value))
        .min_thickness(48.0)
        // egui_plot fades a label by its spacing over this range: the grid's lines are farther
        // apart than its end
        .label_spacing((Y_LABEL_SPACING - 1.0)..=Y_LABEL_SPACING)
}

/// The hints of a time axis named `name`: each of its labels (a mark of [`time_grid`]) drawn at
/// full strength where it fits.
pub fn x_axis(name: &str) -> AxisHints<'static> {
    AxisHints::new_x()
        .label(name.to_owned())
        .formatter(|m, _| crate::app::axis_label(m.value))
        .label_spacing(0.0..=1.0)
}

/// The value of a point along the axis of `input`: its base step over the grid's least spacing.
fn per_point(input: &GridInput) -> Option<f64> {
    let per_point = input.base_step_size / f64::from(GRID_SPACING.min);
    (per_point.is_finite() && per_point > 0.0).then_some(per_point)
}

/// The marks at every `step` within `bounds`.
fn marks(bounds: (f64, f64), step: f64) -> Vec<GridMark> {
    let (lo, hi) = bounds;
    let first = (lo / step).ceil() as i64;
    let last = (hi / step).floor() as i64;
    if last - first > 1000 {
        return Vec::new();
    }
    (first..=last)
        .map(|k| GridMark {
            value: k as f64 * step,
            step_size: step,
        })
        .collect()
}

/// The step of the marks of `input`'s axis: the least of 1, 2 or 5 times a power of ten at
/// least `least` points apart, and [`MOST_LABELS`] at most over the axis.
fn step(input: &GridInput, least: f32) -> Option<f64> {
    let per_point = per_point(input)?;
    let (lo, hi) = input.bounds;
    let long = (hi - lo) / per_point;
    // (an axis whose ends are both labelled has one label more than it has steps)
    let spacing = f64::from(least).max(long / (MOST_LABELS - 1) as f64);
    Some(nice_step(per_point * spacing))
}

/// The grid up a value axis: its lines (each labelled) at the least step of 1, 2 or 5 times a
/// power of ten which keeps them [`Y_LABEL_SPACING`] apart and [`MOST_LABELS`] at most.
pub fn value_grid(input: GridInput) -> Vec<GridMark> {
    step(&input, Y_LABEL_SPACING).map_or_else(Vec::new, |s| marks(input.bounds, s))
}

/// The grid along a time axis over the times from `first` to `last`: its marks at the least
/// step of 1, 2 or 5 times a power of ten [`X_LABEL_SPACING`] apart and [`MOST_LABELS`] at most,
/// within the times, and at the first and the last time each (those of the steps nearer to
/// either than [`X_LABEL_SPACING`] left out): the axis says where the times start and end.
pub fn time_grid(first: f64, last: f64) -> impl Fn(GridInput) -> Vec<GridMark> {
    move |input| {
        let (Some(per_point), Some(step)) = (per_point(&input), step(&input, X_LABEL_SPACING))
        else {
            return Vec::new();
        };
        if last <= first {
            return marks(input.bounds, step);
        }
        let room = per_point * f64::from(X_LABEL_SPACING);
        let end = |value: f64| GridMark {
            value,
            step_size: step.max(room),
        };
        let mut out = vec![end(first)];
        out.extend(
            marks(input.bounds, step)
                .into_iter()
                .filter(|m| m.value - first >= room && last - m.value >= room),
        );
        out.push(end(last));
        out
    }
}

/// The least of 1, 2 and 5 times a power of ten at or above `x`.
pub fn nice_step(x: f64) -> f64 {
    let x = x.max(1e-300);
    let power = 10f64.powf(x.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * power)
        .find(|s| *s >= x * (1.0 - 1e-9))
        .unwrap_or(10.0 * power)
}

/// The nice step after `step`.
pub fn next_nice(step: f64) -> f64 {
    nice_step(step * 1.0001)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The grid input of an axis `long` points long over `bounds`.
    fn input(bounds: (f64, f64), long: f64) -> GridInput {
        GridInput {
            bounds,
            base_step_size: (bounds.1 - bounds.0) / long * f64::from(GRID_SPACING.min),
        }
    }

    #[test]
    fn an_axis_has_its_most_labels_at_most() {
        // the bounds on the steps' own values too, where both ends are labelled
        for hi in [1.0, 7.0, 8.0, 16.0, 30.0, 40.0, 80.0] {
            for long in [60.0, 150.0, 400.0, 2000.0] {
                let up = value_grid(input((0.0, hi), long));
                assert!(up.len() <= MOST_LABELS, "0 to {hi} over {long}: {up:?}");
                let along = time_grid(0.0, hi)(input((0.0, hi), long));
                assert!(
                    (2..=MOST_LABELS).contains(&along.len()),
                    "0 to {hi} over {long}: {along:?}"
                );
            }
        }
    }
}
