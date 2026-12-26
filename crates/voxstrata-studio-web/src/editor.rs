//! The frame of a model editor in Studio's page: an `<iframe>` under the window's canvas, which lets
//! it show where its pane is ([`voxstrata_studio::EditorFrame`]). It is of another origin, in a
//! sandbox and without a referrer. Nothing is sent to it, and the page listens to no message of it.

use std::cell::Cell;
use std::rc::Rc;

use voxstrata_studio::{EditorAddress, EditorFrame, EditorLoads};
use wasm_bindgen::prelude::*;

/// What the editor may do: run its scripts as its own origin, take input, ask in dialogs of its own,
/// and download the study it made. It may not open tabs or lead Studio's page elsewhere.
const SANDBOX: &str = "allow-scripts allow-same-origin allow-forms allow-modals allow-downloads";

/// The event by which a document tells what its policy kept out.
const VIOLATION: &str = "securitypolicyviolation";

/// The frame of the editor at an address.
pub struct Frame {
    address: EditorAddress,
    /// The window's canvas, which has the keyboard when the frame is hidden.
    canvas: web_sys::HtmlCanvasElement,
    /// Where eframe keeps what is under the canvas.
    container: web_sys::HtmlElement,
    /// Wakes the window as the frame loaded.
    ctx: egui::Context,
    frame: Option<web_sys::HtmlIFrameElement>,
    loads: Rc<Cell<EditorLoads>>,
    heard: Option<Closure<dyn FnMut()>>,
    /// Hears that the browser kept a page out of the frame.
    kept_out: Option<Closure<dyn FnMut(web_sys::SecurityPolicyViolationEvent)>>,
}

impl Frame {
    /// The frame for the editor at `address`, not loaded yet, in the window of `cc` on `canvas`.
    pub fn new(
        address: EditorAddress,
        canvas: web_sys::HtmlCanvasElement,
        cc: &eframe::CreationContext<'_>,
    ) -> Result<Frame, JsValue> {
        Ok(Frame {
            address,
            canvas,
            container: cc.embedded_views().container()?,
            ctx: cc.egui_ctx.clone(),
            frame: None,
            loads: Rc::new(Cell::new(EditorLoads::Waiting)),
            heard: None,
            kept_out: None,
        })
    }

    /// The element, which loads the address once it is in the page; none: this browser shows no page
    /// of another host in one that is isolated.
    fn made(&mut self) -> Result<Option<web_sys::HtmlIFrameElement>, JsValue> {
        let document = self.canvas.owner_document().ok_or("no document")?;
        let frame: web_sys::HtmlIFrameElement = document.create_element("iframe")?.dyn_into()?;
        if crate::run::isolated() {
            let name = JsValue::from_str("credentialless");
            if !js_sys::Reflect::has(&frame, &name)? {
                return Ok(None);
            }
            js_sys::Reflect::set(&frame, &name, &JsValue::TRUE)?;
        }
        frame.set_id("editor");
        frame.set_title("Model editor");
        frame.set_attribute("sandbox", SANDBOX)?;
        frame.set_referrer_policy("no-referrer");
        self.keep_to_its_origin(&document, &frame)?;
        let (of, loads, ctx) = (frame.clone(), self.loads.clone(), self.ctx.clone());
        let heard = Closure::<dyn FnMut()>::new(move || {
            // (the browser gives the document of a frame of the page's own origin alone: where no
            // policy kept that out)
            let own = of.content_document().is_some();
            if own {
                of.remove();
            }
            loads.set(match own {
                true => EditorLoads::OwnOrigin,
                false => EditorLoads::Loaded,
            });
            ctx.request_repaint();
        });
        frame.set_onload(Some(heard.as_ref().unchecked_ref()));
        self.heard = Some(heard);
        frame.set_src(self.address.as_str());
        Ok(Some(frame))
    }

