//! A file read whole by its address, from a host that is not trusted: with no token and no
//! cookies, its bytes counted as they come, and from no other place than the address names: where
//! its host sends the reader on, nothing is followed. (A page is not told where that leads.)

use url::Url;

/// How long a host may take to answer, and in a page to go on with its answer, s.
const TIMEOUT_SECONDS: u32 = 30;

/// Takes the room for so many more bytes; false: there is none.
pub type Room<'a> = &'a (dyn Fn(u64) -> bool + Send + Sync);

/// Why a file is not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// The host has no such file.
    Missing,
    /// The host wants a sign-in (401).
    Locked,
    /// There is no room for it.
    NoRoom,
    /// The host sends the reader on to another address (a redirect).
    Elsewhere,
    /// What went wrong, in a sentence.
    Failed(String),
}

/// The host `url` is at, as an address begins.
fn origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// `address` as one a file is read from: `http` or `https`, with no user or password in it.
fn address_of(address: &str) -> Result<Url, Unread> {
    let refuse = |why: &str| Err(Unread::Failed(format!("{address} {why}")));
    match Url::parse(address) {
        Ok(url) if !matches!(url.scheme(), "http" | "https") => {
            refuse("is no address of a file: one starts with http:// or https://.")
        }
        Ok(url) if !url.username().is_empty() || url.password().is_some() => {
            // (not repeated: it holds a password)
            let why = "An address with a user or a password in it is not read.";
            Err(Unread::Failed(why.into()))
        }
        Ok(url) => Ok(url),
        Err(why) => refuse(&format!("is no address: {why}.")),
    }
}

/// What the answer `status` of the host of `url` means for the file: nothing where it comes.
fn refused(url: &Url, status: u16) -> Result<(), Unread> {
    match status {
        200 => Ok(()),
        301 | 302 | 303 | 307 | 308 => Err(Unread::Elsewhere),
        401 => Err(Unread::Locked),
        404 | 410 => Err(Unread::Missing),
        403 => Err(Unread::Failed(format!(
            "The server at {} does not give {url} away (403).",
            origin(url)
        ))),
        _ => Err(Unread::Failed(format!(
            "The server at {} answered {url} with {status}.",
            origin(url)
        ))),
    }
}

/// The bytes of the file at `address`, each taken from `room` before it is kept.
#[cfg(not(target_arch = "wasm32"))]
pub async fn read(address: &str, room: Room<'_>) -> Result<Vec<u8>, Unread> {
    use std::io::Read;
    use std::time::Duration;

    let url = address_of(address)?;
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(TIMEOUT_SECONDS.into())))
        .timeout_recv_response(Some(Duration::from_secs(TIMEOUT_SECONDS.into())))
        .build()
        .new_agent();
    let answer = agent.get(url.as_str()).call().map_err(|_| {
        Unread::Failed(format!(
            "No server answers at {}. Check the address, and that its server runs.",
            origin(&url)
        ))
    })?;
    refused(&url, answer.status().as_u16())?;
    let mut body = answer.into_body();
    let mut body = body.with_config().limit(u64::MAX).reader();
    let mut bytes = Vec::new();
    let mut piece = vec![0; 1 << 16];
    loop {
        let broke = |e| Unread::Failed(format!("{url} broke off as it was read: {e}."));
        let read = body.read(&mut piece).map_err(broke)?;
        if read == 0 {
            return Ok(bytes);
        }
        if !room(read as u64) {
            return Err(Unread::NoRoom);
        }
        bytes.extend_from_slice(&piece[..read]);
    }
}

/// The bytes of the file at `address`, each taken from `room` before it is kept.
#[cfg(target_arch = "wasm32")]
pub async fn read(address: &str, room: Room<'_>) -> Result<Vec<u8>, Unread> {
    page::read(address, room).await
}

#[cfg(target_arch = "wasm32")]
pub(crate) use page::body;

#[cfg(target_arch = "wasm32")]
mod page {
    use std::cell::Cell;

