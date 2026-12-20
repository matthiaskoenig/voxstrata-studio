# M1: the web build draws in a worker and decodes in a worker pool

M0 spike (e) showed that a view drawn in a dedicated worker keeps its frames while the page's
thread is blocked (`docs/results/m0-worker-rendering.md`). M1 builds that into Studio's web
build:

- **The render worker.** It has its own WebGPU device and Studio's renderer and brick loader
  (`voxstrata_studio::host::Host`). It draws each panel into the panel's canvas, an
  OffscreenCanvas the page hands it, on the worker's own `requestAnimationFrame`.
- **The page.** It keeps egui: the window, input, playback, probes and courses. It sends the
  panels' scenes, volumes, meshes and tubes over the bridge (`voxstrata_studio::bridge`,
  postcard bytes). It gets back the worker's status, picks and frame times.
  - The panels' canvases lie under egui's canvas, where egui placed each panel's embedded view.
  - egui keeps the pointer over them.
- **The decode pool.** It has `hardwareConcurrency - 2` workers, at least 2, each its own wasm
  instance. They fetch and decode the bricks and hand them back as transferred buffers.
  - The render worker starts the pool and reads through it.
  - Without a render worker, the page starts it.
- **The fallback.** Where a worker cannot draw (no WebGPU or no OffscreenCanvas in workers), or
  with `?render=main`, the page draws the panels itself and still decodes in the pool.
  - The status bar then says `rendering on the main thread`.
- **The release build.** `cargo xtask web` builds in the `web-release` profile: one codegen
  unit and fat LTO. It runs `wasm-opt -O3` where wasm-opt is installed. It was not installed
  here, so the wasm is 12.9 MB.

## The E2E

`cargo xtask web-e2e` builds the app, serves it and drives headless Chrome through
chrome-devtools-axi. Each pointer event is sent where the browser's hit-testing sends a user's.
It runs these checks:

| Check | What it does |
|---|---|
| `opens_and_draws` | The default synthetic field (256^3, 3 levels, 16 times) opens, its view settles, and the panels are drawn in the worker. |
| `scrubs_and_plays` | A click on the timeline's rail seeks and settles; the play button plays, time moves on, and the button pauses. |
| `main_thread_blocks_do_not_stall_the_view` | Seek to a time not read yet, then block the page's thread for 200 ms. No gap between the worker's frames may exceed 50 ms. |
| `a_pin_reads_the_same_value_as_native` | Probe and pin the panel's centre. The pin's course at every time and the probe's value equal what the native reader finds there (`values_at` example). |
| `no_console_errors` | The page's console, the workers' errors included (forwarded by the page), holds no error. |
| `the_fallback_says_where_it_draws` | With `?render=main`, the view settles drawn on the page, and the window says so. |
| `no_console_errors_in_the_fallback` | The fallback's console holds no error either. |

## Results

Headless Chrome 159 on Linux, WebGPU on the Intel UHD 770 (gen-12lp), a 1905 x 2053 window,
20 hardware threads (a pool of 18 decode workers). All checks passed.

| | Render worker | Page (fallback) |
|---|---|---|
| Open to settled (29 bricks) | 0.87 s | 1.16 s |
| A seek to a time not read (29 bricks) | 1.16 s, 25 bricks/s | 1.10 s, 26 bricks/s |
| Worst gap between frames, view at rest | 19.3 ms | - |
| Worst gap between frames, page blocked 200 ms during a seek | 16.9 ms | 200 ms or more (M0: 12 frames lost) |
| Bricks uploaded during and after that block | 29 | - |

- **The page cannot stall the view.**
  - The worker kept 60 fps through the 200 ms block.
  - Its worst gap there was 16.9 ms, while it went on uploading the seek's bricks.
- **Bricks/s.** Both paths read at the same rate because the decode pool does the work in both.
  - The loader keeps 8 reads in flight (`IN_FLIGHT`).
  - A synthetic brick costs about 300 ms to cut in wasm, so 8 at once gives about 26 bricks/s.
  - The first build read one brick at a time in the worker, 4 bricks/s. The E2E found this.
    - The cause: the worker's loader was made with one slot.
    - Now the browser's loader keeps `IN_FLIGHT` reads whichever thread it runs on.
- **Colours.** Running the E2E also showed that the main thread darkened every panel picture,
  natively and on the page. egui read the picture's sRGB colours as linear ones.
  - The renderer now also hands hosts the picture as stored (`RenderedView::display`).
  - The window and the worker's canvas show the same colours, with viridis(0) at (68, 1, 84).
  - The test is `the_window_shows_a_panel_in_the_colours_it_was_drawn_in`.

## Not measured

- **Safari 26 and Firefox 141+** are not installed on this machine.
- **A dGPU.**
- **A store over HTTP.** The decode pool reads stores (`SourceSpec::Store`), but the E2E opens
  the synthetic field only.
- **wasm-opt's gain.** wasm-opt is not installed here.

## Rulings

1. **The bridge carries scenes, not documents.**
   - The page keeps the presenter, playback, interaction and probes, and sends what the
     renderer draws.
   - The worker hosts the renderer and the loader (M0 ruling 2: a host layer, not a second
     renderer).
   - Cost if wrong: a pick or probe crosses the bridge once more than a worker-side document
     would need.
2. **Playback and a 3D view's spin stay with the page.**
   - A block of the page holds them up.
   - It does not hold up the worker's frames or its brick uploads, and the E2E measures those.
   - Cost if wrong: a spin stutters while the page is blocked. The worker would need to
     extrapolate it.
