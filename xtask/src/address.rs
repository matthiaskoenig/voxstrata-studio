//! The page's address is the full page's: no code of `voxstrata-studio-web` but the full
//! page's own (`src/page.rs`) reads or writes its page's location or history, so that the
//! `<voxstrata-studio>` element (`element.js`, and the Rust it starts Studio with) never
//! touches the address of the docs page it is in; it tells its view in its `change` events
//! instead. Every Rust module of the crate and every script of its `web/` is read, so a module
//! added later is held to this too. (eframe, which runs the window, reads `location` for its
//! own `web_info` and listens to `hashchange` and `popstate`; it never writes them, and it is
//! not read here.)

use std::path::{Path, PathBuf};

/// The crate whose sources are read, from the workspace's root.
const CRATE: &str = "crates/voxstrata-studio-web";

/// The full page's module, which owns its address and the tab's history.
const PAGE: &str = "src/page.rs";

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

/// What reads like it and is not: a WGSL output's `@location(n)`, a worker's own `location`
/// (the address of its script, not the page's), and the `location` of a property of a run's
/// store (`cell` or `point`: where its values are, `result/4`).
const NOT_THE_PAGES: &[&str] = &[
    "@location(",
    "scope().location()",
    "location: property.location",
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
            let mut code = code.split(" // ").next().unwrap_or_default().to_owned();
            for not in NOT_THE_PAGES {
                code = code.replace(not, "");
            }
            TOUCHES
                .iter()
                .any(|t| code.contains(t))
                .then(|| (i + 1, line.trim().to_owned()))
        })
        .collect()
}

/// The sources read: every `.rs` of the crate's `src/` (but the full page's) and every `.js` of
/// its `web/`, in their folders too, from the workspace's root, in order.
pub fn sources(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for (dir, extension) in [("src", "rs"), ("web", "js")] {
        let crate_dir = root.join(CRATE);
        let mut dirs = vec![crate_dir.join(dir)];
        while let Some(dir) = dirs.pop() {
            let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            for entry in entries {
                let path = entry.map_err(|e| e.to_string())?.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == extension)
                    && path != crate_dir.join(PAGE)
                {
                    out.push(path);
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

/// What of the crate's sources under `root` reaches the page's address or history (or could
/// not be read).
pub fn violations(root: &Path) -> Vec<String> {
    let sources = match sources(root) {
        Ok(sources) => sources,
        Err(e) => return vec![e],
    };
    let mut out = Vec::new();
    for path in sources {
        let name = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        match std::fs::read_to_string(&path) {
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
                      f(); // never history\n\
                      @fragment fn fs() -> @location(0) vec4f {}\n\
                      let href = scope().location().href();\n\
                      const a = { location: property.location };\n";
        assert_eq!(
            touches(source),
            [
                (3, "history.replaceState(null, '', '?x');".to_owned()),
                (4, "let l = window.location(); // the address".to_owned()),
            ]
        );
    }

    #[test]
    fn every_source_but_the_full_pages_is_read() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let names: Vec<String> = sources(&root)
            .unwrap()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        for name in [
            "element.rs",
            "embed.rs",
            "leaving.rs",
            "lib.rs",
            "element.js",
            "render-worker.js",
            "run-worker.js",
            "coi.js",
            // a module's folder too
            "lobule.rs",
        ] {
            assert!(names.iter().any(|n| n == name), "{name}: {names:?}");
        }
        assert!(!names.iter().any(|n| n == "page.rs"), "{names:?}");
    }

    #[test]
    fn the_elements_sources_never_reach_the_address() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        assert_eq!(violations(&root), Vec::<String>::new());
    }
}
