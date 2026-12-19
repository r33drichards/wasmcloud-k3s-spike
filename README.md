# wasmCloud on k3s spike

Date: 2026-12-18. Context: Soulshale Minecraft (WASIX, raw TCP 25565, world
filesystem), Codex Astra WASIX app-server (WebSocket, durable volume), Wasmer
Edge TCP/UDP alpha with no Discord reply yet.

## TL;DR verdict

- **Codex-style HTTP/WS app: plausible.** wasmCloud v2 is component-model
  native, HTTP ingress via k8s Service, volumes via wasi:filesystem preopens,
  long-lived "service" primitive. Port is a rewrite from WASIX POSIX-ish to
  WASI 0.2/0.3 components (wasm32-wasip2), not a redeploy.
- **Soulshale Minecraft raw TCP: viable since wasmCloud 2.14.0.**
  Service binds stay loopback-confined virtual, but a declared port can
  `publish:` a real host port spliced into the service listener
  (port 25565 publish 25565). TCP only — UDP cannot publish, so no
  external Bedrock. Verified locally 2026-12-18 (below). Remaining work
  is the wasip2 port, not ingress.
- **k3s itself is the easy part.** Official k3s path, Helm chart
  oci://ghcr.io/wasmcloud/charts/runtime-operator v2.14.0, bundled NATS,
  3 host pods by default.

## Hands-on done in sandbox (2026-12-18)

- wash 2.14.0 installed to ~/.wash/bin/wash (install script hit GitHub API
  rate limit; binary fetched via authenticated `gh release download`).
- `wash new` templates/http-hello-world -> hello/ ; `wash build` OK,
  375K component, wasm32-wasip2, ~51s.
- `wash new` templates/service-tcp -> tcp-echo/ (service-leet TCP listener
  0.0.0.0:7777 + http-api proxy component); `wash build` OK (349K + 175K).
- `wash dev` in tcp-echo: HTTP on 127.0.0.1:8000 served UI; host provides
  wasi:sockets@0.2.0, wasi:http 0.2+0.3, filesystem, messaging, nats.
  Note host memory pool reservation logged 3.9TiB virtual, guest heap 4GiB
  default — tune on small nodes.
- **Publish test 2026-12-18:** tcp-echo/.wash/config.yaml
  `dev.service_ports: [{name: leet, port: 7777, publish: 25565}]`,
  wash dev log `published port addr=127.0.0.1:25565 target=127.0.0.1:7777`,
  external `printf 'Hello World\n' | nc 127.0.0.1 25565` -> `H3110 W0r1d`.
  wash dev publishing is loopback-only, no flag; wash host needs
  --publish-ports, k8s chart networking.publishPorts +
  operator.publishedPortRanges grant (k3s/values.yaml).
- Not done: k3s install in sandbox (memory ~300MiB available at check,
  container/systemd constraints, direct TCP denied). Manifests below are
  ready for a real node/VM.

## Architecture (v2, Dec 2026)

- Monorepo wasmCloud/wasmCloud, CNCF Incubating. wash CLI + wash-runtime
  (Wasmtime wrapper, plugin capability model) + runtime-operator (k8s
  operator, CRDs Host/Workload/WorkloadDeployment/WorkloadReplicaSet/
  WorkloadDaemonSet/Artifact) + NATS JetStream control plane.
- Workload = stateless components (invocation-based, wasi:http handler etc)
  + optional single long-lived **service** (wasi:cli/run, stateful,
  TCP listener on virtual loopback, restarts on crash).
- HTTP routing: operator manages EndpointSlice for a user k8s Service ->
  host pods. Runtime Gateway deprecated since 2.0.3.
- Components: WASI 0.2 component model today (templates pin wasi 0.2.x,
  wasip2 1.0.3+wasi-0.2.9 in build); wasi:http/handler@0.3 and
  wasi:sockets@0.3 appearing in host plugins — P3 async/cooperative threads
  is the direction, not yet the default template target.
- Deny-by-default capabilities declared in WIT world; host plugins for
  wasi:keyvalue, wasi:blobstore (NATS JetStream default, filesystem in dev),
  wasi:config, logging, messaging, secrets.
