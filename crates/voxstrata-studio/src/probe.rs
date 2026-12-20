//! The probe: the value of each panel's variable at the point under the pointer, at the time
//! shown, as stored (float32) at the finest level written then, which it names (`level 0`), and
//! says over a panel drawing a mesh's volume that what it draws is resampled (`resampled`; the
//! value read is the store's at the point, in the cell holding it); "no value" where the store
//! holds none (a lumen), "Off the grid" beside the grid, and in the iso mode, where only a
//! surface gives a point, "Point at a surface". A value is always of the time shown: a new time
//! empties it until its own arrives, while a move keeps the last value until the next.

use std::sync::Arc;

use voxstrata_data::volume::BrickSource;
use voxstrata_doc::format::format_quantity;
use voxstrata_render::Hit;
use voxstrata_render::volume::VolumeGrid;

use crate::reads::Reads;

/// What the panel under the pointer picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aim {
    /// The point of a slice's plane (none beside the grid).
    Plane,
    /// A surface only (the iso mode).
    Surfaces,
    /// The faces of a cutaway, the cloud of a volume (none beside them).
    Solid,
}

/// What the probe says.
#[derive(Clone, Debug, PartialEq)]
pub enum ProbeReading {
    /// The values of the panels' variables at the point.
    Value {
        /// Per panel its variable and the value (none: no value there, or not read yet).
        per_panel: Vec<(String, Option<f32>)>,
        /// The level read.
        level: u8,
        /// The point, um.
        position_um: [f64; 3],
    },
    /// The point is beside the grid.
    OffTheGrid,
    /// The iso mode found no surface under the pointer.
    PointAtASurface,
}

impl ProbeReading {
    /// What a reading without values says.
    pub fn text(&self) -> Option<&'static str> {
        match self {
            ProbeReading::Value { .. } => None,
            ProbeReading::OffTheGrid => Some("Off the grid"),
            ProbeReading::PointAtASurface => Some("Point at a surface"),
        }
    }

    /// The name of the level read: `level 0`, and `level 0 \u{00b7} resampled` over a panel
    /// drawing a volume resampled from a mesh (its value is the store's at the point; what the
    /// panel draws there is resampled).
    pub fn level_text(level: u8, resampled: bool) -> String {
        if resampled {
            format!("level {level} \u{00b7} resampled")
        } else {
            format!("level {level}")
        }
    }
}

/// A value as the probe shows it: `1.50 mM`, or `no value`.
pub fn value_text(value: Option<f32>, units: &str) -> String {
    value.map_or_else(
        || "no value".to_owned(),
        |v| format_quantity(f64::from(v), units, 3),
    )
}

/// The voxel of `grid`'s level `level` holding `p`, none beyond the grid's box (its faces are
/// the grid's).
pub fn voxel_at(grid: &VolumeGrid, level: u32, p: [f64; 3]) -> Option<[u32; 3]> {
    let size = f64::from(grid.voxel_size_at(level));
    let dims = grid.level_dims(level);
    let (lo, hi) = grid.bounds();
    let inside = (0..3).all(|a| {
        let slack = 1e-4 * f64::from(grid.voxel_size);
        p[a] >= f64::from(lo[a]) - slack && p[a] <= f64::from(hi[a]) + slack
    });
    inside.then(|| {
        [0, 1, 2].map(|a| {
            let v = ((p[a] - f64::from(grid.origin[a])) / size).floor();
            (v.max(0.0) as u32).min(dims[a].saturating_sub(1))
        })
    })
}

/// The voxel, time and level of a read, and the point's bits where a source reads the point
/// itself ([`BrickSource::resampled`]: its values are at points, not voxels).
type Key = ([u32; 3], u32, u8, Option<[u64; 3]>);

/// The probe of a window.
#[derive(Default)]
pub struct Probe {
    reads: Reads<(Key, Vec<Option<f32>>)>,
    /// The read wanted last and the one running.
    wanted: Option<Key>,
    running: Option<Key>,
    /// The last values read, and their key.
    last: Option<(Key, Vec<Option<f32>>)>,
}

impl Probe {
    /// A probe.
    pub fn new() -> Probe {
        Probe::default()
    }

    /// Whether the value of the point asked for last has not arrived yet.
    pub fn loading(&self) -> bool {
        self.wanted.is_some() && self.last.as_ref().map(|l| l.0) != self.wanted
    }

    /// The reading at `hit` (of a panel picking as `aim`) of the variables `sources` at output
    /// time `time`: none where the panel picks nothing and says nothing.
    pub fn at(
        &mut self,
        hit: Option<Hit>,
        aim: Aim,
        sources: &[(String, Arc<dyn BrickSource>)],
        time: u32,
    ) -> Option<ProbeReading> {
        self.collect();
        let Some(hit) = hit else {
            self.wanted = None;
            return match aim {
                Aim::Plane => Some(ProbeReading::OffTheGrid),
                Aim::Surfaces => Some(ProbeReading::PointAtASurface),
                Aim::Solid => None,
            };
        };
        let (_, first) = sources.first()?;
        let grid = first.grid();
        let position_um = hit.position.to_array().map(f64::from);
        // the finest level written at this time (a store may hold level 0 at some times only)
        let level = sources
            .iter()
            .map(|(_, s)| s.finest_level(time))
            .max()
            .unwrap_or(0);
        let Some(voxel) = voxel_at(&grid, u32::from(level), position_um) else {
            self.wanted = None;
            return Some(ProbeReading::OffTheGrid);
        };
        let point = sources
            .iter()
            .any(|(_, s)| s.resampled())
            .then(|| position_um.map(f64::to_bits));
        let key = (voxel, time, level, point);
        self.wanted = Some(key);
        if self.running.is_none() && self.last.as_ref().map(|l| l.0) != Some(key) {
            self.running = Some(key);
            let sources: Vec<Arc<dyn BrickSource>> =
                sources.iter().map(|(_, s)| s.clone()).collect();
            self.reads.spawn(async move {
                let mut values = Vec::with_capacity(sources.len());
                for source in &sources {
                    let read = source.sample_at(time, level, voxel, position_um).await;
                    values.push(read.ok().flatten());
                }
                (key, values)
            });
        }
        // the last values while they are of the time shown
        let values: Vec<Option<f32>> = match &self.last {
            Some(((_, t, _, _), values)) if *t == time => values.clone(),
            _ => vec![None; sources.len()],
        };
        Some(ProbeReading::Value {
            per_panel: sources
                .iter()
                .zip(values)
                .map(|((name, _), v)| (name.clone(), v))
                .collect(),
            level,
            position_um,
        })
    }

    /// The pointer is off the panels: nothing is wanted, and the read running ends unseen.
    pub fn leave(&mut self) {
        self.collect();
        self.wanted = None;
    }

    /// Take the reads that ended.
    fn collect(&mut self) {
        for (key, values) in self.reads.take() {
            if self.running == Some(key) {
                self.running = None;
            }
            self.last = Some((key, values));
        }
    }

    /// Whether reads are running (the window draws again when they end).
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }
}
