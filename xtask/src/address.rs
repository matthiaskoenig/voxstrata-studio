//! The page's address is the full page's: the code of the `<voxstrata-studio>` element
//! (`element.js`, and the Rust it starts Studio with) never reads or writes its page's
//! location or history. A docs page owns its address; the element tells its view in its
//! `change` events instead.

use std::path::Path;

/// The element's sources, from the workspace's root.
pub const ELEMENT_SOURCES: &[&str] = &[
    "crates/voxstrata-studio-web/web/element.js",
    "crates/voxstrata-studio-web/src/element.rs",
    "crates/voxstrata-studio-web/src/embed.rs",
];

/// What reaches the page's address or history, in JavaScript or through web-sys.
const TOUCHES: &[&str] = &[
    "location",
    "history",
    "replaceState",
    "pushState",
    "replace_state",
    "push_state",
    "hashchange",
    "popstate",
];

/// The lines of `source` (code, not comments) that reach the page's address or history: their
/// numbers (from 1) and text.
pub fn touches(source: &str) -> Vec<(usize, String)> {
    source
        .lines()
        .enumerate()
        .filter_map(|(i, line)| {
            let code = line.trim_start();
            if code.starts_with("//") || code.starts_with('*') || code.starts_with("/*") {
                return None;
            }
            // a comment after the code
            let code = code.split(" // ").next().unwrap_or_default();
            TOUCHES
                .iter()
                .any(|t| code.contains(t))
                .then(|| (i + 1, line.trim().to_owned()))
        })
        .collect()
}

/// What of the element's sources under `root` reaches the page's address or history (or could
/// not be read).
pub fn violations(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for name in ELEMENT_SOURCES {
        match std::fs::read_to_string(root.join(name)) {
            Ok(source) => out.extend(
                touches(&source)
                    .into_iter()
                    .map(|(n, line)| format!("{name}:{n} reaches the page's address: {line}")),
            ),
            Err(e) => out.push(format!("{name}: {e}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_reaching_the_address_is_found_and_a_comment_is_not() {
        let source = "// the page's history is the page's\n\
                      const a = 1;\n\
                      history.replaceState(null, '', '?x');\n\
                      let l = window.location(); // the address\n\
                      /// `window.location` is the page's\n\
                      f(); // never history\n";
        assert_eq!(
            touches(source),
            [
                (3, "history.replaceState(null, '', '?x');".to_owned()),
                (4, "let l = window.location(); // the address".to_owned()),
            ]
        );
    }

    #[test]
    fn the_elements_sources_never_reach_the_address() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        assert_eq!(violations(&root), Vec::<String>::new());
    }
}
