//! Cooperative checkpoint / restricted-ABI memory snapshot spike.
//! Snapshot is disposable cache; world generation is authoritative.
use anyhow::{bail, Result};
use wasmtime::*;

pub const GUEST: &str = r#"
(module
  (memory (export "memory") 1)
  (data (i32.const 2048) "INITDATA")
  (global $ticks (export "ticks") (mut i64) (i64.const 0))
  (global $seed (export "seed") (mut i64) (i64.const 88172645463325252))
  (global $f (export "f") (mut f64) (f64.const 0))
  (global $resources (export "resources") (mut i32) (i32.const 0))
  (global $quiesced (export "quiesced") (mut i32) (i32.const 0))
  (func (export "open_resource") (global.set $resources (i32.add (global.get $resources) (i32.const 1))))
  (func (export "quiesce") (result i32)
    ;; cooperative: close resources, mark frozen; host must check resources==0
    (global.set $resources (i32.const 0))
    (global.set $quiesced (i32.const 1))
    (global.get $resources))
  (func (export "resume") (result i32)
    (global.set $quiesced (i32.const 0))
    (global.set $resources (i32.const 1)) ;; fresh listener/executor handle
    (global.get $resources))
  (func (export "tick") (result i64)
    (if (i32.eq (global.get $quiesced) (i32.const 1)) (then (return (i64.const -1))))
    (global.set $ticks (i64.add (global.get $ticks) (i64.const 1)))
    (global.set $seed (i64.xor (global.get $seed) (i64.shl (global.get $seed) (i64.const 13))))
    (global.set $seed (i64.xor (global.get $seed) (i64.shr_u (global.get $seed) (i64.const 7))))
    (global.set $f (f64.add (global.get $f) (f64.const 0.5)))
    (i64.store (i32.const 1024) (i64.add (i64.load (i32.const 1024)) (global.get $ticks)))
    (i64.store (i32.const 1032) (i64.xor (i64.load (i32.const 1032)) (global.get $seed)))
    (global.get $ticks))
  (func (export "zero_init") (i64.store (i32.const 2048) (i64.const 0)))
  (func (export "init_word") (result i64) (i64.load (i32.const 2048)))
  (func (export "set_f_nan") (global.set $f (f64.reinterpret_i64 (i64.const 0x7ff8000000000001))))
  (func (export "grow_and_mark") (result i32)
    (drop (memory.grow (i32.const 2)))
    (i64.store (i32.const 131072) (i64.const 0x50115EED))
    (memory.size))
  (func (export "state") (result i64 i64 i64 i32)
    (global.get $ticks) (i64.load (i32.const 1024)) (i64.load (i32.const 1032)) (memory.size))
  (func (export "digest") (result i64)
    (i64.xor (i64.xor (global.get $ticks) (i64.load (i32.const 1024)))
             (i64.xor (i64.load (i32.const 1032)) (global.get $seed))))
)
"#;

pub const ABI_VERSION: u32 = 1;
const MAGIC: &[u8; 4] = b"SSNP";
const MAX_SNAPSHOT: usize = 512 * 1024 * 1024;

