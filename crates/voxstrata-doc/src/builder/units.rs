//! The units of the numbers of a study and its scene, which their schemas say in words alone.
//!
//! They are those of voxstrata's contracts (`docs/contracts.md`): length um, time s,
//! concentration mM, pressure Pa. A test walks both schemas and finds each number here.

use crate::command::Part;

/// A unit that is not the contracts' to say: that of the map a number is held against.
const OF_MAP: &str = "map unit";
/// A unit that is not the contracts' to say: that of the quantity in the cell model.
const OF_MODEL: &str = "model unit";

/// The units by place; `*` is any item of a list, or any key of a map: a key that a schema names
/// stands here by its name, so that the test misses one that is new.
const STUDY: &[(&str, &str)] = &[
    ("/bile/fraction", ""),
    ("/bile/k", "um^2"),
    ("/bile/root_pressure_pa", "Pa"),
    ("/bile/secretion_per_s", "1/s"),
    ("/bile/terminal_ball_um", "um"),
    (
        "/bile/terminal_conductance_total_um3_per_s_pa",
        "um^3/(s*Pa)",
    ),
    ("/bile/viscosity", "Pa*s"),
    ("/cells/atol", OF_MODEL),
    ("/cells/parameters/*/replace/above", OF_MAP),
    ("/cells/parameters/*/replace/value", OF_MODEL),
    ("/cells/parameters/*/value", OF_MODEL),
    ("/cells/rtol", ""),
    ("/cells/split_step", "s"),
    ("/cells/time_unit_s", "s"),
    ("/fields/*/boundaries/*/dirichlet", "mM"),
    ("/fields/*/boundaries/*/flux", "mM*um/s"),
    ("/fields/*/decay", "1/s"),
    ("/fields/*/diffusion", "um^2/s"),
    ("/fields/*/initial", "mM"),
    ("/fields/*/porosity", ""),
    ("/fields/*/source", "mM/s"),
    ("/mesh/refinements", ""),
    ("/perfusion/boundaries/*/pressure", "Pa"),
    ("/perfusion/direction/g0", "1/um"),
    ("/perfusion/k_across", "um^2"),
    ("/perfusion/k_along", "um^2"),
    (
        "/perfusion/terminal_conductance_total_um3_per_s_pa/*",
        "um^3/(s*Pa)",
    ),
    ("/perfusion/viscosity", "Pa*s"),
    ("/result/raster/levels", ""),
    ("/result/raster/origin_um/*", "um"),
    ("/result/raster/um_per_px", "um/px"),
    ("/solver/linear_rtol", ""),
    ("/time/dt", "s"),
    ("/time/end", "s"),
    ("/time/outputs/*", "s"),
    ("/voxel/ct/agents/*/k/*", "HU/mM"),
    ("/voxel/ct/hu0", "HU"),
    ("/voxel/curve_dt", "s"),
    ("/voxel/exclusive/center_um/*", "um"),
    ("/voxel/exclusive/resistant_fraction", ""),
    ("/voxel/exclusive/rotation_deg/*", "deg"),
    ("/voxel/exclusive/seed", ""),
    ("/voxel/exclusive/semiaxes_um/*", "um"),
    ("/voxel/exclusive/step_s", "s"),
    ("/voxel/exclusive/tumor_fraction", ""),
    ("/voxel/image_bits", ""),
    ("/voxel/images/*/level", ""),
    ("/voxel/images/*/times/*", "s"),
    ("/voxel/inflow/*/points/*/0", "s"),
    ("/voxel/inflow/*/points/*/1", "mM"),
    ("/voxel/initial_states/*/center_um/*", "um"),
    ("/voxel/initial_states/*/inside", ""),
    ("/voxel/initial_states/*/outside", ""),
    ("/voxel/initial_states/*/radius_um", "um"),
    ("/voxel/initial_states/*/rotation_deg/*", "deg"),
    ("/voxel/initial_states/*/semiaxes_um/*", "um"),
    ("/voxel/movie/bits", ""),
    ("/voxel/movie/every/*/step", "s"),
    ("/voxel/movie/every/*/until", "s"),
    ("/voxel/movie/level", ""),
    ("/voxel/mri/agents/*/r1/bile", "1/(mM*s)"),
    ("/voxel/mri/agents/*/r1/blood", "1/(mM*s)"),
    ("/voxel/mri/agents/*/r1/cells", "1/(mM*s)"),
    ("/voxel/mri/agents/*/r1/lumen", "1/(mM*s)"),
    ("/voxel/mri/agents/*/r2s/bile", "1/(mM*s)"),
    ("/voxel/mri/agents/*/r2s/blood", "1/(mM*s)"),
    ("/voxel/mri/agents/*/r2s/cells", "1/(mM*s)"),
    ("/voxel/mri/agents/*/r2s/lumen", "1/(mM*s)"),
    ("/voxel/mri/field_t", "T"),
    ("/voxel/mri/flip_deg", "deg"),
    ("/voxel/mri/level", ""),
    ("/voxel/mri/m0", ""),
    ("/voxel/mri/t1_s", "s"),
    ("/voxel/mri/t2s_s", "s"),
    ("/voxel/mri/te_s", "s"),
    ("/voxel/mri/tr_s", "s"),
    ("/voxel/neighborhoods/*/blocked_faces/*/voxel/*", ""),
    ("/voxel/neighborhoods/*/radius_um", "um"),
    ("/voxel/regions/*/max_um/*", "um"),
    ("/voxel/regions/*/min_um/*", "um"),
    ("/voxel/voxel_um", "um"),
];

