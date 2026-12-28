//! The pure-Rust Zarr v3 reader against zarrs: arrays zarrs wrote (sharded or not, zstd or not,
//! index at either end, both key encodings, both byte orders, chunks left unwritten) read back
//! the same, region by region.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use voxstrata_io::zarr3::{Array, ByteRange, FsStore, Store};
use zarrs::array::{Array as ZArray, ArraySubset};
use zarrs::filesystem::FilesystemStore;

const SHAPE: [u64; 4] = [3, 13, 37, 41];

fn value(t: u64, z: u64, y: u64, x: u64) -> f32 {
    (t * 1_000_000 + z * 10_000 + y * 100 + x) as f32 * 0.5
}

fn codecs(sharded: bool, zstd: bool, index_at_end: bool, big: bool) -> Value {
    let mut chain = vec![
        json!({"name": "bytes", "configuration": {"endian": if big { "big" } else { "little" }}}),
    ];
    if zstd {
        chain.push(json!({"name": "zstd", "configuration": {"level": 3, "checksum": false}}));
    }
    if !sharded {
        return Value::Array(chain);
    }
    json!([{"name": "sharding_indexed", "configuration": {
        "chunk_shape": [1, 4, 8, 8],
        "codecs": chain,
        "index_codecs": [{"name": "bytes", "configuration": {"endian": "little"}}, {"name": "crc32c"}],
        "index_location": if index_at_end { "end" } else { "start" }
    }}])
}

/// `codecs` with the bytes of its elements, of `element` bytes each, shuffled after `bytes`
/// (the codec `numcodecs.shuffle`), in the chunks of a shard where it is sharded.
fn shuffled(mut codecs: Value, element: u64) -> Value {
    let shuffle = json!({"name": "numcodecs.shuffle", "configuration": {"elementsize": element}});
    let chain = match codecs[0]["configuration"].get_mut("codecs") {
        Some(inner) => inner,
        None => &mut codecs,
    };
    chain.as_array_mut().unwrap().insert(1, shuffle);
    codecs
}

/// Write an array with zarrs: every time but the last, and nothing at z >= 9 (unwritten chunks).
fn write(dir: &Path, path: &str, codecs: Value, v2_keys: bool) {
    let meta = json!({
        "zarr_format": 3,
        "node_type": "array",
        "shape": SHAPE,
        "data_type": "float32",
        "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": [1, 8, 16, 16]}},
        "chunk_key_encoding": if v2_keys {
            json!({"name": "v2", "configuration": {"separator": "."}})
        } else {
            json!({"name": "default", "configuration": {"separator": "/"}})
        },
        "fill_value": "NaN",
        "codecs": codecs,
    });
    let full = dir.join(path.trim_start_matches('/'));
    std::fs::create_dir_all(&full).unwrap();
    std::fs::write(full.join("zarr.json"), meta.to_string()).unwrap();
    let storage = Arc::new(FilesystemStore::new(dir).unwrap());
    let array = ZArray::open(storage, path).unwrap();
    let (t1, z1) = (SHAPE[0] - 1, 9);
    let mut values = Vec::new();
    for t in 0..t1 {
        for z in 0..z1 {
            for y in 0..SHAPE[2] {
                for x in 0..SHAPE[3] {
                    values.push(value(t, z, y, x));
                }
            }
        }
    }
    let subset = ArraySubset::new_with_ranges(&[0..t1, 0..z1, 0..SHAPE[2], 0..SHAPE[3]]);
    array
        .store_array_subset(&subset, values.as_slice())
        .unwrap();
}

fn zarrs_region(dir: &Path, path: &str, lo: &[u64], hi: &[u64]) -> Vec<f32> {
    let storage = Arc::new(FilesystemStore::new(dir).unwrap());
    let array = ZArray::open(storage, path).unwrap();
    let ranges: Vec<_> = lo.iter().zip(hi).map(|(a, b)| *a..*b).collect();
    array
        .retrieve_array_subset::<Vec<f32>>(&ArraySubset::new_with_ranges(&ranges))
        .unwrap()
}

/// Equal, NaN included.
fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()))
}

