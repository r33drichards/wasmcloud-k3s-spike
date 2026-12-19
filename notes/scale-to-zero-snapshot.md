# Soulshale scale-to-zero + snapshotting (wasmCloud/k3s)

Date: 2026-12-18. Question: scale Soulshale to 0 when no clients are
connected, and snapshot memory+disk like "Vercel QuickJS Wasm"?

## TL;DR

- **Yes to scale-to-zero, via a wake-on-connect proxy, not via wasmCloud
  idle detection.** `WorkloadDeployment` implements the k8s `/scale`
  subresource and `minReplicas: 0` is supported — but only the workload
  scales to zero; the host group keeps running. There is no built-in
  "TCP connection count = 0, suspend the service" behaviour, and a
  workload at 0 cannot emit the metric that would wake it. Something
  small must always listen on public 25565, answer status pings with an
  "asleep" MOTD without waking, and scale 0→1 on a login handshake.
  That something already exists: **itzg/mc-router**, whose k8s
  autoscaler only scales StatefulSets, but whose **webhook scaler** can
  POST to a tiny scaler service that patches the WorkloadDeployment
  scale subresource. No fork needed.
- **No memory snapshot in wasmCloud.** Wasmtime/wasmCloud has no
  instance checkpoint/restore. The memory-snapshot things that exist
  are: Wasmer WASIX journaling/Instaboot (WASIX only — incompatible
  with a wasip2 component service), vercel-labs/quickjs-wasi (a library
  that snapshots one QuickJS VM's linear memory; host handles/sockets
  don't survive), Wizer (build-time pre-initialisation only), and CRIU
  (native containers, CRI-O only; k3s runs containerd, whose checkpoint
  call is unimplemented). Vercel Sandbox snapshots are **filesystem
  only** (Firecracker disk image), and Fluid compute is instance reuse,
  not snapshotting. So on wasmCloud: **disk state = world PVC (already
  the plan), memory state = thrown away, cold start = Soulshale
  init + world load.** Measure that; it's the whole cost of waking.
- If memory-resume ever matters, it's an argument for the
  WASIX-in-a-container route (Wasmer journal experiment), not
  wasmCloud. Or cooperative in-app checkpointing (serialize loaded
  chunks/entities to the PVC on idle), which is just fast save/load.

## What "scale to zero" means in wasmCloud (two different things)

1. **Invocation components**: stateless `wasi:http` etc. components are
   instantiated per request from a pool and reclaimed after; wasmCloud
   markets this as scale-to-zero density (~12 KiB per idle component,
   ~1–2 ms cold start incl. wake, 42k–163k components per host in
   2.11/2.12 benchmarks). Soulshale is not this shape.
2. **Services**: the long-lived stateful primitive Soulshale needs —
   one pinned instance, `wasi:cli/run`, runs for the workload's
   lifetime, restarts on crash, holds sockets/state. A service does
   **not** idle-suspend. It runs until the workload is scaled/deleted.

Scaling mechanics (operator manual, autoscaling page):

- `WorkloadDeployment` (and `WorkloadReplicaSet` since 2.12) implements
  `/scale`: `kubectl scale workloaddeployment soulshale --replicas=0`,
  HPA, or KEDA all work. Target the deployment, not the replica set.
- Autoscaling changes component instance count on **existing hosts**;
  host group is a separate Deployment. Docs explicitly: "Setting
  `minReplicas: 0` is supported, but only the workload scales to
  zero — the host group keeps running. If you need true zero-cost
  idle, scale the host group separately."
- HPA `Resource`/`Pods` metrics don't apply (components aren't pods);
  use External/Object metrics via Prometheus Adapter or KEDA. Host
  guest metrics exist (`guest.invocation.duration`, guest memory
  gauges) but nothing like "open TCP connections on the service".
- KEDA does the 0↔1 activation + cooldown; HPA alone floors at 1.

Consequence for Soulshale: replicas 0 frees the guest heap/world cache
(the big RAM) and its CPU tick. It does not free the host pod,
operator, NATS, or the k3s node. On your own node that's the right
trade anyway — the node is on regardless; what you save is RAM/CPU
headroom for other worlds/services, and the host is shared.

## Connection-aware wake: the proxy owns 25565

The backend can't wake itself: at replicas 0 nothing listens, and a
metric-based scaler sees a flat 0 forever. The wake signal has to be
in the data path. Minecraft-specific requirements:

- **Status ping must not wake.** Server-list refreshes are constant;
  waking on ping = never asleep. Only a handshake with next-state =
  login should wake. Answer pings while asleep with a MOTD
  ("Asleep — connect to wake").
