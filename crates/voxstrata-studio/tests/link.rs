//! The options of Studio's own page in its link that place something beside the views: the address
//! of a model editor (`editor=`).

use voxstrata_studio::{EditorAddress, PageLink, element_attributes, is_link};

const PAGE: &str = "https://studio.example/app/?builder=x";

#[test]
fn editor_is_an_option_of_the_page_and_not_of_the_element() {
    let link = PageLink::read("time=2&editor=https://models.example/?path=a.json");
    assert!(link.notes.is_empty(), "{:?}", link.notes);
    assert_eq!(
        link.option("editor"),
        Some("https://models.example/?path=a.json")
    );
    // it stays in the page's address, and is no part of the view
    assert_eq!(
        link.page_query("time=2"),
        "time=2&editor=https://models.example/?path%3Da.json"
    );
    assert!(is_link("https://h/studio/?editor=https://models.example/"));
    // the author of another page cannot place an editor in it
    assert!(!element_attributes().iter().any(|a| a == "editor"));
}

/// What the page takes of `editor=<address>`; none: it is refused, for why.
fn taken(address: &str, page: &str) -> Result<EditorAddress, String> {
    let escaped = address.replace('%', "%25").replace('&', "%26");
    let mut link = PageLink::read(&format!("time=2&editor={escaped}&render=main"));
    let taken = link.take_editor(page).expect("an editor is given");
    // what is refused does not stay in the page's address either: it may hold a password
    assert_eq!(
        link.option("editor").is_some(),
        taken.is_ok(),
        "{address} on {page}"
    );
    assert!(link.page_query("time=2").contains("render=main"));
    taken
}

#[test]
fn an_editor_address_with_a_password_or_of_studios_origin_is_refused() {
    let refused = |address: &str, page: &str, why: &str| {
        let said = taken(address, page).expect_err(address);
        assert!(said.contains(why), "{address} on {page}: {said}");
        assert!(!said.contains("secret"), "{said}");
    };
    for address in [
        "https://ann:secret@models.example/",
        "https://ann@models.example/",
        "https://:secret@models.example/",
    ] {
        refused(address, PAGE, "a user name or a password");
    }
    for address in [
        "https://studio.example/",
        "https://studio.example/other/",
        "HTTPS://STUDIO.example:443/other/",
    ] {
        refused(address, PAGE, "Studio's own");
    }
    refused("http://127.0.0.1:8080/e/", "http://127.0.0.1:8080/", "own");
    for address in [
        "/editor/",
        "models.example",
        "javascript:alert(1)",
        "data:text/html,x",
        "file:///secret",
        "blob:https://models.example/1",
        "https://",
    ] {
        refused(address, PAGE, "http:// or https://");
    }
    // a page read over https shows nothing read over http but what this machine serves
    refused("http://models.example/", PAGE, "over https");
    refused("http://192.168.0.7:8000/", PAGE, "over https");
    for address in [
        "http://localhost:8000/",
        "http://127.0.0.1:8000/",
        "http://[::1]:8000/",
        "https://models.example/",
        // (another port or scheme is another origin)
        "https://studio.example:8443/",
    ] {
        taken(address, PAGE).unwrap_or_else(|why| panic!("{address}: {why}"));
    }
    taken("http://models.example/", "http://studio.example/").unwrap();
    taken("http://127.0.0.1:8000/", "http://127.0.0.1:8080/").unwrap();
}

#[test]
fn an_editor_address_is_kept_as_it_is_and_names_its_host() {
    let editor = taken("https://models.example:8443/e/?path=a.json", PAGE).unwrap();
    assert_eq!(
        editor.as_str(),
        "https://models.example:8443/e/?path=a.json"
    );
    assert_eq!(editor.host(), "models.example:8443");
    assert_eq!(
        taken("http://[::1]:8000/", PAGE).unwrap().host(),
        "[::1]:8000"
    );
    // (none is given)
    for query in ["", "time=2", "editor=", "editor=%20"] {
        assert!(PageLink::read(query).take_editor(PAGE).is_none(), "{query}");
    }
}

/// The policy of the page for a frame of the editor at `address`.
fn policy(address: &str) -> Option<String> {
    let given = address.replace('%', "%25").replace('#', "%23");
    let given = given
        .replace(';', "%3B")
        .replace('&', "%26")
        .replace('+', "%2B");
    let mut link = PageLink::read(&format!("editor={given}"));
    let editor = link.take_editor("http://studio.example/").unwrap();
    let editor = editor.unwrap_or_else(|why| panic!("{address}: {why}"));
    editor.frame_policy()
}

#[test]
fn the_policy_of_the_frame_names_the_editors_origin_alone() {
    // the hosts of CSP's grammar: labels of letters, digits and "-" between single dots, and
    // one dot more at the end
    for (address, origin) in [
        (
            "https://models.example/edit?a=b;c#d",
            "https://models.example",
        ),
        ("https://MODELS.example:443/", "https://models.example"),
        (
            "https://a-b.models-2.example:8443/",
            "https://a-b.models-2.example:8443",
        ),
        (
            "https://m\u{fc}ller.example/",
            "https://xn--mller-kva.example",
        ),
        ("http://models.example./", "http://models.example."),
        ("http://localhost:8000/", "http://localhost:8000"),
        ("http://127.0.0.1:8000/", "http://127.0.0.1:8000"),
        ("http://192.168.0.7/", "http://192.168.0.7"),
    ] {
        let want = format!("frame-src {origin}");
        assert_eq!(policy(address), Some(want), "{address}");
    }
    // the hosts an address may have and a policy cannot name
    for address in [
        "http://[::1]:8000/",
        "http://[2001:db8::7]/",
        "http://my_host:8000/",
        "http://_models.example/",
        "http://a;b.example/",
        "http://a,b.example/",
        "http://a'b.example/",
        "http://a+b.example/",
        "http://a&b.example/",
        "http://a~b.example/",
        "http://a!b.example/",
        "http://a$b.example/",
        "http://a(b).example/",
        "http://a=b.example/",
        "http://a*b.example/",
        "http://*.example/",
        "http://*/",
        "http://a..example/",
        "http://.example/",
        "http://models.example../",
    ] {
        assert_eq!(policy(address), None, "{address}");
    }
}
