//! The documents of voxstrata-studio: what a window shows (view/1) and the study being built.
//!
//! A [`Document`] is what a window shows of a store, panel by panel, and what its panels share.
//! It is written as JSON (its [`schema`]) and as the query of a URL, Studio's own grammar
//! ([`query`], `docs/url.md`: [`Document::from_query`], [`Document::to_query`]).
//!
//! A [`builder::StudyDoc`] is a study and its scene as they are written. It is changed by
//! [`command`]s, each a step of undo.

pub mod builder;
pub mod command;
mod document;
mod flow;
pub mod format;
pub mod hcc;
pub mod lobule;
#[cfg(feature = "serde")]
mod pairs;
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
