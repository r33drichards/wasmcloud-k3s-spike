# snapshot-proto

Cooperative checkpoint / restricted-ABI memory snapshot, implemented
with Astra design + review (WS turns 2026-12-18). See
../notes/memory-snapshot-design.md.

Implemented (src/lib.rs):
- Versioned binary envelope: magic, format, artifact tag, ABI,
  world_uuid + world_generation, tick, globals (name/type/raw bits,
  f64 NaN bit-exact), sparse non-zero pages, digest, bounds checks,
  duplicate global/page rejection.
- Capture only at FROZEN boundary: guest quiesce() returned,
  resources==0. Restore fresh instance: grow, full overlay (zeroes
  omitted sparse/init pages), globals, resume().
- Corrupt/truncated/artifact/ABI/world mismatch -> cold-load fresh
  instance with fallback reason; never partially-restored instance.
- Quiesce FSM: Running→Quiescing→Draining→Frozen→Persisting→Stopped
  →Restoring→Rehydrating→Running, ColdLoading fallback; wake before
  freeze cancels, after freeze queues; world-persist failure aborts
  scale-down, snapshot failure cold-loads.

Tests: `cargo test` 7 deterministic tests (uninterrupted vs resume
identical digest, 10 cycles no drift, NaN sparse, sparse-zeroed init
page, corrupt/stale cold-load, FSM races, seeded crash matrix).
Demo: `cargo run` tick=1000 gen=7 encoded ~131KB raw 196KB,
restore tick=1001.

Gaps (Astra review): FNV->SHA256/BLAKE3, engine fingerprint,
global completeness vs compiler globals, host futures accounting,
init side effects, durable publication crash test, k8s fencing,
Soulshale heap benchmark + shadow-mode integration.