    /// Lets the frames of the page show the editor's origin alone, before anything is asked for:
    /// a page of Studio's own origin, to which the address may lead on, would be free of its
    /// sandbox, and one of a third host would stand under the name of the first.
    fn keep_to_its_origin(
        &mut self,
        document: &web_sys::Document,
        frame: &web_sys::HtmlIFrameElement,
    ) -> Result<(), JsValue> {
        let Some(policy) = self.address.frame_policy() else {
            return Ok(());
        };
        let (of, loads, ctx) = (frame.clone(), self.loads.clone(), self.ctx.clone());
        let kept_out = Closure::<dyn FnMut(_)>::new(
            move |violation: web_sys::SecurityPolicyViolationEvent| {
                if violation.effective_directive() == "frame-src" {
                    of.remove();
                    loads.set(EditorLoads::Elsewhere);
                    ctx.request_repaint();
                }
            },
        );
        document.add_event_listener_with_callback(VIOLATION, kept_out.as_ref().unchecked_ref())?;
        self.kept_out = Some(kept_out);
        let meta = document.create_element("meta")?;
        meta.set_attribute("http-equiv", "Content-Security-Policy")?;
        meta.set_attribute("content", &policy)?;
        let head = document.query_selector("head")?.ok_or("no head")?;
        head.append_child(&meta)?;
        Ok(())
    }

    fn style(&self, styles: &[(&str, String)]) {
        let Some(frame) = &self.frame else { return };
        let style = frame.style();
        for (name, value) in styles {
            if style.get_property_value(name).ok().as_deref() != Some(value.as_str()) {
                let _ = style.set_property(name, value);
            }
        }
    }

    fn lay(&self, [left, top, width, height]: [f32; 4]) {
        self.style(&[
            ("left", format!("{left}px")),
            ("top", format!("{top}px")),
            ("width", format!("{width}px")),
            ("height", format!("{height}px")),
        ]);
    }
}

impl EditorFrame for Frame {
    fn load(&mut self, at: [f32; 4]) {
        match self.made() {
            Ok(Some(frame)) => {
                self.frame = Some(frame.clone());
                self.lay(at);
                // (said as what it is: a frame that waits is said to be late, of its service)
                if let Err(why) = self.container.append_child(&frame) {
                    web_sys::console::warn_1(&why);
                    self.frame = None;
                    self.loads.set(EditorLoads::Failed);
                }
            }
            Ok(None) => self.loads.set(EditorLoads::Unsupported),
            Err(why) => {
                web_sys::console::warn_1(&why);
                self.loads.set(EditorLoads::Failed);
            }
        }
    }

    fn loads(&self) -> EditorLoads {
        self.loads.get()
    }

    fn place(&mut self, at: Option<[f32; 4]>) {
        if let Some(at) = at {
            self.lay(at);
        } else if let Some(frame) = &self.frame {
            // (a frame out of sight would keep the keyboard)
            let document = frame.owner_document();
            let active = document.and_then(|document| document.active_element());
            if active.is_some_and(|active| active == ***frame) {
                let _ = self.canvas.focus();
            }
        }
        // (hidden, not taken out: it would load again)
        let shown = if at.is_some() { "visible" } else { "hidden" };
        self.style(&[("visibility", shown.to_owned())]);
    }

    fn open_in_tab(&self) {
        let Some(window) = web_sys::window() else {
            return;
        };
        // (the tab cannot reach back to this one)
        let opened = window.open_with_url_and_target_and_features(
            self.address.as_str(),
            "_blank",
            "noopener,noreferrer",
        );
        if let Err(why) = opened {
            web_sys::console::warn_1(&why);
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        if let Some(frame) = &self.frame {
            frame.set_onload(None);
            frame.remove();
        }
        if let (Some(document), Some(kept_out)) = (self.canvas.owner_document(), &self.kept_out) {
            let kept_out = kept_out.as_ref().unchecked_ref();
            let _ = document.remove_event_listener_with_callback(VIOLATION, kept_out);
        }
    }
}