pub fn artifact_tag(wat: &str) -> u64 { // FNV-1a; production: sha256
    let mut h = 0xcbf29ce484222325u64;
    for b in wat.bytes() { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); }
    h ^ (wat.len() as u64)
}
fn fnv(data: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &b in data { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); }
    h
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub artifact: u64,
    pub abi: u32,
    pub world_uuid: u64,
    pub world_generation: u64,
    pub tick: i64,
    pub globals: Vec<(String, u8, u64)>, // name, type tag 0=i32 1=i64 2=f32 3=f64, raw bits
    pub memory: Vec<u8>,
}
impl Snapshot {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(MAGIC);
        out.extend(1u32.to_le_bytes()); // format version
        out.extend(self.artifact.to_le_bytes());
        out.extend(self.abi.to_le_bytes());
        out.extend(self.world_uuid.to_le_bytes());
        out.extend(self.world_generation.to_le_bytes());
        out.extend(self.tick.to_le_bytes());
        out.extend((self.globals.len() as u32).to_le_bytes());
        for (name, ty, bits) in &self.globals {
            out.extend((name.len() as u32).to_le_bytes());
            out.extend(name.as_bytes());
            out.push(*ty);
            out.extend(bits.to_le_bytes());
        }
        // sparse pages: only non-zero 64KiB pages
        let pages = self.memory.len() / 65536;
        out.extend((pages as u32).to_le_bytes());
        let nz: Vec<usize> = (0..pages).filter(|&p| self.memory[p*65536..(p+1)*65536].iter().any(|&b| b != 0)).collect();
        out.extend((nz.len() as u32).to_le_bytes());
        for p in nz {
            out.extend((p as u32).to_le_bytes());
            out.extend(&self.memory[p*65536..(p+1)*65536]);
        }
        let digest = fnv(&out);
        out.extend(digest.to_le_bytes());
        out
    }
    pub fn decode(data: &[u8]) -> Result<Self> {
        if data.len() > MAX_SNAPSHOT || data.len() < 8 { bail!("snapshot size"); }
        let (body, dig) = data.split_at(data.len() - 8);
        if fnv(body) != u64::from_le_bytes(dig.try_into()?) { bail!("digest mismatch"); }
        let mut c = Cursor { b: body, i: 0 };
        if c.take(4)? != MAGIC { bail!("magic"); }
        if c.u32()? != 1 { bail!("format version"); }
        let artifact = c.u64()?; let abi = c.u32()?;
        let world_uuid = c.u64()?; let world_generation = c.u64()?; let tick = c.i64()?;
        let ng = c.u32()? as usize;
        if ng > 1024 { bail!("globals bound"); }
        let mut globals = Vec::new();
        for _ in 0..ng {
            let n = c.u32()? as usize;
            if n > 256 { bail!("name bound"); }
            let name = String::from_utf8(c.take(n)?.to_vec())?;
            let ty = c.u8()?; let bits = c.u64()?;
            if globals.iter().any(|g: &(String,u8,u64)| g.0 == name) { bail!("duplicate global"); }
            globals.push((name, ty, bits));
        }
        let pages = c.u32()? as usize;
        if pages > MAX_SNAPSHOT / 65536 { bail!("pages bound"); }
        let nz = c.u32()? as usize;
        if nz > pages { bail!("sparse bound"); }
        let mut memory = vec![0u8; pages * 65536]; let mut seen = Vec::new();
        for _ in 0..nz {
            let p = c.u32()? as usize;
            if p >= pages { bail!("page index"); }
            if seen.contains(&p) { bail!("duplicate page"); } seen.push(p);
            memory[p*65536..(p+1)*65536].copy_from_slice(c.take(65536)?);
        }
        if c.i != body.len() { bail!("trailing bytes"); }
        Ok(Self { artifact, abi, world_uuid, world_generation, tick, globals, memory })
    }
}
struct Cursor<'a> { b: &'a [u8], i: usize }
impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let s = self.b.get(self.i..self.i+n).ok_or_else(|| anyhow::anyhow!("truncated"))?;
        self.i += n; Ok(s)
    }
    fn u8(&mut self) -> Result<u8> { Ok(self.take(1)?[0]) }
    fn u32(&mut self) -> Result<u32> { Ok(u32::from_le_bytes(self.take(4)?.try_into()?)) }
    fn u64(&mut self) -> Result<u64> { Ok(u64::from_le_bytes(self.take(8)?.try_into()?)) }
    fn i64(&mut self) -> Result<i64> { Ok(i64::from_le_bytes(self.take(8)?.try_into()?)) }
}

pub fn instantiate(engine: &Engine, module: &Module) -> Result<(Store<()>, Instance)> {
    let mut store = Store::new(engine, ());
    let inst = Linker::new(engine).instantiate(&mut store, module)?;
    Ok((store, inst))
}

const GLOBAL_NAMES: [&str; 5] = ["ticks", "seed", "f", "resources", "quiesced"];

/// Capture only at FROZEN boundary: guest quiesce() returned, resources==0.
pub fn capture(store: &mut Store<()>, inst: &Instance, world_generation: u64) -> Result<Snapshot> { capture_world(store, inst, 0x5011, world_generation) }
pub fn capture_world(store: &mut Store<()>, inst: &Instance, world_uuid: u64, world_generation: u64) -> Result<Snapshot> {
    let q = inst.get_typed_func::<(), i32>(&mut *store, "quiesce")?;
    if q.call(&mut *store, ())? != 0 { bail!("resources outstanding at freeze"); }
    let mut globals = Vec::new();
    let mut tick = 0i64;
    for name in GLOBAL_NAMES {
        let g = inst.get_global(&mut *store, name).ok_or_else(|| anyhow::anyhow!("unexported global {name}: ineligible"))?;
        let (ty, bits) = match g.get(&mut *store) {
            Val::I32(v) => (0, v as i64 as u64),
            Val::I64(v) => { if name == "ticks" { tick = v; } (1, v as u64) }
            Val::F32(v) => (2, v as u64),
            Val::F64(v) => (3, v),
            _ => bail!("unsupported global type {name}"),
        };
        globals.push((name.to_string(), ty, bits));
    }
    let memory = inst.get_memory(&mut *store, "memory").ok_or_else(|| anyhow::anyhow!("no memory"))?;
    Ok(Snapshot { artifact: artifact_tag(GUEST), abi: ABI_VERSION, world_uuid, world_generation, tick, globals, memory: memory.data(&*store).to_vec() })
}

