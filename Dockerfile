FROM rust:1.91-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY static ./static
RUN --mount=type=cache,id=disk-monitor-cargo,target=/usr/local/cargo/registry \
    --mount=type=cache,id=disk-monitor-target,target=/build/target \
    cargo test --locked && cargo build --release --locked && cp target/release/disk-monitor /disk-monitor

FROM docker:29-cli AS dockercli
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl systemd coreutils && rm -rf /var/lib/apt/lists/*
COPY --from=dockercli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=dockercli /usr/local/libexec/docker/cli-plugins/docker-buildx /usr/local/libexec/docker/cli-plugins/docker-buildx
COPY --from=build /disk-monitor /usr/local/bin/disk-monitor
COPY --chmod=755 entrypoint.sh /usr/local/bin/entrypoint.sh
ENV DOCKER_CONFIG=/tmp/docker-config
EXPOSE 8000
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD curl -fsS http://localhost:8000/health || exit 1
ENTRYPOINT ["entrypoint.sh"]
