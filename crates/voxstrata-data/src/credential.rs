//! The token of a server, kept together with the place it was given for.
//!
//! A token opens the server it was given for and nothing else. So that no call site has to
//! remember this, the token is held only in a [`Credential`], which says the `Authorization`
//! header of a request by that request's own address ([`Credential::bearer_for`]): for an
//! address of another origin, or outside the server's path, it says none.

use url::Url;

/// A bearer token and the place it opens: an origin (scheme, host and port) and the path of
/// the server's root there.
#[derive(Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Credential {
    /// The origin, as a URL writes it (`http://host:8000`).
    origin: String,
    /// The path of the server's root, `/` at both ends (`/` alone: the whole origin).
    path: String,
    /// The token.
    token: String,
}

/// The origin of `url` as a URL writes it; none where it has none of its own (a file, a blob).
fn origin_of(url: &Url) -> Option<String> {
    let origin = url.origin();
    (origin.is_tuple() && matches!(url.scheme(), "http" | "https"))
        .then(|| origin.ascii_serialization())
}

/// The path of `url` up to its last `/`: the directory its files are under.
fn directory(url: &Url) -> String {
    let path = url.path();
    match path.rfind('/') {
        Some(end) => path[..=end].to_owned(),
        None => "/".to_owned(),
    }
}

impl Credential {
    /// `token` for the server whose root is `server` (an `http` or `https` URL; what follows
    /// its last `/`, its query and its fragment do not count). None where `server` is no such
    /// address, or the token is empty: a token goes to no other kind of place.
    pub fn new(server: &str, token: &str) -> Option<Credential> {
        let url = Url::parse(server).ok()?;
        let origin = origin_of(&url)?;
        (!token.is_empty()).then(|| Credential {
            origin,
            path: directory(&url),
            token: token.to_owned(),
        })
    }

    /// Whether the token was given for the address `url`: the same origin, under the server's
    /// root.
    pub fn covers(&self, url: &str) -> bool {
        Url::parse(url).is_ok_and(|url| {
            origin_of(&url).as_deref() == Some(self.origin.as_str())
                && url.path().starts_with(self.path.as_str())
        })
    }

    /// The `Authorization` header of a request to `url`: the token where it was given for that
    /// address, none for any other. The one way a token gets into a request.
    pub fn bearer_for(&self, url: &str) -> Option<String> {
        self.covers(url).then(|| format!("Bearer {}", self.token))
    }

    /// The server's root the token was given for (`http://host:8000/`).
    pub fn server(&self) -> String {
        format!("{}{}", self.origin, self.path)
    }

    /// The token itself, for the one who keeps it between two sessions of a tab (together
    /// with [`Credential::server`]). Requests take [`Credential::bearer_for`] instead.
    pub fn secret(&self) -> &str {
        &self.token
    }
}

/// A credential says where it opens, never its token: it is safe in a log or a panic.
impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Credential({}, token hidden)", self.server())
    }
}

/// The credentials a window holds: at most one a server, the one given last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keyring {
    held: Vec<Credential>,
}

impl Keyring {
    /// Keep `credential`, in place of one given before for the same server.
    pub fn keep(&mut self, credential: Credential) {
        self.held.retain(|c| c.server() != credential.server());
        self.held.push(credential);
    }

    /// The credential given for the address `url`: that of the server nearest above it; none
    /// where no token was given for it.
    pub fn for_address(&self, url: &str) -> Option<Credential> {
        self.held
            .iter()
            .filter(|c| c.covers(url))
            .max_by_key(|c| c.path.len())
            .cloned()
    }

