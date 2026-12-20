//! The JSON schema of the document.

use crate::document::Document;

/// The JSON schema of a `view/1` document.
pub fn schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Document)).expect("a schema is JSON")
}
