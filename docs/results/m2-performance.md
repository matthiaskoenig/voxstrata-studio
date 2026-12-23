# M2 results: performance

All runs are of 2026-12-23, on the code of fa5389a, on one machine: Intel Core with the integrated
**Intel UHD 770** (ADL-S GT1, the 30 fps target), 20 threads, 62 GiB of memory, Linux 7.0, stores on
the local SSD. There is no discrete GPU in it, so the 60 fps target of one is not measured. The output
of every run, with its command, is in [`m2-performance-raw.txt`](m2-performance-raw.txt). Chrome's
memory and the probe were measured on 1b8d6a8, before the last change of the vessels' caps and of the
totals, which touches neither; of the comparison with an earlier build only rates and medians were kept.

| Store | What it is |
| --- | --- |
| `lobules7-h150-308f3c9` | FEM (result/4): 7 lobules, 88 618 vertices, 451 779 tetrahedra, 12 times; `tracer` |
| `example-vessels-ged-308f3c9` | FEM (result/4): a block with four vessel trees, 103 132 vertices, 553 482 tetrahedra, 7 times; `ged` |
| bile-200um | voxels (result/5): 500 x 500 x 100, 4 levels, 181 times; `ged`, for comparison with M1 |
| `cube-quad-100000` (8db7f98) | geometry/1: vascular trees of 100 000 terminals |

## The desktop window

**How.** So as to open no windows on a desktop in use (and a window on a locked one gets no frames),
the window ran in a compositor of its own on the same GPU, with no screen:
`gnome-shell --headless --virtual-monitor 2560x1440@60` (46.0). It gave the window 2486 x 1376
pixels, 93 % of 1440p. Its frames are not held to the display's 60 Hz, so a rate above 60 says how
much room there is, not what a screen shows. The release build, and for each store:

```sh
voxstrata-studio "?store=<store>&p1.view=3d&p1.mode=<cutaway|volume>" --size 2560x1440 --bench 15
```

It turns the 3D view all the time while it plays at 2 times a second.

| Store, mode | First picture | fps | Frame p50 / p90 / p99 / max, ms | Playback | Peak memory |
| --- | --- | --- | --- | --- | --- |
| lobules7, cutaway | 0.50 s | 85 | 9.4 / 19.7 / 21.2 / 86 | 2.00 / s | 247 MiB |
| lobules7, volume | 0.54 s | 82 | 9.9 / 19.6 / 47.4 / 82 | 1.99 / s | 301 MiB |
| vessels-ged, cutaway | 0.54 s | 81 | 10.3 / 19.8 / 21.1 / 73 | 2.00 / s | 266 MiB |
| vessels-ged, volume | 0.68 s | 72 | 11.5 / 19.9 / 21.2 / 72 | 2.00 / s | 324 MiB |
| bile-200um, cutaway | 0.58 s | 55 | 17.0 / 20.6 / 53.3 / 77 | 2.00 / s | 333 MiB |
| bile-200um, volume | 0.55 s | 40 | 24.1 / 28.5 / 46.1 / 88 | 2.00 / s | 316 MiB |

The first picture is counted from the process's start; the files were most likely in the system's cache. The
memory is the process's own (VmHWM), which on an integrated GPU may leave out part of what the
driver holds. One frame of each run took 70 to 90 ms; which one was not looked into.

Until this measurement a finite element store did not play at all: the first runs of the
benchmark reported 0 steps a second. That is fixed (m2-parity.md), and the table is of the fixed
build. The whole caps of the vessels (m2-parity.md) cost bile-200um about 2 to 3 ms a frame: the
build before them drew it at 59 and 46 fps, measured beside the one after it.

## In Chrome

**How.** Headless Chrome with WebGPU on Vulkan, a window of 2560 x 1440 at a device-pixel ratio of
1, the page and the stores from one local server. The script is [`m2-perf.js`](m2-perf.js): it waits
for the first settled picture, plays at 2 times a second and drags the view for 15 s.

| Store, mode | First picture | Render worker | Its longest gap | Page: p50 / p90 / max, ms | Playback |
| --- | --- | --- | --- | --- | --- |
| lobules7, cutaway | 1.56 s | 60.6 fps | 17.9 ms | 16.6 / 18.6 / 27.3 | 1.93 / s |
| lobules7, volume | 1.59 s | 60.5 fps | 49.6 ms | 16.6 / 18.6 / 70.6 | 1.93 / s |
| vessels-ged, cutaway | 1.83 s | 60.4 fps | 17.1 ms | 16.6 / 19.0 / 23.7 | 1.93 / s |
| vessels-ged, volume | 2.00 s | 60.7 fps | 17.8 ms | 16.6 / 19.1 / 24.0 | 1.93 / s |

- The rate is the display's 60 Hz, which caps it. One frame of lobules7 in volume mode took 50 ms in the
  worker and 71 ms on the page; it did not in the run before (17.4 and 25.6 ms), and was not looked into.
