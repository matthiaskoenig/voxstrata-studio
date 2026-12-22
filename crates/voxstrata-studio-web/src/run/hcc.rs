//! The HCC demo as the run worker is asked it: the bundle's study, scene, cell model and
//! composition (`live/hcc/`, the exclusive model's under `exclusive/`), read by the page and
//! made into the run of the form's settings ([`HccPlan::configure`]); the worker is given the
//! study and scene so made, the images to read and the lineage to export exactly.

use std::sync::Arc;

use js_sys::Array;
use voxstrata_studio::hcc_form::{HccPlan, HccSettings, ImageRead};
use voxstrata_studio::run_panel::RunRequest;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use super::object;

/// The text at `url`, or why not.
async fn text_at(url: &str) -> Result<String, String> {
    let fetch = js_sys::Reflect::get(&js_sys::global(), &"fetch".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .ok_or("this page cannot fetch")?;
    let failed = |e: JsValue| format!("{url} could not be read ({e:?})");
    let promise: js_sys::Promise = fetch
        .call1(&js_sys::global(), &url.into())
        .map_err(failed)?
        .dyn_into()
        .map_err(failed)?;
    let response: web_sys::Response = JsFuture::from(promise)
        .await
        .map_err(failed)?
        .dyn_into()
        .map_err(failed)?;
    if !response.ok() {
        return Err(format!("{url} could not be read ({})", response.status()));
    }
    let text = JsFuture::from(response.text().map_err(failed)?)
        .await
        .map_err(failed)?;
    text.as_string().ok_or_else(|| format!("{url} is not text"))
}

/// The run of `settings`, made of the bundle's files at `bundle`.
pub async fn plan(settings: HccSettings, bundle: &str) -> Result<Arc<HccPlan>, String> {
    let [study, scene, sbml, composition] = settings.template_files();
    let at = |file: &str| format!("{bundle}/live/hcc/{file}");
    let (study, scene, sbml, composition) = futures_util::future::try_join4(
        text_at(&at(study)),
        text_at(&at(scene)),
        text_at(&at(sbml)),
        text_at(&at(composition)),
    )
    .await?;
    let json = |text: &str, what: &str| {
        serde_json::from_str::<serde_json::Value>(text)
            .map_err(|e| format!("the bundle's HCC {what} is not JSON ({e})"))
    };
    let study = json(&study, "study")?;
    let scene = json(&scene, "scene")?;
    HccPlan::configure(settings, &study, &scene, &sbml, &composition).map(Arc::new)
}

/// The message which asks the run worker for the run `request` of `plan`, voxstrata's bundle at
/// `bundle`.
pub fn message(
    request: &RunRequest,
    plan: &HccPlan,
    bundle: &str,
) -> Result<js_sys::Object, JsValue> {
    let to_js = |v: &serde_json::Value| js_sys::JSON::parse(&v.to_string());
    let images = Array::new();
    for image in &plan.images {
        let read = match &image.read {
            ImageRead::Field(id) => object(&[("kind", "field".into()), ("id", id.into())])?,
            ImageRead::Cell(id) => object(&[("kind", "cell".into()), ("id", id.into())])?,
            ImageRead::Property(id) => object(&[("kind", "property".into()), ("id", id.into())])?,
            ImageRead::Flux(id, axis) => object(&[
                ("kind", "flux".into()),
                ("id", id.into()),
                ("axis", (*axis).into()),
            ])?,
        };
        images.push(&read);
    }
    let lineage: Array = plan.lineage.iter().map(JsValue::from).collect();
    let sbml = plan
        .inputs
        .get(2)
        .map(|i| String::from_utf8_lossy(&i.bytes).into_owned())
        .unwrap_or_default();
    object(&[
        ("type", "voxels".into()),
        ("bundle", bundle.into()),
        ("study", to_js(&plan.study)?),
        ("scene", to_js(&plan.scene)?),
        ("sbml", sbml.into()),
        ("images", images.into()),
        ("lineage", lineage.into()),
        ("memoryPages", plan.settings.engine_pages().into()),
        // the run's worker computes too
        ("workers", request.cores.saturating_sub(1).into()),
    ])
}
