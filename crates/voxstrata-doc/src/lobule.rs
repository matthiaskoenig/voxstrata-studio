//! The lobule demo's inputs as a link names them (`scene=lobule2d&lobule.radius=250&…`,
//! `docs/url.md`): each within its bounds, none of them the demo's default. The run panel holds
//! the values; this is what goes in the address, so that a reload runs the same. The lobule's
//! own are the 2D lobule's (a slab's lobule is fixed); the duration is every lobule scene's.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::hcc::within;

/// The lobule demo's inputs a link names: each none at the demo's default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LobuleRun {
    /// The radius of the hexagonal lobule, um, 100 to 600 (`lobule.radius`).
    pub radius_um: Option<f64>,
    /// The rings of neighbouring lobules, 0 to 4 (`lobule.rings`).
    pub rings: Option<u32>,
    /// How far the veins are moved, a fraction of the radius, 0 to 0.25 (`lobule.jitter`).
    pub jitter: Option<f64>,
    /// The seed of the jitter, 0 to 9999 (`lobule.seed`).
    pub seed: Option<u32>,
    /// The radius of the central vein, um, 1 to 200 (`lobule.central`).
    pub central_um: Option<f64>,
    /// The radius of the portal veins at the corners, um, 1 to 200 (`lobule.portal`).
    pub portal_um: Option<f64>,
    /// The size of the elements at the walls of the veins, um, 2 to 100 (`lobule.wall`).
    pub wall_um: Option<f64>,
    /// The size of the elements in the interior, um, 2 to 200 (`lobule.interior`).
    pub interior_um: Option<f64>,
    /// The time simulated, whole minutes, 1 to 1440 (`lobule.minutes`): every lobule scene's.
    pub minutes: Option<u32>,
}

impl LobuleRun {
    /// Whether it names nothing: every input at the demo's default.
    pub fn is_empty(&self) -> bool {
        *self == LobuleRun::default()
    }

    /// The inputs a slab runs with: its duration alone (its lobule is fixed).
    pub fn of_slab(&self) -> LobuleRun {
        LobuleRun {
            minutes: self.minutes,
            ..LobuleRun::default()
        }
    }
}

/// The names of the lobule demo's inputs, in the order a query writes them.
pub const NAMES: &[&str] = &[
    "lobule.radius",
    "lobule.rings",
    "lobule.jitter",
    "lobule.seed",
    "lobule.central",
    "lobule.portal",
    "lobule.wall",
    "lobule.interior",
    "lobule.minutes",
];

/// The names of the 2D lobule's own inputs: all but the duration.
pub const LOBULE_NAMES: &[&str] = &[
    "lobule.radius",
    "lobule.rings",
    "lobule.jitter",
    "lobule.seed",
    "lobule.central",
    "lobule.portal",
    "lobule.wall",
    "lobule.interior",
];

/// The lobule's radius, um.
pub const RADIUS_UM: (f64, f64) = (100.0, 600.0);
/// The rings of neighbouring lobules.
pub const RINGS: (u32, u32) = (0, 4);
/// How far the veins are moved, a fraction of the radius.
pub const JITTER: (f64, f64) = (0.0, 0.25);
/// The seed of the jitter.
pub const SEEDS: (u32, u32) = (0, 9999);
/// The radius of a vein, um.
pub const VEIN_UM: (f64, f64) = (1.0, 200.0);
/// The size of the elements at the walls, um.
pub const WALL_UM: (f64, f64) = (2.0, 100.0);
/// The size of the elements in the interior, um.
pub const INTERIOR_UM: (f64, f64) = (2.0, 200.0);
/// The time simulated, min.
pub const MINUTES: (u32, u32) = (1, 1440);

/// A whole number within `(lo, hi)`.
fn whole(text: &str, (lo, hi): (u32, u32)) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|v| (lo..=hi).contains(v))
}

/// `v` to `decimals`, without trailing zeros.
fn shown(v: f64, decimals: i32) -> String {
    let scale = 10f64.powi(decimals);
    let r = (v * scale).round() / scale;
    format!("{}", if r == 0.0 { 0.0 } else { r })
}

/// Read the value of the lobule input `name` (one of [`NAMES`]) into `run`, a length to whole
/// um and the jitter to a hundredth; else what it is not and what is used instead, as a
/// link's note says them.
pub(crate) fn read(run: &mut LobuleRun, name: &str, value: &str) -> Result<(), (String, String)> {
    let bad = |expected: &str, instead: &str| Err((expected.to_owned(), instead.to_owned()));
    let um = |v: f64| v.round();
    match name {
        "lobule.radius" => match within(value, RADIUS_UM) {
            Some(v) => run.radius_um = Some(um(v)),
            None => return bad("a radius from 100 to 600 um", "the radius is 300 um"),
        },
        "lobule.rings" => match whole(value, RINGS) {
            Some(v) => run.rings = Some(v),
            None => return bad("a whole number of rings from 0 to 4", "the lobule has none"),
        },
        "lobule.jitter" => match within(value, JITTER) {
            Some(v) => run.jitter = Some((v * 100.0).round() / 100.0),
            None => return bad("a jitter from 0 to 0.25", "its veins are not moved"),
        },
        "lobule.seed" => match whole(value, SEEDS) {
            Some(v) => run.seed = Some(v),
            None => return bad("a whole number from 0 to 9999", "the seed 0 is used"),
        },
        "lobule.central" => match within(value, VEIN_UM) {
            Some(v) => run.central_um = Some(um(v)),
            None => {
                return bad(
                    "a radius from 1 to 200 um",
                    "the central vein's radius is 30 um",
                );
            }
        },
        "lobule.portal" => match within(value, VEIN_UM) {
            Some(v) => run.portal_um = Some(um(v)),
            None => {
                return bad(
                    "a radius from 1 to 200 um",
                    "the portal veins' radius is 25 um",
                );
            }
        },
        "lobule.wall" => match within(value, WALL_UM) {
            Some(v) => run.wall_um = Some(um(v)),
            None => return bad("a size from 2 to 100 um", "the walls' elements are 8 um"),
        },
        "lobule.interior" => match within(value, INTERIOR_UM) {
            Some(v) => run.interior_um = Some(um(v)),
            None => {
                return bad(
                    "a size from 2 to 200 um",
                    "the interior's elements are 30 um",
                );
            }
        },
        "lobule.minutes" => match whole(value, MINUTES) {
            Some(v) => run.minutes = Some(v),
            None => {
                return bad(
                    "a whole number of minutes from 1 to 1440",
                    "the run is 30 min",
                );
            }
        },
        _ => {}
    }
    Ok(())
}

/// The names and values of `run`, in the order of [`NAMES`]: what it names.
pub(crate) fn written(run: &LobuleRun) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let mut put = |name: &'static str, value: Option<String>| {
        if let Some(v) = value {
            out.push((name, v));
        }
    };
    put("lobule.radius", run.radius_um.map(|v| shown(v, 0)));
    put("lobule.rings", run.rings.map(|v| v.to_string()));
    put("lobule.jitter", run.jitter.map(|v| shown(v, 2)));
    put("lobule.seed", run.seed.map(|v| v.to_string()));
    put("lobule.central", run.central_um.map(|v| shown(v, 0)));
    put("lobule.portal", run.portal_um.map(|v| shown(v, 0)));
    put("lobule.wall", run.wall_um.map(|v| shown(v, 0)));
    put("lobule.interior", run.interior_um.map(|v| shown(v, 0)));
    put("lobule.minutes", run.minutes.map(|v| v.to_string()));
    out
}
