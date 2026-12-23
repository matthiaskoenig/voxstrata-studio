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

use crate::weight::REGULAR;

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
    // the files' own default weight may be the thinnest: text that states none is regular, over
    // a view in the light theme (families of their own) as heavy as regular text is made there
    // (JetBrains Mono's large x-height reads big next to Public Sans: a little smaller)
    for step in std::iter::once(None).chain(STEPS.map(|(ppp, _)| Some(ppp))) {
        for (name, bytes, family, scale) in [
            ("public-sans", PUBLIC_SANS, FontFamily::Proportional, 1.0),
            (
                "public-sans-ext",
                PUBLIC_SANS_EXT,
                FontFamily::Proportional,
                1.0,
            ),
            (
                "jetbrains-mono",
                JETBRAINS_MONO,
                FontFamily::Monospace,
                0.94,
            ),
            (
                "jetbrains-mono-ext",
                JETBRAINS_MONO_EXT,
                FontFamily::Monospace,
                0.94,
            ),
        ] {
            let weight = step.map_or(REGULAR, |ppp| over_views_weight(&family, REGULAR, ppp));
            let tweak = FontTweak {
                scale,
                coords: VariationCoords::new([(b"wght", weight)]),
                ..FontTweak::default()
            };
            let name = step.map_or(name.to_owned(), |ppp| over_views_name(name, ppp));
            add(&name, bytes, tweak);
        }
    }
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
        let keys = fonts.families.entry(family.clone()).or_default();
        for (i, name) in first.into_iter().chain(["phosphor"]).enumerate() {
            keys.insert(i, name.to_owned());
        }
        // over a view: the same fonts in their heavier weight, and what stands behind them
        let keys = keys.clone();
        for (ppp, _) in STEPS {
            let heavier = keys.iter().map(|name| {
                let own = over_views_name(name, ppp);
                if fonts.font_data.contains_key(&own) {
                    own
                } else {
                    name.clone()
                }
            });
            let heavier = heavier.collect();
            fonts
                .families
                .insert(over_views(family.clone(), ppp), heavier);
        }
    }
    fonts
}

/// How much heavier regular text is over the views in the light theme, by the pixels per point:
/// the nearest are taken.
const STEPS: [(f32, f32); 5] = [
    (1.0, 300.0),
    (1.25, 265.0),
    (1.5, 245.0),
    (2.0, 205.0),
    (3.0, 140.0),
];

/// The one of [`STEPS`] for `ppp` pixels per point.
fn step(ppp: f32) -> (f32, f32) {
    let off = |step: (f32, f32)| (step.0 - ppp).abs();
    STEPS
        .into_iter()
        .min_by(|a, b| off(*a).total_cmp(&off(*b)))
        .unwrap_or(STEPS[0])
}

/// The weight that gives text of `family` and `weight` over a dark view in the light theme the
/// strength it has there in the dark theme, at `ppp` pixels per point.
///
/// egui makes the edges of the glyphs of a dark theme heavier, which is one setting for all text
/// of a theme; the light theme has none of it, for its panels, and makes up for it over the views
/// with the stems. The finer the pixels, the less of a glyph is edge, and the less it takes. The
/// numbers are fitted to the ink of the drawn text
/// (`text_over_a_view_looks_the_same_in_both_themes` in `tests/gallery.rs`).
pub(crate) fn over_views_weight(family: &FontFamily, weight: f32, ppp: f32) -> f32 {
    let (_, regular) = step(ppp);
    let (more, most) = match family {
        FontFamily::Monospace => (1.2 * regular, 800.0),
        // (a heavier text is less edge)
        _ => (regular * (1.0 - (weight - REGULAR) / 440.0), 900.0),
    };
    (weight + more).min(most)
}

/// The name of the font or the family `name` over a view at `ppp` pixels per point.
fn over_views_name(name: &str, ppp: f32) -> String {
    format!("{name}-over-views-{}", step(ppp).0)
}

/// The family of text of `family` over a view in the light theme, at `ppp` pixels per point.
pub(crate) fn over_views(family: FontFamily, ppp: f32) -> FontFamily {
    match family {
        FontFamily::Proportional => FontFamily::Name(over_views_name("sans", ppp).into()),
        FontFamily::Monospace => FontFamily::Name(over_views_name("mono", ppp).into()),
        named @ FontFamily::Name(_) => named,
    }
}
