//! The images of a result/5 store: what each is (its `voxstrata` attribute) and what a reader of
//! one needs to know about it.

use std::sync::Arc;

use contracts::{ImageKind, VoxelResultMeta};
use glam::Vec3;
use serde_json::Value;
use voxstrata_data::{DataError, ImageInfo};
use voxstrata_render::volume::VolumeGrid;

use super::movie::{Axis, MovieOf};

/// What a reader of one image needs: where it is, the grid and the time axis of the store (shared
/// with the store, which raises the times written as the store grows), and the image's part of
/// the movie where the store has one of it.
#[derive(Clone, Debug)]
pub(crate) struct ImageSpec {
    /// The image's name.
    pub name: String,
    /// Its group: `fields/<name>`, `properties/<name>` or `tags`.
    pub group: String,
    /// Whether it changes over time (axes t, z, y, x), as the fields do.
    pub timed: bool,
    /// The voxels of level 0, x, y and z.
    pub dims: [u32; 3],
    /// The lower corner of the grid in um.
    pub origin: Vec3,
    /// The edge of a voxel in um.
    pub voxel_size: f32,
    /// The times the store is shown at, and how many are written.
    pub axis: Arc<Axis>,
    /// The units of the values.
    pub units: String,
    /// The paths of the levels the image's multiscales list, finest first.
    pub levels: Option<Vec<String>>,
    /// What its levels hold at each output time (shared with the store, which reads it again as
    /// it grows).
    pub held: Arc<std::sync::RwLock<super::held::Held>>,
    /// The image in the movie, where the store has a movie of it.
    pub movie: Option<MovieOf>,
}

/// Where the values of a level of an image at a time are read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Frame {
    /// In the image, which is fixed over the run.
    Fixed,
    /// In the image at this output time.
    Output(u32),
    /// In the movie at this movie time, where the values of the level span `range` (none: it
    /// has no value there).
    Movie {
        /// The movie time.
        time: u32,
        /// The range of the level at it.
        range: Option<[f32; 2]>,
    },
}

impl ImageSpec {
    /// The times of the image: those of the store's axis, one for an image fixed over the run.
    pub fn times(&self) -> u32 {
        if self.timed { self.axis.len() } else { 1 }
    }

    /// The leading times written.
    pub fn written(&self) -> u32 {
        if self.timed { self.axis.written() } else { 1 }
    }

    /// The output times of the image, which its levels record a range of each: one for an image
    /// fixed over the run.
    pub fn outputs(&self) -> u32 {
        if self.timed { self.axis.outputs() } else { 1 }
    }

    /// The times in s (0 for an image fixed over the run).
    pub fn time_values(&self) -> Vec<f64> {
        if self.timed {
            self.axis.times().to_vec()
        } else {
            vec![0.0]
        }
    }

    /// The time unit.
    pub fn time_unit(&self) -> String {
        if self.timed { "s" } else { "" }.to_owned()
    }

    /// The grid of `levels` levels.
    pub fn grid(&self, levels: usize) -> VolumeGrid {
        VolumeGrid::new(self.dims, levels as u32, self.voxel_size, self.origin)
    }

    /// What a timed image shows at time index `time`: the output time it reads its own values
    /// at (the time itself, or the last one before it for an image the movie does not hold),
    /// and its movie time where the movie holds the image there.
    fn shown(&self, time: u32) -> (Option<u32>, Option<(u32, &MovieOf)>) {
        let Some(mark) = self.axis.mark(time) else {
            return (None, None);
        };
        let movie = mark.movie.zip(self.movie.as_ref());
        let output = mark.output.filter(|_| mark.exact || movie.is_none());
        (output, movie)
    }

    /// The finest level holding time index `time`.
    pub fn finest_level(&self, time: u32) -> u8 {
        let held = self.held.read().expect("the image's levels");
        if !self.timed {
            return held.finest(time);
        }
        let (output, movie) = self.shown(time);
        let own = output.map(|t| held.finest(t));
        let film = movie.map(|(_, film)| film.level);
        match (own, film) {
            (Some(a), Some(b)) => a.min(b),
            (a, b) => a.or(b).unwrap_or(0),
        }
    }

    /// The extent of the values at time index `time`, as the store records it: that of the
    /// finest level holding the time.
    pub fn extent_at(&self, time: u32) -> Option<[f32; 2]> {
        let held = self.held.read().expect("the image's levels");
        if !self.timed {
            return held.extent(time);
        }
        match self.shown(time) {
            (Some(t), Some((m, film))) if film.level < held.finest(t) => film.extent(m),
            (Some(t), _) => held.extent(t),
            (None, Some((m, film))) => film.extent(m),
            (None, None) => None,
        }
    }

    /// The extent of the values over the times written, as the store records it.
    pub fn extent_written(&self) -> Option<[f32; 2]> {
        if self.movie.is_none() {
            let outputs = if self.timed {
                self.axis.outputs_written()
            } else {
                1
            };
            let held = self.held.read().expect("the image's levels");
            return held.extent_until(outputs);
        }
        (0..self.written())
            .filter_map(|t| self.extent_at(t))
            .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
    }

