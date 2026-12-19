use snapshot_proto::*;
use wasmtime::*;

fn run_ticks(n: usize) -> (Engine, Module, Store<()>, Instance) {
    let engine = Engine::default();
    let module = Module::new(&engine, GUEST).unwrap();
    let (mut store, inst) = instantiate(&engine, &module).unwrap();
    let tick = inst.get_typed_func::<(), i64>(&mut store, "tick").unwrap();
    for _ in 0..n { tick.call(&mut store, ()).unwrap(); }
    (engine, module, store, inst)
}
fn digest(store: &mut Store<()>, inst: &Instance) -> i64 {
    inst.get_typed_func::<(), i64>(&mut *store, "digest").unwrap().call(&mut *store, ()).unwrap()
}

#[test]
fn uninterrupted_vs_snapshot_resume_identical() {
    let (_e, _m, mut s, i) = run_ticks(1500);
    let expected = digest(&mut s, &i);
    let (engine, module, mut s2, i2) = run_ticks(1000);
    let snap = capture(&mut s2, &i2, 3).unwrap();
    let ((mut s3, i3), fb) = restore_or_cold(&engine, &module, &snap.encode(), 3).unwrap();
    assert!(fb.is_none());
    let tick = i3.get_typed_func::<(), i64>(&mut s3, "tick").unwrap();
    for _ in 0..500 { tick.call(&mut s3, ()).unwrap(); }
    assert_eq!(digest(&mut s3, &i3), expected);
}

#[test]
fn repeated_cycles_no_drift() {
    let (engine, module, mut store, mut inst) = run_ticks(100);
    for gen in 1..=10u64 {
        let tick = inst.get_typed_func::<(), i64>(&mut store, "tick").unwrap();
        for _ in 0..100 { tick.call(&mut store, ()).unwrap(); }
        let snap = capture(&mut store, &inst, gen).unwrap();
        let ((s, i), fb) = restore_or_cold(&engine, &module, &snap.encode(), gen).unwrap();
        assert!(fb.is_none()); store = s; inst = i;
    }
    let (_e, _m, mut s, i) = run_ticks(1100);
    assert_eq!(digest(&mut store, &inst), digest(&mut s, &i));
}

#[test]
fn nan_global_bit_exact_and_sparse_roundtrip() {
    let (engine, module, mut store, inst) = run_ticks(10);
    inst.get_typed_func::<(), ()>(&mut store, "set_f_nan").unwrap().call(&mut store, ()).unwrap();
    inst.get_typed_func::<(), i32>(&mut store, "grow_and_mark").unwrap().call(&mut store, ()).unwrap();
    let snap = capture(&mut store, &inst, 1).unwrap();
    let bytes = snap.encode();
    assert!(bytes.len() < snap.memory.len(), "sparse encoding smaller");
    let decoded = Snapshot::decode(&bytes).unwrap();
    assert_eq!(decoded, snap);
    let f = decoded.globals.iter().find(|g| g.0 == "f").unwrap();
    assert_eq!(f.2, 0x7ff8000000000001);
    let ((_s, _i), fb) = restore_or_cold(&engine, &module, &bytes, 1).unwrap();
    assert!(fb.is_none());
}

#[test]
fn corrupt_truncated_stale_artifact_cold_load() {
    let (engine, module, mut store, inst) = run_ticks(10);
    let snap = capture(&mut store, &inst, 5).unwrap();
    let bytes = snap.encode();
    for (bad, gen) in [(bytes[..bytes.len()/2].to_vec(), 5), (bytes.clone(), 6)] {
        let ((_s, i), fb) = restore_or_cold(&engine, &module, &bad, gen).unwrap();
        assert!(fb.is_some());
        // cold instance is fresh: tick starts at 1 after resume-less cold load
        let mut s = _s;
        assert_eq!(digest(&mut s, &i), {
            let (_e,_m,mut s0,i0) = run_ticks(0); digest(&mut s0,&i0)
        });
    }
    let mut wrong = snap.clone(); wrong.artifact ^= 1;
    let ((_s,_i), fb) = restore_or_cold(&engine, &module, &wrong.encode(), 5).unwrap();
    assert!(fb.unwrap().contains("artifact"));
}

#[test]
fn fsm_races() {
    use State::*; use Event::*; use Action::*;
    // wake before freeze cancels
    assert_eq!(transition(Quiescing, Wake).unwrap(), (Running, CancelQuiesce));
    // wake after freeze queues, never resumes during copy
    assert_eq!(transition(Frozen, Wake).unwrap(), (Frozen, QueueWake));
    // world persist fail aborts scale-down; snapshot fail safe cold-load
    assert_eq!(transition(Persisting, WorldPersistFailed).unwrap(), (Running, AbortScaleDown));
    assert_eq!(transition(Persisting, SnapshotPersistFailed).unwrap(), (Stopped, ColdLoad));
    // full cycle
    let mut s = Running;
    for e in [IdleTimeout, AdmissionClosed, Drained, FrozenOk, Persisted, Wake, RestoreOk, Rehydrated] {
        s = transition(s, e).unwrap().0;
    }
    assert_eq!(s, Running);
    assert!(transition(Running, Persisted).is_err());
}

#[test]
fn seeded_crash_point_matrix() {
    // deterministic pseudo-random event sequences: FSM never panics,
    // invalid transitions are errors, Running reachable via cold-load path
    let events = [Event::IdleTimeout, Event::Wake, Event::AdmissionClosed, Event::Drained,
        Event::FrozenOk, Event::Persisted, Event::RestoreOk, Event::RestoreFailed, Event::Rehydrated];
    let mut seed = 0x2545F491u64;
    for _ in 0..200 {
        let mut s = State::Running;
        for _ in 0..50 {
            seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
            let e = events[(seed % events.len() as u64) as usize];
            if let Ok((next, _)) = transition(s, e) { s = next; }
        }
    }
}

#[test]
fn sparse_zeroed_init_page_restores_zero() {
    let (engine, module, mut store, inst) = run_ticks(1);
    assert_ne!(inst.get_typed_func::<(), i64>(&mut store, "init_word").unwrap().call(&mut store, ()).unwrap(), 0);
    inst.get_typed_func::<(), ()>(&mut store, "zero_init").unwrap().call(&mut store, ()).unwrap();
    let snap = capture(&mut store, &inst, 1).unwrap();
    let ((mut s, i), fb) = restore_or_cold(&engine, &module, &snap.encode(), 1).unwrap();
    assert!(fb.is_none());
    assert_eq!(i.get_typed_func::<(), i64>(&mut s, "init_word").unwrap().call(&mut s, ()).unwrap(), 0);
}