    use js_sys::{Reflect, Uint8Array};
    use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        AbortController, ReadableStreamDefaultReader, ReferrerPolicy, Request, RequestCache,
        RequestCredentials, RequestInit, RequestRedirect, Response, ResponseType,
    };

    use super::{Room, TIMEOUT_SECONDS, Unread, Url, address_of, refused};

    /// Ends a request whose host is silent for [`TIMEOUT_SECONDS`]; let go, it ends it as well.
    struct Patience {
        ends: AbortController,
        fires: Closure<dyn FnMut()>,
        timer: Cell<JsValue>,
    }

    fn call(name: &str, arguments: &[&JsValue]) -> JsValue {
        let global = js_sys::global();
        let function = Reflect::get(&global, &name.into()).ok();
        let function = function.and_then(|f| f.dyn_into::<js_sys::Function>().ok());
        let arguments: js_sys::Array = arguments.iter().copied().collect();
        let done = function.and_then(|f| f.apply(&JsValue::NULL, &arguments).ok());
        done.unwrap_or(JsValue::NULL)
    }

    impl Patience {
        fn new() -> Result<Patience, JsValue> {
            let ends = AbortController::new()?;
            let end = ends.clone();
            let patience = Patience {
                ends,
                fires: Closure::new(move || end.abort()),
                timer: Cell::new(JsValue::NULL),
            };
            patience.again();
            Ok(patience)
        }

        /// The host gave a sign of life.
        fn again(&self) {
            call("clearTimeout", &[&self.timer.take()]);
            let ms = JsValue::from(TIMEOUT_SECONDS * 1000);
            let timer = call("setTimeout", &[self.fires.as_ref(), &ms]);
            self.timer.set(timer);
        }

        fn over(&self) -> bool {
            self.ends.signal().aborted()
        }
    }

    impl Drop for Patience {
        fn drop(&mut self) {
            call("clearTimeout", &[&self.timer.take()]);
            // (what is not read to its end is not sent to its end)
            self.ends.abort();
        }
    }

    /// What a request says that got no answer, or lost it. A page is told no more than that it
    /// failed, whether nothing answers or the server does not let the page read it.
    fn lost(url: &Url, patience: &Patience) -> Unread {
        if patience.over() {
            return Unread::Failed(format!(
                "The server of {url} did not answer in {TIMEOUT_SECONDS} s. Check that it runs, \
                 then try again."
            ));
        }
        let page = Reflect::get(&js_sys::global(), &"origin".into()).ok();
        let page = page.and_then(|o| o.as_string()).unwrap_or_default();
        Unread::Failed(format!(
            "The browser could not read {url}. Either no server answers there, or the server does \
             not let this page read it (CORS). Check the address, and that the server allows \
             requests from {page}."
        ))
    }

    pub async fn read(address: &str, room: Room<'_>) -> Result<Vec<u8>, Unread> {
        let url = address_of(address)?;
        let broken = |e: JsValue| {
            web_sys::console::warn_1(&e);
            Unread::Failed(format!("The browser refused to read {url}."))
        };
        let patience = Patience::new().map_err(broken)?;
        let init = RequestInit::new();
        init.set_method("GET");
        init.set_credentials(RequestCredentials::Omit);
        init.set_referrer_policy(ReferrerPolicy::NoReferrer);
        // (followed, another host would have the request before it is known which that is)
        init.set_redirect(RequestRedirect::Manual);
        // (a study that was edited since is read as it is now)
        init.set_cache(RequestCache::NoCache);
        init.set_signal(Some(&patience.ends.signal()));
        let request = Request::new_with_str_and_init(url.as_str(), &init).map_err(broken)?;
        let answer = call("fetch", &[&request]).dyn_into::<js_sys::Promise>();
        let answer: Response = match JsFuture::from(answer.map_err(broken)?).await {
            Ok(answer) => answer.unchecked_into(),
            Err(_) => return Err(lost(&url, &patience)),
        };
        if answer.type_() == ResponseType::Opaqueredirect {
            return Err(Unread::Elsewhere);
        }
        refused(&url, answer.status())?;
        let room = |bytes: u64| {
            patience.again();
            room(bytes)
        };
        let read = body(&answer, room).await;
        read.map_err(|_| lost(&url, &patience))?
            .ok_or(Unread::NoRoom)
    }

    /// The body of `answer`, each piece taken from `room` before it is kept; none where there is no
    /// room for it, and the rest is not read.
    pub(crate) async fn body(
        answer: &Response,
        mut room: impl FnMut(u64) -> bool,
    ) -> Result<Option<Vec<u8>>, JsValue> {
        let mut bytes = Vec::new();
        let Some(body) = answer.body() else {
            return Ok(Some(bytes));
        };
        let reader: ReadableStreamDefaultReader = body.get_reader().unchecked_into();
        loop {
            let piece = JsFuture::from(reader.read()).await?;
            let of = |name: &str| Reflect::get(&piece, &name.into()).unwrap_or_default();
            if of("done").is_truthy() {
                return Ok(Some(bytes));
            }
            let piece: Uint8Array = of("value").unchecked_into();
            if !room(piece.length().into()) {
                let _ = JsFuture::from(reader.cancel()).await;
                return Ok(None);
            }
            let start = bytes.len();
            bytes.resize(start + piece.length() as usize, 0);
            piece.copy_to(&mut bytes[start..]);
        }
    }
}
