#!/bin/sh
set -eu
mkdir -p /data
# Offline mode: WASIX shell forces online_mode=false unless SOULSHALE_ONLINE=1.
# No Mojang account needed to join. EULA acceptance seeded on volume.
[ -f /data/eula.txt ] || printf 'eula=true\n' > /data/eula.txt
if [ ! -f /data/server.properties ]; then
  cat > /data/server.properties <<'PROPS'
online-mode=false
server-port=25566
motd=Soulshale WASIX offline
max-players=20
pause-when-empty-seconds=60
PROPS
fi
# lmoik: op level 4 (offline UUID), survival default. Op allows
# /gamemode creative|spectator|survival switching in-session.
cat > /data/ops.json <<'OPS'
[{"uuid":"a2400532-9c6b-3a52-bd64-a424df1d9a93","name":"lmoik","level":4,"bypassesPlayerLimit":true}]
OPS
for kv in "gamemode=survival" "force-gamemode=true"; do
  k=${kv%%=*}
  if grep -q "^$k=" /data/server.properties; then sed -i "s/^$k=.*/$kv/" /data/server.properties; else echo "$kv" >> /data/server.properties; fi
done
echo "Seeded ops.json lmoik op4, gamemode=survival force-gamemode=true"
# Pre-seed vanilla cache: WASIX guest cannot do HTTP HEAD/range download of
# Mojang server.jar (unsupported), so it crash-loops on first start with an
# empty volume. Soulshale skips download entirely if either the extracted
# pack (<cache>/vanilla/<sha1>/.complete) or a kept jar
# (<cache>/vanilla/server-<sha1>.jar, SHA-1 checked in-guest) is present.
# Jar is baked into the image at build time (host-side curl); copy onto the
# volume only when the extracted pack is missing. After first boot the pack
# persists on the volume and this is a no-op.
VANILLA_SHA1=61082a6d523bb729ae1e775a0c3c74bdee576c27
if [ ! -f "/data/cache/vanilla/$VANILLA_SHA1/.complete" ] && [ ! -f "/data/cache/vanilla/server-$VANILLA_SHA1.jar" ]; then
  mkdir -p /data/cache/vanilla
  cp /app/vanilla-server.jar "/data/cache/vanilla/server-$VANILLA_SHA1.jar.tmp"
  mv "/data/cache/vanilla/server-$VANILLA_SHA1.jar.tmp" "/data/cache/vanilla/server-$VANILLA_SHA1.jar"
  echo "Seeded vanilla server jar into /data/cache/vanilla (offline extraction, no guest download)"
fi
# Guest binds 25566; supervisor owns 25565, quiesces idle guest into a
# checkpoint envelope on /data, answers status while asleep, wakes on login.
# SOULSHALE_SUPERVISOR=0 = direct guest on 25565 (pre-snapshot behaviour).
for kv in "server-port=25566"; do
  k=${kv%%=*}
  if grep -q "^$k=" /data/server.properties; then sed -i "s/^$k=.*/$kv/" /data/server.properties; else echo "$kv" >> /data/server.properties; fi
done
if [ "${SOULSHALE_SUPERVISOR:-1}" = "0" ]; then
  sed -i "s/^server-port=.*/server-port=25565/" /data/server.properties
  exec wasmer run --net --volume /data:/server --env SOULSHALE_DIR=/server /app/soulshale-wasix.wasm
fi
exec python3 /app/supervisor.py
