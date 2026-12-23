//! OME-Zarr slides: 0.4 on Zarr v2 (bioformats2raw's layout, blosc) and 0.5 on Zarr v3 (sharded,
//! zstd) read alike, tile by tile, as RGBA; the codecs as numcodecs writes them; the levels
//! placed in the slide frame; a slide accepted under a store only in its frame.

use std::path::Path;

use voxstrata_io::slide::{Fit, Refusal, Slide, accept};
use voxstrata_io::testing::{SLIDE_UM_PER_PX, SlideBuilder, SlideCodec, SlideFormat, kept_dir};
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
    // its own frame: shown, as its own
    assert_eq!(accept(Some(&tissue_frame), &tissue), Ok(Fit::Own));
    // another slide at another pixel size, or at the same
    assert_eq!(
        accept(Some(&tissue_frame), &small),
        Err(Refusal::OtherSlide)
    );
    assert_eq!(
        accept(Some(&tissue_frame), &another),
        Err(Refusal::OtherSlide)
    );
    // this slide at another pixel size (another copy of it)
    assert_eq!(
        accept(Some(&frame("tissue", 0.25)), &tissue),
        Err(Refusal::OtherSize)
    );
    // a store of no slide's frame
    assert_eq!(accept(None, &tissue), Err(Refusal::NoFrame));
    // the multiscale's name counts as the slide's too, and a name given (a URL's last part)
    let titled = frame("small", SLIDE_UM_PER_PX);
    assert_eq!(accept(Some(&titled), &small), Ok(Fit::Own));
    let small = small.named("mouse_he");
    assert_eq!(small.name, "mouse_he");
    assert_eq!(
        accept(Some(&frame("mouse_he", SLIDE_UM_PER_PX)), &small),
        Ok(Fit::Own)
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
    // a sibling stain registered onto the tissue's frame: shown, with its warp's error
    let registered = sibling.registered.as_ref().expect("registered");
    assert_eq!(
        accept(Some(&tissue_frame), &sibling),
        Ok(Fit::Registered(registered.clone()))
    );
    assert_eq!(registered.to, "tissue");
    assert_eq!(registered.median_um, Some(23.3));
    assert_eq!(registered.p95_um, Some(50.4));
    // registered onto another frame: refused as any other slide
    assert_eq!(
        accept(Some(&frame("small", 0.5)), &sibling),
        Err(Refusal::OtherSlide)
    );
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

#[test]
fn a_shard_index_is_read_by_a_suffix_range_where_the_host_gzips() {
    let dir = kept_dir("slide-gzipping-host");
    let builder = SlideBuilder::fixture("small-v3.zarr");
    builder.write(&dir.join("small-v3.zarr"));
    // a host which gzips what it sends whole (nginx's `gzip on`), as the web build's does
    let host = voxstrata_devhost::serve(dir.clone(), 0).expect("the host");
    let store: std::sync::Arc<dyn Store> =
        std::sync::Arc::new(HttpStore::new(&host.url("/gzip/small-v3.zarr"), None));
    let slide = pollster::block_on(Slide::open(store)).expect("the slide opens over HTTP");
    reads_as_built(&slide, &builder);
    let requests: Vec<String> = host.asked.try_iter().collect();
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

#[test]
fn a_blosc_frame_which_lies_about_its_size_is_refused_before_it_is_read() {
    // a chunk of 64 x 64 bytes, its frame's header then made to say other sizes: 4 GiB (which
    // would be made room for before a byte is read), and fewer bytes than the chunk holds
    let chunk: Vec<u8> = (0..64 * 64).map(|i| (i % 7) as u8).collect();
    let good = zarr2::blosc::encode(&chunk, 1, 1, lz4_flex::block::compress);
    assert_eq!(
        zarr2::decode_compressed("blosc", &good, chunk.len()).as_deref(),
        Ok(chunk.as_slice())
    );
    for (says, said) in [(u32::MAX, "4294967295"), (100, "100")] {
        let mut lying = good.clone();
        lying[4..8].copy_from_slice(&says.to_le_bytes());
        let error = zarr2::decode_compressed("blosc", &lying, chunk.len()).unwrap_err();
        assert!(
            error.contains(&format!(
                "the chunk's blosc frame says it holds {said} bytes, where a chunk of the array \
                 holds 4096"
            )),
            "{error}"
        );
    }
    // stored as they are, the same
    let stored = zarr2::blosc::encode(&chunk, 1, 1, |b| b.to_vec());
    let mut lying = stored.clone();
    lying[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(zarr2::decode_compressed("blosc", &lying, chunk.len()).is_err());
}

/// Open the slide at `path` after `change` was applied to the `.zarray` of its level `level`:
/// what it says where it is refused.
fn opened_with(path: &Path, level: u32, change: impl FnOnce(&mut serde_json::Value)) -> String {
    let at = path.join(format!("0/{level}/.zarray"));
    let mut meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&at).expect("the level's metadata")).unwrap();
    change(&mut meta);
    std::fs::write(&at, serde_json::to_vec(&meta).unwrap()).unwrap();
    let store: std::sync::Arc<dyn Store> = std::sync::Arc::new(FsStore::new(path));
    match pollster::block_on(Slide::open(store)) {
        Ok(slide) => {
            // (a slide which opens must then read: no tile of it may panic)
            for k in 0..slide.levels.len() as u8 {
                let _ = pollster::block_on(slide.tile(k, [0, 0]));
            }
            "it opened".to_owned()
        }
        Err(e) => e.to_string(),
    }
}

#[test]
fn a_slide_whose_levels_differ_in_channels_or_planes_is_refused_naming_the_level() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.zarr");
    // a coarser level of one channel where the first has three (an index past its values
    // where its tile is read)
    SlideBuilder::small().write(&path);
    let why = opened_with(&path, 1, |meta| {
        let channel = meta["shape"]
            .as_array()
            .unwrap()
            .iter()
            .position(|n| n.as_u64() == Some(3))
            .expect("the channel axis");
        meta["shape"][channel] = 1.into();
        meta["chunks"][channel] = 1.into();
    });
    assert!(
        why.contains("level 1") && why.contains("1 channel") && why.contains("3"),
        "{why}"
    );
}

#[test]
fn a_slide_stored_in_tiles_too_large_to_read_is_refused_in_words() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.zarr");
    // a level which claims one chunk of 70000 by 70000 pixels (its count overflows 32 bits)
    SlideBuilder::small().write(&path);
    let why = opened_with(&path, 0, |meta| {
        let rank = meta["shape"].as_array().unwrap().len();
        meta["shape"][rank - 2] = 70_000.into();
        meta["shape"][rank - 1] = 70_000.into();
        meta["chunks"][rank - 2] = 70_000.into();
        meta["chunks"][rank - 1] = 70_000.into();
    });
    assert!(why.contains("more than is read at once"), "{why}");
}
