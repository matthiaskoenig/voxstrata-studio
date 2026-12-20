//! Iso-surfaces of a field: the default levels of a colour range, and the surface of a level
//! built by marching cubes on the GPU over every brick of one level (one level, so that the
//! bricks' surfaces meet without seams), cached, and bounded by the triangles the graphics
//! device holds.

use std::sync::{Arc, Mutex};

use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_kernels::Kernels;
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};
use voxstrata_render::{Caps, Gpu, Scale, TriMesh};

/// The most bricks an iso-surface is built from: the finest level of at most this many.
pub const ISO_BRICKS: u32 = 160;

/// The bytes a triangle takes on the device (three positions): the device's largest buffer
/// over this is the most triangles it holds.
pub const BYTES_PER_TRIANGLE: u64 = 36;

/// The bound of the surfaces kept (voxstrata-viewer's 128 MiB of iso buffers).
pub const CACHE_BYTES: u64 = 128 << 20;

/// Where the default levels lie in the colour range (of its decades in a log scale).
pub const ISO_FRACTIONS: [f64; 3] = [0.25, 0.5, 0.75];

/// A span whose ends differ by less than this share of their size is of no width.
pub const UNIFORM_SHARE: f64 = 1e-5;

/// Whether the span `[lo, hi]` is of no width: uniform within [`UNIFORM_SHARE`].
pub fn uniform_span(lo: f64, hi: f64) -> bool {
    (hi - lo).abs() <= UNIFORM_SHARE * lo.abs().max(hi.abs())
}

/// The default levels of the colour range of `scale`: at 25, 50 and 75 % of it (of its decades
/// in a log scale, where the colour bar has those colours), to 3 significant digits or as many
/// more as tell them apart; none for a range of no width.
pub fn default_levels(scale: Scale) -> Option<[f32; 3]> {
    let [lo, hi] = scale.ends().map(f64::from);
    if uniform_span(lo, hi) {
        return None;
    }
    let at = |share: f64| match scale {
        Scale::Log { .. } => lo * (hi / lo).powf(share),
        Scale::Linear { .. } => lo + share * (hi - lo),
    };
    let raw = ISO_FRACTIONS.map(at);
    let mut digits = 3;
    let apart = |d: usize| {
        let r = raw.map(|v| to_precision(v, d));
        r[0] != r[1] && r[1] != r[2] && r[0] != r[2]
    };
    while digits < 15 && !apart(digits) {
        digits += 1;
    }
    Some(raw.map(|v| to_precision(v, digits) as f32))
}

