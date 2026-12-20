//! The time courses of the pinned points: a lane per variable, in it a line per point, read from
//! the store a brick per time and distinct brick of the points (none kept); of a mesh, the store's
//! value at each point, as the probe reads it. [`AT_ONCE`] times are
//! read at once for all lanes together, those nearest the time shown first, so that every lane
//! fills around it before any lane's far times; a time counts once every lane has it. All points
//! are read at one level: the finest whose reads fit [`COURSE_READS`], else the coarsest, and no
//! finer than a level written at every time. A new point reads its own times alone; a new level
//! or store reads them all again. A value is none (a gap) where the store holds none and at a
//! time not written.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use voxstrata_data::volume::BrickSource;
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};

use crate::pins::{Pin, Pins};
use crate::probe::voxel_at;
use crate::reads::Reads;

/// The budget of brick reads of a course load (voxstrata-viewer's `COURSE_READS`).
pub const COURSE_READS: usize = 2048;

/// The times read at once.
pub const AT_ONCE: usize = 4;

/// A point's line in a lane: its values at the output times.
#[derive(Clone, Debug, PartialEq)]
pub struct CourseLine {
    /// The point's number.
    pub pin: u8,
    /// Per output time its value; none where there is none, or not read yet.
    pub values: Vec<Option<f32>>,
}

/// The lane of a variable.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    /// The variable.
    pub variable: String,
    /// Its units.
    pub units: String,
    /// The output times, s.
    pub times: Vec<f64>,
    /// A line per point.
    pub lines: Vec<CourseLine>,
}

/// A point as its course knows it: its number and where it is (a point moved is another).
type PinKey = (u8, [u64; 3]);

fn pin_key(p: &Pin) -> PinKey {
    (p.number, p.at.map(f64::to_bits))
}

/// A point's values so far: per variable per time; and per time whether it was read.
type PinValues = (Vec<Vec<Option<f32>>>, Vec<bool>);

/// The values of the points read at a time: per point, per variable.
type TimeRead = (u64, u32, Result<Vec<(PinKey, Vec<Option<f32>>)>, String>);

/// The time courses of a window.
#[derive(Default)]
pub struct Courses {
    reads: Reads<TimeRead>,
    /// Bumped when the store or the level changes: reads of an older one are dropped.
    generation: u64,
    /// The sources' identities the courses are of.
    sources: Vec<usize>,
    level: Option<u8>,
    /// Whether a source is resampled from a mesh: its values are the mesh's at the points, of no
    /// level.
    resampled: bool,
    /// Per point: per variable its values; and the times read for it.
    values: HashMap<PinKey, PinValues>,
    in_flight: BTreeSet<u32>,
    written: u32,
    failure: Option<String>,
}

/// The finest level of `grids` whose reads for `points` at `written` times fit the budget, else
/// the coarsest.
fn course_level(grids: &[VolumeGrid], points: &[[f64; 3]], written: u32) -> u8 {
    let levels = grids.iter().map(|g| g.levels).min().unwrap_or(1).max(1);
    for level in 0..levels {
        let reads: usize = grids
            .iter()
            .map(|g| {
                points
                    .iter()
                    .filter_map(|&p| voxel_at(g, level, p))
                    .map(|v| v.map(|c| c / CORE))
                    .collect::<BTreeSet<_>>()
                    .len()
            })
            .sum::<usize>()
            * written as usize;
        if reads <= COURSE_READS {
            return level as u8;
        }
    }
    (levels - 1) as u8
}

impl Courses {
    /// The lanes of the points `pins` over the variables `sources`, the time shown being
    /// `shown`; reads the next times.
    pub fn poll(
        &mut self,
        pins: &Pins,
        sources: &[(String, Arc<dyn BrickSource>)],
        shown: u32,
    ) -> Vec<Lane> {
        let identities: Vec<usize> = sources
            .iter()
            .map(|(_, s)| Arc::as_ptr(s).cast::<()>() as usize)
            .collect();
        let written = sources.iter().map(|(_, s)| s.written()).min().unwrap_or(0);
        let times = sources
            .first()
            .map(|(_, s)| s.time_values())
            .unwrap_or_default();
        let grids: Vec<VolumeGrid> = sources.iter().map(|(_, s)| s.grid()).collect();
        let points: Vec<[f64; 3]> = pins.iter().map(|p| p.at).collect();
        // no finer than a level the store holds at every time written (a store may write its
        // finest level at some times only): one line without gaps, of one level
        let held = sources
            .iter()
            .flat_map(|(_, s)| (0..written).map(|t| s.finest_level(t)))
            .max()
            .unwrap_or(0);
        let level = course_level(&grids, &points, written).max(held);
        if identities != self.sources || Some(level) != self.level {
            self.generation += 1;
            self.sources = identities;
            self.level = Some(level);
            self.resampled = sources.iter().any(|(_, s)| s.resampled());
            self.values.clear();
            self.in_flight.clear();
            self.failure = None;
        }
        // the points pinned, each with its values so far
        let count = times.len().max(written as usize);
        let keys: Vec<PinKey> = pins.iter().map(pin_key).collect();
        self.values.retain(|k, _| keys.contains(k));
        for key in &keys {
            self.values
                .entry(*key)
                .or_insert_with(|| (vec![vec![None; count]; sources.len()], vec![false; count]));
        }
        for (generation, time, result) in self.reads.take() {
            if generation != self.generation {
                continue;
            }
            self.in_flight.remove(&time);
            match result {
                Ok(read) => {
                    for (key, per_variable) in read {
                        if let Some((values, loaded)) = self.values.get_mut(&key) {
                            for (lane, v) in values.iter_mut().zip(per_variable) {
                                if let Some(slot) = lane.get_mut(time as usize) {
                                    *slot = v;
                                }
                            }
                            if let Some(l) = loaded.get_mut(time as usize) {
                                *l = true;
                            }
                        }
                    }
                }
                Err(e) => self.failure = Some(e),
            }
        }
        self.written = written;
        if self.failure.is_none() {
            self.read_next(sources, shown, level, written);
        }
        sources
            .iter()
            .enumerate()
            .map(|(v, (name, source))| Lane {
                variable: name.clone(),
                units: source.units(),
                times: times.clone(),
                lines: pins
                    .iter()
                    .map(|p| CourseLine {
                        pin: p.number,
                        values: self.values[&pin_key(p)].0[v].clone(),
                    })
                    .collect(),
            })
            .collect()
    }

