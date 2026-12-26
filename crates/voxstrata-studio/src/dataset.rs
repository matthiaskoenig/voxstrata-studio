//! What the window shows: a field's bricks or a mesh with its variables, and what the UI needs
//! to know about it.

use std::sync::{Arc, mpsc};
use voxstrata_data::Credential;

use voxstrata_data::BoxFuture;
use voxstrata_data::mesh::MeshSource;
use voxstrata_data::volume::{BrickSource, Synthetic};
use voxstrata_data::{ImageInfo, ImageKind};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::result5::{ResultStore, Totals};

use crate::about::Record;
use crate::bridge::SourceSpec;
use crate::mesh_worker::RemoteMesh;

/// Opens another field of the same store and sends the dataset once its metadata was read (on a
/// thread natively, a task in the browser).
#[cfg(not(target_arch = "wasm32"))]
pub type FieldOpener = Arc<dyn Fn(String, mpsc::Sender<Result<Dataset, String>>) + Send + Sync>;
/// Opens another field of the same store and sends the dataset once its metadata was read (on a
/// thread natively, a task in the browser).
#[cfg(target_arch = "wasm32")]
pub type FieldOpener = Arc<dyn Fn(String, mpsc::Sender<Result<Dataset, String>>)>;

/// Where a store's field `name` is read again (a decode worker opens it there).
#[cfg(not(target_arch = "wasm32"))]
type SpecOf = Arc<dyn Fn(&str) -> SourceSpec + Send + Sync>;

