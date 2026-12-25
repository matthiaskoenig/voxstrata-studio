//! Write a slide of voxstrata-io's tests (`testing::SlideBuilder::fixture`) where asked, for
//! the web app's end-to-end run (`cargo xtask web-e2e`) to serve.
//!
//! `cargo run -p voxstrata-io --features testing --example write_slide -- <fixture> <dir>`,
//! for instance `marked.zarr /tmp/mouse_apap_281mg_m1_he.zarr`.

use std::path::Path;
use std::process::ExitCode;

use voxstrata_io::testing::SlideBuilder;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [fixture, dir] = args.as_slice() else {
        eprintln!("usage: write_slide <fixture> <dir>");
        return ExitCode::FAILURE;
    };
    let dir = Path::new(dir);
    if dir.exists()
        && let Err(e) = std::fs::remove_dir_all(dir)
    {
        eprintln!("{}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    SlideBuilder::fixture(fixture).write(dir);
    ExitCode::SUCCESS
}
