//! The view/1 document of voxstrata-studio: sources, pipeline, layers and their visual mapping,
//! views, time; commands, undo and patches.
//!
//! A [`Document`] is what a window shows of a store, panel by panel, and what its panels share.
//! It is written as JSON (its [`schema`]) and as the query of a URL, the voxstrata-viewer's
//! ([`Document::from_query`], [`Document::to_query`]).

mod document;
mod flow;
pub mod format;
pub mod present;
mod query;
pub mod said;
mod schema;

pub use document::{
    Axis, CameraState, Colormap, DEFAULT_BUDGET_MIB, Document, Iso, MAX_PINS, Mode3d, Note, Panel,
    PanelSettings, RangeMode, Shared, Side, SliceState, Source, Theme, VectorOverlay, VesselColour,
    VesselStyle, View2d, ViewFormat, ViewKind, resolve_var,
};
pub use query::LINK_POINT_REACH;
pub use schema::schema;