/// Why a store did not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// Its server asks for a token: none was given, or another.
    Locked(String),
    /// It was made again since its address was written: it is at another address now.
    MadeAgain,
    /// Anything else, in words.
    Other(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Locked(why) | OpenError::Other(why) => f.write_str(why),
            OpenError::MadeAgain => f.write_str(
                "the store was made again since this address was written, and its server does \
                 not list it any more. Open it from the server's list",
            ),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<String> for OpenError {
    fn from(why: String) -> OpenError {
        OpenError::Other(why)
    }
}

impl From<OpenError> for String {
    fn from(e: OpenError) -> String {
        e.to_string()
    }
}

impl From<voxstrata_io::IoError> for OpenError {
    fn from(e: voxstrata_io::IoError) -> OpenError {
        use voxstrata_data::DataError;
        match e {
            voxstrata_io::IoError::Data(DataError::MadeAgain) => OpenError::MadeAgain,
            voxstrata_io::IoError::Data(e @ DataError::Locked { .. }) => {
                OpenError::Locked(e.to_string())
            }
            e => OpenError::Other(e.to_string()),
        }
    }
}

/// What a dataset shows: the bricks of a field of voxels, or a mesh and its variables.
#[derive(Clone)]
pub enum Shown {
    /// The bricks of the field shown.
    Bricks(Arc<dyn BrickSource>),
    /// A mesh store: its every variable.
    Mesh(Arc<dyn MeshSource>),
    /// A geometry store: its pieces drawn over its rasters, its variables
    /// ([`Dataset::geometry`]).
    Geometry,
}

/// The data a window shows.
pub struct Dataset {
    /// The name in the title bar ("bile-200um").
    pub name: String,
    /// The contract or kind ("result/5", "synthetic").
    pub contract: String,
    /// The images of the store that can be shown (fields and properties).
    pub fields: Vec<ImageInfo>,
    /// The field shown.
    pub field: String,
    /// Its bricks, or the mesh.
    pub source: Shown,
    /// Opens the store's other fields (none: one field only, or a mesh, whose variables are
    /// open with it).
    pub opener: Option<FieldOpener>,
    /// The voxel store (its vessel trees, their lumen); none for a synthetic field or a mesh.
    pub store: Option<Arc<ResultStore>>,
    /// The mesh store, where this thread holds it.
    pub mesh_store: Option<Arc<Result4Store>>,
    /// The mesh store, where the mesh worker holds it (in the browser).
    pub remote_mesh: Option<Arc<crate::mesh_worker::RemoteMesh>>,
    /// Where another wasm instance (the browser's render and decode workers) opens the field
    /// again; none for a store on this machine's disk.
    pub spec: Option<SourceSpec>,
    /// The geometry store and what is made of it, where the store is one.
    pub geometry: Option<Arc<crate::geometry::Made>>,
    /// Where the store was opened from, as a link names it: its URL, or its directory on this
    /// machine (none: made here, as the synthetic field).
    pub address: Option<String>,
    /// Whether its panels open in the 3D view (a run's slab), unless a link says otherwise.
    pub opens_in_3d: bool,
    /// The output time at which the store's first variable shows the most (its largest value
    /// recorded; the first of equals), where a whole store of voxels opens.
    pub shows_most: usize,
    /// Whether it is the store of a run in this page, written as it is shown: it opens at its
    /// last output time written.
    pub live: bool,
    /// The number of the run in this page that Build mode shows the store of.
    pub page_run: Option<u32>,
}

/// Why the open of a run's store kept nothing: its run was let go while it opened (stopped and
/// run again, or its page let go).
const LET_GO: &str = "the run was let go as its store opened";

impl Dataset {
    /// A dataset of one field of `source`.
    pub fn new(
        name: &str,
        contract: &str,
        fields: Vec<ImageInfo>,
        field: &str,
        source: Arc<dyn BrickSource>,
        opener: Option<FieldOpener>,
    ) -> Dataset {
        Dataset {
            name: name.to_owned(),
            contract: contract.to_owned(),
            fields,
            field: field.to_owned(),
            source: Shown::Bricks(source),
            opener,
            store: None,
            mesh_store: None,
            remote_mesh: None,
            spec: None,
            geometry: None,
            address: None,
            opens_in_3d: false,
            shows_most: 0,
            live: false,
            page_run: None,
        }
    }

    /// The geometry store `store`, named `name` and read at `at` (none: on this machine's
    /// disk), showing raster `field` (or the first, where it has any): its pieces made here, so
    /// run it off the window's thread.
    pub fn of_geometry(
        name: String,
        store: Arc<voxstrata_io::geometry::GeometryStore>,
        field: Option<&str>,
        at: Option<crate::geometry::At>,
    ) -> Result<Dataset, String> {
        let made = crate::geometry::Made::of(&name, store, at, &[]);
        let fields = made.images();
        let field = match field {
            Some(f) if !fields.iter().any(|i| i.name == f) => {
                return Err(format!(
                    "The geometry store has no raster {f}: it has {}.",
                    if fields.is_empty() {
                        "none".to_owned()
                    } else {
                        fields
                            .iter()
                            .map(|i| i.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                ));
            }
            Some(f) => f.to_owned(),
            None => fields.first().map(|i| i.name.clone()).unwrap_or_default(),
        };
        Ok(Dataset {
            name,
            contract: contracts::GEOMETRY_VERSION.to_owned(),
            fields,
            field,
            source: Shown::Geometry,
            opener: None,
            store: None,
            mesh_store: None,
            remote_mesh: None,
            spec: None,
            geometry: Some(Arc::new(made)),
            address: None,
            opens_in_3d: false,
            shows_most: 0,
            live: false,
            page_run: None,
        })
    }

    /// The slide whose um frame the store is in (none: of no slide, or a voxel store).
    pub fn slide(&self) -> Option<contracts::Slide> {
        if let Some(s) = &self.mesh_store {
            return s.meta().slide;
        }
        if let Some(s) = &self.remote_mesh {
            return s.slide();
        }
        self.geometry
            .as_ref()
            .and_then(|g| g.store.frame_slide().cloned())
    }

    /// The mesh store `store`, named `name`, showing variable `field` (or the first): its
    /// variables are its images as the panels name them
    /// ([`voxstrata_doc::present::mesh_images`]).
    pub fn of_mesh(
        name: String,
        store: Arc<Result4Store>,
        field: Option<&str>,
    ) -> Result<Dataset, String> {
        let mut dataset = Dataset::of_mesh_source(name, store.clone(), field)?;
        dataset.mesh_store = Some(store);
        Ok(dataset)
    }

    /// The mesh store the mesh worker holds ([`Dataset::of_mesh`]).
    pub fn of_remote_mesh(
        name: String,
        store: Arc<crate::mesh_worker::RemoteMesh>,
        field: Option<&str>,
    ) -> Result<Dataset, String> {
        let mut dataset = Dataset::of_mesh_source(name, store.clone(), field)?;
        dataset.remote_mesh = Some(store);
        Ok(dataset)
    }

    /// The store of a run in this page, `store`, as it is written: named `name`, run `run` of the
    /// page, its panels in 3D where `in_3d`. Its mesh is held by the mesh worker where the page
    /// has one (the store read through the page: [`crate::mesh_worker::set_live_store`]), else
    /// here.
    pub async fn open_live(
        store: voxstrata_io::zarr3::MemoryStore,
        run: u32,
        name: String,
        in_3d: bool,
    ) -> Result<Dataset, String> {
        let root = voxstrata_io::zarr3::metadata(&store, "")
            .await
            .map_err(|e| e.to_string())?;
        if voxstrata_io::contract_of(&root).map_err(|e| e.to_string())?
            == voxstrata_io::Contract::Voxels
        {
            // read here, and by the mesh worker through the page (its bricks for the render
            // worker); a native window's host reads it here too
            if !crate::live_voxels::keep(run, store.clone()) {
                return Err(LET_GO.to_owned());
            }
            crate::mesh_worker::set_live_store(run, store.clone());
            let result = ResultStore::open(Arc::new(store))
                .await
                .map_err(|e| e.to_string())?;
            let mut dataset = live_voxels(name, Arc::new(result), run, None).await?;
            // the render worker reads its bricks through the mesh worker: started first
            #[cfg(target_arch = "wasm32")]
            if let Some(ask) = crate::mesh_worker::mesh_link() {
                if !crate::live_voxels::held(run) {
                    return Err(LET_GO.to_owned());
                }
                crate::mesh_worker::start_for_live_voxels(ask, run, &dataset.field).await?;
            }
            dataset.opens_in_3d = in_3d;
            return Ok(dataset);
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(ask) = crate::mesh_worker::mesh_link() {
            if !crate::live_voxels::held(run) {
                return Err(LET_GO.to_owned());
            }
            crate::mesh_worker::set_live_store(run, store);
            let remote = crate::mesh_worker::RemoteMesh::open_live(run, ask).await?;
            let mut dataset = Dataset::of_remote_mesh(name, Arc::new(remote), None)?;
            dataset.opens_in_3d = in_3d;
            dataset.live = true;
            return Ok(dataset);
        }
        let _ = run;
        let store = Result4Store::open(Arc::new(store))
            .await
            .map_err(|e| e.to_string())?;
        let mut dataset = Dataset::of_mesh(name, Arc::new(store), None)?;
        dataset.opens_in_3d = in_3d;
        dataset.live = true;
        Ok(dataset)
    }

    /// The mesh of `source`, named `name`, showing variable `field` (or the first).
    pub fn of_mesh_source(
        name: String,
        source: Arc<dyn MeshSource>,
        field: Option<&str>,
    ) -> Result<Dataset, String> {
        let fields = voxstrata_doc::present::mesh_images(&source.variables());
        let field = chosen(field, &fields)?;
        if !fields.iter().any(|f| f.name == field) {
            return Err(format!("The store has no variable {field}."));
        }
        Ok(Dataset {
            name,
            contract: "result/4".to_owned(),
            fields,
            field,
            source: Shown::Mesh(source),
            opener: None,
            store: None,
            mesh_store: None,
            remote_mesh: None,
            spec: None,
            geometry: None,
            address: None,
            opens_in_3d: false,
            shows_most: 0,
            live: false,
            page_run: None,
        })
    }

    /// The bricks shown (none: a mesh).
    pub fn bricks(&self) -> Option<Arc<dyn BrickSource>> {
        match &self.source {
            Shown::Bricks(source) => Some(source.clone()),
            Shown::Mesh(_) | Shown::Geometry => None,
        }
    }

    /// The mesh shown (none: voxels).
    pub fn mesh(&self) -> Option<Arc<dyn MeshSource>> {
        match &self.source {
            Shown::Mesh(source) => Some(source.clone()),
            Shown::Bricks(_) | Shown::Geometry => None,
        }
    }

    /// The store whose totals and record of its run are read: the voxel store, or the mesh
    /// store held here or in the mesh worker (none: a synthetic field).
    pub fn info(&self) -> Option<StoreInfo> {
        if let Some(store) = &self.store {
            return Some(StoreInfo::Voxels(store.clone()));
        }
        if let Some(store) = &self.mesh_store {
            return Some(StoreInfo::Mesh(store.clone()));
        }
        self.remote_mesh.clone().map(StoreInfo::Remote)
    }

    /// The store's vessel trees (none: it has none).
    pub fn vessels(&self) -> Option<VesselsOf<'_>> {
        if let Some(v) = self.store.as_ref().and_then(|s| s.vessels()) {
            return Some(VesselsOf::of(v));
        }
        if let Some(v) = self.mesh_store.as_ref().and_then(|s| s.vessels()) {
            return Some(VesselsOf::of(v));
        }
        let v = self.remote_mesh.as_ref()?.vessels()?;
        Some(VesselsOf {
            start: &v.start,
            end: &v.end,
            radius: &v.radius,
            tree: &v.tree,
            trees: &v.trees,
        })
    }

    /// The output times, in the unit of [`Dataset::time_unit`].
    pub fn times(&self) -> Vec<f64> {
        match &self.source {
            Shown::Bricks(source) => source.time_values(),
            Shown::Mesh(source) => source.times(),
            Shown::Geometry => Vec::new(),
        }
    }

    /// The unit of the output times, as the store gives it.
    pub fn time_unit(&self) -> String {
        match &self.source {
            Shown::Bricks(source) => source.time_unit(),
            Shown::Mesh(source) => source.time_unit(),
            Shown::Geometry => String::new(),
        }
    }

    /// The dataset of the result store `store`.
    pub fn with_store(mut self, store: Arc<ResultStore>) -> Dataset {
        self.store = Some(store);
        self
    }

    /// The dataset, opened from `address` (as a link names it).
    pub fn at(mut self, address: &str) -> Dataset {
        self.address = Some(address.to_owned());
        self
    }

    /// The dataset, which `spec` opens again elsewhere.
    pub fn with_spec(mut self, spec: SourceSpec) -> Dataset {
        self.spec = Some(spec);
        self
    }

    /// The analytic field of `edge`^3 voxels (for demos, tests and benchmarks).
    pub fn synthetic(edge: u32, levels: u32, times: u32) -> Dataset {
        Dataset {
            name: format!("synthetic-{edge}"),
            contract: "synthetic".to_owned(),
            fields: vec![ImageInfo::field("blobs", "")],
            field: "blobs".to_owned(),
            source: Shown::Bricks(Arc::new(Synthetic::new(edge, levels, times))),
            opener: None,
            store: None,
            mesh_store: None,
            remote_mesh: None,
            geometry: None,
            address: None,
            opens_in_3d: false,
            shows_most: 0,
            live: false,
            page_run: None,
            spec: Some(SourceSpec::Synthetic {
                edge,
                levels,
                times,
            }),
        }
    }

    /// The dataset, which opens at the time its store's first variable shows the most, by the
    /// ranges the store keeps of each time (where they cannot be read: at its first).
    pub(crate) async fn find_most(mut self) -> Dataset {
        let (Some(store), Some(first)) = (&self.store, self.fields.first()) else {
            return self;
        };
        let source = match &self.source {
            Shown::Bricks(source) if first.name == self.field => source.clone(),
            _ => match store.field(&first.name).await {
                Ok(source) => source,
                Err(_) => return self,
            },
        };
        let mut most: Option<(usize, f32)> = None;
        for time in 0..source.written() {
            if let Some([_, hi]) = source.extent_at(time)
                && hi.is_finite()
                && most.is_none_or(|(_, m)| hi > m)
            {
                most = Some((time as usize, hi));
            }
        }
        self.shows_most = most.map_or(0, |(time, _)| time);
        self
    }

    /// The first field of the store at `address`: a URL (read with `token`,
    /// [`Dataset::open_current`]), or a directory of this machine. It blocks on the network or
    /// the disk: run it off the window's thread.
    pub async fn open_at(address: &str, token: Option<Credential>) -> Result<Dataset, OpenError> {
        #[cfg(not(target_arch = "wasm32"))]
        if !(address.starts_with("http://") || address.starts_with("https://")) {
            return Dataset::open(std::path::Path::new(address), None);
        }
        Dataset::open_current(address, token, None).await
    }

    /// [`Dataset::open_url`]; a store of `voxstrata serve` made again since `url` was written
    /// (its generation is gone) is opened where its server serves it now.
    pub async fn open_current(
        url: &str,
        token: Option<Credential>,
        field: Option<String>,
    ) -> Result<Dataset, OpenError> {
        let opened = Dataset::open_url(url, token.clone(), field.clone()).await;
        let Err(OpenError::MadeAgain) = &opened else {
            return opened;
        };
        let Some(server) = crate::server_view::server_of_store(url) else {
            return opened;
        };
        let client = voxstrata_compute::serve::ServeClient::new(server, token.clone());
        match client.current_url(url).await {
            Ok(Some(now)) if now != url => Dataset::open_url(&now, token, field).await,
            Ok(_) => Err(OpenError::MadeAgain),
            Err(e) => Err(OpenError::Other(e.to_string())),
        }
    }

    /// Field `field` (or the first) of the store at `path`, of either kind
    /// ([`voxstrata_io::open_any`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: &std::path::Path, field: Option<&str>) -> Result<Dataset, OpenError> {
        use voxstrata_io::zarr3::FsStore;
        let opened = pollster::block_on(voxstrata_io::open_any(Arc::new(FsStore::new(path))))?;
        let name = path
            .file_name()
            .filter(|n| *n != "result.zarr")
            .or_else(|| path.parent().and_then(|p| p.file_name()))
            .map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
        let opened = match opened {
            voxstrata_io::Opened::Voxels(store) => Dataset::of_result(name, store, field, None),
            voxstrata_io::Opened::Mesh(store) => Dataset::of_mesh(name, store, field),
            voxstrata_io::Opened::Geometry(store) => Dataset::of_geometry(name, store, field, None),
        }?;
        // a link names the directory whatever the working directory it is opened from
        let address = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        let opened = pollster::block_on(opened.find_most());
        Ok(opened.at(&address.display().to_string()))
    }

    /// Field `field` (or the first) of the result store at `url` (as `voxstrata serve` serves
    /// it), read with `token` (its bearer token). It blocks on the network: run it off the
    /// window's thread.
    #[cfg(not(target_arch = "wasm32"))]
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
    #[cfg(not(target_arch = "wasm32"))]
    async fn open_http(
        url: &str,
        token: Option<Credential>,
        field: Option<String>,
    ) -> Result<Dataset, OpenError> {
        use voxstrata_io::zarr3::HttpStore;
        let (at, key) = (url.to_owned(), token.clone());
        let store = match voxstrata_io::open_any(Arc::new(HttpStore::new(url, token))).await? {
            voxstrata_io::Opened::Voxels(store) => store,
            voxstrata_io::Opened::Mesh(store) => {
                return Ok(Dataset::of_mesh(store_name(url), store, field.as_deref())?);
            }
            voxstrata_io::Opened::Geometry(store) => {
                let at = Some((url.to_owned(), key));
                let name = store_name(url);
                return Ok(Dataset::of_geometry(name, store, field.as_deref(), at)?);
            }
        };
        let spec: SpecOf = Arc::new(move |field: &str| SourceSpec::Store {
            url: at.clone(),
            token: key.clone(),
            field: field.to_owned(),
        });
        let name = store_name(url);
        let opened = Dataset::of_result(name, store, field.as_deref(), Some(spec))?;
        Ok(opened.find_most().await)
    }

    /// Field `field` (or the first) of the open result store `store`.
    #[cfg(not(target_arch = "wasm32"))]
    fn of_result(
        name: String,
        store: Arc<ResultStore>,
        field: Option<&str>,
        spec: Option<SpecOf>,
    ) -> Result<Dataset, String> {
        let fields = shown(&store);
        let field = chosen(field, &fields)?;
        let source = pollster::block_on(store.field(&field)).map_err(|e| e.to_string())?;
        let opener: FieldOpener = {
            let (name, store, spec) = (name.clone(), store.clone(), spec.clone());
            Arc::new(move |field, sender| {
                let (name, store, spec) = (name.clone(), store.clone(), spec.clone());
                std::thread::spawn(move || {
                    let _ = sender.send(Dataset::of_result(name, store, Some(&field), spec));
                });
            })
        };
        let dataset =
            Dataset::new(&name, "result/5", fields, &field, source, Some(opener)).with_store(store);
        Ok(match spec {
            Some(spec) => dataset.with_spec(spec(&field)),
            None => dataset,
        })
    }
}

/// Field `field` (or the first) of the voxel store `store` of the page's run `run`, held in the
/// page's memory as the run writes it: read elsewhere as [`SourceSpec::Live`].
async fn live_voxels(
    name: String,
    store: Arc<ResultStore>,
    run: u32,
    field: Option<String>,
) -> Result<Dataset, String> {
    let fields = shown(&store);
    let field = chosen(field.as_deref(), &fields)?;
    let source = crate::live_voxels::LiveField::of(store.clone(), &field)
        .await
        .map_err(|e| e.to_string())?;
    let mut dataset = Dataset::new(
        &name,
        "result/5",
        fields,
        &field,
        Arc::new(source),
        Some(live_opener(name.clone(), store.clone(), run)),
    )
    .with_store(store)
    .with_spec(SourceSpec::Live {
        run,
        field: field.clone(),
    });
    dataset.live = true;
    dataset.opens_in_3d = true;
    Ok(dataset)
}

/// Opens another field of the voxel store of the page's run.
fn live_opener(name: String, store: Arc<ResultStore>, run: u32) -> FieldOpener {
    Arc::new(move |field, sender| {
        let opening = live_voxels(name.clone(), store.clone(), run, Some(field));
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            let _ = sender.send(pollster::block_on(opening));
        });
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let _ = sender.send(opening.await);
        });
    })
}

