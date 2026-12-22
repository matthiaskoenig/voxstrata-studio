# M2 results: performance

All runs are of 2026-12-22 on one machine: Intel Core with the integrated **Intel UHD 770** (ADL-S
GT1, the 30 fps target), 20 threads, 62 GiB of memory, Linux 7.0, stores on the local SSD. There is
no discrete GPU in it, so the 60 fps target of one is not measured.

| Store | What it is |
| --- | --- |
| `lobules7-h150-308f3c9` | FEM (result/4): 7 lobules, 88 618 vertices, 451 779 tetrahedra, 12 times; `tracer` |
| `example-vessels-ged-308f3c9` | FEM (result/4): a block with four vessel trees, 103 132 vertices, 553 482 tetrahedra, 7 times; `ged` |
| bile-200um | voxels (result/5): 500 x 500 x 100, 4 levels, 181 times; `ged`, for comparison with M1 |
| `cube-quad-100000` (8db7f98) | geometry/1: vascular trees of 100 000 terminals |

## The desktop window

**How.** The desktop was locked, and a window on a locked screen gets no frames. So the window ran
in a compositor of its own on the same GPU, with no screen:
`gnome-shell --headless --virtual-monitor 2560x1440@60` (46.0). It gave the window 2486 x 1376
pixels, 93 % of 1440p. Its frames are not held to the display's 60 Hz, so a rate above 60 says how
much room there is, not what a screen shows. The release build, and for each store:

```sh
voxstrata-studio "?store=<store>&p1.view=3d&p1.mode=<cutaway|volume>" --size 2560x1440 --bench 15
```

It turns the 3D view all the time while it plays at 2 times a second.

| Store, mode | First picture | fps | Frame p50 / p90 / p99 / max, ms | Playback | Peak memory |
| --- | --- | --- | --- | --- | --- |
| lobules7, cutaway | 0.54 s | 76 | 10.8 / 19.6 / 21.4 / 83 | 2.00 / s | 247 MiB |
| lobules7, volume | 0.64 s | 80 | 10.5 / 19.5 / 21.1 / 83 | 2.00 / s | 297 MiB |
| vessels-ged, cutaway | 0.55 s | 79 | 10.8 / 19.6 / 21.2 / 84 | 2.00 / s | 268 MiB |
| vessels-ged, volume | 0.69 s | 70 | 11.6 / 19.6 / 21.5 / 72 | 2.00 / s | 322 MiB |
| bile-200um, cutaway | 0.52 s | 59 | 14.5 / 20.0 / 37.0 / 105 | 2.00 / s | 335 MiB |
| bile-200um, volume (12 s) | 0.54 s | 46 | 20.5 / 25.2 / 43.6 / 79 | 2.00 / s | 315 MiB |

The first picture is counted from the process's start; the files were most likely in the system's cache. The
memory is the process's own (VmHWM), which on an integrated GPU may leave out part of what the
driver holds. One frame of each run took 70 to 105 ms; which one was not looked into.

Until this measurement a finite element store did not play at all: the first runs of the
benchmark reported 0 steps a second. That is fixed (m2-parity.md), and the table is of the fixed
build. All figures here, Chrome's too, are of the build before the last change of the vessels' caps,
an addition in a shader.

## In Chrome

**How.** Headless Chrome with WebGPU on Vulkan, a window of 2560 x 1440 at a device-pixel ratio of
1, the page and the stores from one local server. The script is [`m2-perf.js`](m2-perf.js): it waits
for the first settled picture, plays at 2 times a second and drags the view for 15 s.

| Store, mode | First picture | Render worker | Its longest gap | Page: p50 / p90 / max, ms | Playback |
| --- | --- | --- | --- | --- | --- |
| lobules7, cutaway | 1.46 s | 60.6 fps | 17.0 ms | 16.6 / 18.5 / 23.1 | 1.93 / s |
| lobules7, volume | 1.52 s | 60.6 fps | 17.7 ms | 16.6 / 18.4 / 22.2 | 1.93 / s |
| vessels-ged, cutaway | 1.85 s | 60.8 fps | 17.3 ms | 16.6 / 18.5 / 24.5 | 1.93 / s |
| vessels-ged, volume | 1.97 s | 60.7 fps | 17.0 ms | 16.6 / 18.5 / 22.6 | 1.93 / s |

