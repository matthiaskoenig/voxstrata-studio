//! What the levels of an image hold at each output time, from each level's `range` attribute (a
//! range per time, null where the level holds none; one range of an image fixed over the run).
//! The engine writes the finest levels of a large grid at some output times only (bile-200um:
//! level 0 at 0, 600, 1200 and 1800 s), and a run still writing holds null at the times to come:
//! the store reads them again as it grows ([`super::ResultStore::refresh`]).

use serde_json::Value;

/// The levels an image holds at each time, and the extent of its values there.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Held {
    /// Per time: the finest level holding it.
    finest: Vec<u8>,
    /// Per time: the extent of the values of that level (none: not recorded).
    extent: Vec<Option<[f32; 2]>>,
}

/// The ranges a level's metadata records: `Some` per time it names (`None` where null), or none
/// without the attribute. An image fixed over the run records one range.
pub(crate) fn ranges(level: &Value) -> Option<Vec<Option<[f32; 2]>>> {
    let range = level["attributes"].get("range")?;
    let pair = |v: &Value| -> Option<[f32; 2]> {
        let a = v.as_array()?;
        Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
    };
    let list = range.as_array()?;
    if list.first().is_some_and(Value::is_number) {
        return Some(vec![pair(range)]);
    }
    Some(list.iter().map(pair).collect())
}

impl Held {
    /// From the metadata of each level (finest first) of an image of `times` output times. A
    /// level without ranges, or a time beyond them, counts as holding it; a time no level holds
    /// (not written yet) takes level 0.
    pub fn from_levels(levels: &[Value], times: u32) -> Held {
        let ranges: Vec<Option<Vec<Option<[f32; 2]>>>> = levels.iter().map(ranges).collect();
        let mut held = Held::default();
        for t in 0..times as usize {
            let holds = |r: &Option<Vec<Option<[f32; 2]>>>| match r {
                Some(list) => list.get(t).is_none_or(Option::is_some),
                None => true,
            };
            let finest = ranges.iter().position(holds);
            held.finest.push(finest.unwrap_or(0) as u8);
            held.extent.push(
                finest
                    .and_then(|l| ranges[l].as_ref())
                    .and_then(|list| list.get(t).copied().flatten())
                    .filter(|[lo, hi]| lo.is_finite() && hi.is_finite() && lo <= hi),
            );
        }
        held
    }

    /// The finest level holding time index `time`.
    pub fn finest(&self, time: u32) -> u8 {
        self.finest.get(time as usize).copied().unwrap_or(0)
    }

    /// The extent of the values at time index `time`, as recorded.
    pub fn extent(&self, time: u32) -> Option<[f32; 2]> {
        self.extent.get(time as usize).copied().flatten()
    }

    /// The extent over the first `written` times, as recorded (none where no time records one).
    pub fn extent_until(&self, written: u32) -> Option<[f32; 2]> {
        self.extent
            .iter()
            .take(written as usize)
            .flatten()
            .copied()
            .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_finest_level_holding_each_time() {
        let levels = [
            json!({"attributes": {"range": [[0, 1], null, [0, 3], null, null]}}),
            json!({"attributes": {"range": [[0, 1], [0, 2], [0, 3], [0, 4], null]}}),
            json!({"attributes": {}}),
        ];
        let held = Held::from_levels(&levels, 6);
        // time 4: written at no level (yet); time 5: beyond the ranges (a run writing)
        assert_eq!(
            (0..6).map(|t| held.finest(t)).collect::<Vec<_>>(),
            [0, 1, 0, 1, 2, 0]
        );
        assert_eq!(held.extent(1), Some([0.0, 2.0]));
        assert_eq!(held.extent(4), None);
        assert_eq!(held.extent_until(4), Some([0.0, 4.0]));
        // an image fixed over the run records one range
        let fixed = Held::from_levels(&[json!({"attributes": {"range": [2.5, 7]}})], 1);
        assert_eq!((fixed.finest(0), fixed.extent(0)), (0, Some([2.5, 7.0])));
    }
}