    /// Where level `level` of time index `time` is read. An error where it is not written: the
    /// time is not, or its finest levels are not (a brick of them would be all NaN, posing as
    /// data). At an output time the image's own values are read where it holds the level, else
    /// the movie's.
    pub fn frame(&self, time: u32, level: u8) -> Result<Frame, DataError> {
        self.check_written(time)?;
        if !self.timed {
            return Ok(Frame::Fixed);
        }
        let (output, movie) = self.shown(time);
        if let Some(t) = output
            && level >= self.held.read().expect("the image's levels").finest(t)
        {
            return Ok(Frame::Output(t));
        }
        match movie {
            Some((time, film)) if level >= film.level => Ok(Frame::Movie {
                time,
                range: film.range(level, time),
            }),
            _ => Err(DataError::NotWritten),
        }
    }

    /// An error where time index `time` is not written.
    pub fn check_written(&self, time: u32) -> Result<(), DataError> {
        if time >= self.written() {
            Err(DataError::NotWritten)
        } else {
            Ok(())
        }
    }

    /// The output times whose coarsest level gives the default colour range: the first, middle
    /// and last written.
    pub fn range_times(&self) -> Vec<u32> {
        let w = if self.timed {
            self.axis.outputs_written()
        } else {
            1
        };
        let mut times = match w {
            0 => Vec::new(),
            w => vec![0, (w - 1) / 2, w - 1],
        };
        times.dedup();
        times
    }

    /// The index along the first axes of the image's arrays at `frame`: `[t]` of a field (the
    /// output time, or the movie time in the movie's arrays), none of a property.
    pub fn lead(frame: Frame) -> Vec<u64> {
        match frame {
            Frame::Fixed => Vec::new(),
            Frame::Output(time) | Frame::Movie { time, .. } => vec![u64::from(time)],
        }
    }

    /// Where the image's own values are read at output time `output` (of a timed image).
    pub fn at_output(&self, output: u32) -> Frame {
        if self.timed {
            Frame::Output(output)
        } else {
            Frame::Fixed
        }
    }
}

/// The range of `values` (finite ones), widened by `range`.
pub(crate) fn widen(range: &mut [f32; 2], values: &[f32]) {
    for &v in values.iter().filter(|v| v.is_finite()) {
        *range = [range[0].min(v), range[1].max(v)];
    }
}

/// `[0, 1]` for a range that holds no value.
pub(crate) fn or_unit(range: [f32; 2]) -> [f32; 2] {
    if range[0] > range[1] {
        [0.0, 1.0]
    } else {
        range
    }
}

/// An image the root of a store names, by its section.
pub(crate) struct Named {
    pub name: String,
    pub group: String,
    pub kind: ImageKind,
}

/// The images of a store in order: its fields, then its properties, then its tags and its
/// domain.
pub(crate) fn named(meta: &VoxelResultMeta) -> Vec<Named> {
    let fields = meta.fields.iter().map(|n| Named {
        name: n.clone(),
        group: format!("fields/{n}"),
        kind: ImageKind::Field,
    });
    let properties = meta.properties.iter().map(|n| Named {
        name: n.clone(),
        group: format!("properties/{n}"),
        kind: ImageKind::Property,
    });
    let tags = (!meta.tags.is_empty()).then(|| Named {
        name: "tags".to_owned(),
        group: "tags".to_owned(),
        kind: ImageKind::Tags,
    });
    let domain = meta.domain.then(|| Named {
        name: "domain".to_owned(),
        group: "domain".to_owned(),
        kind: ImageKind::Domain,
    });
    fields.chain(properties).chain(tags).chain(domain).collect()
}

/// The description of image `named` from its group's metadata (`None`: none was found): its
/// `voxstrata` attribute where it reads as the contract's image info, else what can be told;
/// the names of its categories where the group's attribute `categories` lists them (a store of
/// a run in Studio's page: the states of the exclusive HCC model).
pub(crate) fn info(named: &Named, group: Option<&Value>) -> ImageInfo {
    let categories: Vec<String> = group
        .and_then(|g| g["attributes"]["categories"].as_array())
        .map(|c| {
            c.iter()
                .filter_map(|n| n.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let attribute = group.map(|g| &g["attributes"]["voxstrata"]);
    match attribute.and_then(|a| serde_json::from_value::<contracts::ImageInfo>(a.clone()).ok()) {
        Some(i) => ImageInfo {
            name: named.name.clone(),
            long_name: i.long_name,
            units: i.units,
            kind: i.kind,
            description: i.description,
            categories,
        },
        None => ImageInfo {
            name: named.name.clone(),
            long_name: named.name.clone(),
            units: attribute
                .and_then(|a| a["units"].as_str())
                .unwrap_or_default()
                .to_owned(),
            kind: named.kind,
            description: String::new(),
            categories,
        },
    }
}

/// The level paths the OME multiscales of a group's metadata list, finest first.
pub(crate) fn level_paths(group: Option<&Value>) -> Option<Vec<String>> {
    group?["attributes"]["ome"]["multiscales"][0]["datasets"]
        .as_array()
        .map(|d| {
            d.iter()
                .filter_map(|d| d["path"].as_str().map(str::to_owned))
                .collect()
        })
}
