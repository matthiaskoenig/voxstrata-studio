# M1 results: performance

All runs are on this machine (2026-12-20):

- **GPU:** Intel UHD 770 (ADL-S GT1), the integrated GPU and the 30 fps target. No discrete GPU
  was available.
- **Store:** bile-200um: 500 x 500 x 100 voxels of 200 um, 4 levels, 181 times, 9.1 GB, read
  from the local SSD. Level 0 is written at 0, 600, 1 200 and 1 800 s; the other times have
  levels 1 to 3.
- **View:** `ged`, one panel, starting at 300 s.

## In Chrome (WebGPU on the iGPU)

Setup:

- Headless Chrome on Vulkan with a 2560 x 1440 window at a device-pixel ratio of 1.
- The page and the store come from one local server.
- The script is [`m1-perf.js`](m1-perf.js). For each run it:
  1. waits for the first settled picture;
  2. switches the panel to 3D;
  3. starts playback at 2 times a second;
  4. turns the view with a continuous drag for 15 s, one pointer move per animation frame.

| Run | First picture | Frames while turning and playing | Longest frame gap | Playback |
| --- | --- | --- | --- | --- |
| render worker, cutaway | 1.37 s | 60.6 fps (worker) | 27 ms | 2.00 / s |
| render worker, volume | 1.58 s | 60.6 fps (worker) | 21 ms | 2.00 / s |
| main thread (`?render=main`), cutaway | 1.46 s | 60.0 fps (page) | 38 ms (p90 22 ms) | 2.00 / s |

- **First picture:** counted from the page's navigation, so it includes loading and compiling
  the 12.9 MB wasm. The time to the first 3D picture after the switch is 0.31 s for the cutaway
  and 0.61 s for the volume.
- **Frame rate:**
  - The worker held the display's 60 Hz while turning and playing, twice the 30 fps target.
  - The main-thread path held 60 Hz on the page's animation frames.
- **Playback:** kept its 2 times a second. At the level-0 times (600 s) the status bar says for a
  moment that the store cannot keep 2/s. Those times hold 8 times the bricks.
- **Memory:** the page's JavaScript heap is 6 to 15 MiB. The wasm heap and the GPU's atlas
  (1 000 bricks) are not in that figure.

The `m1-web.md` results (Task 15) cover the worker against a blocked main thread: frames kept
coming at 16.9 ms while the page was blocked for 200 ms.

## Desktop

The desktop session was locked during the run. A native window gets no frames from a locked
Wayland session, and under Xvfb wgpu can only take the software rasterizer. So:

- **Final-quality pictures on the iGPU.** These come from voxstrata-batch, Studio's renderer
  without its window: every brick read, then the picture read back. The time is from the
  process's start to the PNG, at 2560 x 1440:

  | View | at 300 s (level 1) | at 600 s (level 0) | Peak memory |
  | --- | --- | --- | --- |
  | 2D slice | 0.29 s | 0.50 s | 193 to 279 MiB |
  | 3D cutaway | 0.44 s | 0.70 s | 180 to 251 MiB |

- **Movies at final quality, 1280 x 720.** All 181 times, H.264 through ffmpeg:
  - 2D: 15.0 s, or 12 pictures a second;
  - 3D: 24.8 s, or 7.3 pictures a second.
- **The whole window under Xvfb on llvmpipe (software).** The window was 1440 x 900, turning
  in 3D while playing at 2/s, measured with `--bench 15`:
  - first picture 0.26 s;
  - 24 fps (p50 37 ms, p90 57 ms);
  - playback 1.99 / s;
  - peak memory 490 MiB.

  Software rendering is a lower bound; it says nothing about the iGPU target.
- **Still to measure:** the window on the iGPU at 1440p, with the desktop unlocked:

  ```sh
  voxstrata-studio <bile-200um>/result.zarr ged --time 30 --size 2560x1440 --bench 15
  ```

  It prints one JSON line with these fields:
  - the first picture's time from the process's start;
  - fps and the p50, p90 and p99 frame times;
  - steps per second against the playback speed;
  - peak memory.

## Against the targets

| Target | Result |
| --- | --- |
| 30 fps on the iGPU while interacting and playing | met in Chrome at 1440p (60 fps worker, both 3D modes); desktop window on the iGPU still to be measured |
| 60 fps on a discrete GPU | no discrete GPU here |
| first picture about a second | Chrome 1.4 to 1.6 s with the wasm load; desktop 0.3 to 0.7 s at final quality |
