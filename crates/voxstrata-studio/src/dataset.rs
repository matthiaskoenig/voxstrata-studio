//! What the window shows: one volume source and what the UI needs to know about it.

use std::sync::{Arc, mpsc};

use voxstrata_data::volume::{BrickSource, Synthetic};
use voxstrata_data::{ImageInfo, ImageKind};
use voxstrata_io::result5::ResultStore;

/// Opens another field of the same store and sends the dataset (at once natively, when its
/// metadata arrived in the browser).
pub type FieldOpener = Arc<dyn Fn(String, mpsc::Sender<Result<Dataset, String>>)>;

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
    /// Its bricks.
    pub source: Arc<dyn BrickSource>,
    /// Opens the store's other fields (none: one field only).
    pub opener: Option<FieldOpener>,
    /// The result store (its vessel trees, their lumen); none for a synthetic field.
    pub store: Option<Arc<ResultStore>>,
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
            source,
            opener,
            store: None,
        }
    }

    /// The dataset of the result store `store`.
    pub fn with_store(mut self, store: Arc<ResultStore>) -> Dataset {
        self.store = Some(store);
        self
    }

    /// The analytic field of `edge`^3 voxels (for demos, tests and benchmarks).
    pub fn synthetic(edge: u32, levels: u32, times: u32) -> Dataset {
        Dataset {
            name: format!("synthetic-{edge}"),
            contract: "synthetic".to_owned(),
            fields: vec![ImageInfo::field("blobs", "")],
            field: "blobs".to_owned(),
            source: Arc::new(Synthetic::new(edge, levels, times)),
            opener: None,
            store: None,
        }
    }

    /// Field `field` (or the first) of the result store at `path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: &std::path::Path, field: Option<&str>) -> Result<Dataset, String> {
        use voxstrata_io::zarr3::FsStore;
        let store = pollster::block_on(ResultStore::open(Arc::new(FsStore::new(path))))
            .map_err(|e| e.to_string())?;
        let name = path
            .file_name()
            .filter(|n| *n != "result.zarr")
            .or_else(|| path.parent().and_then(|p| p.file_name()))
            .map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
        Dataset::of_result(name, Arc::new(store), field)
    }

    /// Field `field` (or the first) of the open result store `store`.
    #[cfg(not(target_arch = "wasm32"))]
    fn of_result(
        name: String,
        store: Arc<ResultStore>,
        field: Option<&str>,
    ) -> Result<Dataset, String> {
        let fields = shown(&store);
        let field = chosen(field, &fields)?;
        let source = pollster::block_on(store.field(&field)).map_err(|e| e.to_string())?;
        let opener: FieldOpener = {
            let (name, store) = (name.clone(), store.clone());
            Arc::new(move |field, sender| {
                let _ = sender.send(Dataset::of_result(
                    name.clone(),
                    store.clone(),
                    Some(&field),
                ));
            })
        };
        Ok(Dataset::new(&name, "result/5", fields, &field, source, Some(opener)).with_store(store))
    }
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