fn regions() -> Vec<([u64; 4], [u64; 4])> {
    vec![
        ([0, 0, 0, 0], SHAPE),
        ([1, 2, 5, 7], [2, 11, 30, 33]),
        ([0, 7, 15, 15], [1, 10, 17, 17]),
        ([2, 0, 0, 0], [3, 13, 37, 41]),
        ([1, 12, 36, 40], [2, 13, 37, 41]),
        ([0, 3, 0, 9], [3, 4, 37, 10]),
    ]
}

#[test]
fn every_layout_reads_as_zarrs_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::new(dir.path());
    let layouts = [
        ("/sharded", codecs(true, true, true, false), false),
        ("/index-first", codecs(true, true, false, false), false),
        ("/sharded-raw", codecs(true, false, true, true), false),
        ("/plain-zstd", codecs(false, true, true, false), false),
        ("/plain-v2", codecs(false, false, true, true), true),
        // (voxstrata's rounded images, and its movie of 16 bits)
        (
            "/sharded-shuffle",
            shuffled(codecs(true, true, true, false), 4),
            false,
        ),
        (
            "/sharded-shuffle-2",
            shuffled(codecs(true, true, true, false), 2),
            false,
        ),
        (
            "/plain-shuffle",
            shuffled(codecs(false, true, true, true), 4),
            false,
        ),
        (
            "/plain-shuffle-raw",
            shuffled(codecs(false, false, true, false), 4),
            false,
        ),
    ];
    for (path, codecs, v2) in layouts {
        write(dir.path(), path, codecs, v2);
        let array = pollster::block_on(Array::open(&store, path)).unwrap();
        assert_eq!(array.shape(), SHAPE);
        for (lo, hi) in regions() {
            let ours = pollster::block_on(array.read_region(&store, &lo, &hi)).unwrap();
            let theirs = zarrs_region(dir.path(), path, &lo, &hi);
            assert!(same(&ours, &theirs), "{path} {lo:?}..{hi:?}");
        }
        // spot values: written, and the fill of what was not
        let at = |t, z, y, x| {
            pollster::block_on(array.read_region(
                &store,
                &[t, z, y, x],
                &[t + 1, z + 1, y + 1, x + 1],
            ))
            .unwrap()[0]
        };
        assert_eq!(at(1, 4, 20, 30), value(1, 4, 20, 30), "{path}");
        assert!(
            at(2, 4, 20, 30).is_nan() && at(0, 10, 0, 0).is_nan(),
            "{path}"
        );
    }
}

#[test]
fn a_shuffle_of_no_bytes_is_refused_in_words() {
    for (size, said) in [(json!(0), "0"), (json!("four"), "\"four\"")] {
        let mut codecs = shuffled(codecs(false, true, true, false), 4);
        codecs[1]["configuration"]["elementsize"] = size;
        let meta = json!({
            "zarr_format": 3,
            "node_type": "array",
            "shape": SHAPE,
            "data_type": "float32",
            "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": [1, 8, 16, 16]}},
            "fill_value": "NaN",
            "codecs": codecs,
        });
        let error = Array::from_metadata("a", &meta).unwrap_err().to_string();
        assert!(
            error.contains(&format!(
                "the codec numcodecs.shuffle of elements of {said} bytes is not read"
            )),
            "{error}"
        );
    }
}

#[test]
fn a_damaged_shard_index_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "/a", codecs(true, true, true, false), false);
    let shard = dir.path().join("a/c/0/0/0/0");
    let mut bytes = std::fs::read(&shard).unwrap();
    let n = bytes.len();
    bytes[n - 10] ^= 0xff;
    std::fs::write(&shard, bytes).unwrap();
    let store = FsStore::new(dir.path());
    let array = pollster::block_on(Array::open(&store, "a")).unwrap();
    let e =
        pollster::block_on(array.read_region(&store, &[0, 0, 0, 0], &[1, 1, 1, 1])).unwrap_err();
    assert!(e.to_string().contains("checksum"), "{e}");
}

#[test]
fn a_region_outside_the_array_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "/a", codecs(true, true, true, false), false);
    let store = FsStore::new(dir.path());
    let array = pollster::block_on(Array::open(&store, "a")).unwrap();
    assert!(pollster::block_on(array.read_region(&store, &[0, 0, 0, 0], &[1, 14, 1, 1])).is_err());
    assert!(FsStore::new(dir.path()).get_blocking("../x").is_err());
}

