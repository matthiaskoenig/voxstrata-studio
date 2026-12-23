//! The window's slide: an OME-Zarr image of the stained section under the store shown, in the
//! store's slide frame. It is opened off the window's thread ([`open`]), accepted or refused by
//! the store's frame ([`accept`]), then drawn under each panel's data as a
//! slide layer, its tiles read as the panels show them ([`crate::tiles`]). The slide bar
//! ([`crate::slide_bar`]) shows and hides it and sets its brightness, contrast and opacity.

use std::sync::Arc;
use voxstrata_data::Credential;

use voxstrata_doc::format::{NBSP, distinct_digits, format_count, format_number};
use voxstrata_io::slide::{Fit, Refusal, Slide};
use voxstrata_render::{SlideId, SlideLayer};

use crate::bridge::{SlideRefusal, SlideSpec};

/// The opacity the data is drawn at over a slide once one is shown (the slide shows through).
pub const OPACITY_OVER_SLIDE: f32 = voxstrata_doc::DATA_OVER_SLIDE;

/// `um` micrometres as Studio says them, to `digits` significant digits, the units after a
/// space which does not break.
fn um(value: f64, digits: usize) -> String {
    format!("{}{NBSP}µm", format_number(value, digits))
}

/// Whether `slide` is shown under a store whose slide frame is `frame` (`None`: a store of no
/// slide's frame) ([`voxstrata_io::slide::accept`]): what the window says of it where it is a
/// registered stain, else why it is not shown and what to open instead. Pixel sizes are said
/// with the digits which tell them apart.
pub fn accept(frame: Option<&contracts::Slide>, slide: &Slide) -> Result<Option<String>, String> {
    let name = &slide.name;
    match voxstrata_io::slide::accept(frame, slide) {
        Ok(Fit::Own) => Ok(None),
        Ok(Fit::Registered(r)) => {
            let error = match (r.median_um, r.p95_um) {
                (Some(m), Some(p)) => format!(
                    "the non-rigid step left a median error of {}, {} at the 95th percentile",
                    um(m, 3),
                    um(p, 3)
                ),
                (Some(m), None) => {
                    format!("the non-rigid step left a median error of {}", um(m, 3))
                }
                (None, Some(p)) => format!(
                    "the non-rigid step left an error of {} at the 95th percentile",
                    um(p, 3)
                ),
                (None, None) => "the error of its non-rigid step was not measured".to_owned(),
            };
            Ok(Some(format!(
                "{name} is registered onto the slide {}: {error}.",
                r.to
            )))
        }
        Err(Refusal::NoFrame) => Err(format!(
            "The slide {name} is not shown: the store shown is in no slide's frame (its scene \
             was not made from a slide), so nothing places the slide under it."
        )),
        Err(refusal) => {
            let frame = frame.expect("a refusal by a frame has one");
            let digits = distinct_digits(&[slide.um_per_px, frame.um_per_px]);
            let (here, there) = (um(slide.um_per_px, digits), um(frame.um_per_px, digits));
            let other = &frame.name;
            Err(match refusal {
                Refusal::OtherSize => format!(
                    "The slide {name} at {here} a pixel is not shown: the store shown is in the \
                     frame of this slide at {there} a pixel, where its pixels would not lie on \
                     the store's. Open the copy of {name} at {there} a pixel, which the store \
                     was made from."
                ),
                _ if voxstrata_io::slide::same_size(slide.um_per_px, frame.um_per_px) => {
                    format!(
                        "The slide {name} is not shown: the store shown is in the frame of the \
                         slide {other}. Open the slide {other}, which the store was made from."
                    )
                }
                _ => format!(
                    "The slide {name} at {here} a pixel is not shown: the store shown is in the \
                     frame of the slide {other} at {there} a pixel. Open the slide {other}, \
                     which the store was made from."
                ),
            })
        }
    }
}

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
    /// Which add of the stage's it is ([`crate::stage::Stage::add_slide`]): a late refusal
    /// of another add is not its.
    pub generation: u64,
    /// The opacity the data is drawn at over it while it is shown (0 to 1); the data's own
    /// (the document's) while it is hidden.
    pub data_opacity: f32,
}

impl Shown {
    /// The slide accepted under the store, drawn as stored.
    pub fn new(opened: Opened, note: Option<String>, generation: u64) -> Shown {
        Shown {
            spec: opened.spec,
            slide: opened.slide,
            note,
            visible: true,
            brightness: 0.0,
            contrast: 1.0,
            opacity: 1.0,
            data_opacity: OPACITY_OVER_SLIDE,
            generation,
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
pub async fn open(address: String, token: Option<Credential>) -> Added {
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

/// The window's message of the slide `name` at `address` which the device that draws does not
/// show, for `why`, and what to do.
pub fn refused(name: &str, address: &str, why: &SlideRefusal) -> String {
    match why {
        SlideRefusal::Unopened(why) => not_opened(address, why),
        SlideRefusal::TooLarge { tile, most } => format!(
            "The slide {name} is not shown: its tiles of {} by {} pixels are larger than the \
             GPU draws, at most {} pixels a side. Write the slide again in smaller tiles to \
             show it.",
            format_count(u64::from(tile[1])),
            format_count(u64::from(tile[0])),
            format_count(u64::from(*most)),
        ),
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