/// A served store's name in the title bar: the directory of its `result.zarr`.
pub(crate) fn store_name(url: &str) -> String {
    // (not of its own query, a presigned URL's)
    let url = url.split(['?', '#']).next().unwrap_or(url);
    // (a folder chosen in the browser by its own name)
    if let Some((_, name)) = url
        .strip_prefix("folder:")
        .and_then(|rest| rest.split_once('/'))
    {
        return name.to_owned();
    }
    url.trim_end_matches('/')
        .trim_end_matches("/result.zarr")
        .trim_end_matches("/geometry.zarr")
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("store")
        .to_owned()
}

/// The images of a result store the window shows: every one but the tags.
pub(crate) fn shown(store: &ResultStore) -> Vec<ImageInfo> {
    store
        .images()
        .iter()
        .filter(|i| !matches!(i.kind, ImageKind::Tags | ImageKind::Domain))
        .cloned()
        .collect()
}

/// The field asked for, or the first.
pub(crate) fn chosen(field: Option<&str>, fields: &[ImageInfo]) -> Result<String, String> {
    field
        .map(str::to_owned)
        .or_else(|| fields.first().map(|f| f.name.clone()))
        .ok_or_else(|| "the store has no fields".to_owned())
}

/// The vessel trees of a store, as the window draws and probes them.
#[derive(Clone, Copy, Debug)]
pub struct VesselsOf<'a> {
    /// The end of each piece towards its tree's root in um.
    pub start: &'a [[f32; 3]],
    /// The other end of each piece in um.
    pub end: &'a [[f32; 3]],
    /// The radius of each piece in um.
    pub radius: &'a [f32],
    /// The tree of each piece: an index into `trees`.
    pub tree: &'a [u16],
    /// The letters of the trees.
    pub trees: &'a [String],
}

