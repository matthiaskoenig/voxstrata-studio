# Voxstrata Studio

One native and web tool for biomedical data at every scale: voxel simulations and their time
courses, FEM meshes, vessel graphs, whole-slide images and MRI/CT, in one micrometre frame. Studio
is the viewer and the model builder of [voxstrata](https://github.com/matthiaskoenig/voxstrata);
it replaces voxstrata-viewer, the slideviz viewer and visfem.

Its renderer, `voxstrata-render`, is a standalone wgpu crate with no dependency on any UI toolkit,
on voxstrata or on a file format, for use in other applications.

Status: milestone M0 (skeleton, spikes and the Graphite look). The design is
`docs/superpowers/specs/2026-12-19-voxstrata-render-design.md` in the voxstrata repository; the
plan of M0 is `docs/plans/2026-12-19-m0.md`.

## In the browser

https://matthiaskoenig.github.io/voxstrata-studio/ runs Studio on WebGPU (Chrome or Edge; Safari
and Firefox are not tested yet). Without a store it shows a synthetic field. A store of
`voxstrata serve --cors https://matthiaskoenig.github.io` opens with
`?store=<url of the store>&field=<name>&time=<index>#token=<token>`.

## Crates

| Crate | What it is |
|---|---|
| `voxstrata-render` | the wgpu renderer: GPU context, residency, passes, picking, headless capture |
| `voxstrata-data` | the dataset model: grids, meshes, graphs, tile pyramids, time, units, frames |
| `voxstrata-io` | readers: Zarr v3/OME-Zarr, voxstrata contracts, VTK, slides, DICOM, NIfTI |
| `voxstrata-pipeline` | the demand-driven filter graph |
| `voxstrata-doc` | the view/1 document, commands, undo |
| `voxstrata-compute` | local, SSH, Slurm, voxstrata serve and browser runs |
| `voxstrata-ui` | the Graphite design system on egui |
| `voxstrata-studio` | the application (native) |
| `voxstrata-studio-web` | the web entry (wasm, WebGPU) |

`cargo xtask check-deps` checks that every crate depends only on the crates below it.

## Licence

MIT.
