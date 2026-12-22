//! The comparison of the snapshots: what differs to the eye fails it.

#[allow(dead_code, reason = "the gallery asks for the rest")]
mod picture;

use image::{Rgba, RgbaImage};

/// A bar of a window, with the magnifier of a search button on it or not.
fn bar(button: bool) -> RgbaImage {
    let mut h = egui_kittest::Harness::builder()
        .with_size([120.0, 40.0])
        .with_context_setup(|ctx| voxstrata_ui::install(ctx, voxstrata_ui::ThemeKind::GraphiteDark))
        .wgpu()
        .build_ui(move |ui| {
            if button {
                voxstrata_ui::widgets::icon_button(
                    ui,
                    voxstrata_ui::icons::MAGNIFYING_GLASS,
                    "Search",
                    None,
                );
            }
        });
    h.run();
    h.render().expect("the bar")
}

/// The edge of a light body on black, slanted: stepped, or its share of each pixel.
fn edge(smooth: bool) -> RgbaImage {
    RgbaImage::from_fn(400, 120, |x, y| {
        let share = (f64::from(y) - f64::from(x) * 0.25 + 0.5).clamp(0.0, 1.0);
        let v = if smooth { share } else { share.round() };
        let v = (v * 200.0) as u8;
        Rgba([v, v, v, 255])
    })
}

#[test]
fn a_missing_button_or_a_changed_outline_fails_the_comparison() {
    let dir = tempfile::tempdir().expect("a folder");
    let compare = |new: &RgbaImage, name: &str, update: &str| {
        picture::compare_in(dir.path(), new, name, update)
    };
    for (name, old, new) in [
        ("button", bar(false), bar(true)),
        ("outline", edge(false), edge(true)),
    ] {
        assert!(compare(&old, name, "").is_err(), "{name}: no snapshot yet");
        compare(&old, name, "1").expect("made");
        compare(&old, name, "").expect("the same picture");
        assert!(compare(&new, name, "").is_err(), "{name}: another picture");
        compare(&new, name, "1").expect("updated");
        compare(&new, name, "").expect("the new one is the snapshot");
    }
    // a pixel or two of another rasterizer pass, and are written on demand
    let mut near = edge(true);
    near.put_pixel(3, 3, Rgba([255, 0, 0, 255]));
    compare(&near, "outline", "").expect("one pixel off");
    compare(&near, "outline", "force").expect("written");
    let kept = image::open(dir.path().join("outline.png")).expect("kept");
    assert!(kept.to_rgba8() == near, "force writes any difference");
}
