//! The session: what the user chose that goes with them to the next store the window opens.
//!
//! Playback's looping and speed, the edges (a mesh's and a voxel store's apart) and each
//! variable's colour map, range mode and scale go to the next store, where its link gives none
//! of its own. A fixed range starts again from the next store's values: its ends were the last
//! store's. The camera does not go: another store opens fitted, unless its link gives one.
//! A panel whose variable is added again starts from the defaults (the chips' Add), and the
//! session takes it as it is when the next store opens.

use std::collections::HashMap;

use voxstrata_doc::{Colormap, Document, RangeMode, Shared};

/// How a variable was drawn: its colour map, range mode and scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    colormap: Colormap,
    range: RangeMode,
    log: bool,
}

/// What the window keeps of the stores it showed for the next one.
#[derive(Clone, Debug, Default)]
pub struct Session {
    /// Whether playback loops, as last set; none: never set.
    looping: Option<bool>,
    /// Playback's speed, as last set.
    speed: Option<f32>,
    /// The edges of a voxel store's panels and of a mesh's, as last set.
    edges: [Option<bool>; 2],
    /// Each variable's look, by its name, as last shown.
    looks: HashMap<String, Look>,
}

/// The range mode which stands for a fixed range whose ends the next store's values set
/// ([`Session::give`]): ends that are not numbers.
pub const FIXED_FROM_THE_VALUES: RangeMode = RangeMode::Fixed {
    lo: f64::NAN,
    hi: f64::NAN,
};

/// Whether `range` is a fixed range whose ends the store's values are still to set.
pub fn fixed_from_the_values(range: &RangeMode) -> bool {
    matches!(range, RangeMode::Fixed { lo, hi } if !lo.is_finite() || !hi.is_finite())
}

impl Session {
    /// Keep what `doc`, the document of the store left (`mesh`: a mesh store's), chose.
    pub fn keep(&mut self, doc: &Document, mesh: bool) {
        let s = &doc.shared;
        self.looping = Some(s.loop_);
        self.speed = Some(s.speed);
        if let Some(on) = doc.panels.iter().find_map(|p| p.settings.edges) {
            self.edges[usize::from(mesh)] = Some(on);
        }
        for panel in &doc.panels {
            let p = &panel.settings;
            self.looks.insert(
                panel.variable.clone(),
                Look {
                    colormap: p.colormap,
                    range: p.range,
                    log: p.log,
                },
            );
        }
    }

    /// Give `doc`, the document of the store opened (`mesh`: a mesh store's), what the session
    /// kept, where it holds the default: what its link gave stays.
    pub fn give(&self, doc: &mut Document, mesh: bool) {
        let default = Shared::default();
        let s = &mut doc.shared;
        if let Some(looping) = self.looping
            && s.loop_ == default.loop_
        {
            s.loop_ = looping;
        }
        if let Some(speed) = self.speed
            && s.speed == default.speed
        {
            s.speed = speed;
        }
        for panel in &mut doc.panels {
            let p = &mut panel.settings;
            if p.edges.is_none() {
                p.edges = self.edges[usize::from(mesh)];
            }
            let untouched =
                p.colormap == Colormap::default() && p.range == RangeMode::default() && !p.log;
            if let Some(look) = self.looks.get(&panel.variable).filter(|_| untouched) {
                p.colormap = look.colormap;
                p.log = look.log;
                p.range = match look.range {
                    RangeMode::Fixed { .. } => FIXED_FROM_THE_VALUES,
                    other => other,
                };
            }
        }
    }
}
