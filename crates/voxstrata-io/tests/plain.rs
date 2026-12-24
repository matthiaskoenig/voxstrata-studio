//! A file read by its address alone: no token, no cookies, counted as it comes, and nothing of
//! another host.

use std::sync::atomic::{AtomicU64, Ordering};

use voxstrata_devhost::{Served, serve};
use voxstrata_io::plain::{Unread, read};

fn host() -> (tempfile::TempDir, Served) {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("a.json"), b"{\"a\": 1}").unwrap();
    std::fs::write(root.path().join("large"), vec![7u8; 3 << 20]).unwrap();
    let served = serve(root.path().to_owned(), 0).unwrap();
    (root, served)
}

/// Reads `address` with room for `most` bytes.
fn read_most(address: &str, most: u64) -> Result<Vec<u8>, Unread> {
    let left = AtomicU64::new(most);
    let room = move |bytes: u64| {
        let take = |left: u64| left.checked_sub(bytes);
        left.try_update(Ordering::SeqCst, Ordering::SeqCst, take)
            .is_ok()
    };
    pollster::block_on(read(address, &room))
}

#[test]
fn a_file_is_read_with_no_token_and_no_cookie() {
    let (_root, host) = host();
    let read = read_most(&host.url("/a.json"), 100).unwrap();
    assert_eq!(read, b"{\"a\": 1}");
    let asked = host.asked.try_recv().unwrap().to_ascii_lowercase();
    assert!(asked.starts_with("get /a.json"), "{asked}");
    assert!(
        !asked.contains("authorization") && !asked.contains("cookie"),
        "{asked}"
    );
}

#[test]
fn a_file_past_the_room_is_not_read_to_its_end() {
    let (_root, host) = host();
    let large = host.url("/large");
    assert_eq!(read_most(&large, 3 << 20).unwrap().len(), 3 << 20);
    assert_eq!(read_most(&large, (3 << 20) - 1), Err(Unread::NoRoom));
    // one that is packed on its way is counted as it is unpacked
    let packed = host.url("/gzip/large");
    assert_eq!(read_most(&packed, 1 << 20), Err(Unread::NoRoom));
}

#[test]
fn what_is_not_there_and_what_needs_a_sign_in_are_told_apart() {
    let (_root, host) = host();
    assert_eq!(read_most(&host.url("/b.json"), 100), Err(Unread::Missing));
    assert_eq!(
        read_most(&host.url("/locked/a.json"), 100),
        Err(Unread::Locked)
    );
    let Err(Unread::Failed(why)) = read_most("http://127.0.0.1:1/a.json", 100) else {
        panic!()
    };
    assert!(why.contains("127.0.0.1:1"), "{why}");
}

#[test]
fn a_redirect_is_followed_nowhere() {
    let (_root, host) = host();
    let (_other_root, other) = self::host();
    // to another host, which hears nothing of it
    let away = host.url(&format!("/to/{}/a.json", other.port));
    let read = read_most(&away, 100);
    assert!(read.is_err(), "{read:?}");
    assert!(other.asked.try_recv().is_err(), "the other host was asked");
    // and on the same host, where it may lead out of the folder that is read
    let own = host.url(&format!("/to/{}/a.json", host.port));
    let read = read_most(&own, 100);
    assert!(read.is_err(), "{read:?}");
    let asked: Vec<String> = host.asked.try_iter().collect();
    assert!(
        !asked.iter().any(|text| text.starts_with("GET /a.json")),
        "{asked:?}"
    );
}

#[test]
fn an_address_that_is_none_is_refused() {
    for address in [
        "/home/a/study.json",
        "file:///etc/passwd",
        "ftp://h/a",
        "http://",
        "https://a:b@h/x",
    ] {
        let read = read_most(address, 100);
        assert!(
            matches!(read, Err(Unread::Failed(_))),
            "{address}: {read:?}"
        );
    }
}
