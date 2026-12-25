//! A stand-in of a model editor's page, for the checks of the pane that shows one: plain, with a
//! field to type in. It tells its own server what happens in it, for no page of another origin can
//! look into it: each is a request ([`crate::Served::asked`]).
//!
//! | Request | When |
//! | --- | --- |
//! | `GET /` | the page is loaded |
//! | `GET /told?runs` | its script runs |
//! | `GET /told?typed=<text>` | something was typed in its field |
//! | `GET /told?heard` | a message came to it from a page |
//! | `GET /told?leads` | it leads itself to `<address>`, with `#leads=<address>` in its own |
//! | `GET /told?spoke` | it sent its messages to the page that holds it |

use std::path::Path;

/// The page.
pub const PAGE: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>An editor</title>
  <style>
    body { margin: 0; padding: 20px; font: 14px system-ui, sans-serif; color: #222; background: #fff; }
    h1 { font-size: 18px; margin: 0 0 12px; }
    input { font: inherit; width: 200px; padding: 6px; }
  </style>
</head>
<body>
  <h1>A page in the place of an editor</h1>
  <label>Name <input id="name" autocomplete="off"></label>
  <script>
    const tell = (what) => fetch(`told?${what}`);
    addEventListener("message", () => tell("heard"));
    document.getElementById("name").addEventListener("input", (event) =>
      tell(`typed=${encodeURIComponent(event.target.value)}`));
    // what an editor may say, and what the parts of Studio say to one another
    const speak = () => {
      for (const message of [
        "Open in Studio",
        { jsonrpc: "2.0", id: 1, method: "studio.open", params: { path: "result.zarr" } },
        { type: "composition.simulate", store: "result.zarr" },
        { gpu_error: "a message of the editor" },
        { bytes: new Uint8Array([0, 1, 2]) },
      ]) parent.postMessage(message, "*");
      tell("spoke");
    };
    if (location.hash === "#speaks") setInterval(speak, 500);
    tell("runs");
    // (a link followed)
    if (location.hash.startsWith("#leads=")) {
      tell("leads").then(() => location.assign(location.hash.slice("#leads=".length)));
    }
  </script>
</body>
</html>
"##;

/// Puts the page into `dir`, to be served there ([`crate::serve`]).
pub fn put(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("index.html"), PAGE)?;
    std::fs::write(dir.join("told"), "")
}
