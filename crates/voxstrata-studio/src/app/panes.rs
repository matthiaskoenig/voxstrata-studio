//! The panes of the window's tiles: what each draws, and the look of their tabs.

use egui::{Color32, Stroke, Ui};
use egui_tiles::{Behavior, SimplificationOptions, Tile, TileId, Tiles, UiResponse};
use voxstrata_ui::theme_in;

use super::build::Ask;
use super::editor_pane::EditorPane;
use super::{Pane, Studio};

/// What the views' pane and the dock's are drawn by.
pub(super) enum Middle<'a> {
    /// The store open.
    Store(&'a mut Studio),
    /// What a window without a store shows, in the place of the views.
    Other(&'a mut dyn FnMut(&mut Ui)),
}

pub(super) struct Panes<'a> {
    pub(super) middle: Middle<'a>,
    /// The model editor's pane, where the window has one.
    pub(super) editor: Option<&'a mut EditorPane>,
    /// What the model editor's pane asked.
    pub(super) ask: Option<Ask>,
    /// The theme's colours (the tab bars').
    pub(super) p: voxstrata_ui::tokens::Palette,
}

/// Whether the views are in the tile `id` of `tiles`.
fn holds_views(tiles: &Tiles<Pane>, id: TileId) -> bool {
    match tiles.get(id) {
        Some(Tile::Pane(pane)) => *pane == Pane::Views,
        Some(Tile::Container(container)) => {
            container.children().any(|child| holds_views(tiles, *child))
        }
        None => false,
    }
}

impl Behavior<Pane> for Panes<'_> {
    fn pane_ui(&mut self, ui: &mut Ui, _tile_id: TileId, pane: &mut Pane) -> UiResponse {
        match (&mut self.middle, *pane) {
            (_, Pane::Editor) => {
                if let Some(editor) = &mut self.editor {
                    self.ask = editor.ui(ui);
                }
            }
            (Middle::Other(draw), _) => draw(ui),
            (Middle::Store(s), Pane::Views) => s.views_ui(ui),
            (Middle::Store(s), Pane::Performance) => s.performance_ui(ui),
            (Middle::Store(s), Pane::Courses) => s.courses_ui(ui),
            (Middle::Store(s), Pane::Totals) => s.totals_ui(ui),
        }
        UiResponse::None
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        match *pane {
            Pane::Views => "Views".into(),
            Pane::Performance => "Performance".into(),
            Pane::Courses => "Time courses".into(),
            Pane::Totals => "Totals over time".into(),
            Pane::Editor => "Model editor".into(),
        }
    }

    fn tab_title_for_tile(&mut self, tiles: &Tiles<Pane>, tile_id: TileId) -> egui::WidgetText {
        match tiles.get(tile_id) {
            Some(Tile::Pane(pane)) => self.tab_title_for_pane(pane),
            // (the views over the dock, in a tab beside the model editor's)
            Some(Tile::Container(_)) if holds_views(tiles, tile_id) => "Views".into(),
            Some(Tile::Container(container)) => format!("{:?}", container.kind()).into(),
            None => "".into(),
        }
    }

    fn on_tab_button(
        &mut self,
        tiles: &mut Tiles<Pane>,
        tile_id: TileId,
        button_response: egui::Response,
    ) -> egui::Response {
        let title = self.tab_title_for_tile(tiles, tile_id).text().to_owned();
        let tab = (title, button_response.rect);
        if let Some(editor) = &mut self.editor {
            editor.tabs.push(tab.clone());
        }
        if let (Middle::Store(s), Some(Tile::Pane(_))) = (&mut self.middle, tiles.get(tile_id)) {
            s.dock_tabs.push(tab);
        }
        button_response
    }

    fn simplification_options(&self) -> SimplificationOptions {
        SimplificationOptions {
            all_panes_must_have_tabs: false,
            ..Default::default()
        }
    }

    fn gap_width(&self, _style: &egui::Style) -> f32 {
        6.0
    }

    fn tab_bar_height(&self, _style: &egui::Style) -> f32 {
        28.0
    }

    fn tab_bar_color(&self, _visuals: &egui::Visuals) -> Color32 {
        self.p.bg
    }

    fn tab_bg_color(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &Tiles<Pane>,
        _tile_id: TileId,
        state: &egui_tiles::TabState,
    ) -> Color32 {
        if state.active {
            self.p.panel
        } else {
            Color32::TRANSPARENT
        }
    }

    fn tab_outline_stroke(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &Tiles<Pane>,
        _tile_id: TileId,
        state: &egui_tiles::TabState,
    ) -> Stroke {
        if state.active {
            Stroke::new(1.0, self.p.line)
        } else {
            Stroke::NONE
        }
    }

    fn tab_bar_hline_stroke(&self, _visuals: &egui::Visuals) -> Stroke {
        Stroke::new(1.0, self.p.line)
    }

    fn tab_text_color(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &Tiles<Pane>,
        _tile_id: TileId,
        state: &egui_tiles::TabState,
    ) -> Color32 {
        if state.active {
            self.p.text
        } else {
            self.p.muted
        }
    }

    fn tab_title_spacing(&self, _visuals: &egui::Visuals) -> f32 {
        12.0
    }

    fn resize_stroke(&self, ui: &Ui, _resize_id: egui::Id, state: egui::HighlightState) -> Stroke {
        let p = theme_in(ui).palette;
        match state {
            egui::HighlightState::Idle => Stroke::NONE,
            egui::HighlightState::Hovered => Stroke::new(1.0, p.line),
            egui::HighlightState::Active => Stroke::new(1.0, p.accent),
        }
    }
}
