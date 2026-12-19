# Railway demo: wasmCloud tcp-echo service (publish 25565) + snapshot-proto,
# single container, no k3s (Railway has no privileged containers).
# Build context: spike root (railway up from ~/workspace/wasmcloud-k3s-spike,
# or set Root Directory accordingly and Dockerfile path railway/Dockerfile).

FROM rust:1-bookworm AS build
RUN rustup target add wasm32-wasip2
WORKDIR /src
COPY tcp-echo/ tcp-echo/
COPY snapshot-proto/ snapshot-proto/
RUN cd tcp-echo && cargo build --workspace --target wasm32-wasip2 --release
RUN cd snapshot-proto && cargo build --release

FROM debian:bookworm-slim
ARG WASH_VERSION=2.14.0
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
# wash binary (verify asset name for the pinned version before first deploy;
# install script hit GitHub API rate limits in the sandbox spike)
RUN curl -fsSL https://wasmcloud.com/install.sh | sh -s -- --version ${WASH_VERSION} \
    || curl -fsSL https://raw.githubusercontent.com/wasmCloud/wasmCloud/main/install.sh | sh
WORKDIR /app
COPY tcp-echo/.wash/ tcp-echo/.wash/
COPY tcp-echo/wit/ tcp-echo/wit/
COPY --from=build /src/tcp-echo/target/wasm32-wasip2/release/http_api.wasm \
     tcp-echo/target/wasm32-wasip2/release/http_api.wasm
COPY --from=build /src/tcp-echo/target/wasm32-wasip2/release/service-leet.wasm \
     tcp-echo/target/wasm32-wasip2/release/service-leet.wasm
COPY --from=build /src/snapshot-proto/target/release/snapshot-proto /usr/local/bin/snapshot-proto
COPY railway/entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh && mkdir -p /data
# HTTP (wash dev) on 8000 -> Railway public domain; TCP publish 25565 ->
# Railway TCP Proxy (assigned external port, not 25565).
EXPOSE 8000 25565
ENTRYPOINT ["/entrypoint.sh"]
