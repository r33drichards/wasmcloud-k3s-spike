use anyhow::Result;
use snapshot_proto::*;
use wasmtime::*;

fn main() -> Result<()> {
    let engine = Engine::default();
    let module = Module::new(&engine, GUEST)?;
    let (mut store, inst) = instantiate(&engine, &module)?;
    let tick = inst.get_typed_func::<(), i64>(&mut store, "tick")?;
    for _ in 0..1000 { tick.call(&mut store, ())?; }
    inst.get_typed_func::<(), ()>(&mut store, "set_f_nan")?.call(&mut store, ())?;
    inst.get_typed_func::<(), i32>(&mut store, "grow_and_mark")?.call(&mut store, ())?;
    let digest = inst.get_typed_func::<(), i64>(&mut store, "digest")?;
    let before = digest.call(&mut store, ())?;

    let snap = capture(&mut store, &inst, 7)?;
    let bytes = snap.encode();
    println!("snapshot tick={} gen={} encoded={}B raw_mem={}B", snap.tick, snap.world_generation, bytes.len(), snap.memory.len());
    drop(store);

    let ((mut store2, inst2), fallback) = restore_or_cold(&engine, &module, &bytes, 7)?;
    assert!(fallback.is_none());
    let d2 = inst2.get_typed_func::<(), i64>(&mut store2, "digest")?;
    assert_eq!(d2.call(&mut store2, ())?, before);
    let tick2 = inst2.get_typed_func::<(), i64>(&mut store2, "tick")?;
    assert_eq!(tick2.call(&mut store2, ())?, 1001);
    println!("restore OK digest={before:#x} globals+heap+growth, resume tick=1001");

    // corrupt -> cold load
    let mut bad = bytes.clone(); bad[40] ^= 0xff;
    let ((_s, _i), fb) = restore_or_cold(&engine, &module, &bad, 7)?;
    println!("corrupt fallback: {}", fb.unwrap());
    // stale generation -> cold load
    let ((_s, _i), fb) = restore_or_cold(&engine, &module, &bytes, 8)?;
    println!("stale-gen fallback: {}", fb.unwrap());
    println!("SNAPSHOT OK");
    Ok(())
}
