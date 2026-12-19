//! What the window shows: one volume source and what the UI needs to know about it.

use std::sync::Arc;

use voxstrata_data::volume::{BrickSource, Synthetic};

/// The data a window shows.
pub struct Dataset {
    /// The name in the title bar ("bile-200um").
    pub name: String,
    /// The contract or kind ("result/5", "synthetic").
    pub contract: String,
    /// The fields of the store; the one shown first.
    pub fields: Vec<String>,
    /// The field shown.
    pub field: String,
    /// Its bricks.
    pub source: Arc<dyn BrickSource>,
}

impl Dataset {
    /// The analytic field of `edge`^3 voxels (for demos, tests and benchmarks).
    pub fn synthetic(edge: u32, levels: u32, times: u32) -> Dataset {
        Dataset {
            name: format!("synthetic-{edge}"),
            contract: "synthetic".to_owned(),
            fields: vec!["blobs".to_owned()],
            field: "blobs".to_owned(),
            source: Arc::new(Synthetic::new(edge, levels, times)),
        }
    }

    /// Field `field` of the result store at `path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: &std::path::Path, field: Option<&str>) -> Result<Dataset, String> {
        use voxstrata_data::volume::{ZarrField, result_fields};
        let fields = result_fields(path).map_err(|e| e.to_string())?;
        let field = field
            .map(str::to_owned)
            .or_else(|| fields.first().cloned())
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
        Ok(Dataset {
            name,
            contract: "result/5".to_owned(),
            fields,
            field,
            source: Arc::new(source),
        })
    }
}
