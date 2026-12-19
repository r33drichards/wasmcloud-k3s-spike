#!/bin/sh
set -eu
mkdir -p /data
# Offline mode: WASIX shell forces online_mode=false unless SOULSHALE_ONLINE=1.
# No Mojang account needed to join. EULA acceptance seeded on volume.
[ -f /data/eula.txt ] || printf 'eula=true\n' > /data/eula.txt
if [ ! -f /data/server.properties ]; then
  cat > /data/server.properties <<'PROPS'
online-mode=false
server-port=25565
motd=Soulshale WASIX offline
max-players=20
pause-when-empty-seconds=60
PROPS
fi
exec wasmer run --net --volume /data:/server --env SOULSHALE_DIR=/server /app/soulshale-wasix.wasm
