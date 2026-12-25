//! The web entry of Voxstrata Studio: wasm on WebGPU, reading result stores from
//! `voxstrata serve` (or any server that answers `Range` requests).
//!
//! The page's URL is the view (`docs/url.md`): `?store=<url of the store>&p1.var=<name>&time=<s>`
//! and the rest of Studio's link, the token of `voxstrata serve` in the fragment
//! (`#token=<token>`, never sent to a server, kept for the tab in `history.state`). A `store` that
//! is the address of the server itself (`?store=http://host:port/`, or `?server=`) lists its
//! stores and runs; a `geometry` without a store shows that geometry alone; without either it
//! shows the form to open one (with `synthetic=<edge>`, a synthetic field). The page rewrites its address as the view
//! changes (`history.replaceState`, the token kept), so that a reload shows the same view.
//!
//! The panels are drawn in a render worker ([`worker`]) into canvases under egui's, and the
//! bricks are decoded in a pool of decode workers ([`pool`]); where the browser cannot draw in a
//! worker (no WebGPU or no OffscreenCanvas there), or with `?render=main`, the page draws them
//! itself, still decoding in the pool, and the status bar says so. A mesh store is held by a
//! mesh worker ([`mesh`]), which reads it and makes its pieces. The workers stop as the page
//! goes into the browser's back/forward cache ([`leaving`]).
//!
//! A query with `scene` (`?scene=lobule2d|slab3d|slab3d150`) opens the lobule demo as a study to run
//! in the browser, `?scene=hcc` the HCC demo's tumour in voxels ([`run`]): voxstrata's live API in a
//! run worker, its store shown as it is written; the page's service worker (`coi.js`)
//! isolates it for the run's kernel workers (`coi=0`: not, one core).
//!
//! A query with `builder` opens the study at that address to edit it ([`studies`]); what of it is not
//! saved is kept as a draft in the browser ([`drafts`]).
//!
//! A page with `editor` shows the model editor at that address in a pane beside the views
//! ([`editor`]).
//!
//! The `<voxstrata-studio>` element ([`element`], `element.js`) shows Studio in another page,
//! its attributes the link's names; it never touches that page's address.

#[cfg(target_arch = "wasm32")]
pub mod bridge;
#[cfg(target_arch = "wasm32")]
pub mod browser_keys;
#[cfg(target_arch = "wasm32")]
pub mod device_pixels;
#[cfg(target_arch = "wasm32")]
pub mod download;
#[cfg(target_arch = "wasm32")]
mod drafts;
#[cfg(target_arch = "wasm32")]
mod editor;
#[cfg(target_arch = "wasm32")]
pub mod element;
#[cfg(target_arch = "wasm32")]
pub mod embed;
#[cfg(target_arch = "wasm32")]
pub mod errors;
#[cfg(target_arch = "wasm32")]
mod folder;
#[cfg(target_arch = "wasm32")]
pub mod leaving;
#[cfg(target_arch = "wasm32")]
pub mod mesh;
#[cfg(target_arch = "wasm32")]
pub mod mesh_port;
#[cfg(target_arch = "wasm32")]
mod page;
#[cfg(target_arch = "wasm32")]
pub mod pool;
#[cfg(target_arch = "wasm32")]
pub mod run;
#[cfg(target_arch = "wasm32")]
mod studies;
#[cfg(target_arch = "wasm32")]
pub mod worker;

/// What the status bar says where the page draws the panels itself.
pub const ON_THE_MAIN_THREAD: &str = "rendering on the main thread";

#[cfg(target_arch = "wasm32")]
pub use page::start;
