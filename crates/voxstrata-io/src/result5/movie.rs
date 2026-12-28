//! The movie of a result/5 store (voxstrata `docs/contracts.md`, "With `voxel.movie`"): the group
//! `movie`, some of the fields a second time for playback, at movie times of their own (dense
//! where the run changes fast), from a coarse level on, as integers of 8 or 16 bits on the linear
//! scale of the level's range at the time.
//!
//! A store with a movie is shown on one time axis ([`Axis`]): its output times and its movie
//! times together. At an output time an image reads its float values as ever; at a movie time in
//! between, an image of the movie reads the movie's values, made floats again ([`value`]), from
//! the movie's finest level on, and an image the movie does not hold stays at its last output
//! time. A store without a movie has its output times alone, as before.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, RwLock};

use serde::Deserialize;
use serde_json::Value;

use crate::IoError;

/// The movie of a store, as its group `movie` describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Movie {
    /// The movie times in s, increasing.
    pub times: Vec<f64>,
    /// The bits of a stored value: 8 or 16.
    pub bits: u8,
    /// The finest level the movie holds (its number among the levels of the fields).
    pub level: u8,
    /// The names of the fields the movie holds.
    pub images: Vec<String>,
}

/// The attribute `movie` of the group `movie`.
#[derive(Deserialize)]
struct Described {
    times: Vec<f64>,
    written: u32,
    bits: u8,
    level: u8,
    images: Vec<String>,
}

impl Movie {
    /// The movie the group `group` (the metadata of `movie`) describes, and the leading movie
    /// times written; none where the group describes no movie.
    pub(crate) fn of_group(group: &Value) -> Result<Option<(Movie, u32)>, IoError> {
        let Some(described) = group["attributes"].get("movie") else {
            return Ok(None);
        };
        let d: Described = serde_json::from_value(described.clone())
            .map_err(|e| IoError::Contract(format!("the movie's attributes: {e}")))?;
        if !matches!(d.bits, 8 | 16) {
            return Err(IoError::Contract(format!(
                "the movie stores values of {} bits: 8 or 16 are read",
                d.bits
            )));
        }
        if d.times.iter().any(|t| !t.is_finite()) || d.times.windows(2).any(|w| w[0] >= w[1]) {
            return Err(IoError::Contract(
                "the movie's times are not increasing".to_owned(),
            ));
        }
        if d.written as usize > d.times.len() {
            return Err(IoError::Contract(format!(
                "the movie says {} of its {} times are written",
                d.written,
                d.times.len()
            )));
        }
        let movie = Movie {
            times: d.times,
            bits: d.bits,
            level: d.level,
            images: d.images,
        };
        Ok(Some((movie, d.written)))
    }

    /// The shortest step between two movie times in s: the step playback keeps its speed at
    /// (none: fewer than two times).
    pub fn step(&self) -> Option<f64> {
        self.times
            .windows(2)
            .map(|w| w[1] - w[0])
            .min_by(f64::total_cmp)
    }
}

/// The value a movie of `bits` bits stores as `q`, of a level whose values at the time span
/// `range` (none: the level has no value there): `lo + (q - 1) / (2^bits - 2) (hi - lo)`, to half
/// a step of that scale what the run computed; NaN for 0, which marks a voxel without a value.
pub(crate) fn value(q: u32, range: Option<[f32; 2]>, bits: u8) -> f32 {
    let (Some([lo, hi]), true) = (range, q > 0) else {
        return f32::NAN;
    };
    let steps = f64::from((1u32 << bits) - 2);
    let (lo, hi) = (f64::from(lo), f64::from(hi));
    // (in double: the difference of two single values and its product keep their digits)
    (lo + f64::from(q - 1).min(steps) / steps * (hi - lo)) as f32
}

/// The ranges of the levels of an image of the movie, from the movie's finest level on: per
/// level and movie time, none where the level has no value (or is not written yet).
pub(crate) type Ranges = Vec<Vec<Option<[f32; 2]>>>;

/// The ranges the metadata of each level of a movie's image record.
pub(crate) fn ranges_of(levels: &[Value]) -> Ranges {
    levels
        .iter()
        .map(|l| super::held::ranges(l).unwrap_or_default())
        .collect()
}

/// An image of the movie: where it is and how its values are made floats again.
#[derive(Clone, Debug)]
pub(crate) struct MovieOf {
    /// Its group, `movie/<name>`.
    pub group: String,
    /// The finest level it holds.
    pub level: u8,
    /// The bits of a stored value.
    pub bits: u8,
    /// The ranges of its levels (shared with the store, which reads them again as it grows).
    pub ranges: Arc<RwLock<Ranges>>,
}

impl MovieOf {
    /// The path of level `level` of the image (`level` at least the movie's finest).
    pub fn path(&self, level: u32) -> String {
        format!("{}/{level}", self.group)
    }

