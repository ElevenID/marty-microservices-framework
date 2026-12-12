FROM rust:1.95-bookworm@sha256:6258907abe69656e41cd992e0b705cdcfabcbbe3db374f92ed2d47121282d4a1 AS official-rust
FROM ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd AS build

RUN apt-get --error-on=any update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates gcc libc6-dev make pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY --from=official-rust /usr/local/rustup /usr/local/rustup
COPY --from=official-rust /usr/local/cargo/bin /usr/local/cargo/bin
ENV CARGO_HOME=/usr/local/cargo RUSTUP_HOME=/usr/local/rustup
ENV PATH=/usr/local/cargo/bin:$PATH

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --locked --release -p mmf-services --bin identity-service

FROM ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd

RUN apt-get --error-on=any update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && usermod --login appuser --home /home/appuser --move-home ubuntu \
    && groupmod --new-name appuser ubuntu

COPY --from=build /src/target/release/identity-service /usr/local/bin/identity-service

ENV MMF_BIND=0.0.0.0:8000
EXPOSE 8000
USER appuser

HEALTHCHECK --interval=30s --timeout=3s --start-period=30s --retries=3 \
    CMD curl --fail --silent http://localhost:8000/health >/dev/null || exit 1

ENTRYPOINT ["/usr/local/bin/identity-service"]