/// 2026-12-12T12:10:31Z, s since 1970-01-01 UTC.
const LAST_OUTPUT: u64 = 1_797_077_431;

#[test]
fn a_file_store_tells_when_a_key_was_last_written() {
    use voxstrata_io::zarr3::Store;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("zarr.json");
    std::fs::write(&file, "{}").unwrap();
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(LAST_OUTPUT);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(at)
        .unwrap();
    let store = FsStore::new(dir.path());
    let modified = pollster::block_on(store.modified("zarr.json")).unwrap();
    assert_eq!(modified, Some(LAST_OUTPUT as f64));
    assert_eq!(pollster::block_on(store.modified("absent")).unwrap(), None);
    assert!(pollster::block_on(store.modified("../zarr.json")).is_err());
}

#[test]
fn a_memory_store_tells_when_a_key_was_set() {
    use voxstrata_io::zarr3::{MemoryStore, Store};
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
    };
    let store = MemoryStore::new();
    let before = now();
    store.insert("zarr.json", b"{}".to_vec());
    let after = now();
    let modified = pollster::block_on(store.modified("zarr.json"))
        .unwrap()
        .expect("a time");
    assert!(before <= modified && modified <= after, "{modified}");
    assert_eq!(pollster::block_on(store.modified("absent")).unwrap(), None);
}

/// A server on a port of its own answering each request with `answer`, the requests it got
/// sent on the channel.
fn server(answer: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sent, got) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
            }
            let _ = sent.send(String::from_utf8_lossy(&request).into_owned());
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    (base, got)
}

#[test]
fn an_http_store_tells_when_a_key_was_last_written_by_its_last_modified() {
    use voxstrata_io::zarr3::{HttpStore, Store};
    let (base, got) = server(
        "HTTP/1.1 200 OK\r\nLast-Modified: Sat, 12 Dec 2026 12:10:31 GMT\r\nContent-Length: 2\r\n\
         Connection: close\r\n\r\n",
    );
    let store = HttpStore::new(&base, voxstrata_data::Credential::new(&base, "t0ken"));
    let modified = pollster::block_on(store.modified("zarr.json")).unwrap();
    assert_eq!(modified, Some(LAST_OUTPUT as f64));
    let request = got.recv().unwrap();
    assert!(request.starts_with("HEAD /zarr.json "), "{request}");
    assert!(request.contains("Bearer t0ken"), "{request}");
    // a server which does not tell, or has no such file
    let (base, _got) = server("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n");
    let store = HttpStore::new(&base, None);
    assert_eq!(
        pollster::block_on(store.modified("zarr.json")).unwrap(),
        None
    );
    let (base, _got) =
        server("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let store = HttpStore::new(&base, None);
    assert_eq!(
        pollster::block_on(store.modified("zarr.json")).unwrap(),
        None
    );
}

#[test]
fn a_store_whose_address_holds_a_query_asks_each_file_with_it() {
    use voxstrata_io::zarr3::{HttpStore, Store, key_url};
    assert_eq!(
        key_url("http://h/s.zarr?sig=a%2Fb&e=1", "fields/g/zarr.json"),
        "http://h/s.zarr/fields/g/zarr.json?sig=a%2Fb&e=1"
    );
    assert_eq!(
        key_url("http://h/s.zarr/", "zarr.json"),
        "http://h/s.zarr/zarr.json"
    );
    let (base, got) = server(
        "HTTP/1.1 200 OK\r\nLast-Modified: Sat, 12 Dec 2026 12:10:31 GMT\r\nContent-Length: 2\r\n\
         Connection: close\r\n\r\n",
    );
    let store = HttpStore::new(&format!("{base}/s.zarr?sig=abc"), None);
    pollster::block_on(store.modified("zarr.json")).unwrap();
    let request = got.recv().unwrap();
    assert!(
        request.starts_with("HEAD /s.zarr/zarr.json?sig=abc "),
        "{request}"
    );
}

#[test]
fn an_http_store_sends_a_token_only_to_the_server_it_was_given_for() {
    use voxstrata_data::Credential;
    use voxstrata_io::zarr3::{ByteRange, HttpStore, Store};
    let ok = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    // its own server: sent, with a read and with the question when a key was written
    let (base, got) = server(ok);
    let own = HttpStore::new(&base, Credential::new(&base, "t0ken"));
    pollster::block_on(own.get("zarr.json", ByteRange::All)).unwrap();
    assert!(got.recv().unwrap().contains("Bearer t0ken"));
    // another server's (another port of this host): never
    let (other, got) = server(ok);
    let foreign = HttpStore::new(&other, Credential::new(&base, "t0ken"));
    pollster::block_on(foreign.get("zarr.json", ByteRange::All)).unwrap();
    let request = got.recv().unwrap();
    assert!(request.starts_with("GET /zarr.json "), "{request}");
    assert!(
        !request.to_ascii_lowercase().contains("authorization"),
        "{request}"
    );
    assert!(!request.contains("t0ken"), "{request}");
    let (other, got) = server(ok);
    let foreign = HttpStore::new(&other, Credential::new(&base, "t0ken"));
    pollster::block_on(foreign.modified("zarr.json")).unwrap();
    let request = got.recv().unwrap();
    assert!(
        !request.to_ascii_lowercase().contains("authorization"),
        "{request}"
    );
    // a store whose address leaves its server's path
    let (other, got) = server(ok);
    let inner = Credential::new(&format!("{other}/serve/"), "t0ken");
    let outside = HttpStore::new(&format!("{other}/elsewhere/a.zarr"), inner);
    pollster::block_on(outside.get("zarr.json", ByteRange::All)).unwrap();
    let request = got.recv().unwrap();
    assert!(
        !request.to_ascii_lowercase().contains("authorization"),
        "{request}"
    );
}

/// The metadata of a plain `float32` array of `shape` in chunks of `chunk`.
fn plain(shape: Value, chunk: Value) -> Value {
    json!({
        "zarr_format": 3, "node_type": "array", "shape": shape, "data_type": "float32",
        "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": chunk}},
        "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
        "fill_value": 0.0,
        "codecs": [{"name": "bytes", "configuration": {"endian": "little"}}],
    })
}