    /// The range of level `level` at movie time `time`.
    pub fn range(&self, level: u8, time: u32) -> Option<[f32; 2]> {
        let ranges = self.ranges.read().expect("the movie's ranges");
        let of_level = ranges.get(usize::from(level.checked_sub(self.level)?))?;
        of_level.get(time as usize).copied().flatten()
    }

    /// The extent of the values at movie time `time`, as the movie's finest level records it.
    pub fn extent(&self, time: u32) -> Option<[f32; 2]> {
        self.range(self.level, time)
            .filter(|[lo, hi]| lo.is_finite() && hi.is_finite() && lo <= hi)
    }

    /// The values a level stores at a movie time as `stored`, floats again.
    pub fn values(&self, stored: impl Iterator<Item = u32>, range: Option<[f32; 2]>) -> Vec<f32> {
        stored.map(|q| value(q, range, self.bits)).collect()
    }
}

/// What a store holds at a time of its axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    /// The last output time at or before it (none: it is before the first).
    pub output: Option<u32>,
    /// Whether it is that output time itself.
    pub exact: bool,
    /// Its movie time, where it is one.
    pub movie: Option<u32>,
}

/// The times a store is shown at: its output times and, with a movie, its movie times too, in
/// order; and how many of each are written (raised as the store grows).
#[derive(Debug)]
pub(crate) struct Axis {
    times: Vec<f64>,
    marks: Vec<Mark>,
    /// The output times there are.
    outputs: u32,
    outputs_written: AtomicU32,
    movie_written: AtomicU32,
}