/// `v` rounded to `digits` significant digits, a tie away from zero (JavaScript's
/// `toPrecision`).
pub fn to_precision(v: f64, digits: usize) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    // the decimal digits well past those kept: an exact tie shows as 5 then zeros
    let text = format!("{:.*e}", digits + 20, v.abs());
    let (mantissa, exponent) = text.split_once('e').expect("an exponent");
    let exponent: i32 = exponent.parse().expect("an integer exponent");
    let all: Vec<u8> = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|b| b - b'0')
        .collect();
    let mut kept: Vec<u8> = all[..digits].to_vec();
    let mut exponent = exponent;
    if all[digits] >= 5 {
        // round up, carrying
        let mut i = digits;
        loop {
            if i == 0 {
                kept.insert(0, 1);
                kept.pop();
                exponent += 1;
                break;
            }
            i -= 1;
            if kept[i] == 9 {
                kept[i] = 0;
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    let digits_text: String = kept.iter().map(|d| char::from(b'0' + d)).collect();
    let value: f64 = format!("{}.{}e{exponent}", &digits_text[..1], &digits_text[1..])
        .parse()
        .expect("a number");
    value.copysign(v)
}

/// The level an iso-surface of `grid` is built from: the finest of at most [`ISO_BRICKS`]
/// bricks (the coarsest where none is).
pub fn iso_lod(grid: &VolumeGrid) -> u8 {
    (0..grid.levels)
        .find(|&l| grid.bricks(l).iter().product::<u32>() <= ISO_BRICKS)
        .unwrap_or(grid.levels.saturating_sub(1)) as u8
}

/// The most triangles the device of `caps` holds in one buffer.
pub fn triangle_limit(caps: &Caps) -> u32 {
    (caps.limits.max_buffer_size / BYTES_PER_TRIANGLE).min(u64::from(u32::MAX)) as u32
}

/// An iso-surface.
#[derive(Clone, Debug)]
pub struct IsoResult {
    /// Its triangles (shared with the cache).
    pub mesh: Arc<TriMesh>,
    /// Whether every triangle is there: false when the surface has more than the budget, which
    /// it holds as far as they fit.
    pub complete: bool,
    /// The least and largest value of the field read (at the level and time), none where it
    /// has none: why a level outside it gives no surface.
    pub span: Option<[f32; 2]>,
}

/// The source, time, level, value and budget of a surface; the source by its address (the
/// cache keeps it alive, so the address is not reused).
type Key = (usize, u32, u8, u32, u32);

struct Entry {
    key: Key,
    _source: Arc<dyn BrickSource>,
    result: IsoResult,
    bytes: u64,
}

/// Builds iso-surfaces on the GPU and keeps the last ones, up to [`CACHE_BYTES`].
pub struct IsoBuilder {
    gpu: Gpu,
    kernels: Arc<Kernels>,
    cache: Mutex<Vec<Entry>>,
}

impl IsoBuilder {
    /// A builder running `kernels` on `gpu`.
    pub fn new(gpu: Gpu, kernels: Arc<Kernels>) -> IsoBuilder {
        IsoBuilder {
            gpu,
            kernels,
            cache: Mutex::new(Vec::new()),
        }
    }

    /// The surface of `source` at `value` at output time `time`, from the bricks of level
    /// `level_of_detail`, of at most `budget_triangles` triangles; the one built before when
    /// asked again. Bricks whose values do not reach `value` give nothing and are not marched.
    pub async fn surface(
        &self,
        source: &Arc<dyn BrickSource>,
        time: u32,
        level_of_detail: u8,
        value: f32,
        budget_triangles: u32,
    ) -> Result<IsoResult, DataError> {
        let key: Key = (
            Arc::as_ptr(source).cast::<()>() as usize,
            time,
            level_of_detail,
            value.to_bits(),
            budget_triangles,
        );
        {
            let mut cache = self.cache.lock().expect("the iso cache is not poisoned");
            if let Some(i) = cache.iter().position(|e| e.key == key) {
                // the most recent last
                let entry = cache.remove(i);
                let result = entry.result.clone();
                cache.push(entry);
                return Ok(result);
            }
        }
        let grid = source.grid();
        let level = u32::from(level_of_detail).min(grid.levels.saturating_sub(1));
        let size = grid.voxel_size_at(level);
        let dims = grid.level_dims(level);
        let [bx, by, bz] = grid.bricks(level);
        let budget = budget_triangles as usize * 3;
        let mut mesh = TriMesh::default();
        let mut span: Option<[f32; 2]> = None;
        let mut complete = true;
        'bricks: for z in 0..bz {
            for y in 0..by {
                for x in 0..bx {
                    let brick = [x, y, z];
                    let mut texels = source
                        .brick_async(BrickKey {
                            time,
                            level: level as u8,
                            brick,
                        })
                        .await?;
                    // no value past the grid's last voxels: no cell reaches beyond them
                    for k in 0..BRICK {
                        for j in 0..BRICK {
                            for i in 0..BRICK {
                                let past = [i, j, k].iter().enumerate().any(|(a, &t)| {
                                    i64::from(brick[a] * CORE) + i64::from(t) > i64::from(dims[a])
                                });
                                if past {
                                    texels[(i + BRICK * (j + BRICK * k)) as usize] = f32::NAN;
                                }
                            }
                        }
                    }
                    // the values of the brick's own voxels; those it reads, with its apron
                    let mut own: Option<[f32; 2]> = None;
                    let mut read: Option<[f32; 2]> = None;
                    for k in 0..BRICK {
                        for j in 0..BRICK {
                            for i in 0..BRICK {
                                let v = texels[(i + BRICK * (j + BRICK * k)) as usize];
                                if !v.is_finite() {
                                    continue;
                                }
                                widen(&mut read, v);
                                let t = [i, j, k];
                                let inside = (0..3).all(|a| {
                                    let voxel = i64::from(brick[a] * CORE) + i64::from(t[a]) - 1;
                                    (1..=CORE).contains(&t[a]) && voxel < i64::from(dims[a])
                                });
                                if inside {
                                    widen(&mut own, v);
                                }
                            }
                        }
                    }
                    if let Some([lo, hi]) = own {
                        widen(&mut span, lo);
                        widen(&mut span, hi);
                    }
                    let Some([lo, hi]) = read else { continue };
                    if value < lo || value > hi {
                        continue;
                    }
                    let origin =
                        [0, 1, 2].map(|a| grid.origin[a] + ((brick[a] * CORE) as f32 - 0.5) * size);
                    let part = self
                        .kernels
                        .marching_cubes(&self.gpu, &texels, origin, size, value)
                        .await;
                    let offset = mesh.positions.len() as u32;
                    mesh.positions.extend_from_slice(&part.positions);
                    mesh.normals.extend_from_slice(&part.normals);
                    mesh.indices.extend(part.indices.iter().map(|i| i + offset));
                    if mesh.indices.len() > budget {
                        mesh.indices.truncate(budget);
                        complete = false;
                        break 'bricks;
                    }
                }
            }
        }
        let result = IsoResult {
            mesh: Arc::new(mesh),
            complete,
            span,
        };
        let bytes = (result.mesh.positions.len() * 24 + result.mesh.indices.len() * 4) as u64;
        let mut cache = self.cache.lock().expect("the iso cache is not poisoned");
        cache.push(Entry {
            key,
            _source: source.clone(),
            result: result.clone(),
            bytes,
        });
        // the least recent first out, the newest always kept
        while cache.len() > 1 && cache.iter().map(|e| e.bytes).sum::<u64>() > CACHE_BYTES {
            cache.remove(0);
        }
        Ok(result)
    }
}

/// `span` widened to hold `v`.
fn widen(span: &mut Option<[f32; 2]>, v: f32) {
    *span = Some(match *span {
        Some([lo, hi]) => [lo.min(v), hi.max(v)],
        None => [v, v],
    });
}
