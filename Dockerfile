# syntax=docker/dockerfile:1
#
# CtrlBench container images.
#
#   docker build -t ctrlbench .                  # default: runtime image
#   docker build --target gui-test -t cb-gui .   # adds Xvfb GUI smoke test
#   docker build --target builder -t cb-build .  # build env with toolchain
#
# `docker run ctrlbench` executes `ctrlbench --selftest`, which validates
# pad detection and the HID thread headlessly (no display needed).

# ---------------------------------------------------------------------------
FROM debian:bookworm-slim AS builder

ENV DEBIAN_FRONTEND=noninteractive

# curl/ca-certificates are only needed once, to bootstrap rustup.
RUN apt-get update \
    && apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH

RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --default-toolchain stable --profile minimal

# System build deps come from the project's own install script so the
# Dockerfile and docs never drift apart.
COPY scripts/install-deps.sh /usr/local/bin/install-deps.sh
RUN install-deps.sh --build

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN cargo build --release --locked

# ---------------------------------------------------------------------------
# Shared runtime dependency layer.
FROM debian:bookworm-slim AS runtime-deps

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY scripts/install-deps.sh /usr/local/bin/install-deps.sh
RUN install-deps.sh --runtime

# ---------------------------------------------------------------------------
# Optional target: proves the GUI actually starts under Xvfb. The app runs
# until killed; timeout's 124 exit means it stayed up the full 15 s without
# panicking, which is the pass condition.
FROM runtime-deps AS gui-test

RUN apt-get update \
    && apt-get install -y --no-install-recommends xvfb xauth \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /src/target/release/ctrlbench /usr/local/bin/ctrlbench
RUN timeout 15 xvfb-run -a ctrlbench; test $? -eq 124

ENTRYPOINT ["ctrlbench"]
CMD ["--selftest"]

# ---------------------------------------------------------------------------
# Default target: lean runtime image.
FROM runtime-deps AS runtime

COPY --from=builder /src/target/release/ctrlbench /usr/local/bin/ctrlbench

# No display in a container; --selftest validates detection + HID headless.
ENTRYPOINT ["ctrlbench"]
CMD ["--selftest"]
