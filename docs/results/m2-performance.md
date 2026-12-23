# M2 results: performance

All runs are of 2026-12-23, on the code of 1b8d6a8, on one machine: Intel Core with the integrated
**Intel UHD 770** (ADL-S GT1, the 30 fps target), 20 threads, 62 GiB of memory, Linux 7.0, stores on
the local SSD. There is no discrete GPU in it, so the 60 fps target of one is not measured. The output
of every run, with its command, is in [`m2-performance-raw.txt`](m2-performance-raw.txt).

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
| lobules7, cutaway | 0.53 s | 86 | 9.4 / 19.5 / 20.6 / 81 | 2.00 / s | 250 MiB |
| lobules7, volume | 0.60 s | 83 | 10.0 / 19.5 / 21.1 / 81 | 2.00 / s | 298 MiB |
| vessels-ged, cutaway | 0.53 s | 82 | 10.4 / 19.5 / 21.5 / 80 | 2.00 / s | 267 MiB |
| vessels-ged, volume | 0.67 s | 70 | 11.6 / 19.7 / 21.5 / 84 | 2.00 / s | 318 MiB |
| bile-200um, cutaway | 0.55 s | 55 | 16.8 / 20.4 / 47.1 / 99 | 2.00 / s | 343 MiB |
| bile-200um, volume | 0.56 s | 40 | 23.7 / 27.9 / 48.4 / 83 | 2.00 / s | 322 MiB |

The first picture is counted from the process's start; the files were most likely in the system's cache. The
memory is the process's own (VmHWM), which on an integrated GPU may leave out part of what the
driver holds. One frame of each run took 80 to 100 ms; which one was not looked into.

Until this measurement a finite element store did not play at all: the first runs of the
benchmark reported 0 steps a second. That is fixed (m2-parity.md), and the table is of the fixed
build. The whole caps of the vessels (m2-parity.md) cost bile-200um about 2 to 3 ms a frame: the
build before them drew it at 59 and 46 fps on the same day.

## In Chrome

**How.** Headless Chrome with WebGPU on Vulkan, a window of 2560 x 1440 at a device-pixel ratio of
1, the page and the stores from one local server. The script is [`m2-perf.js`](m2-perf.js): it waits
for the first settled picture, plays at 2 times a second and drags the view for 15 s.

| Store, mode | First picture | Render worker | Its longest gap | Page: p50 / p90 / max, ms | Playback |
| --- | --- | --- | --- | --- | --- |
| lobules7, cutaway | 1.40 s | 60.6 fps | 17.1 ms | 16.6 / 18.6 / 23.6 | 1.93 / s |
| lobules7, volume | 1.58 s | 60.7 fps | 17.4 ms | 16.6 / 18.6 / 25.6 | 1.93 / s |
| vessels-ged, cutaway | 1.79 s | 60.6 fps | 17.3 ms | 16.6 / 18.7 / 25.4 | 1.93 / s |
| vessels-ged, volume | 2.01 s | 60.6 fps | 17.0 ms | 16.5 / 18.3 / 25.4 | 1.93 / s |

- The rate is the display's 60 Hz, which caps it.
- The first picture is counted from the navigation, with the 16.5 MB of wasm loaded and compiled.
  **It misses "about a second"**, by 0.4 to 1.0 s (M1 had 1.4 to 1.6 s for voxels). See below.
- The playback counts whole steps in 15 s (29 of 30), so 1.93 is 2 a second to within a step.
- **Memory** while playing, the proportional share (PSS) of the processes: the page 341 MiB
  (lobules7) and 377 MiB (vessels-ged), Chrome's GPU process 137 and 140 MiB. The page's JavaScript
  heap alone is 3 to 9 MiB.

### What the first picture costs

From three rounds a store and mode, ms from the navigation, of the page with marks in it:

| Step | lobules7 | vessels-ged |
| --- | --- | --- |
| the page, the adapter, the wasm read and compiled, its code started | 77 to 88 | 78 to 115 |
| the mesh worker started, the store opened in it | to 685 to 729 | to 1 104 to 1 173 |
| the render worker started and the window's device ready | to 799 to 893 | to 1 193 to 1 273 |
| the window made | to 817 to 922 | to 1 209 to 1 297 |
| the first picture, cutaway | at 1 352 to 1 488 | at 1 770 to 1 850 |
| the first picture, volume | at 1 514 to 1 672 | at 1 943 to 1 994 |

- The largest part is the opening of the store in the mesh worker, 0.55 to 0.6 s and about 1.0 s, more
  for the larger mesh. The desktop has its first picture of the same stores in about half a second
  altogether.
- Nothing is drawn meanwhile: the render worker is started only after the store is open. Its start,
  about 0.1 s, could run beside it.
- From the window to the picture it takes 0.5 to 0.8 s more: the surfaces or the bricks of the mesh are
  made and sent to the render worker.
- The wasm, from a local server, is under 0.1 s; over a network its download comes on top.

Not changed here: it is a miss, for a later milestone.

`cargo xtask web-e2e` times three more views while they turn, in the worker at 2560 x 1440, on the
final build: the volume of a mesh, a mesh with its vessel trees, flow lines and pressure lines, and a
small cube's geometry with its trees and terminals: 16.7 ms a frame each (p95 16.8 ms), the display's
rate.

## Trees of 100 000 terminals

`cube-quad-100000` alone, in 3D, in the desktop window as above. **It misses the target of 30 fps.**

| Drawn | Window | fps | Frame p50, ms |
| --- | --- | --- | --- |
| tubes and terminals (the default) | 2486 x 1376 | 6.5 | 150 |
| tubes and terminals | 1280 x 720 | 6.9 | 145 |
| lines and terminals (`p1.vessels=lines`) | 2486 x 1376 | 12 | 84 |
| terminals alone (`p1.vessels=off`) | 2486 x 1376 | 13 | 76 |

- A quarter of the pixels takes nearly the same time, so the cost is the number of things drawn, not the
  pixels they cover.
- The terminals take about 76 ms, the tubes about 74 ms more, the lines about 8 ms.
- The first picture takes 0.43 s, the memory is 261 MiB.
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
| 30 fps on the iGPU at 1440p while interacting and playing | met for both FEM stores in both modes: 70 to 86 fps in the desktop window (93 % of 1440p, no screen), 60 fps in Chrome |
| the same, trees of 100 000 terminals | **missed**: 6.5 fps |
| 60 fps on a discrete GPU | not measured: there is none here |
| first picture about a second | met on the desktop: 0.5 to 0.7 s; **missed** in Chrome: 1.4 to 2.0 s, most of it opening the store in the mesh worker |

Still to do by hand, on the unlocked desktop: the command above, for the figures on a real screen.
