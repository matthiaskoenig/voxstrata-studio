//! The window's slide: an OME-Zarr image of the stained section under the store shown, in the
//! store's slide frame. It is opened off the window's thread ([`open`]), accepted or refused by
//! the store's frame ([`voxstrata_io::slide::accept`]), then drawn under each panel's data as a
//! slide layer, its tiles read as the panels show them ([`crate::tiles`]). The slide bar
//! ([`crate::slide_bar`]) shows and hides it and sets its brightness, contrast and opacity.

use std::sync::Arc;

use voxstrata_io::slide::Slide;
use voxstrata_render::{SlideId, SlideLayer};

use crate::bridge::SlideSpec;

/// The opacity the data is drawn at over a slide once one is shown (the slide shows through).
pub const OPACITY_OVER_SLIDE: f32 = 0.6;

/// The renderer's id of the window's slide.
pub const SLIDE_ID: SlideId = 1;

/// A slide opened: where it is, and the slide.
pub struct Opened {
    /// Where its tiles are read (its address and token).
    pub spec: SlideSpec,
    /// The slide.
    pub slide: Arc<Slide>,
}

/// A slide opened, or why it was not.
pub type Added = Result<Opened, String>;

/// The slide shown under the store.
pub struct Shown {
    /// Where its tiles are read.
    pub spec: SlideSpec,
    /// The slide.
    pub slide: Arc<Slide>,
    /// What the window says of it besides its name (a registered stain's warp).
    pub note: Option<String>,
    /// Whether it is drawn.
    pub visible: bool,
    /// Its brightness (-1 to 1), contrast (0 up) and opacity (0 to 1).
    pub brightness: f32,
    /// See `brightness`.
    pub contrast: f32,
    /// See `brightness`.
    pub opacity: f32,
}

impl Shown {
    /// The slide accepted under the store, drawn as stored.
    pub fn new(opened: Opened, note: Option<String>) -> Shown {
        Shown {
            spec: opened.spec,
            slide: opened.slide,
            note,
            visible: true,
            brightness: 0.0,
            contrast: 1.0,
            opacity: 1.0,
        }
    }

    /// Its layer as the renderer draws it.
    pub fn layer(&self) -> SlideLayer {
        SlideLayer {
            slide: SLIDE_ID,
            brightness: self.brightness,
            contrast: self.contrast,
            opacity: self.opacity,
        }
    }
}

/// The store of the slide `spec` names: over HTTP for a URL, else (natively) the directory.
fn store_of(spec: &SlideSpec) -> Result<Arc<dyn voxstrata_io::zarr3::Store>, String> {
    let http = spec.url.starts_with("http://") || spec.url.starts_with("https://");
    if http {
        return Ok(Arc::new(voxstrata_io::zarr3::HttpStore::new(
            &spec.url,
            spec.token.clone(),
        )));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Ok(Arc::new(voxstrata_io::zarr3::FsStore::new(
            std::path::Path::new(&spec.url),
        )))
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err("the browser reads a slide over HTTP only (http://…)".to_owned())
    }
}

/// Open the slide `spec` names, named by its address.
pub async fn open_spec(spec: &SlideSpec) -> Result<Slide, String> {
    let store = store_of(spec)?;
    let slide = Slide::open(store).await.map_err(|e| e.to_string())?;
    Ok(slide.named(&voxstrata_io::slide::store_name_of(&spec.url)))
}

/// Open the slide at `address` (a directory, or a URL read with `token`); why it could not be,
/// in the window's words.
pub async fn open(address: String, token: Option<String>) -> Added {
    let spec = SlideSpec {
        url: address,
        token,
    };
    match open_spec(&spec).await {
        Ok(slide) => Ok(Opened {
            spec,
            slide: Arc::new(slide),
        }),
        Err(why) => Err(not_opened(&spec.url, &why)),
    }
}

/// The window's message of a slide at `address` not opened for `why` (a sentence of its own
/// where it is one, else said after a colon).
pub fn not_opened(address: &str, why: &str) -> String {
    let why = why.trim().trim_end_matches('.');
    if why.starts_with(char::is_uppercase) {
        format!("The slide {address} could not be opened. {why}.")
    } else {
        format!("The slide {address} could not be opened: {why}.")
    }
}

#[cfg(target_arch = "wasm32")]
type SlideOpening = futures_util::future::Shared<
    futures_util::future::LocalBoxFuture<'static, Result<Arc<Slide>, voxstrata_data::DataError>>,
>;

#[cfg(target_arch = "wasm32")]
thread_local! {
    /// The slides this thread opened (or is opening) to read their tiles, by where they are.
    static SLIDES: std::cell::RefCell<std::collections::HashMap<SlideSpec, SlideOpening>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Tile `key` of the slide `spec` names, read and decoded on this thread (a decode worker),
/// the slide opened once for all its tiles.
#[cfg(target_arch = "wasm32")]
pub async fn read_tile(
    spec: SlideSpec,
    key: voxstrata_render::TileKey,
) -> Result<voxstrata_render::Rgba8Tile, voxstrata_data::DataError> {
    use futures_util::FutureExt;
    use voxstrata_data::DataError;
    let opening = SLIDES.with(|s| {
        s.borrow_mut()
            .entry(spec.clone())
            .or_insert_with(|| {
                let spec = spec.clone();
                async move {
                    open_spec(&spec)
                        .await
                        .map(Arc::new)
                        .map_err(DataError::Failed)
                }
                .boxed_local()
                .shared()
            })
            .clone()
    });
    let slide = match opening.await {
        Ok(slide) => slide,
        Err(e) => {
            // opened again at the next read (the server may answer then)
            SLIDES.with(|s| s.borrow_mut().remove(&spec));
            return Err(e);
        }
    };
    slide.tile(key.level, key.tile).await.map_err(|e| match e {
        voxstrata_io::IoError::Data(e) => e,
        voxstrata_io::IoError::Contract(why) => DataError::Failed(why),
    })
}
