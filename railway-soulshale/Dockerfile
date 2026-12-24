FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl xz-utils python3 && rm -rf /var/lib/apt/lists/*
# Wasmer runtime
RUN curl -fsSL https://get.wasmer.io | sh -s -- v7.6.0 || curl -fsSL https://get.wasmer.io | sh
ENV PATH="/root/.wasmer/bin:${PATH}"
ARG WASM_URL=https://github.com/r33drichards/wasmcloud-k3s-spike/releases/download/soulshale-wasix-v2/soulshale-wasix.wasm
RUN mkdir -p /app /data && curl -fsSL -o /app/soulshale-wasix.wasm "$WASM_URL" && ls -lh /app
# Vanilla server jar (Minecraft 26.4, pinned SHA-1) baked in host-side:
# WASIX guest cannot HEAD/range-download it, entrypoint seeds it onto the
# volume cache so Soulshale extracts offline. Mojang content is fetched
# from Mojang at image build, not redistributed in this repo.
ARG VANILLA_SHA1=61082a6d523bb729ae1e775a0c3c74bdee576c27
RUN curl -fsSL -o /app/vanilla-server.jar "https://piston-data.mojang.com/v1/objects/$VANILLA_SHA1/server.jar" \
 && echo "$VANILLA_SHA1  /app/vanilla-server.jar" | sha1sum -c - \
 && ls -lh /app/vanilla-server.jar
COPY railway-soulshale/entrypoint.sh /entrypoint.sh
COPY railway-soulshale/supervisor.py /app/supervisor.py
RUN chmod +x /entrypoint.sh
EXPOSE 25565
ENTRYPOINT ["/entrypoint.sh"]
