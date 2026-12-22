//! The window held by a page as its `<voxstrata-studio>` element: what it tells the element
//! (its view on each change, each store it opens, each warning and error it shows), the page's
//! colour scheme it follows, a view of its attributes shown in place.
//!
//! An element never owns its page's address: the window tells it of the view instead
//! ([`Told::View`]), and the element says it in its `change` event.

use voxstrata_doc::Document;
use voxstrata_ui::widgets::ToastKind;

use super::StudioApp;
use super::link::PageLink;
use crate::dataset::Dataset;

/// What the window tells the element that holds it.
#[derive(Debug, Clone, PartialEq)]
pub enum Told {
    /// The view changed (the first time: the view first shown): the query of its link, as the
    /// page's address would hold it (never a token), and its document, each panel naming its
    /// variable.
    View {
        /// The query of the view's link, without its `?`.
        query: String,
        /// The view.
        document: Box<Document>,
    },
    /// A store opened.
    Opened {
        /// Where it was opened from (none: made here, as the synthetic field).
        store: Option<String>,
        /// Its name, as the title bar shows it.
        name: String,
        /// Its contract or kind ("result/5", "result/4", "geometry/1", "synthetic").
        format: String,
    },
    /// A warning or an error the window shows, once while it shows: what the view's link or
    /// attributes hold that Studio does not know, what could not be opened or read.
    Said {
        /// Whether it is an error (else a warning).
        error: bool,
        /// The message.
        text: String,
    },
}

/// What is told of the store `dataset` opened.
fn opened(dataset: &Dataset) -> Told {
    Told::Opened {
        store: dataset
            .address
            .clone()
            .filter(|a| !super::link::is_folder(a)),
        name: dataset.name.clone(),
        format: dataset.contract.clone(),
    }
}

/// What is told what the window tells its element.
pub(super) type Teller = Box<dyn FnMut(Told)>;

impl StudioApp {
    /// The window, which tells `tell` of each view, each store it opens and each warning and
    /// error it shows (the `<voxstrata-studio>` element's events). Such a window keeps nothing
    /// in its page's storage.
    pub fn with_teller(mut self, tell: Teller) -> StudioApp {
        self.teller = Some(tell);
        // the store the window was made with is open already
        if let Some(told) = self.studio.as_ref().map(|s| opened(&s.dataset)) {
            self.tell(told);
        }
        self
    }

    /// Show the page's colour scheme `theme` (none: the system's) where the view names no theme
    /// (an element follows its page's `color-scheme`).
    pub fn set_page_theme(&mut self, theme: Option<egui::Theme>) {
        if self.page_theme != theme {
            self.page_theme = theme;
            self.base.ctx.request_repaint();
        }
    }

    /// Show the view of `link` (an element's attributes changed) in place where it opens what
    /// the window shows (its store, its server's list, the synthetic field), saying what it
    /// holds that Studio does not know; false, and nothing changed, where it opens another
    /// (the element then starts anew).
    pub fn show_link(&mut self, link: PageLink) -> bool {
        if link.opens() != PageLink::read(&self.link_query()).opens() {
            return false;
        }
        let token = self.link_token.clone();
        self.show_view(link, token);
        // shown in the next frame, which nothing else may ask for
        self.base.ctx.request_repaint();
        true
    }

    /// The device of the window, which its element destroys as it lets the window go (the
    /// browser frees a device only once nothing holds it).
    pub fn device(&self) -> wgpu::Device {
        self.base.gpu.device.clone()
    }

    /// Tell the element that the store `dataset` opened.
    pub(super) fn tell_opened(&mut self, dataset: &Dataset) {
        self.tell(opened(dataset));
    }

    /// Tell the element of the view `query` (the link's) and `document`.
    pub(super) fn tell_view(&mut self, query: &str, document: Document) {
        self.tell(Told::View {
            query: query.to_owned(),
            document: Box::new(document),
        });
    }

    /// Tell the element `why` what it asked for did not open.
    pub(super) fn tell_failed(&mut self, why: &str) {
        self.tell(Told::Said {
            error: true,
            text: format!("The store could not be opened: {why}"),
        });
    }

    /// Tell the element `told`, where one holds the window.
    fn tell(&mut self, told: Told) {
        if let Some(tell) = &mut self.teller {
            tell(told);
        }
    }

    /// Tell the element each warning and error shown since the last frame.
    pub(super) fn tell_element(&mut self) {
        let mut told = self.toasts.take_told();
        if let Some(s) = &mut self.studio {
            told.extend(s.toasts.take_told());
        }
        let Some(tell) = &mut self.teller else {
            return;
        };
        for (kind, text) in told {
            tell(Told::Said {
                error: kind == ToastKind::Error,
                text,
            });
        }
    }
}
