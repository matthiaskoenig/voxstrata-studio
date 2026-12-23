//! The brand fonts (Public Sans for the UI, JetBrains Mono for numbers and code) and the Phosphor
//! icons, with egui's own fonts behind them for symbols and emoji.
//!
//! Both brand fonts are variable (a `wght` axis); weights are chosen per text with
//! [`egui::RichText::variation`] (see [`crate::weight`]). The files are the Latin and Latin
//! Extended subsets of the fonts in voxstrata's documentation, converted to TrueType (SIL Open
//! Font License 1.1, `assets/fonts/OFL-*.txt`).
//!
//! `public-sans-latin.ttf` is changed: six kerning pairs are taken out, those of a space with a
//! hyphen, a soft hyphen and an en dash, each both ways. They close up to all of the space, so
//! "is -0.5" read "is-0.5". `assets/fonts/public_sans_spaces.py` does it, to be run again on a new
//! release of the font.

use egui::epaint::text::VariationCoords;
use egui::{FontData, FontDefinitions, FontFamily, FontTweak};

const PUBLIC_SANS: &[u8] = include_bytes!("../assets/fonts/public-sans-latin.ttf");
const PUBLIC_SANS_EXT: &[u8] = include_bytes!("../assets/fonts/public-sans-latin-ext.ttf");
const JETBRAINS_MONO: &[u8] = include_bytes!("../assets/fonts/jetbrains-mono-latin.ttf");
const JETBRAINS_MONO_EXT: &[u8] = include_bytes!("../assets/fonts/jetbrains-mono-latin-ext.ttf");

/// The font definitions of the design system.
pub fn definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8], tweak: FontTweak| {
        fonts.font_data.insert(
            name.to_owned(),
            FontData::from_static(bytes).tweak(tweak).into(),
        );
    };
    // the files' own default weight is the thinnest: text that states none is regular
    let sans = FontTweak {
        coords: VariationCoords::new([(b"wght", crate::weight::REGULAR)]),
        ..FontTweak::default()
    };
    add("public-sans", PUBLIC_SANS, sans.clone());
    add("public-sans-ext", PUBLIC_SANS_EXT, sans);
    // JetBrains Mono's large x-height reads big next to Public Sans: a little smaller
    let mono = FontTweak {
        scale: 0.94,
        ..FontTweak::default()
    };
    add("jetbrains-mono", JETBRAINS_MONO, mono.clone());
    add("jetbrains-mono-ext", JETBRAINS_MONO_EXT, mono);
    // icons sit on the text's baseline; nudge them to its centre
    let icons = FontTweak {
        y_offset_factor: 0.1,
        ..FontTweak::default()
    };
    add(
        "phosphor",
        egui_phosphor::variants::bytes::regular::FONT,
        icons,
    );

    for (family, first) in [
        (FontFamily::Proportional, ["public-sans", "public-sans-ext"]),
        (
            FontFamily::Monospace,
            ["jetbrains-mono", "jetbrains-mono-ext"],
        ),
    ] {
        let keys = fonts.families.entry(family).or_default();
        for (i, name) in first.into_iter().chain(["phosphor"]).enumerate() {
            keys.insert(i, name.to_owned());
        }
    }
    fonts
}