/// As [`STUDY`], of a scene.
const SCENE: &[(&str, &str)] = &[
    ("/dimension", ""),
    ("/maps/*/no_value", OF_MAP),
    ("/maps/*/origin_um/*", "um"),
    ("/maps/*/um_per_px", "um/px"),
    ("/mesh/axial/height_um", "um"),
    ("/mesh/axial/layers", ""),
    ("/mesh/axial/spacing_um", "um"),
    ("/mesh/bead_um", "um"),
    ("/mesh/bounds_um/*/*", "um"),
    ("/mesh/centre/radius_um", "um"),
    ("/mesh/corner/radius_um", "um"),
    ("/mesh/jitter", ""),
    ("/mesh/lobule_radius_um", "um"),
    ("/mesh/radius_cutoff_um", "um"),
    ("/mesh/rings", ""),
    ("/mesh/seed", ""),
    ("/mesh/size/bead_um", "um"),
    ("/mesh/size/dist_max_um", "um"),
    ("/mesh/size/dist_min_um", "um"),
    ("/mesh/size/interior_um", "um"),
    ("/mesh/size/max_um", "um"),
    ("/mesh/size/min_um", "um"),
    ("/mesh/size/wall_um", "um"),
    ("/mesh/terminal_ball_um", "um"),
    ("/mesh/voxel_um", "um"),
    ("/slide/um_per_px", "um/px"),
];

/// The unit of the number at `pointer` of a file, as the contracts write it (`um^2/s`); the empty
/// text for a number without one, and none where the contracts have no number. An item of a list
/// is given by its number or by `*`.
///
/// The numbers of a coefficient's table (`.../points/*/0` and `.../points/*/1`) have the unit of
/// the map and that of the coefficient.
pub fn unit(part: Part, pointer: &str) -> Option<&'static str> {
    let table = match part {
        Part::Study => STUDY,
        Part::Scene => SCENE,
    };
    let of = |pointer: &str| {
        let found = table.iter().find(|(place, _)| matches(place, pointer));
        found.map(|(_, unit)| *unit)
    };
    of(pointer).or_else(|| {
        let (row, column) = pointer.rsplit_once('/')?;
        let (coefficient, _) = row.rsplit_once('/')?;
        let unit = of(coefficient.strip_suffix("/points")?)?;
        match column {
            "0" => Some(OF_MAP),
            "1" => Some(unit),
            _ => None,
        }
    })
}

/// Whether `pointer` is one of the places `place`, whose `*` is any key or number.
pub fn matches(place: &str, pointer: &str) -> bool {
    let mut tokens = pointer.split('/');
    place
        .split('/')
        .all(|a| tokens.next().is_some_and(|b| a == "*" || a == b))
        && tokens.next().is_none()
}
