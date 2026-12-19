//! What the window shows: one volume source and what the UI needs to know about it.

use std::sync::{Arc, mpsc};

use voxstrata_data::volume::{BrickSource, FieldInfo, Synthetic};

/// Opens another field of the same store and sends the dataset (at once natively, when its
/// metadata arrived in the browser).
pub type FieldOpener = Arc<dyn Fn(String, mpsc::Sender<Result<Dataset, String>>)>;

/// The data a window shows.
pub struct Dataset {
    /// The name in the title bar ("bile-200um").
    pub name: String,
    /// The contract or kind ("result/5", "synthetic").
    pub contract: String,
    /// The fields of the store.
    pub fields: Vec<FieldInfo>,
    /// The field shown.
    pub field: String,
    /// Its bricks.
    pub source: Arc<dyn BrickSource>,
    /// Opens the store's other fields (none: one field only).
    pub opener: Option<FieldOpener>,
}

impl Dataset {
    /// A dataset of one field of `source`.
    pub fn new(
        name: &str,
        contract: &str,
        fields: Vec<FieldInfo>,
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
        }
    }

    /// The analytic field of `edge`^3 voxels (for demos, tests and benchmarks).
    pub fn synthetic(edge: u32, levels: u32, times: u32) -> Dataset {
        Dataset {
            name: format!("synthetic-{edge}"),
            contract: "synthetic".to_owned(),
            fields: vec![FieldInfo {
                name: "blobs".to_owned(),
                units: String::new(),
            }],
            field: "blobs".to_owned(),
            source: Arc::new(Synthetic::new(edge, levels, times)),
            opener: None,
        }
    }

    /// Field `field` of the result store at `path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: &std::path::Path, field: Option<&str>) -> Result<Dataset, String> {
        use voxstrata_data::volume::{ZarrField, result_fields};
        let fields = result_fields(path).map_err(|e| e.to_string())?;
        let field = field
            .map(str::to_owned)
            .or_else(|| fields.first().map(|f| f.name.clone()))
            .ok_or("the store has no fields")?;
        let source = ZarrField::open(path, &field).map_err(|e| e.to_string())?;
        let name = path
            .file_name()
            .filter(|n| *n != "result.zarr")
            .or_else(|| path.parent().and_then(|p| p.file_name()))
            .map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
        let path = path.to_owned();
        let opener: FieldOpener = Arc::new(move |field, sender| {
            let _ = sender.send(Dataset::open(&path, Some(&field)));
        });
        Ok(Dataset {
            name,
            contract: "result/5".to_owned(),
            fields,
            field,
            source: Arc::new(source),
            opener: Some(opener),
        })
    }
}
