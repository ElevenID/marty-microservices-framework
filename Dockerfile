# syntax=docker/dockerfile:1.7@sha256:a57df69d0ea827fb7266491f2813635de6f17269be881f696fbfdf2d83dda33e
FROM scratch AS rust-toolchain
ADD --checksum=sha256:8426a3d170a5879f5682f5fbdd024a1779b3951e7baba685af2d6dc32a6dfc15 https://static.rust-lang.org/dist/rustc-1.95.0-x86_64-unknown-linux-gnu.tar.xz /rustc.tar.xz
ADD --checksum=sha256:e74edd2cf7d0f1f1383b4f00eb90c843750bc489e2ccf7214e6476678a907425 https://static.rust-lang.org/dist/cargo-1.95.0-x86_64-unknown-linux-gnu.tar.xz /cargo.tar.xz
ADD --checksum=sha256:047ea7098803d3500fa1072e9cee5392697e21525559e4458128a2bf874aa382 https://static.rust-lang.org/dist/rust-std-1.95.0-x86_64-unknown-linux-gnu.tar.xz /rust-std.tar.xz

FROM ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd AS build

RUN apt-get --error-on=any update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates gcc libc6-dev make pkg-config xz-utils \
    && rm -rf /var/lib/apt/lists/*

RUN --mount=type=bind,from=rust-toolchain,target=/archives,readonly \
    set -eu; \
    for component in rustc cargo rust-std; do \
        mkdir -p /tmp/rust-component; \
        tar -xJf "/archives/$component.tar.xz" -C /tmp/rust-component --strip-components=1; \
        /tmp/rust-component/install.sh --prefix=/usr/local --disable-ldconfig; \
        rm -rf /tmp/rust-component; \
    done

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