    /// Start reading the times nearest `shown` some point lacks, up to [`AT_ONCE`] at once.
    fn read_next(
        &mut self,
        sources: &[(String, Arc<dyn BrickSource>)],
        shown: u32,
        level: u8,
        written: u32,
    ) {
        let mut order: Vec<u32> = (0..written).collect();
        order.sort_by_key(|&t| (t.abs_diff(shown), t));
        for time in order {
            if self.in_flight.len() >= AT_ONCE {
                break;
            }
            if self.in_flight.contains(&time) {
                continue;
            }
            let lacking: Vec<(PinKey, [f64; 3])> = self
                .values
                .iter()
                .filter(|(_, (_, loaded))| !loaded.get(time as usize).copied().unwrap_or(true))
                .map(|(k, _)| (*k, k.1.map(f64::from_bits)))
                .collect();
            if lacking.is_empty() {
                continue;
            }
            self.in_flight.insert(time);
            let generation = self.generation;
            let sources: Vec<(String, Arc<dyn BrickSource>)> = sources.to_vec();
            self.reads.spawn(async move {
                let result = read_time(&sources, &lacking, time, level).await;
                (generation, time, result)
            });
        }
    }

    /// What the plot says while times arrive: `Loading 1 of 4 times`.
    pub fn status(&self) -> Option<String> {
        if self.values.is_empty() || self.failure.is_some() || self.written == 0 {
            return None;
        }
        let loaded = (0..self.written as usize)
            .filter(|&t| {
                self.values
                    .values()
                    .all(|(_, l)| l.get(t).copied().unwrap_or(false))
            })
            .count();
        (loaded < self.written as usize)
            .then(|| format!("Loading {loaded} of {} times", self.written))
    }

    /// The level read, as the plot names it: `Values from level 1`, or `Values from the mesh` of
    /// a mesh (read at the points themselves); none after a failure.
    pub fn level_text(&self) -> Option<String> {
        if self.failure.is_some() || self.values.is_empty() {
            return None;
        }
        if self.resampled {
            return self.level.map(|_| "Values from the mesh".to_owned());
        }
        self.level.map(|l| format!("Values from level {l}"))
    }

    /// Why the courses stopped, if a read failed.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// The level the courses read (none before the first).
    pub fn level(&self) -> Option<u8> {
        self.level
    }

    /// Whether reads are running.
    pub fn busy(&self) -> bool {
        !self.in_flight.is_empty()
    }
}

/// The values of `points` at `time` of each variable of `sources` at `level`: a brick read per
/// distinct brick of the points; of a source resampled from a mesh, the store's value at each
/// point ([`BrickSource::sample_at`], a store chunk), as the probe reads it.
async fn read_time(
    sources: &[(String, Arc<dyn BrickSource>)],
    points: &[(PinKey, [f64; 3])],
    time: u32,
    level: u8,
) -> Result<Vec<(PinKey, Vec<Option<f32>>)>, String> {
    let mut out: Vec<(PinKey, Vec<Option<f32>>)> =
        points.iter().map(|(k, _)| (*k, Vec::new())).collect();
    for (name, source) in sources {
        let grid = source.grid();
        let voxels: Vec<Option<[u32; 3]>> = points
            .iter()
            .map(|(_, p)| voxel_at(&grid, u32::from(level), *p))
            .collect();
        if source.resampled() {
            // the store's value at the point itself, as the probe reads it: not the voxel's
            // resampled one
            for (slot, (voxel, (_, p))) in out.iter_mut().zip(voxels.iter().zip(points)) {
                let value = match voxel {
                    Some(voxel) => source
                        .sample_at(time, level, *voxel, *p)
                        .await
                        .map_err(|e| format!("The time course of {name} could not be read: {e}"))?,
                    None => None,
                };
                slot.1.push(value);
            }
            continue;
        }
        let bricks: BTreeSet<[u32; 3]> = voxels
            .iter()
            .flatten()
            .map(|v| v.map(|c| c / CORE))
            .collect();
        let mut read: HashMap<[u32; 3], Vec<f32>> = HashMap::new();
        for brick in bricks {
            let texels = source
                .brick_async(BrickKey { time, level, brick })
                .await
                .map_err(|e| format!("The time course of {name} could not be read: {e}"))?;
            read.insert(brick, texels);
        }
        for (slot, voxel) in out.iter_mut().zip(&voxels) {
            let value = voxel.and_then(|v| {
                let texels = read.get(&v.map(|c| c / CORE))?;
                let [i, j, k] = v.map(|c| c % CORE + 1);
                let x = texels[(i + BRICK * (j + BRICK * k)) as usize];
                (!x.is_nan()).then_some(x)
            });
            slot.1.push(value);
        }
    }
    Ok(out)
}
