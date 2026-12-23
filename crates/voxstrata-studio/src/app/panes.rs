//! The panes of the window's tiles: what each draws, and the look of their tabs.

use egui::{Color32, Stroke, Ui};
use egui_tiles::{Behavior, SimplificationOptions, TileId, Tiles, UiResponse};
use voxstrata_ui::theme_in;

use super::{Pane, Studio};

pub(super) struct Panes<'a> {
    pub(super) s: &'a mut Studio,
    /// The theme's colours (the tab bars').
    pub(super) p: voxstrata_ui::tokens::Palette,
}

impl Behavior<Pane> for Panes<'_> {
    fn pane_ui(&mut self, ui: &mut Ui, _tile_id: TileId, pane: &mut Pane) -> UiResponse {
        match *pane {
            Pane::Views => self.s.views_ui(ui),
            Pane::Performance => self.s.performance_ui(ui),
            Pane::Courses => self.s.courses_ui(ui),
            Pane::Totals => self.s.totals_ui(ui),
        }
        UiResponse::None
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        match *pane {
            Pane::Views => "Views".into(),
            Pane::Performance => "Performance".into(),
            Pane::Courses => "Time courses".into(),
            Pane::Totals => "Totals over time".into(),
        }
    }

    fn on_tab_button(
        &mut self,
        tiles: &mut Tiles<Pane>,
        tile_id: TileId,
        button_response: egui::Response,
    ) -> egui::Response {
        if let Some(egui_tiles::Tile::Pane(pane)) = tiles.get(tile_id) {
            let title = self.tab_title_for_pane(pane).text().to_owned();
            self.s.dock_tabs.push((title, button_response.rect));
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
