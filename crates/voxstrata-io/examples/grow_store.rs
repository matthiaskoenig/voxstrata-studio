//! `grow_store <dir> [<times>] [<seconds>]`: write a result/5 store into `<dir>/result.zarr` as a
//! run would, one output time more every `<seconds>` (3 by default) up to `<times>` (8): a ball
//! of glucose crossing a 64 x 64 x 32 voxel grid. For following a store being written, natively
//! and served by `voxstrata serve`, without the engine.

use std::path::PathBuf;
use std::time::Duration;

use voxstrata_io::testing::Result5Builder;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next().map(PathBuf::from) else {
        eprintln!("grow_store <dir> [<times>] [<seconds>]");
        std::process::exit(2);
    };
    let times: u32 = args.next().and_then(|v| v.parse().ok()).unwrap_or(8);
    let seconds: f64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(3.0);
    let values: Vec<f64> = (0..times).map(f64::from).collect();
    let builder = move |written: u32| {
        Result5Builder::new([64, 64, 32], 5.0, &values)
            .field("glucose", "mM", move |t, z, y, x| {
                let cx = 8.0 + 48.0 * t as f32 / (times.max(2) - 1) as f32;
                let d2 = (x as f32 - cx).powi(2)
                    + (y as f32 - 32.0).powi(2)
                    + 2.0 * (z as f32 - 16.0).powi(2);
                5.0 * (-d2 / 120.0).exp()
            })
            .written(written)
    };
    let store = dir.join("result.zarr");
    for written in 1..=times {
        builder(written).write(&store);
        println!("{} of {times} times written", written);
        if written < times {
            std::thread::sleep(Duration::from_secs_f64(seconds));
        }
    }
}
