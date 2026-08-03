# syntax=docker/dockerfile:1.7

ARG RUST_VERSION=1.97.1
ARG CELLD_COMMIT=unknown

FROM rust:${RUST_VERSION}-bookworm AS build
ARG TARGETARCH
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN --mount=type=cache,id=celld2-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=celld2-cargo-git,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,id=celld2-target-${TARGETARCH},target=/src/target,sharing=locked \
    mkdir -p /out && \
    cargo build --release --locked -p celld2 && \
    install -m 755 target/release/celld2 /out/celld

FROM debian:bookworm-slim
RUN apt-get update && \
    apt-get install -y --no-install-recommends ca-certificates && \
    rm -rf /var/lib/apt/lists/*
ARG CELLD_COMMIT
LABEL org.opencontainers.image.title="celld2" \
      org.opencontainers.image.revision="${CELLD_COMMIT}"
COPY --from=build /out/celld /usr/local/bin/celld
ENTRYPOINT ["/usr/local/bin/celld"]
