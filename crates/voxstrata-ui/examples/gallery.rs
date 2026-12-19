//! The voxstrata-ui gallery as a native window: `cargo run -p voxstrata-ui --example gallery`.

use voxstrata_ui::gallery::{GalleryState, gallery};
use voxstrata_ui::{install, theme};

struct App {
    state: GalleryState,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme(ui.ctx()).palette.bg)
                    .inner_margin(12),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if gallery(ui, &mut self.state) {
                        install(ui.ctx(), self.state.theme);
                    }
                });
            });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 780.0])
            .with_title("voxstrata-ui gallery"),
        ..Default::default()
    };
    eframe::run_native(
        "voxstrata-ui gallery",
        options,
        Box::new(|cc| {
            let state = GalleryState::default();
            install(&cc.egui_ctx, state.theme);
            Ok(Box::new(App { state }))
        }),
    )
}