impl<'a> VesselsOf<'a> {
    /// The trees of `v`.
    pub fn of(v: &'a voxstrata_io::result5::Vessels) -> VesselsOf<'a> {
        VesselsOf {
            start: &v.start,
            end: &v.end,
            radius: &v.radius,
            tree: &v.tree,
            trees: &v.trees,
        }
    }

    /// The pieces as tubes (their values not known yet).
    pub fn tubes(&self) -> Vec<voxstrata_render::Tube> {
        (0..self.radius.len())
            .map(|i| voxstrata_render::Tube {
                a: glam::Vec3::from(self.start[i]),
                b: glam::Vec3::from(self.end[i]),
                radius: self.radius[i],
                tree: self.tree[i],
                value: f32::NAN,
            })
            .collect()
    }
}

/// The store of a dataset as its totals and the record of its run are read: a voxel store, a
/// mesh store held here, or one the mesh worker holds.
#[derive(Clone)]
pub enum StoreInfo {
    /// A voxel store (result/5).
    Voxels(Arc<ResultStore>),
    /// A mesh store held here (result/4).
    Mesh(Arc<Result4Store>),
    /// A mesh store the mesh worker holds.
    Remote(Arc<RemoteMesh>),
}

/// The totals of a mesh's run, each without a long name called as its name says.
fn named(totals: Option<Totals>) -> Option<Totals> {
    totals.map(|mut t| {
        for s in &mut t.series {
            s.long_name
                .get_or_insert_with(|| crate::totals::mesh_total_name(&s.name));
        }
        t
    })
}

impl StoreInfo {
    /// Which store it is: another store, another number.
    pub fn id(&self) -> usize {
        match self {
            StoreInfo::Voxels(s) => Arc::as_ptr(s) as *const u8 as usize,
            StoreInfo::Mesh(s) => Arc::as_ptr(s) as *const u8 as usize,
            StoreInfo::Remote(s) => Arc::as_ptr(s) as *const u8 as usize,
        }
    }

