#!/bin/sh
set -eu
# Volume mount (Railway volume -> /data): world + snapshot live here.
# Snapshot demo once at boot: proves restore path against the volume.
mkdir -p /data
snapshot-proto || true
# wash dev is the single-container host (demo grade). Production path is an
# embedded wash-runtime host; wash host alone needs a NATS scheduler +
# operator, and k3s cannot run on Railway (no privileged containers).
# dev.address / service_ports publish come from tcp-echo/.wash/config.yaml
# (publish 25565). Keep outbound traffic silent when idle or Railway
# Serverless will never sleep the service (sleep = 5-10 min no outbound).
cd /app/tcp-echo
# Bind HTTP on all interfaces for Railway public networking (local spike
# config defaults to loopback). Idempotent.
grep -q 'address:' .wash/config.yaml || \
  sed -i 's/^dev:/dev:\n  address: "0.0.0.0:8000"/' .wash/config.yaml
exec wash dev --non-interactive