/// Whether the times `a` and `b` (s) are one: the engine makes an output time and a movie time
/// each from its own steps.
fn same_time(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

impl Axis {
    /// The axis of a store of the output times `outputs` (s), `written` of them written,
    /// without a movie: its output times as they are.
    pub fn of_outputs(outputs: &[f64], written: u32) -> Axis {
        Axis {
            times: outputs.to_vec(),
            marks: (0..outputs.len() as u32)
                .map(|t| Mark {
                    output: Some(t),
                    exact: true,
                    movie: None,
                })
                .collect(),
            outputs: outputs.len() as u32,
            outputs_written: AtomicU32::new(written),
            movie_written: AtomicU32::new(0),
        }
    }

    /// The axis of a store of the output times `outputs` (s), `written` of them written, with
    /// the movie times `movie` (increasing), `movie_written` of them written: both in order, a
    /// time of both once.
    pub fn with_movie(
        outputs: &[f64],
        written: u32,
        movie: &[f64],
        movie_written: u32,
    ) -> Result<Axis, IoError> {
        if outputs
            .windows(2)
            .any(|w| w[0].partial_cmp(&w[1]) != Some(std::cmp::Ordering::Less))
        {
            return Err(IoError::Contract(
                "the output times of a store with a movie are not increasing".to_owned(),
            ));
        }
        let (mut times, mut marks) = (Vec::new(), Vec::new());
        let (mut o, mut m) = (0, 0);
        while o < outputs.len() || m < movie.len() {
            let (output, frame) = (outputs.get(o).copied(), movie.get(m).copied());
            let (exact, filmed) = match (output, frame) {
                (Some(a), Some(b)) if same_time(a, b) => (true, true),
                (Some(a), Some(b)) => (a < b, b < a),
                (output, _) => (output.is_some(), output.is_none()),
            };
            times.push(if exact { output } else { frame }.expect("a time of either"));
            if exact {
                o += 1;
            }
            marks.push(Mark {
                output: o.checked_sub(1).map(|t| t as u32),
                exact,
                movie: filmed.then_some(m as u32),
            });
            if filmed {
                m += 1;
            }
        }
        Ok(Axis {
            times,
            marks,
            outputs: outputs.len() as u32,
            outputs_written: AtomicU32::new(written),
            movie_written: AtomicU32::new(movie_written),
        })
    }

    /// The times in s.
    pub fn times(&self) -> &[f64] {
        &self.times
    }

    /// The number of times.
    pub fn len(&self) -> u32 {
        self.times.len() as u32
    }

    /// The output times there are.
    pub fn outputs(&self) -> u32 {
        self.outputs
    }

    /// The leading output times written.
    pub fn outputs_written(&self) -> u32 {
        self.outputs_written
            .load(Ordering::Acquire)
            .min(self.outputs)
    }

    /// The leading times written: each an output time written, a movie time written, or both
    /// where it is both.
    pub fn written(&self) -> u32 {
        let outputs = self.outputs_written();
        let movie = self.movie_written.load(Ordering::Acquire);
        self.marks.partition_point(|k| {
            (!k.exact || k.output.is_some_and(|t| t < outputs)) && k.movie.is_none_or(|t| t < movie)
        }) as u32
    }

    /// What the store holds at time index `time` (none: past the axis).
    pub fn mark(&self, time: u32) -> Option<Mark> {
        self.marks.get(time as usize).copied()
    }

    /// The output and movie times written are now these: what [`Axis::written`] was before.
    pub fn set_written(&self, outputs: u32, movie: u32) -> u32 {
        let before = self.written();
        self.outputs_written.store(outputs, Ordering::Release);
        self.movie_written.store(movie, Ordering::Release);
        before
    }

    /// The leading movie times written.
    pub fn movie_written(&self) -> u32 {
        self.movie_written.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_stored_value_is_the_value_on_the_scale_of_its_range() {
        let range = Some([2.0, 10.0]);
        // the ends of the scale are the ends of the range, exactly
        assert_eq!(value(1, range, 8), 2.0);
        assert_eq!(value(255, range, 8), 10.0);
        assert_eq!(value(128, range, 8), 6.0);
        assert_eq!(value(1, range, 16), 2.0);
        assert_eq!(value(65535, range, 16), 10.0);
        assert_eq!(value(32768, range, 16), 6.0);
        assert_eq!(value(2, Some([0.0, 254.0]), 8), 1.0);
        // 0 is no value, whatever the range; a level of one value stores 1
        assert!(value(0, range, 8).is_nan() && value(0, None, 16).is_nan());
        assert_eq!(value(1, Some([3.5, 3.5]), 8), 3.5);
        // a level without a value has none to give
        assert!(value(7, None, 8).is_nan());
    }

    #[test]
    fn an_axis_holds_the_output_and_the_movie_times_in_order() {
        let axis =
            Axis::with_movie(&[0.0, 30.0, 45.0], 2, &[0.0, 10.0, 20.0, 30.0, 60.0], 3).unwrap();
        assert_eq!(axis.times(), [0.0, 10.0, 20.0, 30.0, 45.0, 60.0]);
        let marks: Vec<_> = (0..axis.len())
            .map(|t| axis.mark(t).unwrap())
            .map(|k| (k.output, k.exact, k.movie))
            .collect();
        assert_eq!(
            marks,
            [
                (Some(0), true, Some(0)),
                (Some(0), false, Some(1)),
                (Some(0), false, Some(2)),
                (Some(1), true, Some(3)),
                (Some(2), true, None),
                (Some(2), false, Some(4)),
            ]
        );
        // 30 s is written as an output time, and not yet as a movie time
        assert_eq!(axis.written(), 3);
        axis.set_written(2, 4);
        assert_eq!(axis.written(), 4);
        // 45 s is an output time not written: the movie time after it waits for it
        axis.set_written(2, 5);
        assert_eq!(axis.written(), 4);
        assert_eq!(axis.set_written(3, 5), 4);
        assert_eq!(axis.written(), 6);
    }

    #[test]
    fn a_movie_time_before_the_first_output_time_holds_none() {
        let axis = Axis::with_movie(&[5.0], 1, &[0.0, 5.0 + 1e-12], 2).unwrap();
        assert_eq!(axis.times(), [0.0, 5.0]);
        let first = axis.mark(0).unwrap();
        assert_eq!(
            (first.output, first.exact, first.movie),
            (None, false, Some(0))
        );
        let second = axis.mark(1).unwrap();
        assert_eq!(
            (second.output, second.exact, second.movie),
            (Some(0), true, Some(1))
        );
    }

    #[test]
    fn a_store_without_a_movie_has_its_output_times() {
        // (as they are: a store's times need no order without a movie)
        let axis = Axis::of_outputs(&[0.0, 2.0, 1.0], 2);
        assert_eq!(
            (axis.times(), axis.len(), axis.written()),
            (&[0.0, 2.0, 1.0][..], 3, 2)
        );
        assert!(Axis::with_movie(&[0.0, 2.0, 1.0], 3, &[0.0], 1).is_err());
    }

    #[test]
    fn a_movie_is_read_from_its_group_and_refused_in_words() {
        let group = |movie: Value| json!({"attributes": {"movie": movie}});
        let described = json!({
            "times": [0.0, 5.0, 10.0, 30.0], "written": 3, "bits": 16, "level": 1,
            "images": ["icg"],
        });
        let (movie, written) = Movie::of_group(&group(described.clone())).unwrap().unwrap();
        assert_eq!((movie.bits, movie.level, written), (16, 1, 3));
        assert_eq!(
            (movie.images.as_slice(), movie.step()),
            (&["icg".to_owned()][..], Some(5.0))
        );
        assert_eq!(Movie::of_group(&json!({"attributes": {}})).unwrap(), None);
        for (key, value, said) in [
            ("bits", json!(12), "values of 12 bits"),
            ("times", json!([0.0, 5.0, 5.0]), "not increasing"),
            ("written", json!(5), "5 of its 4 times"),
            ("level", json!("coarse"), "the movie's attributes"),
        ] {
            let mut wrong = described.clone();
            wrong[key] = value;
            let error = Movie::of_group(&group(wrong)).unwrap_err().to_string();
            assert!(error.contains(said), "{error}");
        }
    }
}
