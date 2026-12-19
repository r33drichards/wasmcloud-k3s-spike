# Railway deploy + fully scale to 0? (snapshot/wasmCloud Soulshale)

Date: 2026-12-18. Scaffold: ../railway/ (Dockerfile, entrypoint.sh,
railway.toml checklist). Nothing deployed; no paid resources created.

## Verdict

**Compute: yes, effectively scale-to-zero. Literal $0 / true zero: no.**

- Railway Serverless (formerly App Sleeping): enable per service +
  redeploy. Sleeps after 5-10 min with **no outbound traffic** (sampled;
  NTP/telemetry/DB pools/private-network chatter keep it awake). While
  asleep: no compute charge. Still holds an infrastructure slot and is
  de-prioritised; remote cases may need a rebuild to revive.
- Wake: inbound traffic from internet or private network. Docs say
  "first request"; community Minecraft templates prove **TCP proxy
  connections wake it** (serverless Minecraft template; a Dec 2026
  template test: slept ~15 min after last connection, next connection
  woke it, answered ~45 s, same world from volume).
- First-join UX is the catch: first connection may time out / 502
  while waking. Fixes, in order:
  1. In-container wake-hold proxy (template pattern): Railway wakes
     the container on the TCP connection, proxy holds the login until
     the backend is ready. Single service, still fully sleeps.
  2. Kick-and-reconnect ("waking, rejoin in 30 s").
  3. Separate always-on mc-router service: asleep MOTD, status ping
     doesn't wake, login wakes backend via private network. Better
     UX, but that service never sleeps (~256 MB RAM ≈ $2.50/mo +
     CPU), so not *fully* zero. Also its outbound/private traffic
     must not keep the backend awake.
- Status pings wake a single-service setup (inbound + outbound
  response). Server-list refreshes/scanners can keep it awake or
  wake-loop it. No asleep MOTD without an always-on proxy. This is
  the main behavioural regression vs mc-router-on-k3s.
- Graceful sleep: docs don't promise a save hook / SIGTERM grace for
  sleeping. Assume abrupt stop: autosave world + snapshot on idle
  timer inside the app *before* Railway's 5-10 min outbound silence
  window closes, crash-consistent writes, snapshot = disposable
  cache on the volume, world authoritative (per snapshot design).

## TCP / ports

- TCP Proxy: one per service instance; internal port 25565 (wasmCloud
  service publish port) -> Railway-generated domain + **assigned
  external port** (e.g. shuttle.proxy.rlwy.net:15140). Cannot choose
  25565 externally. Custom domain replaces hostname only; players use
  host:assigned-port or DNS SRV _minecraft._tcp.
- No original client IP through TCP proxy (staff statement) — affects
  IP allowlists/online-mode assumptions; wake allowlist by username
  only, unauthenticated pre-login.
- UDP: no UDP proxy documented. Bedrock blocked, same as wasmCloud
  publish.
- HTTP public domain + TCP proxy can coexist on one service (wash dev
  HTTP 8000 for demo/health, TCP 25565 for game).

## Volume / snapshot persistence

- One volume per service, no replicas with a volume, redeploy has a
  downtime gap (single mounter). Mount /data: world + snapshot
  envelope. Survives sleep/wake/redeploy. Backups opt-in, restore
  only same project/environment — export separately for real backup.
- Sizes: Free/Trial 0.5 GB, Hobby 5 GB, Pro 50 GB default (to 1 TB).
  $0.15/GB-mo on used storage. 3k read/write IOPS.
- Snapshot restore on wake = read envelope from volume, cold-load
  fallback on mismatch/corrupt. Memory snapshot does not survive
  Railway sleep by itself — it must be persisted to the volume at
  quiesce, exactly the cooperative checkpoint design.

## k3s / wasmCloud shape on Railway

- **k3s single-node on Railway: infeasible.** No privileged
  containers, no CAP_SYS_ADMIN/CAP_NET_ADMIN, no docker.sock /
  Docker-in-Docker, no host mounts. k3s needs privileged cgroup/mount
  control. Don't attempt.
- wasmCloud operator path also out (needs k8s API). `wash host`
  alone needs a NATS scheduler + control plane to schedule workloads.
- Single-container options:
  1. Demo: `wash dev` in the container (scaffold here). Dev-grade:
     file watching/rebuild semantics, loopback publish spliced to
     container 25565, HTTP 8000. Fine to prove sleep/wake/TCP/volume.
  2. Production: custom embedded `wash-runtime` host binary running
     the Soulshale service + snapshot quiesce/restore + wake-hold
     proxy, one process. This is the real deployable.
  3. WASIX/native Soulshale binary in container (no wasmCloud):
     simplest, loses component story.
- Outbound silence discipline: disable telemetry, NTP-ish chatter,
  NATS heartbeats, connection pools. A wasmCloud host with NATS
  control plane would never sleep — another reason single-container
  embedded host only.

## Cost (Dec 2026 list)

- Robert already on Pro workspace: $20/mo floor sunk, includes $20
  usage. Marginal idle cost of this service asleep ≈ volume only
  (e.g. 10 GB used = $1.50/mo) + egress $0.05/GB when playing.
- Awake: $20/vCPU-mo + $10/GB-mo metered per second of actual use.
  1 vCPU / 2 GB held 24/7 ≈ $40/mo; a few hours/day ≈ $5-10/mo.
  Hobby $5 floor but 5 GB volume cap — world size decides.
- Always-on mc-router add-on ≈ $2.50-5/mo and breaks full zero.

## Deploy steps (when approved; creates paid usage)

1. New service in existing Pro project from spike repo/dir,
   Dockerfile railway/Dockerfile (verify wash install asset for
   2.14.0 first — sandbox install script hit GitHub rate limits).
2. Volume -> /data. Variables: PORT=8000 if HTTP domain wanted.
3. Networking: TCP Proxy internal port 25565; note assigned
   domain:port. Optional HTTP domain -> 8000.
4. Settings -> Deploy -> Serverless ON, then redeploy (setting only
   applies to newly created containers).
5. Test: nc assigned endpoint (leet echo), idle 10+ min, confirm
   sleep in metrics/logs, reconnect and time wake + first-join
   behaviour, check /data snapshot/world persists, confirm no
   outbound traffic keeps it awake.
6. Config as Code railway.toml is deprecated for new services;
   dashboard or IaC (.railway/railway.ts, railway config apply).

## Sources (plain URLs)

https://docs.railway.com/deployments/serverless
https://docs.railway.com/networking/tcp-proxy
https://docs.railway.com/volumes/reference
https://docs.railway.com/pricing/plans
https://railway.com/deploy/minecraft-server-support-for-serverless--serverless-minecraft-server
https://dev.to/talha_ramzan_3878156fea8c/host-a-pterodactyl-20-panel-and-a-minecraft-server-on-railway-that-sleeps-when-nobody-plays-51he
https://station.railway.com/questions/railway-container-runtime-security-contr-4b9220b5
https://station.railway.com/feedback/allow-services-to-be-run-in-privileged-m-8c66b22b
