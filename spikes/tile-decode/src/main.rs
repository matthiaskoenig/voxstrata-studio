//! M0 spike (d): slide tile decode throughput.
//!
//! `extract <tiff> <dir> <n>`: n JPEG tiles of the largest tiled level, made whole with the
//! JPEGTables, plus each re-encoded as a JPEG 2000 codestream (9/7, ICT, 5 levels, 64x64 blocks).
//! `bench <dir>`: decode them all, one thread, per decoder; compare the decoders' pixels.
use std::io::{Read, Seek, SeekFrom};
use std::time::Instant;

/// The `n`-byte unsigned integer at the start of `b`.
fn rd(b: &[u8], le: bool, n: usize) -> u64 {
    let mut v = 0u64;
    for i in 0..n {
        let byte = if le { b[n - 1 - i] } else { b[i] };
        v = (v << 8) | u64::from(byte);
    }
    v
}

struct Ifd {
    width: u64,
    tile: u64,
    compression: u64,
    offsets: Vec<u64>,
    counts: Vec<u64>,
    tables: Vec<u8>,
}

#[cfg(not(target_arch = "wasm32"))]
fn ifds(path: &str) -> Vec<Ifd> {
    let mut f = std::fs::File::open(path).unwrap();
    let mut head = [0u8; 16];
    f.read_exact(&mut head).unwrap();
    let le = &head[..2] == b"II";
    let big = rd(&head[2..4], le, 2) == 43;
    let mut off = if big {
        rd(&head[8..16], le, 8)
    } else {
        rd(&head[4..8], le, 4)
    };
    let read_at = |f: &mut std::fs::File, at: u64, len: usize| {
        let mut b = vec![0u8; len];
        f.seek(SeekFrom::Start(at)).unwrap();
        f.read_exact(&mut b).unwrap();
        b
    };
    let mut out = Vec::new();
    while off != 0 && out.len() < 64 {
        let (nsize, esize, osize) = if big { (8, 20, 8) } else { (2, 12, 4) };
        let n = rd(&read_at(&mut f, off, nsize), le, nsize) as usize;
        let entries = read_at(&mut f, off + nsize as u64, n * esize + osize);
        let mut ifd = Ifd {
            width: 0,
            tile: 0,
            compression: 0,
            offsets: vec![],
            counts: vec![],
            tables: vec![],
        };
        for e in entries[..n * esize].chunks(esize) {
            let tag = rd(&e[0..2], le, 2);
            let typ = rd(&e[2..4], le, 2);
            let count = if big {
                rd(&e[4..12], le, 8)
            } else {
                rd(&e[4..8], le, 4)
            };
            let val = if big { &e[12..20] } else { &e[8..12] };
            let size = match typ {
                1 | 2 | 7 => 1,
                3 => 2,
                4 => 4,
                16 => 8,
                _ => 0,
            };
            let total = size * count as usize;
            let data = if total <= osize {
                val[..total].to_vec()
            } else {
                read_at(&mut f, rd(val, le, osize), total)
            };
            let values = || {
                data.chunks(size)
                    .map(|c| rd(c, le, size))
                    .collect::<Vec<u64>>()
            };
            match tag {
                256 => ifd.width = values()[0],
                322 => ifd.tile = values()[0],
                259 => ifd.compression = values()[0],
                324 => ifd.offsets = values(),
                325 => ifd.counts = values(),
                347 => ifd.tables = data.clone(),
                _ => {}
            }
        }
        out.push(ifd);
        off = rd(&entries[n * esize..], le, osize);
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn extract(path: &str, dir: &str, n: usize) {
    let all = ifds(path);
    let ifd = all
        .iter()
        .filter(|i| i.tile > 0 && i.compression == 7)
        .max_by_key(|i| i.width)
        .expect("a tiled JPEG level");
    println!(
        "level {} wide, {}^2 tiles, {} tiles, tables {} bytes",
        ifd.width,
        ifd.tile,
        ifd.offsets.len(),
        ifd.tables.len()
    );
    // the tiles with the most content: the largest third, evenly spaced
    let mut idx: Vec<usize> = (0..ifd.counts.len())
        .filter(|&i| ifd.counts[i] > 0)
        .collect();
    idx.sort_by_key(|&i| std::cmp::Reverse(ifd.counts[i]));
    idx.truncate((idx.len() / 3).max(n));
    let step = (idx.len() / n).max(1);
    let pick: Vec<usize> = idx.iter().step_by(step).take(n).copied().collect();
    std::fs::create_dir_all(dir).unwrap();
    let mut f = std::fs::File::open(path).unwrap();
    let (mut jb, mut kb) = (0usize, 0usize);
    for (k, &i) in pick.iter().enumerate() {
        let mut tile = vec![0u8; ifd.counts[i] as usize];
        f.seek(SeekFrom::Start(ifd.offsets[i])).unwrap();
        f.read_exact(&mut tile).unwrap();
        let jpeg = if ifd.tables.len() > 4 {
            let mut j = ifd.tables[..ifd.tables.len() - 2].to_vec();
            j.extend_from_slice(&tile[2..]);
            j
        } else {
            tile
        };
        // the reference pixels for the JPEG 2000 copy
        let mut d = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(&jpeg));
        let rgb = d.decode().unwrap();
        let (w, h) = d.dimensions().unwrap();
        let px: Vec<[u16; 3]> = rgb
            .chunks(3)
            .map(|c| [c[0].into(), c[1].into(), c[2].into()])
            .collect();
        let mut opts = pj2k::Jpeg2kOptions::default();
        opts.precision = 8;
        opts.multi_component_transform = true;
        opts.quantization = pj2k::Quantization::ScalarDerived(pj2k::QuantizationStep {
            exponent: std::env::var("STEP").map_or(STEP_EXP, |s| s.parse().unwrap()),
            mantissa: 0,
        });
        let mut j2c = Vec::new();
        pj2k::encode_rgb(&px, w as u32, h as u32, &opts, &mut j2c).unwrap();
        jb += jpeg.len();
        kb += j2c.len();
        std::fs::write(format!("{dir}/{k:04}.jpg"), &jpeg).unwrap();
        std::fs::write(format!("{dir}/{k:04}.j2c"), &j2c).unwrap();
    }
    println!(
        "{} tiles: jpeg {:.0} KiB/tile, j2k {:.0} KiB/tile",
        pick.len(),
        jb as f64 / pick.len() as f64 / 1024.0,
        kb as f64 / pick.len() as f64 / 1024.0
    );
}

const STEP_EXP: u8 = 9;

fn bench(dir: &str) {
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path().display().to_string())
        .collect();
    files.sort();
    let load = |ext: &str| -> Vec<Vec<u8>> {
        files
            .iter()
            .filter(|f| f.ends_with(ext))
            .map(|f| std::fs::read(f).unwrap())
            .collect()
    };
    let (jpegs, j2ks) = (load(".jpg"), load(".j2c"));
    let run = |name: &str,
               tiles: &[Vec<u8>],
               decode: &dyn Fn(&[u8]) -> (usize, Vec<u8>)|
     -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut pixels = 0usize;
        let _ = decode(&tiles[0]);
        let t = Instant::now();
        for tile in tiles {
            let (p, rgb) = decode(tile);
            pixels += p;
            out.push(rgb);
        }
        let s = t.elapsed().as_secs_f64();
        println!(
            "{name:>16}: {:6.1} MP/s, {:5.2} ms/tile ({} tiles)",
            pixels as f64 / s / 1e6,
            s * 1e3 / tiles.len() as f64,
            tiles.len()
        );
        out
    };
    let zune = run("zune-jpeg", &jpegs, &|b| {
        let mut d = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(b));
        let rgb = d.decode().unwrap();
        (rgb.len() / 3, rgb)
    });
    #[cfg(not(target_arch = "wasm32"))]
    {
        let reference = run("jpeg-decoder", &jpegs, &|b| {
            let rgb = jpeg_decoder::Decoder::new(b).decode().unwrap();
            (rgb.len() / 3, rgb)
        });
        compare("zune-jpeg vs jpeg-decoder", &zune, &reference);
    }
    let hayro = run("hayro-jpeg2000", &j2ks, &|b| {
        let image =
            hayro_jpeg2000::Image::new(b, &hayro_jpeg2000::DecodeSettings::default()).unwrap();
        let mut ctx = hayro_jpeg2000::DecoderContext::default();
        let rgb = image.decode(&mut ctx).unwrap().data_u8().unwrap();
        (rgb.len() / 3, rgb)
    });
    let pure = run("pure_jpeg2k", &j2ks, &|b| {
        let (w, h) = (512, 512);
        let px = pj2k::decode_rgb(b, w, h, Default::default()).unwrap();
        let rgb: Vec<u8> = px.iter().flat_map(|p| p.map(|v| v as u8)).collect();
        (rgb.len() / 3, rgb)
    });
    compare("hayro vs pure_jpeg2k", &hayro, &pure);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let ojp = run("openjp2 (port)", &j2ks, &|b| {
            let image = openjp2::Image::from_bytes(b).unwrap();
            let comps = image.components();
            let n = comps[0].data().expect("samples").len();
            let mut rgb = vec![0u8; n * 3];
            for (c, comp) in comps.iter().take(3).enumerate() {
                for (i, v) in comp.data().expect("samples").iter().enumerate() {
                    rgb[i * 3 + c] = (*v).clamp(0, 255) as u8;
                }
            }
            (n, rgb)
        });
        compare("hayro vs openjp2", &hayro, &ojp);
        compare("jpeg2k vs jpeg pixels", &hayro, &zune);
    }
}

fn compare(what: &str, a: &[Vec<u8>], b: &[Vec<u8>]) {
    let (mut max, mut sum, mut n) = (0i32, 0f64, 0usize);
    for (x, y) in a.iter().zip(b) {
        assert_eq!(x.len(), y.len(), "{what}: sizes");
        for (p, q) in x.iter().zip(y) {
            let d = (i32::from(*p) - i32::from(*q)).abs();
            max = max.max(d);
            sum += f64::from(d * d);
            n += 1;
        }
    }
    let psnr = 10.0 * (255.0f64 * 255.0 / (sum / n as f64)).log10();
    println!("{what:>26}: max |diff| {max}, PSNR {psnr:.1} dB");
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a[0].as_str() {
        #[cfg(not(target_arch = "wasm32"))]
        "extract" => extract(&a[1], &a[2], a[3].parse().unwrap()),
        "bench" => bench(&a[1]),
        _ => panic!("extract | bench"),
    }
}
