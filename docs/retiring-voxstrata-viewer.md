# Retiring voxstrata-viewer

Studio does what the viewer did ([the checklist](parity/voxstrata-viewer.md),
[the pictures side by side](results/m2-parity.md)). This page says what replaces each page of the
viewer's site and lists every link and embed of it in voxstrata, so that the pull request there
can be made from the list. The example stores are on Studio's site and the open points are
decided ([below](#what-was-decided)); the pull request in voxstrata and the archiving follow, at
the end of [the rulings](results/m2-rulings.md).

There is no compatibility with the viewer's addresses: Studio's link has its own names
([docs/url.md](url.md)), and a link of the viewer opens nothing in Studio. Every link is
rewritten once, by the tables below.

## The pages of the viewer's site

| Page of the viewer | What it showed | In Studio, as a page | In Studio, in a docs page |
|---|---|---|---|
| `showcase/app/` | a 2D lobule (result/4) | `?store=examples/lobule-2d/result.zarr` | `<voxstrata-studio store="https://matthiaskoenig.github.io/voxstrata-studio/examples/lobule-2d/result.zarr">` |
| `showcase/app3d/` | a 3D lobule (result/4), opened in 3D | `?store=examples/lobule-3d/result.zarr&p1.view=3d` | `<voxstrata-studio store="https://matthiaskoenig.github.io/voxstrata-studio/examples/lobule-3d/result.zarr" p1.view="3d">` |
| `showcase/vessels/` | the vessel tree example (result/4) | `?store=examples/vessels-ged/result.zarr&p1.view=3d` | `<voxstrata-studio store="https://matthiaskoenig.github.io/voxstrata-studio/examples/vessels-ged/result.zarr" p1.view="3d">` |
| `showcase/voxel/` | the voxel example (result/5) | `?store=examples/voxel-bile-1000um/result.zarr` | `<voxstrata-studio store="https://matthiaskoenig.github.io/voxstrata-studio/examples/voxel-bile-1000um/result.zarr">` |
| `showcase/trees/` | the cube trees (geometry/1), five sets of 10 to 100,000 terminals a tree | `?store=examples/cube-quad-1000/geometry.zarr` | `<voxstrata-studio store="https://matthiaskoenig.github.io/voxstrata-studio/examples/cube-quad-1000/geometry.zarr">` |
| `showcase/lobule/`, `showcase/lobule-demo/` | the lobule demo, run in the browser | `?scene=lobule2d`, `?scene=slab3d`, `?scene=slab3d150` | `<voxstrata-studio scene="lobule2d">` |
| `showcase/hcc/`, `showcase/hcc-demo/` | the HCC demo, run in the browser | `?scene=hcc` | `<voxstrata-studio scene="hcc">` |
| `showcase/app/?store=<server>#token=<token>` | the stores of `voxstrata serve` | `?server=<server>#token=<token>` | the `server` attribute and the element's `token` property |
| `index.md`, `serve.md` | the manual | [README](../README.md), [docs/url.md](url.md) | |
| `results/` | two results of the viewer itself | none: the two pages move into voxstrata's `docs/results/` (decision 3) | |

The page is `https://matthiaskoenig.github.io/voxstrata-studio/`; the element is defined by `element.js` beside it
([The element](url.md#the-element)):

```html
<script type="module" src="https://matthiaskoenig.github.io/voxstrata-studio/element.js"></script>
<voxstrata-studio store="https://matthiaskoenig.github.io/voxstrata-studio/examples/voxel-bile-1000um/result.zarr" p1.view="3d"></voxstrata-studio>
```

A run in an element is on all cores only where the page around it is cross-origin isolated;
elsewhere it runs on one core and says why. Studio's own page isolates itself.

### The example stores

Studio's site carries the example stores of the viewer's site, under `examples/`:

| Store | Format | Its address | Opened by |
|---|---|---|---|
| `lobule-2d` | result/4 | `S/examples/lobule-2d/result.zarr` | `S/?store=examples/lobule-2d/result.zarr` |
| `lobule-3d` | result/4 | `S/examples/lobule-3d/result.zarr` | `S/?store=examples/lobule-3d/result.zarr&p1.view=3d` |
| `vessels-ged` | result/4 | `S/examples/vessels-ged/result.zarr` | `S/?store=examples/vessels-ged/result.zarr&p1.view=3d` |
| `voxel-bile-1000um` | result/5 | `S/examples/voxel-bile-1000um/result.zarr` | `S/?store=examples/voxel-bile-1000um/result.zarr` |
| `cube-quad-10`, `-100`, `-1000`, `-10000`, `-100000` | geometry/1 | `S/examples/cube-quad-<n>/geometry.zarr` | `S/?store=examples/cube-quad-<n>/geometry.zarr` |

`S/` is `https://matthiaskoenig.github.io/voxstrata-studio/`. In a link of Studio's own page
the store is named relative to the page, as above: the page reads it from its own host, and is
not cross-origin isolated while it shows a store
([docs/url.md](url.md#a-run-in-the-browser)), so nothing stands between it and the files. An
element in a page of another site names the store by its whole address, because an address
relative to that page would name that page's host.

The stores are the release assets of voxstrata which the viewer's `showcase.lock.json` pins at
its `main` (the showcase archive of v0.3.0-rc.1, the vessel tree example of 624d00c, the cube
trees of 8db7f98), now pinned in `xtask/examples.lock.json` (address, sha256, format): the site
serves what the viewer's site served. The `pages` workflow puts
them into the built site with `cargo xtask examples`, which downloads each tar once, refuses one
whose sha256 is not the pinned one and holds the site to the 1 GB GitHub Pages publishes (it is
0.53 GB). Nothing of them is in the repository.

### What was decided

1. **The example stores live on Studio's site** (above), so no link depends on the retired site.
2. **The viewer's release check in voxstrata** (the job `canary` of `ci.yml`, which tested the
   viewer's `main` against each change) is replaced by one that tests Studio's readers against
   the change.
3. **The viewer's own results** (`results/2026-12-viewer-3d-benchmark/`,
   `results/2026-12-lobule-3d-viewer/`) move into voxstrata's `docs/results/`, where they were,
   instead of a redirect to an archived site.

## Every link in voxstrata

Of voxstrata at ffe9303e (`main`, 2026-12-22): 88 links in 29 files, found by
`grep -rn voxstrata-viewer` over `docs`, `README.md`, `zensical.toml`, `.github`, `overrides`,
`scripts` and `crates`, without the plans and specs (`docs/superpowers`), which stay as they were
written. The docs embed no viewer: no `<voxstrata-viewer>` element and no frame of it, only links and
the picture of `docs/index.md`, which links to the voxel example. The two embeds are pages of
`scripts/examples`, below the links.

`V/` is `https://matthiaskoenig.github.io/voxstrata-viewer/`, `S/` is `https://matthiaskoenig.github.io/voxstrata-studio/`, `U` is
`https://github.com/matthiaskoenig/voxstrata-studio/blob/main/docs/url.md`.

| File | Line | Link | Studio's |
|---|---|---|---|
| `crates/serve/src/lib.rs` | 92 | `V/showcase/app/` | `S/?store=examples/lobule-2d/result.zarr` |
| `crates/serve/tests/files.rs` | 496 | `V/showcase/app/` | `S/?store=examples/lobule-2d/result.zarr` |
| `crates/voxstrata/tests/serve.rs` | 88 | `V/showcase/app/?store={}/#token=` | `S/?server=http://127.0.0.1:8787/#token=...` |
| `docs/architecture.md` | 6 | `V/` | `S/` |
| `docs/architecture.md` | 260 | `https://github.com/matthiaskoenig/voxstrata-viewer` | `https://github.com/matthiaskoenig/voxstrata-studio` |
| `docs/architecture.md` | 261 | `V/` | `S/` |
| `docs/contracts.md` | 1345 | `V/showcase/hcc-demo/` | `S/?scene=hcc` |
| `docs/contracts.md` | 1359 | `V/showcase/hcc-demo/` | `S/?scene=hcc` |
| `docs/contracts.md` | 1667 | `V/#open-a-voxel-result-and-show-vectors` | `U#a-panel (vectors)` |
| `docs/contracts.md` | 1983 | `V/showcase/app/?store=http://` | `S/?server=http://127.0.0.1:8787/#token=...` |
| `docs/contracts.md` | 2115 | `https://github.com/matthiaskoenig/voxstrata-viewer` | `https://github.com/matthiaskoenig/voxstrata-studio` |
| `docs/demo/hcc/index.md` | 3 | `V/showcase/hcc/` | `S/?scene=hcc` |
| `docs/demo/lobule/index.md` | 3 | `V/showcase/lobule/` | `S/?scene=lobule2d` |
| `docs/demo.md` | 3 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/development.md` | 460 | `https://github.com/matthiaskoenig/voxstrata-viewer` | `https://github.com/matthiaskoenig/voxstrata-studio` |
| `docs/development.md` | 462 | `V/` | `S/` |
| `docs/development.md` | 464 | `V/development/` | `https://github.com/matthiaskoenig/voxstrata-studio (README)` |
| `docs/examples.md` | 20 | `V/` | `S/` |
| `docs/examples.md` | 176 | `V/#the-example` | `S/?store=examples/lobule-2d/result.zarr` |
| `docs/examples.md` | 195 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/examples.md` | 226 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/examples.md` | 228 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/examples.md` | 252 | `V/` | `S/` |
| `docs/examples.md` | 402 | `V/` | `S/` |
| `docs/examples.md` | 403 | `V/#the-3d-view` | `U#a-panel` |
| `docs/examples.md` | 407 | `V/showcase/vessels/` | `S/?store=examples/vessels-ged/result.zarr&p1.view=3d&p1.var=cells.SI&time=300` |
| `docs/examples.md` | 409 | `V/#the-vessel-tree-example` | `S/?store=examples/vessels-ged/result.zarr&p1.view=3d` |
| `docs/hcc-demo.md` | 3 | `V/showcase/hcc-demo/` | `S/?scene=hcc` |
| `docs/index.md` | 25 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/index.md` | 26 | `V/` | `S/` |
| `docs/index.md` | 35 | `V/showcase/voxel/?view=3d&mode=volume&vars=cells.ged&vcolour=tree&pins=33000,40000,10000;74000,62000,10000` | `S/?store=examples/voxel-bile-1000um/result.zarr&p1.var=cells.ged&p1.view=3d&p1.mode=volume&p1.vessels.colour=tree&pins=33000,40000,10000;74000,62000,10000` |
| `docs/index.md` | 44 | `V/` | `S/` |
| `docs/index.md` | 45 | `V/showcase/voxel/?view=3d&mode=volume&vars=cells.ged&vcolour=tree&pins=33000,40000,10000;74000,62000,10000` | `S/?store=examples/voxel-bile-1000um/result.zarr&p1.var=cells.ged&p1.view=3d&p1.mode=volume&p1.vessels.colour=tree&pins=33000,40000,10000;74000,62000,10000` |
| `docs/index.md` | 47 | `V/#the-run-on-the-site` | `S/?store=examples/voxel-bile-1000um/result.zarr&p1.var=cells.ged&p1.view=3d&p1.mode=volume&p1.vessels.colour=tree&pins=33000,40000,10000;74000,62000,10000 (About this run)` |
| `docs/index.md` | 91 | `V/` | `S/` |
| `docs/index.md` | 100 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/index.md` | 107 | `V/` | `S/` |
| `docs/index.md` | 115 | `V/showcase/hcc-demo/` | `S/?scene=hcc` |
| `docs/index.md` | 179 | `V/` | `S/` |
| `docs/index.md` | 186 | `V/showcase/app/?store=http://127.0.0.1:8787/#token=3f9c` | `S/?server=http://127.0.0.1:8787/#token=...` |
| `docs/methods/meshing.md` | 773 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/methods/voxel/store.md` | 13 | `V/#voxel-results` | `U` |
| `docs/methods/voxel/store.md` | 52 | `V/#open-a-voxel-result-and-show-vectors` | `U#a-panel (vectors)` |
| `docs/methods/voxel/store.md` | 439 | `V/#voxel-results` | `U` |
| `docs/redirects.md` | 4 | `https://github.com/matthiaskoenig/voxstrata-viewer` | `https://github.com/matthiaskoenig/voxstrata-studio` |
| `docs/redirects.md` | 5 | `V/` | `S/` |
| `docs/redirects.md` | 13 | `V/` | `S/` |
| `docs/redirects.md` | 14 | `V/showcase/app/` | `S/?store=examples/lobule-2d/result.zarr` |
| `docs/redirects.md` | 15 | `V/showcase/app3d/` | `S/?store=examples/lobule-3d/result.zarr&p1.view=3d` |
| `docs/redirects.md` | 16 | `V/showcase/vessels/` | `S/?store=examples/vessels-ged/result.zarr&p1.view=3d&p1.var=cells.SI&time=300` |
| `docs/redirects.md` | 17 | `V/showcase/voxel/` | `S/?store=examples/voxel-bile-1000um/result.zarr` |
| `docs/redirects.md` | 18 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/redirects.md` | 19 | `V/showcase/lobule/` | `S/?scene=lobule2d` |
| `docs/redirects.md` | 20 | `V/showcase/hcc/` | `S/?scene=hcc` |
| `docs/redirects.md` | 21 | `V/showcase/hcc-demo/` | `S/?scene=hcc` |
| `docs/redirects.md` | 22 | `V/results/2026-12-viewer-3d-benchmark/` | `moved into voxstrata's docs/results/ (decision 3)` |
| `docs/redirects.md` | 23 | `V/results/2026-12-lobule-3d-viewer/` | `moved into voxstrata's docs/results/ (decision 3)` |
| `docs/results/2026-12-lobule-3d-solvers.md` | 259 | `V/#3d-results` | `U#a-panel` |
| `docs/results/2026-12-lobule-3d-solvers.md` | 262 | `V/results/2026-12-lobule-3d-viewer/` | `moved into voxstrata's docs/results/ (decision 3)` |
| `docs/results/2026-12-lobule-3d-viewer.md` | 3 | `V/results/2026-12-lobule-3d-viewer/` | `moved into voxstrata's docs/results/ (decision 3)` |
| `docs/results/2026-12-viewer-3d-benchmark.md` | 3 | `V/results/2026-12-viewer-3d-benchmark/` | `moved into voxstrata's docs/results/ (decision 3)` |
| `docs/results/hcc-tree.md` | 32 | `V/showcase/hcc-demo/` | `S/?scene=hcc` |
| `docs/results/index.md` | 9 | `V/` | `S/` |
| `docs/results/index.md` | 27 | `V/` | `S/` |
| `docs/results/index.md` | 27 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/results/index.md` | 29 | `V/results/2026-12-viewer-3d-benchmark/` | `moved into voxstrata's docs/results/ (decision 3)` |
| `docs/results/index.md` | 29 | `V/results/2026-12-lobule-3d-viewer/` | `moved into voxstrata's docs/results/ (decision 3)` |
| `docs/results/index.md` | 118 | `V/results/2026-12-viewer-3d-benchmark/` | `moved into voxstrata's docs/results/ (decision 3)` |
| `docs/results/index.md` | 124 | `V/results/2026-12-lobule-3d-viewer/` | `moved into voxstrata's docs/results/ (decision 3)` |
| `docs/serve.md` | 7 | `V/` | `S/` |
| `docs/serve.md` | 15 | `V/showcase/app/?store=http://127.0.0.1:8787/#token=3f9c` | `S/?server=http://127.0.0.1:8787/#token=...` |
| `docs/serve.md` | 58 | `V/showcase/app/?store=http://127.0.0.1:8787/#token=3f9c` | `S/?server=http://127.0.0.1:8787/#token=...` |
| `docs/serve.md` | 63 | `V/#a-servers-stores-and-runs` | `U#the-view (server)` |
| `docs/usage.md` | 57 | `V/#3d-results` | `U#a-panel` |
| `docs/usage.md` | 888 | `V/showcase/hcc-demo/` | `S/?scene=hcc` |
| `docs/usage.md` | 902 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `docs/usage.md` | 959 | `V/showcase/lobule-demo/#on-all-cores` | `U#a-run-in-the-browser` |
| `docs/viewer/app3d/index.md` | 3 | `V/showcase/app3d/` | `S/?store=examples/lobule-3d/result.zarr&p1.view=3d` |
| `docs/viewer/app/index.md` | 3 | `V/showcase/app/` | `S/?store=examples/lobule-2d/result.zarr` |
| `docs/viewer.md` | 3 | `V/` | `S/` |
| `docs/viewer/vessels/index.md` | 3 | `V/showcase/vessels/` | `S/?store=examples/vessels-ged/result.zarr&p1.view=3d&p1.var=cells.SI&time=300` |
| `docs/viewer/voxel/index.md` | 3 | `V/showcase/voxel/` | `S/?store=examples/voxel-bile-1000um/result.zarr` |
| `README.md` | 41 | `https://github.com/matthiaskoenig/voxstrata-viewer` | `https://github.com/matthiaskoenig/voxstrata-studio` |
| `README.md` | 43 | `V/` | `S/` |
| `README.md` | 49 | `V/showcase/app/?store=http://127.0.0.1:8787/#token=3f9c` | `S/?server=http://127.0.0.1:8787/#token=...` |
| `zensical.toml` | 43 | `V/` | `S/` |
| `zensical.toml` | 44 | `V/showcase/lobule-demo/` | `S/?scene=lobule2d` |
| `zensical.toml` | 45 | `V/showcase/hcc-demo/` | `S/?scene=hcc` |

### The embeds

`scripts/examples/hcc_roi_viewer.html` (lines 8, 9, 54, 93 to 105) and
`scripts/examples/hcc_tree_viewer.html` (lines 8, 9, 53, 93 to 102) hold the element for the HCC
results (`docs/results/hcc-pk-tree.md` and `docs/results/hcc-tree.md` say how to serve them). In
each: the module becomes `<script type="module" src="studio/element.js"></script>`, with Studio's
built web app (`cargo xtask web`) copied to `studio/` instead of the viewer's `dist/` to `viewer/`;
the element and its style rule become `voxstrata-studio`; its attributes become the link's names:

| Viewer | Studio |
|---|---|
| `result="<store>"` (set by the page's script) | `store="<store>"` |
| `vars="cells.state,lenvatinib"` | `p1.var="cells.state" p2.var="lenvatinib"` |
| `view="3d"`, `mode="volume"` | `p1.view="3d" p1.mode="volume"`, the same for `p2.` |
| `trees="A,P,V"`, `wtrees="0"`, `vop="0.45"` | `vessels.trees="A,P,V"`, `vessels.whole="0"`, `vessels.opacity="0.45"` |
| `clip="on"`, `slice="z:10000"`, `time`, `budget` | `clip="1"`, `slice="z:10000"`, `time`, `budget` |
| `vectors="flux.lenvatinib"`, `arrows="1"` | `p1.vectors="flux:lenvatinib"`, `p1.arrows="1"` |

The scripts of both pages set these attributes by name (`setAttribute`): the same names change
there. These two pages were not tried with the element.

The redirects (`docs/redirects.md` and the pages with `redirect:`) send voxstrata's oldest
addresses to the viewer's site; with the new targets above they go to Studio directly.
`docs/redirects.md` names its targets twice a line, in the text and in the link: both change.

## What else names the viewer

Not links: names, paths and steps to rewrite or remove with the pull request.

| File | Line | Text |
|---|---|---|
| `crates/serve/tests/access.rs` | 98 | `"https://u.github.io/voxstrata-viewer/",` |
| `docs/architecture.md` | 262 | `<voxstrata-viewer>, which draws the stores of both engines with WebGPU, from a static host, from` |
| `docs/development.md` | 526 | `matthiaskoenig/voxstrata-viewer, runs npm ci and installs the two tarballs of packages over` |
| `docs/results/2026-12-lobule-3d-examples.md` | 276 | `# in a checkout of voxstrata-viewer (viewer/ of this repository then):` |
| `docs/results/hcc-pk-tree.md` | 191 | `built in a checkout of its repository beside this one, ../voxstrata-viewer (npm ci && npm run` |
| `docs/results/hcc-pk-tree.md` | 201 | `cp -R ../voxstrata-viewer/dist "$page/viewer"` |
| `docs/results/hcc-pk-tree.md` | 203 | `cp -R docs/assets/brand/voxstrata-viewer "$page/assets/brand/"` |
| `docs/results/hcc-tree.md` | 139 | `beside this one, ../voxstrata-viewer (npm ci && npm run build there):` |
| `docs/results/hcc-tree.md` | 144 | `cp -R ../voxstrata-viewer/dist "$page/viewer"` |
| `docs/results/hcc-tree.md` | 146 | `cp -R docs/assets/brand/voxstrata-viewer "$page/assets/brand/"` |
| `.github/workflows/ci.yml` | 24 | `# viewer is a repository of its own (matthiaskoenig/voxstrata-viewer): the job canary tests its` |
| `.github/workflows/ci.yml` | 200 | `# The viewer (matthiaskoenig/voxstrata-viewer) at its main, against this change: the packages of` |
| `.github/workflows/ci.yml` | 256 | `repository: matthiaskoenig/voxstrata-viewer` |
| `.github/workflows/ci.yml` | 258 | `path: voxstrata-viewer` |
| `.github/workflows/ci.yml` | 270 | `working-directory: voxstrata-viewer` |
| `.github/workflows/ci.yml` | 281 | `working-directory: voxstrata-viewer` |
| `.github/workflows/ci.yml` | 284 | `working-directory: voxstrata-viewer` |
| `.github/workflows/ci.yml` | 290 | `working-directory: voxstrata-viewer` |
| `.github/workflows/ci.yml` | 302 | `working-directory: voxstrata-viewer` |
| `.github/workflows/ci.yml` | 348 | `lock=voxstrata-viewer/showcase.lock.json` |
| `.github/workflows/docs.yml` | 23 | `# (matthiaskoenig/voxstrata-viewer), and the old pages here redirect there (docs/redirects.md).` |
| `scripts/check.sh` | 44 | `# The viewer's checks are in its own repository (matthiaskoenig/voxstrata-viewer).` |
| `scripts/contract/pack-wasm.sh` | 76 | `# (src/live/hcc.worker.ts of voxstrata-viewer):` |
| `scripts/examples/check_vessels_store.py` | 16 | `# How a stale store is replaced; the viewer's documentation (matthiaskoenig/voxstrata-viewer, The` |
| `scripts/examples/check_vessels_store.py` | 22 | `"url and sha256 in showcase.lock.json of the viewer (matthiaskoenig/voxstrata-viewer)"` |
| `scripts/examples/cube_trees.sh` | 2 | `# The five cube vascular trees of the viewer's examples (matthiaskoenig/voxstrata-viewer): the` |
| `scripts/examples/cube_trees.sh` | 85 | `echo "The cube vascular trees of the viewer's examples (matthiaskoenig/voxstrata-viewer), data"` |
| `scripts/examples/cube_trees.sh` | 111 | `echo "== the pins in showcase.lock.json of the viewer (matthiaskoenig/voxstrata-viewer)"` |
| `scripts/examples/hcc_roi_viewer.html` | 8 | `<link rel="icon" href="assets/brand/voxstrata-viewer/favicon.svg" />` |
| `scripts/examples/hcc_roi_viewer.html` | 9 | `<script type="module" src="viewer/voxstrata-viewer.js"></script>` |
| `scripts/examples/hcc_roi_viewer.html` | 54 | `voxstrata-viewer {` |
| `scripts/examples/hcc_roi_viewer.html` | 93 | `<voxstrata-viewer` |
| `scripts/examples/hcc_roi_viewer.html` | 105 | `></voxstrata-viewer>` |
| `scripts/examples/hcc_tree_viewer.html` | 8 | `<link rel="icon" href="assets/brand/voxstrata-viewer/favicon.svg" />` |
| `scripts/examples/hcc_tree_viewer.html` | 9 | `<script type="module" src="viewer/voxstrata-viewer.js"></script>` |
| `scripts/examples/hcc_tree_viewer.html` | 53 | `voxstrata-viewer {` |
| `scripts/examples/hcc_tree_viewer.html` | 93 | `<voxstrata-viewer` |
| `scripts/examples/hcc_tree_viewer.html` | 102 | `></voxstrata-viewer>` |
| `scripts/examples/vessels_ged.sh` | 3 | `# matthiaskoenig/voxstrata-viewer): voxstrata run of` |
| `scripts/examples/vessels_ged.sh` | 106 | `notes="The store of the viewer's vessel tree example (matthiaskoenig/voxstrata-viewer), \` |
| `scripts/examples/vessels_ged.sh` | 127 | `== the pin in showcase.lock.json of the viewer (matthiaskoenig/voxstrata-viewer), its entry vessels-ged` |
| `scripts/examples/voxel_example_study.py` | 13 | `ci.yml) runs it; the viewer's voxel example (matthiaskoenig/voxstrata-viewer) shows its store.` |
| `scripts/render_vtu.py` | 122 | `# viewer (src/slice/slice.ts PLANE_TOL of voxstrata-viewer): the faces of a mesher's slab, whose` |

Text which speaks of "the viewer" without its name is in `docs/development.md` (The viewer, CI,
the example stores), `docs/architecture.md` (The viewer, and the diagram's node), `docs/index.md`
and `docs/usage.md`; the picture `docs/assets/overview/voxel-example.webp` is a screenshot of the
viewer, to be made again with Studio.

## The order

1. Tag and publish Studio (`v0.2.0`), its page and element up.
2. The example stores on Studio's site, where the links point (done: [The example stores](#the-example-stores)).
3. The pull request in voxstrata, from the tables; follow every link of the built site once.
4. A last commit in voxstrata-viewer: its README names Studio.
5. Archive voxstrata-viewer. Its releases and its site stay readable.
