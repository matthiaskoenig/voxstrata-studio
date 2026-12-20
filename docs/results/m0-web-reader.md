# M0 spike (c): the web Zarr reader

Spike (c) asked whether a pure-Rust Zarr v3 reader can serve the browser build: range fetches,
the shard index, ruzstd. It checked the reader's bricks against zarrs and measured its
throughput natively, under wasmtime and in Chrome.

## What was built

- `voxstrata_data::zarr3`, a Zarr v3 reader without C code.
  - It works over any `Store` (`get(key, range)`, async), with `FsStore` for directories and
    `HttpStore` for `fetch` with `Range` and a bearer token.
  - It reads what result/5 stores use: `sharding_indexed` (index at the end or start, crc32c
    checked), `bytes` (either endianness), `zstd` (ruzstd), `crc32c`, both chunk key encodings,
    and f32, f64, u8, u16, i16 and i32 data read as f32.
- Chunk reads run concurrently. Decoded chunks sit in an LRU cache of 128 MiB per level, because
  a brick with its apron touches up to eight chunks and its neighbours touch the same ones.
- A per-key gate stops two readers from fetching and decoding the same chunk or shard index: the
  second one waits for the first.
- `ResultField` opens a field of a result/5 store from any `Store`:
  - it reads the levels the field's OME multiscales list, so a browser sees no 404s;
  - `store_fields` lists the fields with their units.
- `voxstrata-studio-web` is Studio in the browser.
  - It runs on WebGPU and opens `?store=<url>&field=<f>&time=<i>#token=<t>` from
    `voxstrata serve`.
  - In the browser the loader runs up to 8 reads at once on the page's event loop
    (`spawn_local`, `brick_async`).
  - The user can switch fields, which opens them asynchronously.
- `cargo xtask web [--serve <port>]` builds the web app (cargo, then wasm-bindgen) and serves it
  on 127.0.0.1.
- `bench_bricks`, exported to the page as `window.studio_bench`, measures the reader in the
  browser.

## Correctness

| Store and field | Level, time | Bricks | Bricks that differ from zarrs |
|---|---|---|---|
| bile-200um ged | L0 t60 | 162 | 0 |
| bile-200um ged | L1 t7 | | 0 |
| bile-200um mri | L0 t0, L0 t60 | 162 each | 0 |
| bile-100um ged | L0 t60 | 1156 | 0 |

- **Tests.** The tests (`tests/zarr3.rs`) compare five layouts against zarrs: plain, sharded,
  sharded with the index at the start, v2 keys, and big-endian. They also check that a damaged
  shard index is refused.
  - A mutation (inner index order broken) fails them, as it should.
- **Native against wasm.** A wasm32-wasip1 build of the reader gives the same bricks as the
  native one: a hash over every brick's bits matches for bile-200um ged t60 and mri t0.

## Throughput

One brick is 64^3 f32 = 1 MiB, so bricks/s and MiB/s are the same number. The machine is an
Alder Lake-S with 20 threads.

| Reader | ged 200 µm L0 t60 | mri 200 µm L0 t60 | ged 100 µm L0 t60 |
|---|---|---|---|
| zarrs (libzstd), 1 thread | 744 | 697 | 577 |
| ours, 1 thread | 333 | 315 | 170 |
| ours without the chunk cache, 1 thread | 56 | 53 | 44 |
| zarrs, 20 threads | 1349 | 1376 | 1027 |
| ours, 20 threads | 2693 | 2521 | 956 |
| ours under wasmtime (wasm32-wasip1), 1 thread | 272 | 251 | |
| ours in Chrome over `voxstrata serve`, main thread, 8 reads at once | 130 | 124 | |

- **Where the time goes.** ruzstd decodes 6x to 18x slower than libzstd: on 32 inner chunks of
  one shard it ran at 273 MiB/s against 1758 (ged) and 492 against 8895 (mri).
  - The chunk cache and the per-key gate make up for it. Without them ours decoded each chunk
    up to eight times.
  - With them, ours is faster than zarrs on all threads wherever a level's chunks fit in the
    cache (200 µm).
- **Chrome against wasmtime.** Chrome reaches about half of wasmtime's rate on one thread.
  - The decode runs on the main thread, between frames.
  - Every chunk is a cross-origin `fetch` with a CORS preflight, because `Range` and
    `Authorization` are not safelisted headers.
  - A first view of bile-200um opens and draws in about one second: 107 chunk reads, 68 ms to
    1010 ms after page load.
- **Build settings.** Fat LTO with one codegen unit made the wasm 15% smaller (12.3 to 10.5 MB)
  and Chrome 3% to 12% faster. It is not set yet.

## Rulings

1. **Native stays on zarrs, the browser uses the pure-Rust reader.** Both sit behind
   `BrickSource`.
   - zarrs with libzstd is twice as fast on one thread.
   - zarrs on wasm32-unknown-unknown would need zstd's C code built for wasm, a C toolchain the
     web build does not have.
   - ruzstd gives the same bricks.
   - Cost if wrong: two readers to keep. The comparison tests keep them equal.
2. **Decoding moves to workers in M1.** One main thread decodes about 130 bricks/s, so a full
   time step of bile-200um (162 bricks at L0) takes 1.2 s. Spike (e) and M1 move the decode into
   a worker pool, which should scale with cores as it does natively.
3. **Deploy the browser build on the same origin as the stores.** A cross-origin reader pays a
   preflight per chunk URL. Two ways to avoid it:
   - `voxstrata serve` serves the web app, or
   - a reverse proxy (Caddy) puts both under one origin.
4. **The chunk cache budget is 128 MiB per level by default.** At 100 µm one level's time step
   is 1.1 GiB of decoded chunks, which the cache cannot hold. M1 sizes the cache from the
   device's memory and reads bricks in an order that keeps neighbours together.

## Findings for M1

- Run the decode in workers: a decode pool, with fetches made where the decode runs.
- Serve the web app from `voxstrata serve` (same origin, no preflights) and give Studio a URL
  that only needs a token.
- Set `[profile.release]` LTO for the web build, and run wasm-opt in the build once it is
  available.
- The mri field is uniform at t0 (0.171 everywhere). The view is empty there because of the
  data, not a bug.