/// What reading the whole of the array `meta` describes says, from a store which holds nothing
/// else: it must be words, never a panic.
fn read_whole(meta: &Value) -> Result<usize, String> {
    use voxstrata_io::zarr3::MemoryStore;
    let array = Array::from_metadata("a", meta).map_err(|e| e.to_string())?;
    let store = MemoryStore::new();
    let hi = array.shape().to_vec();
    let lo = vec![0; hi.len()];
    pollster::block_on(array.read_region(&store, &lo, &hi))
        .map(|values| values.len())
        .map_err(|e| e.to_string())
}

#[test]
fn an_array_whose_chunks_do_not_match_its_shape_is_refused_in_words() {
    // a chunk of no extent along an axis (a division by zero where it is read)
    let why = read_whole(&plain(json!([4, 4]), json!([4, 0]))).unwrap_err();
    assert!(why.contains("its chunks do not match its shape"), "{why}");
    // chunks of another rank than the shape (an index past the end where it is read)
    let why = read_whole(&plain(json!([4, 4]), json!([4]))).unwrap_err();
    assert!(why.contains("its chunks do not match its shape"), "{why}");
    let why = read_whole(&plain(json!([4]), json!([4, 4]))).unwrap_err();
    assert!(why.contains("its chunks do not match its shape"), "{why}");
    // inner chunks of a shard, the same
    let mut sharded = plain(json!([8, 8]), json!([8, 8]));
    sharded["codecs"] = json!([{"name": "sharding_indexed", "configuration": {
        "chunk_shape": [8],
        "codecs": [{"name": "bytes", "configuration": {"endian": "little"}}],
        "index_codecs": [{"name": "bytes", "configuration": {"endian": "little"}}],
    }}]);
    let why = read_whole(&sharded).unwrap_err();
    assert!(why.contains("inner chunks must tile the shard"), "{why}");
}

