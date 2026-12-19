//! Result stores over HTTP, for the browser: opening a field of a store that
//! `voxstrata serve` (or any server answering `Range` requests) serves, and measuring the reader.

use std::sync::Arc;

use futures_util::StreamExt;
use voxstrata_data::volume::{BrickSource, FieldInfo, ResultField, store_fields};
use voxstrata_data::zarr3::HttpStore;
use voxstrata_render::volume::BrickKey;

use crate::dataset::{Dataset, FieldOpener};
use crate::loader::IN_FLIGHT;

/// The store's name in the title bar: the directory of its `result.zarr`.
fn store_name(url: &str) -> String {
    url.trim_end_matches('/')
        .trim_end_matches("/result.zarr")
        .rsplit('/')
        .next()
        .unwrap_or("store")
        .to_owned()
}

impl Dataset {
    /// Field `field` (or the first) of the result store at `url`, read with `token` (the
    /// bearer token of `voxstrata serve`).
    pub async fn open_url(
        url: &str,
        token: Option<String>,
        field: Option<String>,
    ) -> Result<Dataset, String> {
        open(
            Arc::new(HttpStore::new(url, token)),
            url.to_owned(),
            field,
            None,
        )
        .await
    }
}

async fn open(
    store: Arc<HttpStore>,
    url: String,
    field: Option<String>,
    fields: Option<Vec<FieldInfo>>,
) -> Result<Dataset, String> {
    let fields = match fields {
        Some(f) => f,
        None => store_fields(store.as_ref())
            .await
            .map_err(|e| e.to_string())?,
    };
    let field = field
        .or_else(|| fields.first().map(|f| f.name.clone()))
        .ok_or("the store has no fields")?;
    let source = ResultField::open(store.clone(), &field)
        .await
        .map_err(|e| e.to_string())?;
    let source: Arc<dyn BrickSource> = Arc::new(source);
    let (opener_store, opener_url, opener_fields) = (store, url.clone(), fields.clone());
    let opener: FieldOpener = Arc::new(move |name, sender| {
        let (store, url, fields) = (
            opener_store.clone(),
            opener_url.clone(),
            opener_fields.clone(),
        );
        wasm_bindgen_futures::spawn_local(async move {
            let _ = sender.send(open(store, url, Some(name), Some(fields)).await);
        });
    });
    Ok(Dataset::new(
        &store_name(&url),
        "result/5",
        fields,
        &field,
        source,
        Some(opener),
    ))
}

/// Read every brick of `level` at time index `time` of field `field` of the store at `url`,
/// [`IN_FLIGHT`] at once as the window does; the bricks per second (each 1 MiB of `f32`).
pub async fn bench_bricks(
    url: &str,
    token: Option<String>,
    field: &str,
    level: u8,
    time: u32,
) -> Result<f64, String> {
    let store = Arc::new(HttpStore::new(url, token));
    let source = ResultField::open(store, field)
        .await
        .map_err(|e| e.to_string())?;
    let [bx, by, bz] = source.grid().bricks(level.into());
    let keys: Vec<BrickKey> = (0..bz)
        .flat_map(|z| (0..by).flat_map(move |y| (0..bx).map(move |x| [x, y, z])))
        .map(|brick| BrickKey { time, level, brick })
        .collect();
    let start = js_sys::Date::now();
    let read: Vec<_> = futures_util::stream::iter(keys.iter().map(|k| source.brick_async(*k)))
        .buffer_unordered(IN_FLIGHT)
        .collect()
        .await;
    let seconds = (js_sys::Date::now() - start) / 1000.0;
    if let Some(Err(e)) = read.into_iter().find(Result::is_err) {
        return Err(e.to_string());
    }
    Ok(keys.len() as f64 / seconds)
}
