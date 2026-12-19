# Spikes

Throwaway measurements of M0, kept so their numbers can be made again. They are not workspace
members and nothing depends on them; each is its own Cargo workspace.

- `tile-decode`: spike (d), slide tile decoding (`docs/results/m0-slide-tiles.md`).
  - `cargo run --release -- extract <slide.scn|svs> <dir> 200` cuts the tiles.
  - `cargo run --release -- bench <dir>` decodes them.
  - For wasm, build with `--target wasm32-wasip1` and run under wasmtime or node.
- `worker-render`: spike (e), voxstrata-render in a dedicated worker drawing into an
  OffscreenCanvas (`docs/results/m0-worker-rendering.md`).
  - Build it with `cargo build --release --target wasm32-unknown-unknown`.
  - Then run `wasm-bindgen --target web --out-dir web <wasm>`.
  - Serve `web/` and open `?edge=256&jank=200`.