#[test]
fn an_array_which_claims_more_than_can_be_read_at_once_is_refused_in_words() {
    // a chunk of more elements than fit a machine's memory (or a 32-bit size)
    let huge = 1u64 << 40;
    let why = read_whole(&plain(json!([huge, huge]), json!([huge, huge]))).unwrap_err();
    assert!(why.contains("more than is read at once"), "{why}");
    // a product of sizes which overflows 64 bits
    let most = u64::MAX;
    let why = read_whole(&plain(json!([most, most, most]), json!([most, most, most]))).unwrap_err();
    assert!(why.contains("more than is read at once"), "{why}");
    // small chunks, but a region of more elements than are read at once
    let why = read_whole(&plain(json!([huge, huge]), json!([64, 64]))).unwrap_err();
    assert!(why.contains("more than is read at once"), "{why}");
    // a shard of more inner chunks than an index is read for
    let mut sharded = plain(json!([huge, huge]), json!([huge, huge]));
    sharded["codecs"] = json!([{"name": "sharding_indexed", "configuration": {
        "chunk_shape": [1, 1],
        "codecs": [{"name": "bytes", "configuration": {"endian": "little"}}],
        "index_codecs": [{"name": "bytes", "configuration": {"endian": "little"}}],
    }}]);
    let why = read_whole(&sharded).unwrap_err();
    assert!(why.contains("more than is read at once"), "{why}");
    // what is read at once still is: an array of a common size
    assert_eq!(
        read_whole(&plain(json!([300, 300]), json!([64, 64]))),
        Ok(90_000)
    );
}

/// What a store says of its sizes is not made room for before it is seen to be there.
#[test]
fn a_range_past_the_end_of_a_file_is_an_error_and_no_room() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), b"0123456789").unwrap();
    let store = FsStore::new(dir.path());
    let get = |start, len| pollster::block_on(store.get("a", ByteRange::At { start, len }));
    assert_eq!(get(2, 3).unwrap().unwrap(), b"234");
    for (start, len) in [(0, 1 << 60), (0, u64::MAX), (5, 6), (u64::MAX, 2), (11, 0)] {
        assert!(get(start, len).is_err(), "{start} {len}");
    }
}

/// A pipe may never have a byte: it is no file of a store.
#[cfg(unix)]
#[test]
fn a_pipe_in_a_store_is_not_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = dir.path().join("zarr.json");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let store = FsStore::new(dir.path());
    let (send, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let read = pollster::block_on(store.get("zarr.json", ByteRange::All));
        let _ = send.send(read.map(|_| ()));
    });
    let read = answer.recv_timeout(std::time::Duration::from_secs(10));
    assert!(read.expect("it does not wait").is_err());
}

/// Metadata of more than any store has are not read, nor parsed.
#[test]
fn metadata_past_a_limit_are_not_read() {
    let dir = tempfile::tempdir().unwrap();
    // (a file with a hole takes no room)
    let file = std::fs::File::create(dir.path().join("zarr.json")).unwrap();
    file.set_len(65 << 20).unwrap();
    let store = FsStore::new(dir.path());
    let read = pollster::block_on(store.get("zarr.json", ByteRange::All));
    let why = read.map(|_| ()).unwrap_err().to_string();
    assert!(why.contains("larger than"), "{why}");
}

/// A store that is written anew while it is read: what is read of a file is of one file, whichever
/// it is.
#[test]
fn the_end_of_a_file_that_is_replaced_is_the_end_of_one_of_them() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let place = dir.path().join("a");
    // (one is long and one is short, and each ends in its mark)
    let files = [(900, 1u8), (100, 2u8)].map(|(n, mark)| {
        let mut bytes = vec![0; n];
        bytes.extend([mark; 8]);
        bytes
    });
    std::fs::write(&place, &files[0]).unwrap();
    let done = AtomicBool::new(false);
    let store = FsStore::new(dir.path());
    let wrong = std::thread::scope(|threads| {
        threads.spawn(|| {
            let other = dir.path().join("b");
            for bytes in files.iter().cycle() {
                if done.load(Ordering::Relaxed) {
                    return;
                }
                std::fs::write(&other, bytes).unwrap();
                std::fs::rename(&other, &place).unwrap();
            }
        });
        let is_wrong = |_: &u32| {
            let end = pollster::block_on(store.get("a", ByteRange::Suffix(8)));
            !matches!(end, Ok(Some(end)) if end == [1; 8] || end == [2; 8])
        };
        let wrong = (0..50_000).filter(is_wrong).count();
        done.store(true, Ordering::Relaxed);
        wrong
    });
    assert_eq!(wrong, 0);
}