    /// Whether the store has totals.
    pub fn has_totals(&self) -> bool {
        match self {
            StoreInfo::Voxels(s) => s.has_totals(),
            StoreInfo::Mesh(s) => s.meta().totals,
            StoreInfo::Remote(s) => s.has_totals(),
        }
    }

    /// The output times written so far.
    pub fn written(&self) -> u32 {
        match self {
            StoreInfo::Voxels(s) => s.written(),
            StoreInfo::Mesh(s) => MeshSource::written(s.as_ref()),
            StoreInfo::Remote(s) => MeshSource::written(s.as_ref()),
        }
    }

    /// The totals as written so far (none: the store has none), or why they could not be read.
    pub fn totals(&self) -> BoxFuture<'static, Result<Option<Totals>, String>> {
        match self.clone() {
            StoreInfo::Voxels(s) => {
                Box::pin(async move { s.totals().await.map_err(|e| e.to_string()) })
            }
            StoreInfo::Mesh(s) => {
                Box::pin(async move { s.totals().await.map(named).map_err(|e| e.to_string()) })
            }
            StoreInfo::Remote(s) => Box::pin(async move { s.totals().await.map(named) }),
        }
    }

    /// Whether the store keeps the record of its run.
    pub fn has_record(&self) -> bool {
        match self {
            StoreInfo::Voxels(s) => s.provenance_json().is_some(),
            StoreInfo::Mesh(s) => s.meta().run,
            StoreInfo::Remote(s) => s.has_run(),
        }
    }

