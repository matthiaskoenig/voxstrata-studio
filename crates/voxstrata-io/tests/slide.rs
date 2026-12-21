//! OME-Zarr slides: 0.4 on Zarr v2 (bioformats2raw's layout, blosc) and 0.5 on Zarr v3 (sharded,
//! zstd) read alike, tile by tile, as RGBA; the codecs as numcodecs writes them; the levels
//! placed in the slide frame; a slide accepted under a store only in its frame.

use std::path::Path;

use voxstrata_io::slide::{Slide, accept};
use voxstrata_io::testing::{
    SLIDE_UM_PER_PX, SlideBuilder, SlideCodec, SlideFormat, gzip, kept_dir,
};
use voxstrata_io::zarr2;
use voxstrata_io::zarr3::{FsStore, HttpStore, Store};

fn open(path: &Path) -> Slide {
    let store: std::sync::Arc<dyn Store> = std::sync::Arc::new(FsStore::new(path));
    pollster::block_on(Slide::open(store)).expect("the slide opens")
}

/// Every tile of every level of `slide` holds the pixels `builder` wrote, alpha 255.
fn reads_as_built(slide: &Slide, builder: &SlideBuilder) {
    assert_eq!(slide.levels.len(), builder.levels() as usize);
    for (k, &[rows, cols]) in slide.levels.iter().enumerate() {
        let k = k as u8;
        assert_eq!([rows, cols], builder.level_shape(u32::from(k)), "level {k}");
        let [th, tw] = slide.tile_shape(k);
        for ty in 0..rows.div_ceil(th) {
            for tx in 0..cols.div_ceil(tw) {
                let tile = pollster::block_on(slide.tile(k, [ty, tx])).expect("the tile reads");
                let (h, w) = (th.min(rows - ty * th), tw.min(cols - tx * tw));
                assert_eq!(tile.size, [h, w], "tile {ty} {tx} of level {k}");
                for i in 0..h {
                    for j in 0..w {
                        let at = 4 * (i * w + j) as usize;
                        let rgb = builder.pixel(u32::from(k), ty * th + i, tx * tw + j);
                        assert_eq!(
                            tile.pixels[at..at + 4],
                            [rgb[0], rgb[1], rgb[2], 255],
                            "pixel {i} {j} of tile {ty} {tx} of level {k}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_v2_and_a_v3_slide_read_the_same_pixels() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["small-v2.zarr", "small-v3.zarr"] {
        let builder = SlideBuilder::fixture(name);
        builder.write(&dir.path().join(name));
        let slide = open(&dir.path().join(name));
        // the name of its store, that of its multiscale, the pixel size of its level 0
        assert_eq!(slide.name, name.trim_end_matches(".zarr"));
        assert_eq!(slide.multiscale_name(), "small", "{name}");
        assert_eq!(slide.um_per_px, SLIDE_UM_PER_PX, "{name}");
        assert_eq!(slide.levels, vec![[600, 1000], [300, 500], [150, 250]]);
        assert!(slide.registered.is_none());
        reads_as_built(&slide, &builder);
        // level k pixel j centred at (j 2^k + (2^k - 1) / 2) um_per_px
        let pyramid = slide.pyramid();
        for (k, level) in pyramid.levels.iter().enumerate() {
            let f = f64::from(1u32 << k);
            let centre = (f - 1.0) / 2.0 * SLIDE_UM_PER_PX;
            assert!((level.origin_um[0] - centre).abs() < 1e-9, "{name} {k}");
            assert!((level.origin_um[1] - centre).abs() < 1e-9, "{name} {k}");
            assert!((level.um_per_px - f * SLIDE_UM_PER_PX).abs() < 1e-12);
        }
    }
    // the channels interleaved last (y, x, c), and one grey channel in its window
    for (format, grey) in [
        (SlideFormat::V3Interleaved, false),
        (SlideFormat::V3, true),
        (SlideFormat::V2, true),
    ] {
        let mut builder = SlideBuilder::small().format(format);
        if grey {
            builder = builder.grey([1000.0, 61000.0]);
        }
        let path = dir.path().join(format!("small-{format:?}-{grey}.zarr"));
        builder.write(&path);
        reads_as_built(&open(&path), &builder);
    }
}

#[test]
fn blosc_lz4_zstd_and_zlib_chunks_decode() {
    // the chunks numcodecs wrote (scripts/make-codec-fixtures.py): blosc of lz4, lz4hc, zstd and
    // zlib, byte- and bit-shuffled, split or not, one block or several, stored as they are;
    // zlib, gzip and zstd alone
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/codecs");
    let mut cases = 0;
    for entry in std::fs::read_dir(&data).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("bin") {
            continue;
        }
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let packed = std::fs::read(&path).unwrap();
        let raw = std::fs::read(path.with_extension("raw")).unwrap();
        let id = name.split('-').next().unwrap();
        let decoded = zarr2::decode_compressed(id, &packed, raw.len())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(decoded == raw, "{name} decodes to its input");
        cases += 1;
    }
    assert_eq!(cases, 10);
    // the slide's chunks in each compressor
    let dir = tempfile::tempdir().unwrap();
    for codec in [
        SlideCodec::BloscLz4,
        SlideCodec::BloscZstd,
        SlideCodec::BloscZlib,
        SlideCodec::Zlib,
        SlideCodec::Gzip,
        SlideCodec::Zstd,
        SlideCodec::Raw,
    ] {
        let builder = SlideBuilder::small().codec(codec);
        let path = dir.path().join(format!("small-{codec:?}.zarr"));
        builder.write(&path);
        reads_as_built(&open(&path), &builder);
    }
    // a compressor not read is said by its name
    let error = zarr2::decode_compressed("blosc", &blosclz_frame(), 16).unwrap_err();
    assert!(error.contains("blosclz is not read"), "{error}");
}

/// A blosc frame of blosclz (its compressor 0) with one stream not stored.
fn blosclz_frame() -> Vec<u8> {
    let mut frame = vec![2, 1, 0x10, 1];
    frame.extend_from_slice(&16u32.to_le_bytes());
    frame.extend_from_slice(&16u32.to_le_bytes());
    frame.extend_from_slice(&30u32.to_le_bytes());
    frame.extend_from_slice(&20u32.to_le_bytes());
    frame.extend_from_slice(&6u32.to_le_bytes());
    frame.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
    frame
}

#[test]
fn levels_given_translations_are_placed_by_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("translated.zarr");
    // translations relative to level 0's: level k moved by k um along x and 2k along y
    SlideBuilder::small()
        .translations(|k| [10.0 + f64::from(k), 20.0 + 2.0 * f64::from(k)])
        .write(&path);
    let pyramid = open(&path).pyramid();
    for (k, level) in pyramid.levels.iter().enumerate() {
        assert_eq!(level.origin_um, [k as f64, 2.0 * k as f64], "{k}");
    }
}

#[test]
fn a_slide_of_another_pixel_size_is_refused_naming_both() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "small-v2.zarr",
        "tissue.zarr",
        "another.zarr",
        "sibling.zarr",
    ] {
        SlideBuilder::fixture(name).write(&dir.path().join(name));
    }
    let small = open(&dir.path().join("small-v2.zarr"));
    let tissue = open(&dir.path().join("tissue.zarr"));
    let another = open(&dir.path().join("another.zarr"));
    let sibling = open(&dir.path().join("sibling.zarr"));
    let frame = |name: &str, um_per_px: f64| contracts::Slide {
        name: name.to_owned(),
        um_per_px,
    };
    let tissue_frame = frame("tissue", tissue.um_per_px);
    // its own frame: shown, nothing to say
    assert_eq!(accept(Some(&tissue_frame), &tissue), Ok(None));
    // another pixel size: both slides and both sizes named
    let refused = accept(Some(&tissue_frame), &small).unwrap_err();
    assert_eq!(
        refused,
        "The slide small-v2 at 0.2210677572676025 um a pixel is not shown: the store shown is in \
         the frame of the slide tissue at 0.5 um a pixel. Open the slide tissue, which the \
         store was made from."
    );
    // the same pixel size, another slide
    let refused = accept(Some(&tissue_frame), &another).unwrap_err();
    assert_eq!(
        refused,
        "The slide another at 0.5 um a pixel is not shown: the store shown is in the frame of \
         the slide tissue at 0.5 um a pixel. Open the slide tissue, which the store was made \
         from."
    );
    // a store of no slide's frame
    let refused = accept(None, &tissue).unwrap_err();
    assert_eq!(
        refused,
        "The slide tissue is not shown: the store shown is in no slide's frame (its scene was \
         not made from a slide), so nothing places the slide under it."
    );
    // the multiscale's name counts as the slide's too, and a name given (a URL's last part)
    let titled = frame("small", SLIDE_UM_PER_PX);
    assert_eq!(accept(Some(&titled), &small), Ok(None));
    let small = small.named("mouse_he");
    assert_eq!(small.name, "mouse_he");
    assert_eq!(
        accept(Some(&frame("mouse_he", SLIDE_UM_PER_PX)), &small),
        Ok(None)
    );
    assert_eq!(
        voxstrata_io::slide::store_name_of("https://h/d/mouse%20he.ome.zarr/?x=1"),
        "mouse he"
    );
    // a directory's name as it is: a '#', a '?' or a '%' there is part of it
    assert_eq!(
        voxstrata_io::slide::store_name_of("/data/lab/#recycle/APAP/mouse_he.zarr"),
        "mouse_he"
    );
    assert_eq!(
        voxstrata_io::slide::store_name_of("C:\\slides\\100%25 he?.zarr\\"),
        "100%25 he?"
    );
    // and so a slide in such a directory is named by it
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("#old").join("mouse_he.zarr");
    SlideBuilder::small().write(&path);
    let store: std::sync::Arc<dyn Store> = std::sync::Arc::new(FsStore::new(&path));
    let opened = pollster::block_on(Slide::open(store)).expect("the slide");
    assert_eq!(opened.name, "mouse_he");
    // a sibling stain registered onto the tissue's frame: shown, said with its warp's error
    assert_eq!(
        accept(Some(&tissue_frame), &sibling),
        Ok(Some(
            "sibling is registered onto the slide tissue: the non-rigid step left a median \
             error of 23.3 um, 50.4 um at the 95th percentile."
                .to_owned()
        ))
    );
    let registered = sibling.registered.as_ref().expect("registered");
    assert_eq!(registered.to, "tissue");
    assert_eq!(registered.median_um, Some(23.3));
    assert_eq!(registered.p95_um, Some(50.4));
    // registered onto another frame: refused as any other slide
    assert!(accept(Some(&frame("small", 0.5)), &sibling).is_err());
}

#[test]
fn a_store_not_of_a_slide_is_refused_saying_what_is_read() {
    let dir = tempfile::tempdir().unwrap();
    // four channels
    let path = dir.path().join("four.zarr");
    SlideBuilder::small().channels(4).write(&path);
    let store: std::sync::Arc<dyn Store> = std::sync::Arc::new(FsStore::new(&path));
    let error = pollster::block_on(Slide::open(store))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("it has 4 channels") && error.contains("Studio shows slides of"),
        "{error}"
    );
    // a result's store
    let result = dir.path().join("result.zarr");
    voxstrata_io::testing::Result4Builder::squares([2, 2], 10.0, &[0.0]).write(&result);
    let store: std::sync::Arc<dyn Store> = std::sync::Arc::new(FsStore::new(&result));
    let error = pollster::block_on(Slide::open(store))
        .unwrap_err()
        .to_string();
    assert!(error.contains("no OME-Zarr image there"), "{error}");
    // nothing there
    let store: std::sync::Arc<dyn Store> =
        std::sync::Arc::new(FsStore::new(dir.path().join("none.zarr")));
    let error = pollster::block_on(Slide::open(store))
        .unwrap_err()
        .to_string();
    assert!(error.contains("no OME-Zarr image there"), "{error}");
}

