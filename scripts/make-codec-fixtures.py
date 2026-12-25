# /// script
# requires-python = ">=3.10"
# dependencies = ["numcodecs==0.15.1", "numpy"]
# ///
"""The chunks of the codec tests, compressed by numcodecs (the reference the slide data was
written with): each case is a raw input (`<case>.raw`) and its bytes compressed (`<case>.bin`),
in crates/voxstrata-io/tests/data/codecs/. The decoders of voxstrata-io must give the input back.

Usage: uv run scripts/make-codec-fixtures.py
"""

from pathlib import Path

import numcodecs
import numpy as np

OUT = Path(__file__).resolve().parent.parent / "crates/voxstrata-io/tests/data/codecs"


def pixels(n: int, dtype: str) -> np.ndarray:
    """Something like a slide's row of pixels: smooth, with a little texture, deterministic."""
    i = np.arange(n, dtype=np.float64)
    top = 255 if dtype == "u1" else 65535
    values = top * (0.5 + 0.4 * np.sin(i / 37.0)) + (i % 7) * (top // 255)
    return np.clip(values, 0, top).astype(dtype)


def noise(n: int) -> np.ndarray:
    """Bytes no compressor shrinks: blosc keeps them as they are (its memcpy flag)."""
    return np.random.default_rng(7).integers(0, 256, n, dtype=np.uint8)


CASES = {
    # the slide data's: lz4, byte shuffle, one byte a pixel, one block
    "blosc-lz4-shuffle-u1": (numcodecs.Blosc("lz4", 5, numcodecs.Blosc.SHUFFLE), pixels(5000, "u1")),
    # several blocks, the last one short, two bytes a pixel: split into a stream per byte
    "blosc-lz4-shuffle-u2-blocks": (
        numcodecs.Blosc("lz4", 5, numcodecs.Blosc.SHUFFLE, blocksize=4096),
        pixels(10001, "<u2"),
    ),
    "blosc-zstd-bitshuffle-u2": (
        numcodecs.Blosc("zstd", 3, numcodecs.Blosc.BITSHUFFLE, blocksize=8192),
        pixels(9000, "<u2"),
    ),
    "blosc-zstd-bitshuffle-u1": (
        numcodecs.Blosc("zstd", 3, numcodecs.Blosc.BITSHUFFLE),
        pixels(3001, "u1"),
    ),
    "blosc-zlib-noshuffle-u1": (
        numcodecs.Blosc("zlib", 5, numcodecs.Blosc.NOSHUFFLE, blocksize=2048),
        pixels(7000, "u1"),
    ),
    "blosc-lz4hc-shuffle-u2": (
        numcodecs.Blosc("lz4hc", 9, numcodecs.Blosc.SHUFFLE),
        pixels(6000, "<u2"),
    ),
    "blosc-memcpy": (numcodecs.Blosc("lz4", 5, numcodecs.Blosc.SHUFFLE), noise(3000)),
    "zlib": (numcodecs.Zlib(5), pixels(5000, "u1")),
    "gzip": (numcodecs.GZip(5), pixels(5000, "u1")),
    "zstd": (numcodecs.Zstd(3), pixels(5000, "u1")),
}

if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    for name, (codec, data) in CASES.items():
        raw = data.tobytes()
        (OUT / f"{name}.raw").write_bytes(raw)
        (OUT / f"{name}.bin").write_bytes(bytes(codec.encode(raw if codec.codec_id != "blosc" else data)))
        print(f"{name}: {len(raw)} -> {(OUT / f'{name}.bin').stat().st_size} bytes")
