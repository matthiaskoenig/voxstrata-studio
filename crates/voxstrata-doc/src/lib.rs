//! The view/1 document of voxstrata-studio: sources, pipeline, layers and their visual mapping,
//! views, time; commands, undo and patches.
//!
//! A [`Document`] is what a window shows of a store, panel by panel, and what its panels share.
//! It is written as JSON (its [`schema`]) and as the query of a URL, Studio's own grammar
//! ([`query`], `docs/url.md`: [`Document::from_query`], [`Document::to_query`]).

mod document;
mod flow;
pub mod format;
pub mod hcc;
pub mod lobule;
pub mod present;
pub mod query;
pub mod said;
mod schema;

pub use document::{
    Axis, BrowserRun, CameraState, Colormap, DATA_OVER_SLIDE, Document, Iso, MAX_PINS, Mode3d,
    Note, Panel, PanelSettings, Projection, RangeMode, Shared, Side, SliceState, Source, Theme,
    VectorOverlay, VesselColour, VesselStyle, View2d, ViewFormat, ViewKind, VolumeSettings,
    nearest_time, resolve_var,
};
pub use query::LINK_POINT_REACH;
pub use schema::schema;
