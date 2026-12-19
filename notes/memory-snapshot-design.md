# Implementing memory snapshot for Soulshale (quickjs-wasi style)

Date: 2026-12-18. Spike: design + prototype. Astra design input
incorporated (WS turn on fresh thread 01a28cc5, 2026-12-18 23:35 PST).

## TL;DR

- **Prototype proven at core-module level**: Wasmtime host snapshots
  linear memory (incl. grown pages), restores into a fresh instance,
  heap state continues bit-identically. See `../snapshot-proto/`
  (`cargo run`, wasmtime 36). Two gaps demonstrated in the same run:
  mutable **globals are not restored** by a memory overlay
  (ticks 1000 → 0 while heap counter survived), and **externref table
  entries (host objects) are lost** (null after restore). Those two
  gaps are the whole design problem for Soulshale.
- **Astra's recommendation, which this spike agrees with**: cooperative
  in-app checkpointing first, wasmCloud unmodified; raw memory
  snapshot as a separate optimization experiment under a restricted
  ABI. Forking the wasmCloud host is the worst option (6–12+ weeks,
  permanent fork tax) unless the change is upstreamable.
- Memory snapshot only pays if guest init/world-load dominates wake
  latency. **Measure cold-start phases first** (Astra's first spike):
  pod schedule, compile/instantiate, registry init, world load,
  listener ready. If scheduling dominates, snapshot buys nothing.

## Why quickjs-wasi works and Soulshale is harder

quickjs-wasi snapshots linear memory + `__stack_pointer` +
runtime/context pointers; pending promises survive because the whole
VM state is inside linear memory and the host surface is re-bindable
by name (host callbacks re-registered). No filesystem/network in the
guest at all.

Soulshale state split:

| State | Where | Snapshot survives? |
|---|---|---|
| Loaded chunks, entities, registries, heap | linear memory | yes, if quiesced |
| Tick counter, RNG, stack pointer, allocator metadata in globals | Wasm globals | only if host snapshots/restores each mutable global (exported) or guest checkpoint export serializes them |
| Tokio tasks | heap allocations + **wakers/reactor registrations in host** | heap yes, wakers no — tasks never wake |
| WASI resources: fds, pollables, streams, sockets, clocks | host resource table; guest holds numeric handles | no — restored handles point at dead/absent resources |
| Execution stack / suspended async continuations | Wasmtime host stacks, outside linear memory | no |
| Tables (funcref/externref), multiple memories, component resource tables | host/instance | funcref reconstructible if static; externref no |
| World on PVC | disk | separate; must be generation-consistent with snapshot |

Astra: "A tick boundary is a good application checkpoint, but not
necessarily a valid Wasm execution checkpoint." Memory+globals works
only under a deliberately restricted ABI: guest execution fully
returned to host, no outstanding host calls, runtime resources
destroyed, tables static/reconstructed, identical module, explicit
reinitialization on restore.

## Options

### 1. Cooperative in-app checkpoint (recommended, 1–3 weeks est.)

Soulshale exports, host/wasmCloud unchanged:

```
quiesce()      stop admission, finish tick, drain async work
checkpoint()   persist hot state (loaded chunks/entities/scheduled
               updates/RNG/tick) versioned, atomic vs world generation
shutdown()     release runtime resources, return to host
restore(blob)  reconstruct application state
resume()       fresh tokio executor, timers, listener
```

- World PVC authoritative; hot checkpoint is a cache. Corrupt/
  incompatible checkpoint → discard, cold-load world. Never two pods
  restoring same writable world.
- Persist remaining timer durations, not absolute monotonic stamps;
  decide explicitly whether offline time advances gameplay.
- Works on every route (wasmCloud, WASIX container, native), benefits
  crash recovery too, no fork. This is "fast save/load", and most of
  the wake-latency win if world load dominates.
- Combine with Wizer-baked static data (registries/recipes) to cut
  init. Wizer is build-time only, not runtime checkpoint.

### 2. Custom Wasmtime host, restricted snapshot ABI (3–6 weeks est.)

Own the host (container on k3s, not wasmCloud): guest is a core
module or component with a snapshot contract.

- Snapshot point: after guest `quiesce()` export returns. Host copies
  memory (sparse/dirty-page diff vs baseline to bound size — Soulshale
  heap likely 100s of MB; full copy to PVC each sleep is seconds of
  I/O, maybe still fine at sleep time, restore read is the wake cost),
  mutable globals via exported globals `Global::get/set`, memory size.
- Restore: fresh instance, grow memory, overlay bytes, set globals,
  call `resume()` export which rebuilds tokio executor, reopens files,
  rebinds listener, re-registers timers. Guest must treat every
  pre-snapshot handle/waker as dead — i.e. snapshot ABI is still
  cooperative; host just avoids re-serializing heap state.
- Constraints: exact artifact hash + engine config + memory layout;
  same binary only; snapshot invalidated on deploy. Component-model
  version is harder: resource tables, canonical ABI state, multiple
  memories — core-module/WASIX shape is the tractable one, which
  points back to WASIX-in-container, not wasmCloud service.
- Asyncify unnecessary if checkpoint boundary is cooperative; it
  doesn't solve host-resource restoration anyway (Astra).

### 3. wasmCloud host fork (6–12+ weeks, avoid)

Snapshot inside wasmCloud host: access to store/instance internals,
but component resource tables + trigger-service supervision +
operator lifecycle all interact; permanent rebase tax against a fast
moving v2; only sane if upstreamable as a feature (checkpoint API
proposal to wasmCloud/Wasmtime — long timeline, uncertain).
Wasmtime itself has no instance checkpoint/restore API today;
pooling/CoW instantiation is its cold-start story.

### 4. Wasmer WASIX journaling (1–2 week feasibility spike)

Existing memory+syscall journal replay, asyncify-transformed module,
`--journal-writable --snapshot-on idle`. Only for current WASIX build
in a container. Unknowns from prior note stand: 186 MB asyncify
transform, tokio threads/sockets under replay, journal vs PVC
double-state, journal growth on ticking server. Cheapest way to learn
whether true resume beats cold boot, if cold boot is too slow.

## Quiesce protocol (all options)

```
mc-router: last login conn closes -> idle timer (10m)
  -> scaler: admission off (proxy holds new logins / asleep MOTD)
  -> guest quiesce(): finish tick, save world (atomic generation N),
     drain async, close listener/sockets/fds
  -> checkpoint/snapshot tagged (artifact hash, world generation N)
  -> scale 0 (snapshot+PVC persist; memory freed)
wake: login handshake -> scale 1 -> restore checkpoint/snapshot
  -> resume(): fresh executor/timers/listener -> proxy relays held login
  failure/corruption/version mismatch -> cold load from PVC
```

Race: incoming connection during scale-down cancels shutdown or waits
for replacement; scaler owns replicas field (not GitOps).

## Prototype results (../snapshot-proto, wasmtime 36, core module)

```
before: ticks=1000 counter=500500 checksum=0x51377be4ccdaa401 pages=3
snapshot: 196608 bytes (3 pages)
after:  ticks(global)=0 counter(heap)=500500 checksum=0x51377be4ccdaa401 pages=3
grown-page mark: 0x50115eed
heap+growth restore OK; globals gap: ticks 1000 -> 0
externref after restore: null (host object lost)
PROTO OK
```

Proves: memory overlay + grow-to-size restore is trivial host code
(~30 lines). Globals need separate capture (export them or guest
checkpoint export). Host objects/resources cannot be captured this
way at all — the design must destroy/rebuild them around the snapshot.

Not prototyped: component-model instance (no public memory access to
component internals from host embedding API comparable to core
`Instance::get_memory`), sparse/dirty snapshot, Soulshale-sized heap
copy timing, tokio-task heap survival (expected: allocations survive,
wakers dead).

## Effort / risk summary (Astra estimates, 1 dev familiar w/ Soulshale)

| Approach | Effort | Verdict |
|---|---:|---|
| In-app logical checkpoint | 1–3 wk | production starting point |
| Custom Wasmtime host restricted ABI | 3–6 wk | performance experiment |
| wasmCloud host fork | 6–12+ wk | avoid unless upstreamable |
| Wasmer journaling spike | 1–2 wk | alternative runtime shape |

## Next steps

1. Measure Soulshale cold-start phases on target node (decides if any
   of this matters vs mc-router hold/kick UX).
2. If guest init/world-load dominates: in-app hot checkpoint +
   Wizer static data.
3. If still too slow: Wasmer journal experiment on WASIX build
   (cheaper than custom host), then custom-host restricted ABI.
4. Do not fork wasmCloud for this.

## Sources (plain URLs)

https://github.com/vercel-labs/quickjs-wasi
https://docs.wasmer.io/runtime/cli/
https://docs.wasmer.io/edge/learn/instaboot/
https://docs.rs/crate/wasmtime-wizer/latest
https://wasmcloud.com/docs/overview/workloads/services/

## Wired (2026-12-19, cooperative checkpoint supervisor)

Astra plan review (thread 01a28d86): ship as durable clean-shutdown
protocol, not memory snapshot; envelope advisory, world authoritative;
dirty run-state published before guest start kills stale-clean hole;
login during quiesce held at admission gate; exit != Railway sleep, so
supervisor stays resident, guest destroyed, no outbound while asleep.

Implemented `railway-soulshale/supervisor.py`: owns :25565, guest :25566,
idle quiesce (save-all flush -> stop -> checkpoint envelope on /data),
asleep status answered from cached JSON, login held + guest restart +
proxy. WASIX guest saves all dimensions on stop then hangs in thread
teardown (observed 120s+), so clean = "All dimensions are saved"
barrier seen in guest log, teardown then forced.

Measured locally, real WASIX guest: first cold Done 30.873s (world gen),
existing-world Done 5.257s, asleep status 0.00s, wake login held 4.3s
until guest port open, checkpoint generation=1 clean=True restored.
