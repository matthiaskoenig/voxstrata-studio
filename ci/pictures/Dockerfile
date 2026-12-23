# The machine the tests' pictures are made and compared on: one Ubuntu and one Mesa (lavapipe),
# the same for CI and for whoever makes the pictures again (`cargo xtask pictures`). A software
# rasterizer of another version rounds an edge the other way here and there, which a limit on
# the pixels which may differ can only guess at; with the rasterizer pinned the pictures are
# the same to the pixel, and a difference is a change of Studio.
#
# To move to a newer Mesa: change the base image's digest and the snapshot's time together,
# make the pictures again (`cargo xtask pictures --update`), and look at each which changed.
FROM ubuntu@sha256:541f4bc68ba6724c7bbf055e3f8e9fd1be134f690a5521a22e7904249ed82f09

# The time of Ubuntu's archive the packages are taken at (https://snapshot.ubuntu.com).
ARG SNAPSHOT=20261220T000000Z
# The toolchain of rust-toolchain.toml.
ARG RUST=1.100.1

ENV DEBIAN_FRONTEND=noninteractive
# (the snapshots are served over https: the certificates first, from the image's own lists)
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && apt-get update --snapshot "$SNAPSHOT" \
    && apt-get install -y --no-install-recommends --snapshot "$SNAPSHOT" \
        build-essential curl ffmpeg git mesa-vulkan-drivers pkg-config \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
# (all of rust-toolchain.toml, so that nothing is installed when the tests run, as another user)
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST" \
        --component rustfmt,clippy --target wasm32-unknown-unknown \
    && chmod -R a+rX /opt/rustup /opt/cargo

# The tests draw on lavapipe and compare their pictures, strictly: this is the rasterizer the
# snapshots are made on (crates/voxstrata-ui/tests/picture/mod.rs, Limit::PINNED).
ENV WGPU_ADAPTER_NAME=llvmpipe VOXSTRATA_GOLDEN=compare VOXSTRATA_PICTURES=pinned CARGO_TERM_COLOR=always
WORKDIR /src
