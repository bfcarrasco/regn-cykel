# syntax=docker/dockerfile:1.7
# Regn·cykel: Rust-server (musl, statisk) + Leptos/WASM-frontend. Slut-image: FROM scratch (kun én binær).
ARG RUST=1.99

# ---------- 1) Frontend: Leptos -> WASM med Trunk (wasm-bindgen + wasm-opt hentes automatisk) ----------
FROM rust:${RUST}-slim AS web
ARG TRUNK=0.22.0
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/* \
 && curl -sSfL "https://github.com/trunk-rs/trunk/releases/download/v${TRUNK}/trunk-$(uname -m)-unknown-linux-gnu.tar.gz" | tar -xz -C /usr/local/bin \
 && rustup target add wasm32-unknown-unknown
WORKDIR /app
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    --mount=type=cache,target=/root/.cache/trunk \
    cd crates/web && trunk build --release

# ---------- 2) Server: cargo-chef cacher afhængigheder mellem deploys ----------
FROM rust:${RUST}-alpine AS chef
RUN apk add --no-cache musl-dev gcc && cargo install cargo-chef --locked
WORKDIR /app

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
# Bygges på samme maskine som den kører på -> brug alle CPU-instruktioner (AVX2 m.m.)
ENV RUSTFLAGS="-C target-cpu=native"
COPY --from=planner /app/recipe.json recipe.json
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo chef cook --release -p regn-server --recipe-path recipe.json
COPY . .
COPY --from=web /app/crates/web/dist crates/web/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo build --release -p regn-server && cp target/release/regn-server /regn-server

# ---------- 3) Slut-image: kun binæren (HTTPS-rodcertifikater og frontend er indlejret) ----------
FROM scratch
COPY --from=builder /regn-server /regn-server
ENV PORT=3000
EXPOSE 3000
USER 65534:65534
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s CMD ["/regn-server", "healthcheck"]
ENTRYPOINT ["/regn-server"]

