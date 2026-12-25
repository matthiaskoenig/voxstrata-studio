//! The images of a result/5 store: what each is (its `voxstrata` attribute) and what a reader of
//! one needs to know about it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use contracts::{ImageKind, VoxelResultMeta};
use glam::Vec3;
use serde_json::Value;
use voxstrata_data::{DataError, ImageInfo};
use voxstrata_render::volume::VolumeGrid;

/// What a reader of one image needs: where it is, the grid and times of the store, and how many
/// of the times are written (shared with the store, which raises it as the store grows).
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
    /// The output times of the store in s.
    pub time_values: Vec<f64>,
    /// The units of the values.
    pub units: String,
    /// The paths of the levels the image's multiscales list, finest first.
    pub levels: Option<Vec<String>>,
    /// The leading output times written.
    pub written: Arc<AtomicU32>,
    /// What its levels hold at each time (shared with the store, which reads it again as it
    /// grows).
    pub held: Arc<std::sync::RwLock<super::held::Held>>,
}

impl ImageSpec {
    /// The output times of the image: one for an image fixed over the run.
    pub fn times(&self) -> u32 {
        if self.timed {
            self.time_values.len() as u32
        } else {
            1
        }
    }

    /// The leading times written.
    pub fn written(&self) -> u32 {
        if self.timed {
            self.written.load(Ordering::Acquire).min(self.times())
        } else {
            1
        }
    }

    /// The times in s (0 for an image fixed over the run).
    pub fn time_values(&self) -> Vec<f64> {
        if self.timed {
            self.time_values.clone()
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

    /// The finest level holding time index `time`.
    pub fn finest_level(&self, time: u32) -> u8 {
        self.held.read().expect("the image's levels").finest(time)
    }

    /// The extent of the values at time index `time`, as the store records it.
    pub fn extent_at(&self, time: u32) -> Option<[f32; 2]> {
        self.held.read().expect("the image's levels").extent(time)
    }

    /// The extent of the values over the times written, as the store records it.
    pub fn extent_written(&self) -> Option<[f32; 2]> {
        self.held
            .read()
            .expect("the image's levels")
            .extent_until(self.written())
    }

    /// An error where level `level` of time index `time` is not written: the time is not, or
    /// its finest levels are not (a brick of them would be all NaN, posing as data).
    pub fn check_held(&self, time: u32, level: u8) -> Result<(), DataError> {
        self.check_written(time)?;
        if self.timed && level < self.finest_level(time) {
            return Err(DataError::NotWritten);
        }
        Ok(())
    }

    /// An error where time index `time` is not written.
    pub fn check_written(&self, time: u32) -> Result<(), DataError> {
        if time >= self.written() {
            Err(DataError::NotWritten)
        } else {
            Ok(())
        }
    }

    /// The times whose coarsest level gives the default colour range: the first, middle and last
    /// written.
    pub fn range_times(&self) -> Vec<u32> {
        let w = self.written();
        let mut times = match w {
            0 => Vec::new(),
            w => vec![0, (w - 1) / 2, w - 1],
        };
        times.dedup();
        times
    }

    /// The index along the first axes of time `time`: `[t]` of a field, none of a property.
    pub fn lead(&self, time: u32) -> Vec<u64> {
        if self.timed {
            vec![u64::from(time)]
        } else {
            Vec::new()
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
