//! Write a small result/5 store without a geometry of its own where asked, for the web app's
//! end-to-end run (`cargo xtask web-e2e`) to serve: 8 x 8 x 8 voxels, two times, one field.
//!
//! `cargo run -p voxstrata-io --features testing --example write_voxels -- <dir>`, for instance
//! `/tmp/voxels.zarr`. It writes over a store it wrote before.

use std::path::Path;
use std::process::ExitCode;

use voxstrata_io::testing::Result5Builder;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir] = args.as_slice() else {
        eprintln!("usage: write_voxels <dir>");
        return ExitCode::FAILURE;
    };
    Result5Builder::new([8, 8, 8], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |t, z, y, x| {
            1.0 + t as f32 + (x + y + z) as f32 / 21.0
        })
        .write(Path::new(dir));
    ExitCode::SUCCESS
}