- Filesystem: wasi:filesystem preopens from k8s volumes; hostPath volumes
  gated by runtime.hostGroups[].hostPaths.allowed since 2.11; chart
  hostGroups volumes/volumeMounts/ports passthrough since 2.4. PVC into host
  pod + preopen into component is the persistent-world pattern — but pin
  workload to hostgroup/node or use RWX, replicas=1 for a world.
- Sockets policy: outbound TCP allowed per allowedHosts (enforce since
  2.11), DNS deny-by-default (allowedIpNameLookups), inbound quota,
  host loopback only via host.wasmcloud.internal + --allow-host-loopback.

## Fit: Soulshale

Needs: external raw TCP listen 25565 long-lived, many concurrent conns,
threads/async, world filesystem (large, mmap-ish patterns?), UDP for
Bedrock, online-mode auth outbound HTTPS.
- Service primitive matches long-lived + listen shape, wstd spawn per conn.
- External raw TCP ingress: **publish port 25565** (2.14+, verified
  locally). UDP cannot publish — Bedrock external blocked.
- Threads: single-threaded async (wstd/Tokio current_thread), cooperative
  P3 direction; no OS threads. Soulshale tick/worldgen must fit one
  core + async conns; CPU-heavy chunk gen blocks conns — measure.
- Filesystem: PVC -> host pod volume -> wasi:filesystem preopen /world,
  replicas=1, pin hostgroup/node, RWX if multi-node. Check fsync/rename/
  locking, large file, mmap absence.
- Port: soulshale-wasix shell uses WASIX std sockets/tokio; component port
  means wasip2 + wstd async or wasi:sockets bindings, no std::net listen
  on real interface, filesystem via preopens (std fs works over wasi fs in
  Rust wasip2 for basic ops; check rename/fsync/locking semantics).
- 186MB debug wasm vs components KB-low MB norm; OCI component push of
  that size untested, host memory guard may bite.

## Fit: Codex Astra

Needs: WS server long-lived, outbound HTTPS/MCP, durable thread store,
QuickJS guest, webhook receiver.
- HTTP ingress + service for WS state plausible; wasi:http 0.3 handler.
- Same WASIX->wasip2 rewrite; QuickJS/mcp-js-runtime is WASIX-oriented,
  component embedding unproven.
- Volume preopen for /data equivalent works in principle.

## Evaluation matrix

See notes/evaluation.md.

## Go / no-go criteria

Go (k3s + wasmCloud for component workloads) if hello + tcp-echo deploy on
real k3s, HTTP via NodePort works, volume preopen persists across host pod
restart, resource use fits node.
Go Soulshale spike: wasip2 service port + publish 25565 on real k3s,
status ping + join test, world PVC persistence. Fallback WASIX/native
container on same k3s.

## Next steps

1. Real node/VM: k3s install, helm install (k3s/values.yaml), deploy
   manifests/hello.yaml, curl NodePort.
2. Push tcp-echo components to ghcr (wash oci push), deploy, verify HTTP
   proxy -> service loopback; confirm external TCP to 7777 impossible.
3. Volume test: PVC + hostGroups volume + WorkloadDeployment preopen,
   write/read across pod restart.
4. Deploy manifests/soulshale.yaml (tcp-echo service first, publish
   25565), external nc/status-ping from off-node; verify operator
   publishedPortRanges + host pod selector labels.
5. Decide Soulshale host: container-on-k3s now vs wait Wasmer TCP.

## Sources (plain URLs)

https://github.com/wasmCloud/wasmCloud
https://wasmcloud.com/docs/kubernetes-operator/
https://wasmcloud.com/docs/quickstart/deploy-a-webassembly-workload/?k3s-env=k3s
https://wasmcloud.com/docs/overview/workloads/services/
https://wasmcloud.com/docs/wash/developer-guide/network-access-and-socket-isolation/
https://wasmcloud.com/docs/kubernetes-operator/operator-manual/filesystems-and-volumes/
https://wasmcloud.com/docs/examples/
