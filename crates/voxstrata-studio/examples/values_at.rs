//! The values the native reader finds at a point, per time: what the web build's E2E
//! (`cargo xtask web-e2e`) compares a pinned point's course with.
//!
//! `values_at <spec as JSON> <level> <x> <y> <z>` (the point in um) prints a JSON array with a
//! value per output time (null where there is none).

use voxstrata_studio::bridge::SourceSpec;
use voxstrata_studio::host::open_spec;
use voxstrata_studio::probe::voxel_at;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [spec, level, x, y, z] = args.as_slice() else {
        return Err("usage: values_at <spec as JSON> <level> <x> <y> <z>".to_owned());
    };
    let spec: SourceSpec = serde_json::from_str(spec).map_err(|e| format!("the spec: {e}"))?;
    let level: u8 = level.parse().map_err(|e| format!("the level: {e}"))?;
    let at = [x, y, z].map(|v| v.parse::<f64>().unwrap_or(f64::NAN));
    let source = pollster::block_on(open_spec(&spec)).map_err(|e| e.to_string())?;
    let grid = source.grid();
    let voxel = voxel_at(&grid, u32::from(level), at).ok_or("the point is off the grid")?;
    let values: Vec<Option<f32>> = (0..source.written())
        .map(|time| {
            pollster::block_on(source.sample(time, level, voxel))
                .ok()
                .flatten()
        })
        .collect();
    println!(
        "{}",
        serde_json::to_string(&values).map_err(|e| e.to_string())?
    );
    Ok(())
}
