//! Voxstrata Studio: the viewer and model builder for voxel, mesh, slide and imaging data across
//! scales.
//!
//! M0 builds the main window in the Graphite look around live volume views: the shell, docking,
//! panels, inspector, timeline and command palette, on `voxstrata-render` and `voxstrata-ui`.

pub mod about;
mod app;
pub mod axes;
pub mod bridge;
pub mod builder;
pub mod categories;
pub mod chips;
pub mod courses;
mod dataset;
pub mod decode_pool;
pub mod ending;
pub mod flow;
pub mod flow_ui;
pub mod frame_times;
pub mod geometry;
pub mod hcc_form;
pub mod hcc_plan;
pub mod hcc_store;
pub mod host;
pub mod input;
pub mod iso_jobs;
pub mod legend;
pub mod live_voxels;
mod loader;
pub mod mesh;
pub mod mesh_bricks;
pub mod mesh_worker;
pub mod new_run;
pub mod open_form;
pub mod panel2d;
pub mod panels;
pub mod pins;
pub mod playback;
pub mod probe;
pub mod reads;
pub mod refresh;
pub mod run_panel;
mod samples;
pub mod server_view;
pub mod session;
#[cfg(not(target_arch = "wasm32"))]
pub mod settings;
pub mod settings_popover;
#[cfg(not(target_arch = "wasm32"))]
pub mod signals;
pub mod slice_bar;
pub mod slide;
pub mod slide_bar;
pub mod stage;
#[cfg(not(target_arch = "wasm32"))]
pub mod test_adapter;
pub mod ticker;
pub mod tiles;
pub mod token;
pub mod totals;
pub mod unzip;
pub mod vessels;
mod views;
#[cfg(not(target_arch = "wasm32"))]
pub mod watchdog;
#[cfg(target_arch = "wasm32")]
mod web;
pub mod zip;

pub use app::{
    ArchivePicker, ArchiveSaver, EditorAddress, EditorFrame, EditorLoads, FilePicker, FileSaver,
    FolderPicker, MakePageRunner, Marker, Opens, PAGE_OPTIONS, PageLink, PageRuns, PageStudies,
    PanelChrome, PickedArchive, STUDIO_PAGE, StudioApp, Told, element_attributes, is_link,
};
#[cfg(not(target_arch = "wasm32"))]
pub use app::{MakeRunner, native_options};
#[cfg(not(target_arch = "wasm32"))]
pub use app::{SETTLE_WITHIN, gave_up_waiting};
pub use app::{
    TOKEN_ATTRIBUTES, credential_of_element, credential_of_link, token_server_first_named,
    token_server_of_element,
};
pub use dataset::{Dataset, FieldOpener, OpenError, Shown, StoreInfo, VesselsOf};
pub use legend::{LegendPlace, LegendShown};
#[cfg(target_arch = "wasm32")]
pub use loader::IN_FLIGHT;
#[cfg(target_arch = "wasm32")]
pub use loader::{ReadFn, set_reader, unset_reader};
pub use server_view::credential_of;
pub use tiles::{TileReadFn, set_tile_reader, unset_tile_reader};
pub use voxstrata_compute as compute;
pub use voxstrata_compute::serve::Url;
pub use voxstrata_data::{BoxFuture, Credential, Keyring};
pub use voxstrata_doc::said;
/// The folders of the reader's machine a page holds.
#[cfg(target_arch = "wasm32")]
pub use voxstrata_io::zarr3::folder;
#[cfg(target_arch = "wasm32")]
pub use web::bench_bricks;