/// A host which gzips what it serves whole (GitHub Pages does): a `HEAD` gives the gzipped
/// length; a range is answered from the file as it is. The requests it got are sent on the
/// channel.
fn gzipping_host(root: std::path::PathBuf) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sent, got) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                request.push_str(&line);
            }
            let _ = sent.send(request.clone());
            let mut words = request.split_whitespace();
            let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or("/"));
            let header = |name: &str| {
                request.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
                })
            };
            let answer = match std::fs::read(root.join(path.trim_start_matches('/'))) {
                Err(_) => {
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_vec()
                }
                Ok(body) => {
                    let gzipped = gzip(&body);
                    match header("range") {
                        Some(range) => {
                            let spec = range.trim_start_matches("bytes=");
                            let n = body.len();
                            let (start, end) = match spec.split_once('-').unwrap() {
                                ("", suffix) => (n - suffix.parse::<usize>().unwrap().min(n), n),
                                (a, "") => (a.parse().unwrap(), n),
                                (a, b) => (a.parse().unwrap(), b.parse::<usize>().unwrap() + 1),
                            };
                            let mut a = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{n}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                end - 1,
                                end - start
                            )
                            .into_bytes();
                            a.extend_from_slice(&body[start..end]);
                            a
                        }
                        None if method == "HEAD" => format!(
                            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            gzipped.len()
                        )
                        .into_bytes(),
                        None if header("accept-encoding").is_some_and(|e| e.contains("gzip")) => {
                            let mut a = format!(
                                "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                gzipped.len()
                            )
                            .into_bytes();
                            a.extend_from_slice(&gzipped);
                            a
                        }
                        None => {
                            let mut a = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                            .into_bytes();
                            a.extend_from_slice(&body);
                            a
                        }
                    }
                }
            };
            let _ = stream.write_all(&answer);
        }
    });
    (base, got)
}

#[test]
fn a_shard_index_is_read_by_a_suffix_range_where_the_host_gzips() {
    let dir = kept_dir("slide-gzipping-host");
    let builder = SlideBuilder::fixture("small-v3.zarr");
    builder.write(&dir.join("small-v3.zarr"));
    let (base, got) = gzipping_host(dir.clone());
    let store: std::sync::Arc<dyn Store> =
        std::sync::Arc::new(HttpStore::new(&format!("{base}/small-v3.zarr"), None));
    let slide = pollster::block_on(Slide::open(store)).expect("the slide opens over HTTP");
    reads_as_built(&slide, &builder);
    let requests: Vec<String> = got.try_iter().collect();
    // no length taken from a HEAD (the gzipped one); each shard's index by a suffix range
    assert!(
        requests.iter().all(|r| !r.starts_with("HEAD ")),
        "{requests:?}"
    );
    let suffixes = requests
        .iter()
        .filter(|r| r.to_ascii_lowercase().contains("range: bytes=-"))
        .count();
    assert!(suffixes > 0, "{requests:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
