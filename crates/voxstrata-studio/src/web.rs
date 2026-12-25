//! Result stores over HTTP, for the browser: opening a field of a store that
//! `voxstrata serve` (or any server answering `Range` requests) serves, and measuring the reader.

use std::sync::Arc;
use voxstrata_data::Credential;

use futures_util::StreamExt;
use voxstrata_io::result5::ResultStore;
use voxstrata_io::zarr3::HttpStore;
use voxstrata_render::volume::BrickKey;

use crate::bridge::SourceSpec;
use crate::dataset::{Dataset, FieldOpener, OpenError, chosen, shown, store_name};
use crate::loader::IN_FLIGHT;

impl Dataset {
    /// Field `field` (or the first) of the store at `url` (of either kind), read with `token`
    /// (the bearer token of `voxstrata serve`).
    pub async fn open_url(
        url: &str,
        token: Option<Credential>,
        field: Option<String>,
    ) -> Result<Dataset, OpenError> {
        Dataset::open_http(url, token, field)
            .await
            .map(|d| d.at(url))
    }

    /// [`Dataset::open_url`], its address not named.
    async fn open_http(
        url: &str,
        token: Option<Credential>,
        field: Option<String>,
    ) -> Result<Dataset, OpenError> {
        let http = voxstrata_io::zarr3::store_at(url, token.clone());
        let root = voxstrata_io::zarr3::metadata(http.as_ref(), "")
            .await
            .map_err(voxstrata_io::IoError::from)?;
        // a mesh is held by the page's mesh worker: it is read and its pieces are made there
        if voxstrata_io::contract_of(&root)? == voxstrata_io::Contract::Mesh
            && let Some(ask) = crate::mesh_worker::mesh_link()
        {
            let remote = crate::mesh_worker::RemoteMesh::open(url, token, ask).await?;
            let name = store_name(url);
            return Ok(Dataset::of_remote_mesh(
                name,
                Arc::new(remote),
                field.as_deref(),
            )?);
        }
        let store = match voxstrata_io::open_with_root(http, &root).await? {
            voxstrata_io::Opened::Voxels(store) => store,
            voxstrata_io::Opened::Mesh(store) => {
                return Ok(Dataset::of_mesh(store_name(url), store, field.as_deref())?);
            }
            // (its areas triangulated here, on the window's thread: a few ms for a slide's)
            voxstrata_io::Opened::Geometry(store) => {
                let at = Some((url.to_owned(), token));
                let name = store_name(url);
                return Ok(Dataset::of_geometry(name, store, field.as_deref(), at)?);
            }
        };
        let at = Where {
            url: url.to_owned(),
            token,
        };
        let opened = open(store, store_name(url), field, Arc::new(at)).await?;
        Ok(opened.find_most().await)
    }
}

/// Where a store is read: a decode worker opens its fields there again.
struct Where {
    url: String,
    token: Option<Credential>,
}

async fn open(
    store: Arc<ResultStore>,
    name: String,
    field: Option<String>,
    at: Arc<Where>,
) -> Result<Dataset, String> {
    let fields = shown(&store);
    let field = chosen(field.as_deref(), &fields)?;
    let source = store.field(&field).await.map_err(|e| e.to_string())?;
    let opener: FieldOpener = {
        let (store, name, at) = (store.clone(), name.clone(), at.clone());
        Arc::new(move |field, sender| {
            let (store, name, at) = (store.clone(), name.clone(), at.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let _ = sender.send(open(store, name, Some(field), at).await);
            });
        })
    };
    let spec = SourceSpec::Store {
        url: at.url.clone(),
        token: at.token.clone(),
        field: field.clone(),
    };
    Ok(
        Dataset::new(&name, "result/5", fields, &field, source, Some(opener))
            .with_store(store)
            .with_spec(spec),
    )
}

/// Read every brick of `level` at time index `time` of field `field` of the store at `url`,
/// [`IN_FLIGHT`] at once as the window does; the bricks per second (each 1 MiB of `f32`).
pub async fn bench_bricks(
    url: &str,
    token: Option<Credential>,
    field: &str,
    level: u8,
    time: u32,
) -> Result<f64, String> {
    let store = ResultStore::open(Arc::new(HttpStore::new(url, token)))
        .await
        .map_err(|e| e.to_string())?;
    let source = store.field(field).await.map_err(|e| e.to_string())?;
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
