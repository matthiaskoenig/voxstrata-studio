//! What the window shows: a field's bricks or a mesh with its variables, and what the UI needs
//! to know about it.

use std::sync::{Arc, mpsc};

use voxstrata_data::mesh::MeshSource;
use voxstrata_data::volume::{BrickSource, Synthetic};
use voxstrata_data::{ImageInfo, ImageKind};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::result5::ResultStore;

use crate::bridge::SourceSpec;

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

/// What a dataset shows: the bricks of a field of voxels, or a mesh and its variables.
#[derive(Clone)]
pub enum Shown {
    /// The bricks of the field shown.
    Bricks(Arc<dyn BrickSource>),
    /// A mesh store: its every variable.
    Mesh(Arc<dyn MeshSource>),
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
}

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
        }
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
        })
    }

    /// The bricks shown (none: a mesh).
    pub fn bricks(&self) -> Option<Arc<dyn BrickSource>> {
        match &self.source {
            Shown::Bricks(source) => Some(source.clone()),
            Shown::Mesh(_) => None,
        }
    }

    /// The mesh shown (none: voxels).
    pub fn mesh(&self) -> Option<Arc<dyn MeshSource>> {
        match &self.source {
            Shown::Mesh(source) => Some(source.clone()),
            Shown::Bricks(_) => None,
        }
    }

    /// The output times, in the unit of [`Dataset::time_unit`].
    pub fn times(&self) -> Vec<f64> {
        match &self.source {
            Shown::Bricks(source) => source.time_values(),
            Shown::Mesh(source) => source.times(),
        }
    }

    /// The unit of the output times, as the store gives it.
    pub fn time_unit(&self) -> String {
        match &self.source {
            Shown::Bricks(source) => source.time_unit(),
            Shown::Mesh(source) => source.time_unit(),
        }
    }

    /// The dataset of the result store `store`.
    pub fn with_store(mut self, store: Arc<ResultStore>) -> Dataset {
        self.store = Some(store);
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
            spec: Some(SourceSpec::Synthetic {
                edge,
                levels,
                times,
            }),
        }
    }

    /// Field `field` (or the first) of the store at `path`, of either kind
    /// ([`voxstrata_io::open_any`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: &std::path::Path, field: Option<&str>) -> Result<Dataset, String> {
        use voxstrata_io::zarr3::FsStore;
        let opened = pollster::block_on(voxstrata_io::open_any(Arc::new(FsStore::new(path))))
            .map_err(|e| e.to_string())?;
        let name = path
            .file_name()
            .filter(|n| *n != "result.zarr")
            .or_else(|| path.parent().and_then(|p| p.file_name()))
            .map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
        match opened {
            voxstrata_io::Opened::Voxels(store) => Dataset::of_result(name, store, field, None),
            voxstrata_io::Opened::Mesh(store) => Dataset::of_mesh(name, store, field),
        }
    }

    /// Field `field` (or the first) of the result store at `url` (as `voxstrata serve` serves
    /// it), read with `token` (its bearer token). It blocks on the network: run it off the
    /// window's thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn open_url(
        url: &str,
        token: Option<String>,
        field: Option<String>,
    ) -> Result<Dataset, String> {
        use voxstrata_io::zarr3::HttpStore;
        let (at, key) = (url.to_owned(), token.clone());
        let store = match voxstrata_io::open_any(Arc::new(HttpStore::new(url, token)))
            .await
            .map_err(|e| e.to_string())?
        {
            voxstrata_io::Opened::Voxels(store) => store,
            voxstrata_io::Opened::Mesh(store) => {
                return Dataset::of_mesh(store_name(url), store, field.as_deref());
            }
        };
        let spec: SpecOf = Arc::new(move |field: &str| SourceSpec::Store {
            url: at.clone(),
            token: key.clone(),
            field: field.to_owned(),
        });
        Dataset::of_result(store_name(url), store, field.as_deref(), Some(spec))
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

/// A served store's name in the title bar: the directory of its `result.zarr`.
pub(crate) fn store_name(url: &str) -> String {
    url.trim_end_matches('/')
        .trim_end_matches("/result.zarr")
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
