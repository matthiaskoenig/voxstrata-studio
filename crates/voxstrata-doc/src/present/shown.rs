//! What the document shows and hides of a panel's layers: the data, the geometry over it and
//! its areas' fill, and the slide under it. The presenter applies it to every frame, so a
//! window and voxstrata-batch (an export) draw the same picture of one document.

use voxstrata_render::{Layer, LayerId, LayerKind, RenderScene, SlideLayer};

use super::{LAYERS, Presenter, is_area_fill_layer, is_flow_layer, is_geometry_layer, slide_layer};
use crate::Document;

/// Whether panel `panel` of `doc` draws data (a raster or a result) under the geometry: it
/// shows a variable, and the data is not hidden.
pub fn data_under(doc: &Document, panel: usize) -> bool {
    doc.shared.data_shown
        && doc
            .panels
            .get(panel)
            .is_some_and(|p| !p.variable.is_empty())
}

/// Whether panel `panel` of `doc` fills the geometry's areas: as the document asks, else where
/// nothing is drawn under them (over data they are outlines alone, its colours read true).
pub fn areas_filled(doc: &Document, panel: usize) -> bool {
    doc.shared.areas_filled.unwrap_or(!data_under(doc, panel))
}

/// The panel layer `id` is of.
fn panel_of(id: LayerId) -> usize {
    (id.saturating_sub(1) / LAYERS) as usize
}

/// Whether `layer` is of the store's data, which the document's `data_shown` shows and hides:
/// a volume's layers and its slice, or everything of a `mesh` (its surfaces, the outlines of
/// its tags and its iso-surfaces); not the geometry over it, nor the lines and arrows of its
/// perfusion.
fn of_the_data(layer: &Layer, mesh: bool) -> bool {
    match layer.kind {
        _ if is_geometry_layer(layer.id) => false,
        LayerKind::Volume(_) | LayerKind::Cutaway(_) | LayerKind::Slice(_) => true,
        LayerKind::Lines(_) if is_flow_layer(layer.id) => false,
        LayerKind::Fem(_) | LayerKind::Lines(_) | LayerKind::Mesh(_) => mesh,
        _ => false,
    }
}

impl Presenter {
    /// Draw the slide `slide` under the data of every panel (none: no slide). Whether it shows
    /// and how opaque it is are the document's (`slide_shown`, `slide_opacity`), as is the
    /// data's opacity over it (`data_over_slide`).
    pub fn set_slide(&mut self, slide: Option<SlideLayer>) {
        self.slide = slide;
    }

    /// The slide drawn under the data, where `doc` shows it.
    pub(super) fn slide_shown(&self, doc: &Document) -> Option<SlideLayer> {
        self.slide.filter(|_| doc.shared.slide_shown)
    }

    /// Show and hide the layers of `scene` as `doc` says, and put the slide under them.
    pub(super) fn apply_shown(&self, doc: &Document, scene: &mut RenderScene) {
        let mesh = self.mesh.is_some();
        for layer in &mut scene.layers {
            if is_geometry_layer(layer.id) {
                let panel = panel_of(layer.id);
                if is_area_fill_layer(layer.id) {
                    // (the document's choice, whatever the layer was made as)
                    layer.visible = doc.shared.geometry_shown && areas_filled(doc, panel);
                    if let LayerKind::Fem(fill) = &mut layer.kind {
                        fill.opacity = super::area_opacity(data_under(doc, panel));
                    }
                } else {
                    layer.visible &= doc.shared.geometry_shown;
                }
            } else if of_the_data(layer, mesh) {
                layer.visible &= doc.shared.data_shown;
            } else if let LayerKind::Box(bounds) = &mut layer.kind
                && !doc.shared.data_shown
            {
                // nothing fills the box with the data hidden: all of its outline
                bounds.fill = voxstrata_render::BoxFill::Nothing;
            }
        }
        // the slide under the data, in the store's frame
        if let Some(slide) = self.slide_shown(doc) {
            for view in &mut scene.views {
                let id = slide_layer((view.id.saturating_sub(1)) as usize);
                scene.layers.push(Layer {
                    id,
                    visible: true,
                    kind: LayerKind::Slide(SlideLayer {
                        opacity: doc.shared.slide_opacity,
                        ..slide
                    }),
                });
                view.layers.insert(0, id);
            }
        }
    }
}
