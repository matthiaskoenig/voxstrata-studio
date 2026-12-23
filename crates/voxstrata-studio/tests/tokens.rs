//! Studio's colours come from voxstrata-ui's tokens: its sources name no colour of their own.
//! A colour made of the data's own values (a tree's, a category's, a geometry's) is made of
//! variables and is none of these.

use std::path::{Path, PathBuf};

/// The Rust sources under `dir`.
fn sources(dir: &Path, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("the sources") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            into.push(path);
        }
    }
}

/// Where `line` writes a colour out: a constructor given a number, or a named colour.
fn written_out(line: &str) -> bool {
    const MADE: [&str; 7] = [
        "from_rgb(",
        "from_rgba_unmultiplied(",
        "from_rgba_premultiplied(",
        "from_rgb_additive(",
        "from_gray(",
        "from_black_alpha(",
        "from_white_alpha(",
    ];
    const NAMED: [&str; 12] = [
        "WHITE", "BLACK", "RED", "GREEN", "BLUE", "YELLOW", "GRAY", "ORANGE", "GOLD", "BROWN",
        "PURPLE", "CYAN",
    ];
    let code = line.split("//").next().unwrap_or_default();
    let literal = MADE.iter().any(|made| {
        code.match_indices(made).any(|(at, _)| {
            code[at + made.len()..]
                .trim_start()
                .starts_with(|c: char| c.is_ascii_digit())
        })
    });
    let named = code.match_indices("Color32::").any(|(at, _)| {
        let name: String = code[at + "Color32::".len()..]
            .chars()
            .take_while(|c| c.is_ascii_uppercase() || *c == '_')
            .collect();
        NAMED
            .iter()
            .any(|n| name == *n || name.ends_with(&format!("_{n}")))
    });
    literal || named
}

#[test]
fn the_sources_name_no_colour_outside_the_tokens() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&here.join("src"), &mut files);
    sources(&here.join("../voxstrata-studio-web/src"), &mut files);
    assert!(files.len() > 20, "the sources were found: {}", files.len());
    let mut found = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).expect("a source");
        for (n, line) in text.lines().enumerate() {
            if written_out(line) {
                let name = file
                    .strip_prefix(here)
                    .unwrap_or(file)
                    .display()
                    .to_string();
                found.push(format!("{name}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "colours written outside voxstrata-ui's tokens:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_colour_of_the_data_is_none_written_out() {
    assert!(written_out("let c = Color32::from_rgb(0x5a, 0x61, 0x6a);"));
    assert!(written_out(
        "Stroke::new(1.0, egui::Color32::from_black_alpha(160))"
    ));
    assert!(written_out("view_bg: Color32::BLACK,"));
    assert!(written_out("fill(Color32::DARK_RED)"));
    assert!(!written_out("Color32::from_rgb(r, g, b)"));
    assert!(!written_out("// as Color32::WHITE would"));
    assert!(!written_out("Color32::TRANSPARENT"));
    assert!(!written_out("Color32::PLACEHOLDER"));
}