    /// Whether it holds none.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(server: &str) -> Credential {
        Credential::new(server, "s3cret").expect("an http address")
    }

    #[test]
    fn a_token_is_sent_to_the_server_it_was_given_for() {
        let c = given("http://h:8000/");
        let bearer = Some("Bearer s3cret".to_owned());
        assert_eq!(c.bearer_for("http://h:8000/api/stores"), bearer);
        assert_eq!(c.bearer_for("http://h:8000/stores/a/zarr.json?x=1"), bearer);
        assert_eq!(c.bearer_for("HTTP://H:8000/stores/a"), bearer);
        // the default port, written or not
        let c = given("https://lab.org/");
        assert_eq!(
            c.bearer_for("https://lab.org:443/a"),
            Some("Bearer s3cret".to_owned())
        );
    }

    #[test]
    fn a_token_is_never_sent_to_another_origin() {
        let c = given("http://h:8000/");
        for other in [
            "http://h:8001/stores/a",
            "http://h/stores/a",
            "https://h:8000/stores/a",
            "http://evil.org/stores/a",
            "http://h.evil.org:8000/stores/a",
            // the host is what follows the @, not what stands before it
            "http://h:8000@evil.org/stores/a",
            "http://h:8000.evil.org/stores/a",
            "http://evil.org/http://h:8000/",
            "http://evil.org/?http://h:8000/",
            "http://evil.org#http://h:8000/",
            "//h:8000/stores/a",
            "stores/a",
            "",
            "file:///h:8000/a",
        ] {
            assert_eq!(c.bearer_for(other), None, "{other}");
            assert!(!c.covers(other), "{other}");
        }
    }

    #[test]
    fn a_token_of_a_server_under_a_path_stays_under_it() {
        let c = given("https://lab.org/tools/serve/");
        assert!(c.covers("https://lab.org/tools/serve/stores/a/zarr.json"));
        assert!(c.covers("https://lab.org/tools/serve/"));
        for other in [
            "https://lab.org/tools/other/a",
            "https://lab.org/tools/serve",
            "https://lab.org/tools/server/a",
            "https://lab.org/",
            // a path which climbs out of the server's is where it ends, not where it starts
            "https://lab.org/tools/serve/../other/a",
            "https://lab.org/tools/serve/%2e%2e/other/a",
            "https://lab.org/tools/serve/%2E%2E/other/a",
        ] {
            assert!(!c.covers(other), "{other}");
        }
        // what follows the root's last / does not count, nor its query and fragment
        let c = given("https://lab.org/tools/serve/index.html?x=1#token=t");
        assert_eq!(c.server(), "https://lab.org/tools/serve/");
    }

    #[test]
    fn no_token_is_given_for_a_place_which_is_no_server() {
        assert_eq!(Credential::new("/data/a.zarr", "t"), None);
        assert_eq!(Credential::new("file:///data/a.zarr", "t"), None);
        assert_eq!(Credential::new("folder:a", "t"), None);
        assert_eq!(Credential::new("http://h/", ""), None);
    }

    #[test]
    fn a_credential_does_not_print_its_token() {
        let said = format!("{:?}", given("http://h:8000/"));
        assert!(!said.contains("s3cret"), "{said}");
        assert!(said.contains("http://h:8000/"), "{said}");
    }

    #[test]
    fn a_keyring_gives_each_address_the_token_of_its_own_server() {
        let mut ring = Keyring::default();
        assert!(ring.is_empty());
        ring.keep(Credential::new("http://a:1/", "one").unwrap());
        ring.keep(Credential::new("http://b:2/", "two").unwrap());
        ring.keep(Credential::new("http://b:2/inner/", "three").unwrap());
        let token =
            |ring: &Keyring, url: &str| ring.for_address(url).map(|c| c.secret().to_owned());
        assert_eq!(token(&ring, "http://a:1/stores/x").as_deref(), Some("one"));
        assert_eq!(token(&ring, "http://b:2/stores/x").as_deref(), Some("two"));
        assert_eq!(
            token(&ring, "http://b:2/inner/stores/x").as_deref(),
            Some("three")
        );
        assert_eq!(token(&ring, "http://c:3/stores/x"), None);
        assert_eq!(token(&ring, "/data/x.zarr"), None);
        // a token given again for a server takes the place of the one before
        ring.keep(Credential::new("http://a:1/", "newer").unwrap());
        assert_eq!(
            token(&ring, "http://a:1/stores/x").as_deref(),
            Some("newer")
        );
    }
}