- The first picture is counted from the navigation, with the 16.5 MB of wasm loaded and compiled.
  **It misses "about a second"**, by 0.6 to 1.0 s (M1 had 1.4 to 1.6 s for voxels). See below.
- The playback counts whole steps in 15 s (29 of 30), so 1.93 is 2 a second to within a step.
- **Memory** while playing, the proportional share (PSS) of the processes: the page 341 MiB
  (lobules7) and 377 MiB (vessels-ged), Chrome's GPU process 137 and 140 MiB. The page's JavaScript
  heap alone is 3 to 9 MiB.

### What the first picture costs

From three rounds a store and mode, of the page with marks in it; how long each step takes, ms:

| Step | lobules7 | vessels-ged |
| --- | --- | --- |
| the page read, the wasm compiled and started | 105 to 156 | 132 to 145 |
| the mesh worker started, the store opened in it | 575 to 592 | 969 to 1 018 |
| the render worker started, the window made | 105 to 174 | 109 to 188 |
| the window's first frame, up to the first question to the mesh worker | 92 to 98 | 94 to 97 |
| cutaway: the surfaces cut in the mesh worker | 348 to 377 | 388 to 458 |
| cutaway: sent to the render worker, drawn and settled | 63 to 66 | 62 to 65 |
| volume: the bricks made of the mesh, drawn and settled | 617 to 741 | 631 to 792 |
| **the first picture**, cutaway | at 1 355 to 1 422 | at 1 862 to 1 873 |
| **the first picture**, volume | at 1 537 to 1 724 | at 1 958 to 2 225 |

- Two steps take most of it: the opening of the store, and the making of what is drawn. The opening is
  a third to two fifths of the time for lobules7 (0.6 s) and about half for vessels-ged (1.0 s). For
  lobules7 in volume mode the bricks take longer than the opening.
- They follow each other: the render worker is started only after the store is open, and nothing is
  asked of the mesh worker before the window's first frame. The start of the render worker and the
  window's first frame, 0.2 to 0.3 s together, could run beside the opening.
- The desktop has its first picture of the same stores in 0.5 to 0.7 s altogether.
- Not split further: what the opening does inside the mesh worker, and in volume mode the making of the
  bricks from their drawing.
- The wasm, from a local server, is under 0.1 s; over a network its download comes on top.

Not changed here: it is a miss, for a later milestone.

`cargo xtask web-e2e` times three more views while they turn, in the worker at 2560 x 1440, on the
final build: the volume of a mesh, a mesh with its vessel trees, flow lines and pressure lines, and a
small cube's geometry with its trees and terminals: 16.7 ms a frame each (p95 16.8 to 16.9 ms), the display's
rate.

## Trees of 100 000 terminals

`cube-quad-100000` alone, in 3D, in the desktop window as above. **It misses the target of 30 fps.**

| Drawn | Window | fps | Frame p50, ms |
| --- | --- | --- | --- |
| tubes and terminals (the default) | 2486 x 1376 | 6.5 | 151 |
| tubes and terminals | 1280 x 720 | 6.9 | 145 |
| lines and terminals (`p1.vessels=lines`) | 2486 x 1376 | 12 | 84 |
| terminals alone (`p1.vessels=off`) | 2486 x 1376 | 13 | 76 |

- A quarter of the pixels takes nearly the same time, so the cost is the number of things drawn, not the
  pixels they cover.
- The terminals take about 76 ms, the tubes about 75 ms more, the lines about 8 ms.
- The first picture takes 0.44 s, the memory is 261 MiB.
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
| lobules7 | 451 779 | 246 | 87 ms | 1.2 / 4.7 / 28 us |
| vessels-ged | 553 482 | 790 | 110 ms | 1.6 / 9.0 / 35 us |
| made: uniform | 546 750 | 48 | 54 ms | 0.5 / 1.3 / 28 us |
| made: edges 1 to 100 | 546 750 | 4 374 | 48 ms | 1.3 / 42 / 123 us |
| made: edges 1 to 10 000 | 546 750 | 82 944 | 49 ms | 34 / 2 249 / 2 655 us |

A probe reads one point a frame, so even the last costs under 3 ms; the scan stays.

## Against the targets

| Target | Result |
| --- | --- |
| 30 fps on the iGPU at 1440p while interacting and playing | met for both FEM stores in both modes: 72 to 85 fps in the desktop window (93 % of 1440p, no screen), 60 fps in Chrome |
| the same, trees of 100 000 terminals | **missed**: 6.5 fps |
| 60 fps on a discrete GPU | not measured: there is none here |
| first picture about a second | met on the desktop: 0.5 to 0.7 s; **missed** in Chrome: 1.6 to 2.0 s (1.4 to 2.2 s over all runs); the opening of the store and the making of what is drawn take most of it |

Still to do by hand, on the unlocked desktop: the command above, for the figures on a real screen.
