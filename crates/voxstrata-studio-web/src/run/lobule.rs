//! The lobule demo as the run worker is asked it: its scene (a lobule of the panel's
//! parameters, made by voxstrata's `lobuleScene`, or one of the bundle's slabs), the bundle's
//! demo study with its end and an output time each minute, and the bundle's cell model.

use js_sys::Reflect;
use voxstrata_studio::run_panel::{RunRequest, Scene};
use wasm_bindgen::prelude::*;

use super::object;

/// The time between two output times of the demo, s.
pub const OUTPUT_EVERY_S: f64 = 60.0;

/// The names of the lobule's tags and its zonation map, as the demo study names them.
const TAGS: [(&str, &str); 5] = [
    ("centre", "central_wall"),
    ("corner", "portal_wall"),
    ("outer", "field_cut"),
    ("area", "tissue"),
    ("zonation", "zonation"),
];

/// The message which asks the run worker for the run `request`, voxstrata's bundle at
/// `bundle`.
pub fn message(request: &RunRequest, bundle: &str) -> Result<js_sys::Object, JsValue> {
    let l = request.lobule;
    let scene = match request.scene {
        Scene::Lobule2d => {
            let params = object(&[
                ("lobuleRadiusUm", l.radius_um.into()),
                ("rings", l.rings.into()),
                ("jitter", l.jitter.into()),
                ("seed", l.seed.into()),
                ("centreRadiusUm", l.central_um.into()),
                ("cornerRadiusUm", l.portal_um.into()),
                ("wallSizeUm", l.wall_um.into()),
                ("interiorSizeUm", l.interior_um.into()),
            ])?;
            let tags = js_sys::Object::new();
            for (name, value) in TAGS {
                Reflect::set(&tags, &name.into(), &value.into())?;
            }
            object(&[("lobule", params.into()), ("tags", tags.into())])?
        }
        Scene::Slab3d => object(&[("url", format!("{bundle}/live/slab_h75.scene.json").into())])?,
        Scene::Slab3d150 => object(&[("url", format!("{bundle}/live/slab.scene.json").into())])?,
        // (asked of the worker by [`super::hcc`])
        Scene::Hcc => return Err("the HCC demo is not a lobule's".into()),
    };
    let end = f64::from(request.minutes) * 60.0;
    let study = object(&[
        ("url", format!("{bundle}/live/demo.study.json").into()),
        ("end", end.into()),
        ("every", OUTPUT_EVERY_S.into()),
    ])?;
    object(&[
        ("type", "run".into()),
        ("bundle", bundle.into()),
        ("scene", scene.into()),
        ("study", study.into()),
        ("sbml", format!("{bundle}/live/spt_liver_cell.xml").into()),
        // the run's worker computes too
        ("workers", request.cores.saturating_sub(1).into()),
    ])
}
