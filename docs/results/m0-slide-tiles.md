# M0 spike (d): slide tile decoding

Spike (d) asked how fast pure-Rust decoders turn whole-slide image tiles into pixels, natively
and in wasm: zune-jpeg for JPEG tiles, hayro-jpeg2000 for JPEG 2000 tiles.

## Tiles

- **JPEG.** The JPEG tiles come from a lab slide: a Leica SCN of mouse liver stained with H&E
  (`mouse_apap_000mg_ct-01_he.scn`).
  - The full-resolution level is 75176 px wide, with 512 x 512 YCbCr JPEG tiles of 153 KiB on
    average.
  - The 200 tiles are taken evenly from the largest third of the tiles, which holds tissue, not
    glass.
- **JPEG 2000.** No JPEG 2000 slide was at hand: the OpenSlide test data server
  (openslide.cs.cmu.edu) did not answer from this machine. The JPEG 2000 tiles are the same
  pixels re-encoded with pure_jpeg2k:
  - the settings are the common ones for lossy slide JPEG 2000 (Aperio 33003 stores raw
    codestreams of this kind): irreversible 9/7 wavelet, ICT colour transform, 5 levels,
    64 x 64 code-blocks, one layer;
  - it was done at two rates: 1:23 (35 KiB a tile, 35.5 dB against the JPEG pixels) and 1:9
    (89 KiB, 39.9 dB).
  - JPEG 2000 decoding slows with the rate, as the table shows. A real Aperio 33003/33005 slide
    should confirm these numbers.

## Correctness

- zune-jpeg against jpeg-decoder: at most 3 levels apart (59.4 dB). The two round the IDCT and
  chroma upsampling differently.
- hayro-jpeg2000 against the openjp2 port of OpenJPEG and against pure_jpeg2k: at most 1 level
  apart (80 dB).

## Throughput

One thread on an i7-12700, in megapixels per second. One 512 x 512 tile is 0.26 MP.

| Decoder | Native | wasmtime | node (V8) | wasmtime, simd128 | node (V8), simd128 |
|---|---|---|---|---|---|
| zune-jpeg | 169 | 69 | 58 | 89 | 80 |
| jpeg-decoder | 117 | | | | |
| hayro-jpeg2000, 1:23 | 37 | 18 | 18 | 28 | 27 |
| hayro-jpeg2000, 1:9 | 19 | 11 | 11 | | |
| openjp2 (Rust port of OpenJPEG), 1:23 | 22 | | | | |
| openjp2, 1:9 | 14 | | | | |
| pure_jpeg2k, 1:23 | 8 | 5.4 | 6.9 | 5.5 | 6.9 |

- **What a view costs.** A 1440 x 900 view shows 1.3 MP, about five 512 x 512 tiles (twelve with
  the tiles it cuts at its edges). Filling it on one web worker takes:
  - about 40 ms with JPEG tiles;
  - about 110 ms with JPEG 2000 tiles at 1:23.
  - A pool of four workers brings both under a frame or a few.
- **wasm SIMD.** With simd128, zune-jpeg runs 38% faster and hayro 55% faster. Every browser the
  design targets supports it.
- **V8 against wasmtime.** V8 (node 24, the engine of Chrome) runs within 15% of wasmtime, so
  the wasmtime numbers stand in for Chrome.

## Rulings

1. **zune-jpeg decodes JPEG tiles, natively and on the web.** It is 1.45x jpeg-decoder and
   pure Rust.
   - libjpeg-turbo could not be measured: its headers are not installed here.
   - Cost if wrong: a faster native path later behind the same tile-source trait.
2. **hayro-jpeg2000 decodes JPEG 2000 tiles.** It is 1.4x to 1.7x the openjp2 port, 4.5x
   pure_jpeg2k, and gives the same pixels.
   - Cost if wrong: Aperio JPEG 2000 slides need a worker pool to stay fluid.
3. **The web build is compiled with wasm SIMD** (`.cargo/config.toml`, target
   wasm32-unknown-unknown). The volume reader (ruzstd) is unchanged by it.
   - Cost if wrong: browsers without wasm SIMD (before 2021 to 2023) cannot run Studio.

## For the slide milestone

- Decode tiles in the worker pool that spike (e) and M1 set up for bricks.
- Measure a real Aperio JPEG 2000 slide (33003, 33005) and a real Aperio JPEG slide (240 x 240
  and 256 x 256 tiles at quality 70), whose tiles are smaller than the SCN tiles here.
- NDPI stores each level as one JPEG with restart markers, not as tiles. Reading a region of it
  means decoding from a restart marker, which zune-jpeg has to be checked for.