- **Hold or kick during boot.** Java client gives up after ~30 s.
  Either hold the login (login plugin messages keep it alive) and
  relay once ready, or kick with "waking up, reconnect" while boot
  continues. Hold is nicer if Soulshale boot + world load < ~30 s.
- **Idle timer from last login connection closing** (not last ping),
  e.g. 10 min, then scale to 0. Status pings don't reset it.
- **Abuse**: anyone who can reach 25565 and send a login handshake can
  wake the server (scanner noise, wake-loop DoS). Rate-limit, and use
  an allowlist of player names/IPs for wake permission if the server
  is private. Add wake throttling/crash backoff so a crash-looping
  backend isn't restarted every connect.

Prior art, in order of fit:

- **itzg/mc-router** — routes by handshake hostname, k8s/Docker
  discovery, auto-scale 0↔1, asleep/loading MOTDs, wake-hold
  (`-auto-scale-wake-hold`) and wake-kick, allow/deny wake lists,
  connection rate limiting, Prometheus metrics, PROXY protocol.
  Caveat: native k8s autoscaling scales **StatefulSets only**. For
  wasmCloud use `-auto-scale-webhook-url`: mc-router POSTs scale
  up/down for statically-configured backends; a ~50-line scaler
  service with RBAC to patch `workloaddeployments/scale` does the
  rest. (Or fork mc-router to scale any `/scale` subresource — small
  patch, but webhook avoids owning a fork.)
- **lazymc** (Rust) — same idea for a local process: status handler
  while stopped, hold/kick/forward join methods, graceful stop,
  optional SIGSTOP "frozen" mode (CPU 0 but heap resident — not
  scale-to-zero). Process-manager shape, not k8s; useful reference
  for join handling, not directly deployable here.
- **Infrarust** — proxy with server manager: wake on connect, limbo
  hold with title screen, shutdown after last player + timer, wake
  throttle (1 start/30 s, crash backoff doubling to 10 min). Good
  reference for the backoff policy.
- **zeroscale** — older generic version of the pattern.
- Homelab writeup (lilstrudel) of mc-router + StatefulSet scale-to-zero
  on k8s: confirms pattern, plus two gotchas that apply verbatim here:
  (a) if GitOps (Flux/Argo) declares `spec.replicas`, it fights the
  scaler — leave replicas out of the manifest / ignoreDifferences,
  scaler owns the field; (b) backup tools that discover volumes via
  running pods silently skip sleeping servers — backups must mount
  the PVC directly or snapshot it, not walk pods.

KEDA alternative: ScaledObject min 0 / max 1 on a Prometheus metric of
*pending + active* connections exported by the proxy. Works, but adds
polling latency to wake and a second controller to do what the webhook
does synchronously. Only worth it if KEDA is already in the cluster
for other workloads. Direct webhook patch is simpler and faster.

## Snapshotting: four different things people mean

### 1. Disk/filesystem snapshot — yes, this is the world PVC

- Scale 0/1 doesn't touch the PVC; world persists. That's the main
  mechanism, no snapshot needed for sleep/wake.
- Point-in-time copies: CSI `VolumeSnapshot` if the storage driver
  supports it. k3s default `local-path` provisioner: node-local
  directory, binds pod to that node, **no snapshots, no replication**.
  Longhorn (k3s-supported) adds replicated volumes + CoW snapshots +
  S3 backups, at real ops cost. Middle path for one world: scheduled
  restic/tar backup of the world dir, ideally in the asleep window
  (consistent, no save dance) — but note the PVC is mounted into the
  wasmCloud **host pod** even when the workload is at 0, so an RWO
  backup Job can't mount it concurrently; back up via hostPath on the
  node, RWX, Longhorn snapshot, or scale host group down too.
- **Vercel Sandbox snapshots are exactly this layer**: Firecracker
  microVM, snapshot = compressed copy of the sandbox disk (`.vhs`
  format to S3), restore = new sandbox from that disk. Explicitly
  does **not** capture running processes, connections, or memory;
  taking a snapshot stops the sandbox. Their optimisation post
  (parallel range downloads, parallel decompression, NVMe LRU cache)
  got p75 restore from >40 s to <1 s for 200 MB–few GB disks, and
  "Automatic Persistence" snapshots on stop / restores on resume.
  Lesson for Soulshale: disk restore can be fast; it's world *load*
  into memory that costs, not disk availability — and our PVC never
  leaves the node, so we don't even pay the download.

### 2. Wasm linear-memory snapshot — exists, but not in wasmCloud