/// Restore into fresh unpublished instance; on any error caller cold-loads fresh.
pub fn restore(engine: &Engine, module: &Module, snap: &Snapshot, expected_generation: u64) -> Result<(Store<()>, Instance)> {
    if snap.artifact != artifact_tag(GUEST) { bail!("artifact mismatch"); }
    if snap.abi != ABI_VERSION { bail!("abi mismatch"); }
    if snap.world_uuid != 0x5011 { bail!("world uuid mismatch"); }
    if snap.world_generation != expected_generation { bail!("world generation mismatch"); }
    let (mut store, inst) = instantiate(engine, module)?;
    let memory = inst.get_memory(&mut store, "memory").ok_or_else(|| anyhow::anyhow!("no memory"))?;
    let cur = memory.data_size(&store);
    if snap.memory.len() > cur { memory.grow(&mut store, ((snap.memory.len()-cur)/65536) as u64)?; }
    memory.write(&mut store, 0, &snap.memory)?; // full overlay zeroes omitted sparse pages / init data
    for (name, ty, bits) in &snap.globals {
        let g = inst.get_global(&mut store, name).ok_or_else(|| anyhow::anyhow!("missing global {name}"))?;
        let val = match ty { 0 => Val::I32(*bits as i32), 1 => Val::I64(*bits as i64), 2 => Val::F32(*bits as u32), 3 => Val::F64(*bits), _ => bail!("global type") };
        g.set(&mut store, val)?;
    }
    let resume = inst.get_typed_func::<(), i32>(&mut store, "resume")?;
    resume.call(&mut store, ())?;
    Ok((store, inst))
}

/// Cold-load fallback wrapper: corrupt/mismatch -> fresh instance, reason recorded.
pub fn restore_or_cold(engine: &Engine, module: &Module, bytes: &[u8], expected_generation: u64) -> Result<((Store<()>, Instance), Option<String>)> {
    match Snapshot::decode(bytes).and_then(|s| restore(engine, module, &s, expected_generation)) {
        Ok(pair) => Ok((pair, None)),
        Err(e) => Ok((instantiate(engine, module)?, Some(e.to_string()))),
    }
}

// ---- Quiesce lifecycle FSM (deterministic, injected events) ----
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State { Running, Quiescing, Draining, Frozen, Persisting, Stopped, Restoring, Rehydrating, ColdLoading }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event { IdleTimeout, Wake, AdmissionClosed, Drained, FrozenOk, Persisted, WorldPersistFailed, SnapshotPersistFailed, RestoreOk, RestoreFailed, Rehydrated }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action { None, CancelQuiesce, QueueWake, AbortScaleDown, ColdLoad, PublishReady }

pub fn transition(s: State, e: Event) -> Result<(State, Action)> {
    use State::*; use Event::*; use Action::*;
    Ok(match (s, e) {
        (Running, IdleTimeout) => (Quiescing, None),
        (Quiescing, Wake) => (Running, CancelQuiesce), // wake before freeze cancels
        (Quiescing, AdmissionClosed) => (Draining, None),
        (Draining, Wake) => (Draining, QueueWake),
        (Draining, Drained) => (Frozen, None),
        (Frozen, Wake) => (Frozen, QueueWake), // never resume during copy
        (Frozen, FrozenOk) => (Persisting, None),
        (Persisting, Persisted) => (Stopped, None),
        (Persisting, WorldPersistFailed) => (Running, AbortScaleDown),
        (Persisting, SnapshotPersistFailed) => (Stopped, ColdLoad), // world committed: safe
        (Stopped, Wake) => (Restoring, None),
        (Restoring, RestoreOk) => (Rehydrating, None),
        (Restoring, RestoreFailed) => (ColdLoading, ColdLoad),
        (Rehydrating, RestoreFailed) => (ColdLoading, ColdLoad),
        (Rehydrating, Rehydrated) => (Running, PublishReady),
        (ColdLoading, Rehydrated) => (Running, PublishReady),
        _ => bail!("invalid transition {s:?} + {e:?}"),
    })
}
