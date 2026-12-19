FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl xz-utils && rm -rf /var/lib/apt/lists/*
# Wasmer runtime
RUN curl -fsSL https://get.wasmer.io | sh -s -- v7.6.0 || curl -fsSL https://get.wasmer.io | sh
ENV PATH="/root/.wasmer/bin:${PATH}"
ARG WASM_URL=https://github.com/r33drichards/wasmcloud-k3s-spike/releases/download/soulshale-wasix-v1/soulshale-wasix.wasm
RUN mkdir -p /app /data && curl -fsSL -o /app/soulshale-wasix.wasm "$WASM_URL" && ls -lh /app
COPY railway-soulshale/entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh
EXPOSE 25565
ENTRYPOINT ["/entrypoint.sh"]
