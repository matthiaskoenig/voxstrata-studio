//! Stores over HTTP natively: from object storage by ranges alone, with no `Authorization`
//! header; from a host which takes no suffix range; and the refusals of what cannot be read, each
//! saying what happened and what to do.

use std::path::Path;
use std::sync::Arc;

use voxstrata_devhost::Served;
use voxstrata_io::result5::ResultStore;
use voxstrata_io::testing::Result5Builder;
use voxstrata_io::zarr3::{ByteRange, HttpStore, Store};
use voxstrata_io::{DataError, IoError};
use voxstrata_render::volume::BrickKey;

/// A store of 40 x 24 x 9 voxels in sharded chunks at `dir`, every voxel its own value.
fn write(dir: &Path) {
    Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |t, z, y, x| {
            (1000 * t + 100 * z + 10 * y + x) as f32
        })
        .write(dir);
}

/// A store in a directory, served by the host.
fn served() -> (tempfile::TempDir, Served) {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("run.zarr"));
    let host = voxstrata_devhost::serve(dir.path().to_path_buf(), 0).unwrap();
    (dir, host)
}

fn open(url: &str) -> Result<ResultStore, IoError> {
    pollster::block_on(ResultStore::open(Arc::new(HttpStore::new(url, None))))
}

/// The first brick of the store at `url`, as read over HTTP; and off the disk.
fn first_brick(url: &str, dir: &Path) -> (Vec<f32>, Vec<f32>) {
    let key = BrickKey {
        time: 1,
        level: 0,
        brick: [0, 0, 0],
    };
    let store = open(url).expect("the store opens over HTTP");
    let field = pollster::block_on(store.field("glucose")).unwrap();
    let local = pollster::block_on(ResultStore::open(Arc::new(
        voxstrata_io::zarr3::FsStore::new(dir.join("run.zarr")),
    )))
    .unwrap();
    let there = pollster::block_on(local.field("glucose")).unwrap();
    let bits = |b: Vec<f32>| b.into_iter().filter(|v| !v.is_nan()).collect();
    (
        bits(field.brick(key).expect("a brick over HTTP")),
        bits(there.brick(key).unwrap()),
    )
}

/// The requests the host got since the last call, their headers in lower case.
fn asked(host: &Served) -> Vec<String> {
    host.asked
        .try_iter()
        .map(|r| r.to_ascii_lowercase())
        .collect()
}

#[test]
fn a_store_on_object_storage_opens_with_range_reads() {
    let (dir, host) = served();
    let (over_http, on_disk) = first_brick(&host.url("/bucket/run.zarr"), dir.path());
    assert_eq!(over_http, on_disk);
    let requests = asked(&host);
    // the values by parts of files, nothing with a token
    assert!(
        requests.iter().any(|r| r.contains("range: bytes=")),
        "{requests:?}"
    );
    for r in &requests {
        assert!(!r.contains("authorization:"), "{r}");
        assert!(
            r.contains("/zarr.json") || r.contains("range: bytes=") || r.starts_with("head "),
            "a file read whole: {r}"
        );
    }
}

#[test]
fn a_host_without_suffix_ranges_is_asked_by_the_length_of_the_file() {
    let (dir, host) = served();
    let (over_http, on_disk) = first_brick(&host.url("/blobs/run.zarr"), dir.path());
    assert_eq!(over_http, on_disk);
    let requests = asked(&host);
    // one suffix tried, then never again
    let suffixes = requests.iter().filter(|r| r.contains("bytes=-")).count();
    assert_eq!(suffixes, 1, "{requests:?}");
    // the end of a file: of the length told, by its first and last byte
    let store = HttpStore::new(&host.url("/blobs/run.zarr"), None);
    let whole = pollster::block_on(store.get("zarr.json", ByteRange::All))
        .unwrap()
        .unwrap();
    let end = pollster::block_on(store.get("zarr.json", ByteRange::Suffix(9)))
        .unwrap()
        .unwrap();
    assert_eq!(end, whole[whole.len() - 9..]);
    let all = pollster::block_on(store.get("zarr.json", ByteRange::Suffix(1 << 20)))
        .unwrap()
        .unwrap();
    assert_eq!(all, whole, "a suffix longer than the file is all of it");
    assert_eq!(
        pollster::block_on(store.get("absent", ByteRange::Suffix(9))).unwrap(),
        None
    );
}

#[test]
fn a_server_which_sends_whole_files_is_refused() {
    let (_dir, host) = served();
    let store = HttpStore::new(&host.url("/whole/run.zarr"), None);
    for range in [ByteRange::At { start: 2, len: 4 }, ByteRange::Suffix(4)] {
        let e = pollster::block_on(store.get("zarr.json", range)).unwrap_err();
        assert!(matches!(e, DataError::NoRanges { .. }), "{range:?}: {e:?}");
        let said = e.to_string();
        assert!(said.contains("HTTP 206"), "{said}");
        assert!(said.contains("voxstrata serve"), "{said}");
    }
}

#[test]
fn a_missing_store_and_a_server_which_does_not_answer_are_told_apart() {
    let (_dir, host) = served();
    let url = host.url("/nothing.zarr");
    let said = open(&url).unwrap_err().to_string();
    assert_eq!(
        said,
        format!("there is no store at {url}: no zarr.json is there. Check the address.")
    );
    // a port of the system's own, which nothing listens on and no test is given
    let e = open("http://127.0.0.1:1/run.zarr").unwrap_err();
    assert!(
        matches!(e, IoError::Data(DataError::Unreachable(_))),
        "{e:?}"
    );
    let said = e.to_string();
    assert!(said.contains("no server answers at 127.0.0.1:1 "), "{said}");
    // a server which asks for a token, and one whose store was made again
    let e = open(&host.url("/locked/run.zarr")).unwrap_err();
    assert!(
        matches!(e, IoError::Data(DataError::Locked { .. })),
        "{e:?}"
    );
}