    /// When the store wrote its last output, s since 1970-01-01 UTC (none: it does not tell),
    /// or why it could not be read.
    pub fn written_at(&self) -> BoxFuture<'static, Result<Option<f64>, String>> {
        match self.clone() {
            StoreInfo::Voxels(s) => {
                Box::pin(async move { s.written_at().await.map_err(|e| e.to_string()) })
            }
            StoreInfo::Mesh(s) => {
                Box::pin(async move { s.written_at().await.map_err(|e| e.to_string()) })
            }
            StoreInfo::Remote(s) => Box::pin(async move { s.written_at().await }),
        }
    }

    /// The copy of an input of the run the store keeps at `stored`, as its record names it; or
    /// why it could not be read.
    pub fn input(&self, stored: String) -> BoxFuture<'static, Result<Vec<u8>, String>> {
        match self.clone() {
            StoreInfo::Voxels(s) => {
                Box::pin(async move { s.input(&stored).await.map_err(|e| e.to_string()) })
            }
            StoreInfo::Mesh(_) | StoreInfo::Remote(_) => Box::pin(std::future::ready(Err(
                "a store of a mesh keeps no copies of its inputs".to_owned(),
            ))),
        }
    }

    /// The record of the run (none: the store keeps none), or why it could not be read.
    pub fn record(&self) -> BoxFuture<'static, Result<Option<Record>, String>> {
        match self.clone() {
            StoreInfo::Voxels(s) => Box::pin(async move {
                s.read_provenance()
                    .await
                    .map(|r| r.map(Record::Voxels))
                    .map_err(|e| e.to_string())
            }),
            StoreInfo::Mesh(s) => Box::pin(async move {
                s.run()
                    .await
                    .map(|r| r.map(Record::Mesh))
                    .map_err(|e| e.to_string())
            }),
            StoreInfo::Remote(s) => {
                Box::pin(async move { s.run().await.map(|r| r.map(Record::Mesh)) })
            }
        }
    }
}
