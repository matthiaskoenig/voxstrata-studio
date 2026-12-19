# M0 spike (e): rendering from a worker

Spike (e) asked whether voxstrata-render can draw from a dedicated worker into an
OffscreenCanvas, so that the page's main thread (egui, input, layout) never holds up a frame.
The spike is `spikes/worker-render`.

## What was built

- **The page.** It transfers its canvas (`transferControlToOffscreen`) to a module worker.
- **The worker.** It loads the wasm (wasm-bindgen, `--target web`) and creates the wgpu instance
  (WebGPU only), surface (`SurfaceTarget::OffscreenCanvas`), adapter and device in the worker.
  - It runs voxstrata-render unchanged: a synthetic 256^3 volume, three levels, the brick pool.
  - It cuts bricks in the worker, at most 16 a frame.
  - Every frame it draws the view into the renderer's texture, blits it to the canvas, and
    presents.
- **The frame loop.** It is the worker's own `requestAnimationFrame`.
- **The jank test.** With `?jank=200`, the main thread blocks for 200 ms every two seconds, as a
  heavy UI frame or a long decode on the main thread would.

## Results

Headless Chrome 159 on Linux, WebGPU on the Intel UHD 770 (gen-12lp, not the fallback adapter),
960 x 600 canvas.

| Phase | Frame rate | CPU a frame (worker) | Worst gap between frames |
|---|---|---|---|
| Loading: up to 16 bricks cut a frame in the worker | 1 to 5 fps | 160 to 1140 ms | 1150 ms |
| Loaded, still main thread | 60 fps | 0.8 ms | 16.8 ms |
| Loaded, main thread blocked 200 ms every 2 s | 60 fps | 0.7 to 1.0 ms | 16.8 ms |

- **It works.** Nothing in voxstrata-render assumes the main thread: no change was needed. The
  device, the brick pool, the feedback readback and the WGSL all run in the worker.
- **The main thread cannot stall the view.** In 16 s with the main thread blocked eight times
  for 200 ms, the worker kept 60 fps and no frame came later than 16.8 ms after the one before.
  - On the main thread a 200 ms block costs 12 frames, as in Studio on the main thread today.
- **Bricks cut in the render worker stall it.** Synthetic bricks cost 10 to 70 ms each in wasm.
  - This is the same lesson as spike (c): decoding and cutting belong in decode workers, and
    the render worker only uploads.

## Not measured

- **Safari 26 and Firefox 141+** are not installed on this machine. Firefox's WebGPU support
  differs by operating system. Both browsers need checking on the target machines before M1
  relies on the worker.
- **A dGPU.** The iGPU is vsync-bound at 60 fps here.
- **Studio's UI in the worker setup.** egui stays on the main thread and the views go to the
  worker. That needs one canvas per view, or one canvas for all views with egui drawn on top:
  a design question for M1 (below).

## Rulings

1. **The web build moves rendering into a dedicated worker in M1, with decoding in a pool of
   workers.** The jank test is the reason: a main-thread view drops 12 frames per 200 ms of UI
   or decode work, a worker view drops none.
   - Cost if wrong: one more thread boundary (scene and input messages to the worker).
2. **The renderer stays thread-agnostic.** It needs no change to run in a worker, so M1 adds a
   host layer (messages in, frames out) instead of a second renderer.
   - Cost if wrong: none found.

## For M1

- **Choose how egui and the worker views share the screen.** Two ways:
  - each view its own OffscreenCanvas under egui's transparent canvas (simple; the canvases
    must follow the docking layout);
  - egui sends its draw lists to the worker, which draws everything (one canvas; egui's
    painting crosses the thread boundary every frame).
  - The first is the likelier choice.
- **Move bricks from decode workers to the render worker** as transferable `ArrayBuffer`s, or
  share memory once cross-origin isolation (COOP/COEP) is set.
