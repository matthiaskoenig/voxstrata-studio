//! Voxstrata Studio: the viewer and model builder for voxel, mesh, slide and imaging data across
//! scales.
//!
//! M0 builds the main window in the Graphite look around live volume views: the shell, docking,
//! panels, inspector, timeline and command palette, on `voxstrata-render` and `voxstrata-ui`.

mod app;
mod dataset;
mod loader;
mod views;

pub use app::StudioApp;
#[cfg(not(target_arch = "wasm32"))]
pub use app::native_options;
pub use dataset::Dataset;