- **vercel-labs/quickjs-wasi** (this is presumably the "Vercel QuickJS
  Wasm" reference): QuickJS-ng compiled to Wasm, `snapshot()` captures
  the entire linear memory + `__stack_pointer` + runtime/context
  pointers (pending promises survive), `restore()` overlays the memory
  into a fresh instance and re-links extensions; host callbacks are
  severed and must be re-registered by name. No filesystem/network
  I/O in the package at all. It works because the whole VM state is
  *inside* linear memory and the host surface is re-bindable by name.
  Soulshale's state is not: sockets, file descriptors, async tasks,
  timers, and host-side wasi handles live outside linear memory, so a
  raw memory dump would restore pointers to dead host resources.
  Doing this for Soulshale = designing a cooperative quiesce point
  (no open conns, flush world, serialize in-memory state) — i.e.
  application-level save/load, not a runtime feature.
- **Wizer** (Bytecode Alliance): build-time only. Runs an exported
  `wizer-initialize`, snapshots memory+globals into a new module's
  data segments. Init may not call imports (WASI only with a flag),
  no reference types. Useful to bake static data (registries, recipes,
  terrain tables) into the Soulshale component to cut cold start;
  cannot snapshot a running server.
- **Wasmtime/wasmCloud**: no documented instance checkpoint/restore
  API found. Pooling allocator + CoW memory init make instantiation
  cheap; that's the cold-start story, not resume.

### 3. Wasmer journaling / Instaboot — real memory+disk resume, WASIX only

The closest thing to "snapshot memory+disk" in Wasm:

- Wasmer runtime journals WASIX syscalls, thread stacks (via
  asyncify unwind/rewind), and memory changes to a journal file;
  replaying the journal bootstraps a fresh instance to the
  snapshotted state. CLI (7.3 docs): `--journal` /
  `--journal-writable`, `--snapshot-on` (default: on idle, on exit,
  periodically with `--snapshot-period`, on explicit request; also
  first stdin/environ/**socket listen** — aimed at boot acceleration),
  `--stop-after-snapshot`, journal compaction. Requires the module be
  asyncify-transformed (`wasm-opt --asyncify`).
- **Instaboot** (Wasmer Edge): warm-up HTTP requests run at deploy,
  journal+memory snapshot taken after init, cold starts restore from
  it (claimed 100–200× cold-start reduction; beta). HTTP-request
  shaped; snapshot is of the *initialised* state, refreshed per app
  version / max_age, not a live-server checkpoint you resume players
  into.
- For Soulshale this only applies to the **current WASIX build**
  running under `wasmer run` in a container on k3s — not to a wasip2
  component in wasmCloud. Open questions before believing it:
  asyncify transform on a ~186 MB module (size/perf), tokio threads +
  many sockets under journal replay, listening socket restore,
  clock/random divergence after resume, journal vs world-volume
  double-state (replayed fs writes vs files already on the PVC),
  journal size/growth for a long-lived ticking server, maturity
  (feature-flagged `journal` in wasmer-wasix). Worth a timeboxed
  experiment only if cold-start-from-PVC turns out too slow.

### 4. CRIU / container checkpoint — not on k3s

- Kubernetes container checkpointing (KEP-2008, beta/default since
  1.30) delegates via CRI to CRIU: archive of memory pages, registers,
  FDs, rootfs diff, roughly RSS-sized, secrets in memory recoverable
  from it. **CRI-O is the only runtime implementing it; containerd's
  CRI checkpoint is an unimplemented stub** — and k3s ships containerd.
  There's no restore API either: wrap the archive as an OCI image and
  start a pod from it. Established TCP connections block or complicate
  checkpointing (`--tcp-established`/`--tcp-close`), and checkpointing
  the wasmCloud host pod would capture every workload + host state at
  the wrong granularity, privileged. Dead end here; revisit only if
  containerd implements checkpoint/restore.

### Fluid compute — not a snapshot

Vercel Fluid = in-instance concurrency (many invocations share one
instance, I/O waits overlap) + active-CPU billing + instance reuse
while warm; instances retire/scale to zero when idle (container
functions: SIGTERM after ~5 min no traffic, 30 s grace), and state
that must survive restart belongs in a backing service. Memory/tmp
reuse is a warm-instance optimisation, not persistence across
scale-to-zero. The Soulshale analogue is just "keep 1 warm replica"
— the thing we're trying to avoid paying for — or a short idle
timeout before scaling down.

## Architecture options

### A. mc-router + webhook scaler + WorkloadDeployment 0↔1 (recommended)

```
players ──25565──▶ mc-router (always on, tiny)
                     │  status ping → asleep MOTD (no wake)
                     │  login handshake → webhook scale-up, hold login
                     │  last conn closes → idle timer (10m) → scale-down
                     ▼
              scaler svc ──patch /scale──▶ WorkloadDeployment soulshale
                     ▲                          │ replicas 0 or 1
                     └────── webhook ───────────┘
        backend: wasmCloud service, publish port on cluster-internal
        port (e.g. 25566 via k8s Service to host pod), NOT public 25565
        world: PVC → host pod volume → wasi:filesystem preopen /world
        host group: 1 host pod, shared with other workloads
```

- Public 25565 belongs to the proxy; the published backend port is
  cluster-internal only. This also sidesteps the earlier LB-selector
  pinning problem — proxy dials a Service DNS name.
- Wake latency = scale patch + component instantiate (ms) + Soulshale
  init/world load (dominant, unmeasured) . Hold login up to ~3 min
  with plugin messages, or kick-and-reconnect if boot >30 s.
- Frees guest RAM/CPU at 0; host/operator/NATS stay. Multiple worlds
  share one host and wake independently — this is where it pays.
- Needs: graceful scale-down semantics verified (below), autosave +
  crash-consistent world writes, wake allowlist/rate limit, replicas
  field owned by scaler not GitOps, PROXY protocol or accept
  proxy IP as source (check Soulshale online-mode/auth handling).

### B. A + scale dedicated host group to 0 as well

True zero for guest+host, but wake must scale host group first (pod
schedule, image pull, publish-port bind, PVC attach) then workload —
slower, more failure modes, PVC RWO attach churn. Only if host pod
RAM itself matters or per-tenant isolation demands a dedicated host.
On a single own node: not worth it.

### C. Container-on-k3s StatefulSet + mc-router native autoscale

The proven homelab pattern, no webhook needed (mc-router scales
StatefulSets directly), world PVC, replicas 0↔1. Soulshale as native
or `wasmer run` WASIX in the container. Loses wasmCloud component
story; gains boring maturity and the option to experiment with Wasmer
journaling (option D) in the same shape. Fallback if wasip2 port or
publish-port-on-real-k3s disappoints.

### D. Memory-snapshot resume (research spike, WASIX only)

`wasmer run --journal-writable /world/journal --snapshot-on idle`
(or periodic) in option C's container; on wake, replay journal
instead of cold-booting. Success criteria: resume to accepting
connections materially faster than cold boot, world state consistent
with PVC, no socket/clock weirdness, journal size bounded. Kill it if
asyncify breaks the build or replay re-applies stale fs state.
Cooperative alternative with better ROI: make Soulshale's own
save/load fast (serialize loaded chunks/entities on idle, lazy-load
world on boot, Wizer-bake static data) — benefits every route.

## Open questions / tests before committing

1. **Graceful stop**: what does scaling a WorkloadDeployment to 0 do
   to a running service — signal, grace period, trap? Does Soulshale
   get to save the world? Test with tcp-echo + a stateful toy, then
   design autosave interval + atomic chunk writes assuming abrupt kill.
2. **Cold start budget**: Soulshale init + world load from PVC on the
   target node, p50/p95, vs 30 s client timeout and wake-hold.
3. **Publish port at replicas 0→1**: listener appears/disappears
   cleanly, Service endpoints behaviour, proxy dial retry/backoff.
4. **Host pod volume + RWO PVC**: host restart reschedule, backup
   access while asleep (see §1), local-path node pinning acceptable?
5. **Source IP / online mode** through mc-router (PROXY protocol
   support in Soulshale?) and wake allowlist by username — note
   username isn't authenticated pre-login, so allowlist is
   wake-permission only, not auth.
6. Wasmer journal experiment (option D) only if (2) is too slow.

## Sources (plain URLs)

https://wasmcloud.com/docs/kubernetes-operator/operator-manual/autoscaling/
https://wasmcloud.com/docs/overview/workloads/
https://wasmcloud.com/docs/wash/developer-guide/create-services/
https://wasmcloud.com/docs/overview/hosts/trigger-services/
https://wasmcloud.com/community/2026-10-21-community-meeting/
https://github.com/itzg/mc-router
https://www.lilstrudel.io/blog/minecraft-scale-to-zero
https://deepwiki.com/timvisee/lazymc
https://infrarust.dev/guide/server-management
https://pypi.org/project/zeroscale/0.4.2/
https://docs.wasmer.io/runtime/cli/
https://docs.wasmer.io/edge/learn/instaboot/
https://wasmer.io/posts/announcing-instaboot-instant-cold-starts-for-serverless-apps
https://github.com/vercel-labs/quickjs-wasi
https://vercel.com/changelog/filesystem-snapshots-supported-on-vercel-sandboxes
https://vercel.com/blog/optimizing-vercel-sandbox-snapshots
https://vercel.com/blog/how-ai-gateway-runs-on-fluid-compute
https://docs.rs/crate/wasmtime-wizer/latest
https://mystman.com/blog/the-kubelet-checkpoint-api/
https://idlemodels.com/guides/criu
https://docs.k3s.io/storage/