- The rate is the display's 60 Hz, which caps it.
- The first picture is counted from the navigation, with the 16.5 MB of wasm loaded and compiled.
- The playback counts whole steps in 15 s (29 of 30), so 1.93 is 2 a second to within a step.
- **Memory** while playing, the proportional share (PSS) of the processes: the page 335 MiB
  (lobules7) and 412 MiB (vessels-ged), Chrome's GPU process 138 and 151 MiB. The page's JavaScript
  heap alone is 3 to 9 MiB.

`cargo xtask web-e2e` times two more views while they turn, in the worker at 2560 x 1440, on the final
build: a mesh with its vessel trees, flow lines and pressure lines, and a small cube's geometry with
its trees and terminals: 16.7 ms a frame each (p95 16.9 and 16.8 ms), the display's rate.

## Trees of 100 000 terminals

`cube-quad-100000` alone, in 3D, in the desktop window as above. **It misses the target of 30 fps.**

| Drawn | Window | fps | Frame p50, ms |
| --- | --- | --- | --- |
| tubes and terminals (the default) | 2486 x 1376 | 6.8 | 144 |
| tubes and terminals | 1280 x 720 | 6.8 | 145 |
| lines and terminals (`p1.vessels=lines`) | 2486 x 1376 | 11 | 88 |
| terminals alone (`p1.vessels=off`) | 2486 x 1376 | 12 | 82 |

- A quarter of the pixels takes the same time, so the cost is the number of things drawn, not the
  pixels they cover.
- The terminals take about 82 ms, the tubes about 60 ms more, the lines about 6 ms.
- The first picture takes 0.49 s, the memory is 261 MiB.
- The earlier claim of 7.7 ms for 100 000 points does not hold for this store in the window.

Recorded only: nothing was tuned. The size of the terminals' markers is changed later, and by the
second row alone that need not make them faster.

## The probe on a refined mesh

The probe finds the cell under a point by a uniform grid of buckets and a scan of one bucket. On
a strongly refined mesh one bucket can hold very many cells. Measured with
`cargo run --release -p voxstrata-studio --example locate_time -- <stores>`, about 20 000 points at the
middle of cells, on one thread:

| Mesh | Cells | Most cells in a bucket met | Making the grid | Time a point p50 / p99 / max |
| --- | --- | --- | --- | --- |
| lobules7 | 451 779 | 246 | 86 ms | 1.2 / 4.2 / 27 us |
| vessels-ged | 553 482 | 790 | 106 ms | 1.6 / 8.8 / 37 us |
| made: uniform | 546 750 | 48 | 52 ms | 0.4 / 1.3 / 16 us |
| made: edges 1 to 100 | 546 750 | 4 374 | 47 ms | 1.3 / 39 / 112 us |
| made: edges 1 to 10 000 | 546 750 | 82 944 | 48 ms | 34 / 2 257 / 2 740 us |

A probe reads one point a frame, so even the last costs under 3 ms; the scan stays.

## Against the targets

| Target | Result |
| --- | --- |
| 30 fps on the iGPU at 1440p while interacting and playing | met for both FEM stores in both modes: 70 to 80 fps in the desktop window (93 % of 1440p, no screen), 60 fps in Chrome |
| the same, trees of 100 000 terminals | **missed**: 6.8 fps |
| 60 fps on a discrete GPU | not measured: there is none here |
| first picture about a second | desktop 0.5 to 0.7 s; Chrome 1.5 to 2.0 s with the wasm |

Still to do by hand, on the unlocked desktop: the command above, for the figures on a real screen.
