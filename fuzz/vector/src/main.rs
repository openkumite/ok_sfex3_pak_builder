//! `sfex3-fuzz-vector GUEST SECONDS [SEED]`: makes programs for the vector unit, of any known instructions, translates
//! them as the builder does, and runs them in the engine's compiler, next to the same ones not translated. Both must
//! leave the same behind. A failure's SEED makes it again, first.
use anyhow::{Context, Result, anyhow, bail, ensure};
use sfex3_pak::{translate::vector, vu::good};
use std::time::{Duration, Instant};
use wasmtime::{Caller, Config, Engine, Extern, Linker, Module, Store};

struct Random(u64);
impl Random {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let v = (self.0 ^ self.0 >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let v = (v ^ v >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        (v ^ v >> 31) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    fn one_in(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }
}

const NOTHING: [u32; 2] = [0x8000_033c, 0x2ff];
/// The lower half's instructions by their first seven bits, those that ask for flags more often. Jumps to a register
/// are left out: where such a program goes would be anywhere.
const LOWER: [u32; 32] = [
    0, 1, 4, 5, 8, 9, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x1a, 0x1b, 0x1c, 0x14, 0x15, 0x16, 0x18,
    0x1a, 0x1b, 0x20, 0x28, 0x29, 0x2c, 0x2d, 0x2e, 0x2f, 0x40,
];

/// Two programs, one after the other: the second goes on where the first ends.
fn program(r: &mut Random) -> Vec<u8> {
    let regs = [3, 7, 31][r.below(3) as usize];
    let near = !(31 << 16 | 31 << 11 | 31 << 6) | regs << 16 | regs << 11 | regs << 6;
    let mut all: Vec<[u32; 2]> = vec![];
    for _ in 0..2 {
        let (from, count) = (all.len() as u32, 4 + r.below(40));
        let mut jumped = false;
        for k in 0..count {
            let [low, up] = loop {
                let mut up = r.next() & 0x01ff_ffff;
                if up & 63 < 60 || r.one_in(2) {
                    // (the numbers of the others are among these bits)
                    up &= near;
                }
                let kind = if r.one_in(3) { 0x40 } else { LOWER[r.below(32) as usize] };
                let mut low = r.next() & 0x01ff_ffff | kind << 25;
                if kind == 0x40 {
                    // (their number is where another register would be)
                    low = low & (near | 31 << 6) | if r.one_in(4) { 48 } else { 60 };
                } else if !(2..0x20).contains(&kind) {
                    low &= near | 0x7ff;
                }
                if (0x20..0x40).contains(&kind) {
                    let to = if k > 0 && r.one_in(32) { r.below(k) } else { k + r.below(count - k) };
                    low = low & !0x7ff | (to.wrapping_sub(k + 1)) & 0x7ff;
                }
                if r.one_in(16) {
                    // (the lower half is a number)
                    up |= 1 << 31;
                }
                if r.one_in(6) {
                    up = NOTHING[1];
                }
                let jumps = up >> 31 == 0 && (0x20..0x40).contains(&kind);
                if good(low, up) && !(jumps && (jumped || k + 1 == count)) {
                    jumped = jumps;
                    break [low, up];
                }
            };
            all.push([low, up]);
        }
        // the end, and the pair after it
        all.push([NOTHING[0], NOTHING[1] | 1 << 30]);
        all.push(NOTHING);
        debug_assert!(all.len() as u32 == from + count + 2);
    }
    all.iter().flatten().flat_map(|w| w.to_le_bytes()).collect()
}

/// The little of a system that a panic needs to be heard.
fn wasi(linker: &mut Linker<()>) -> Result<()> {
    let of = "wasi_snapshot_preview1";
    let word = |m: &[u8], at: i32| {
        m.get(at as u32 as usize..).and_then(|m| m.first_chunk()).map_or(0, |b| u32::from_le_bytes(*b))
    };
    linker.func_wrap(of, "random_get", |_: i32, _: i32| 0)?;
    linker.func_wrap(of, "environ_get", |_: i32, _: i32| 0)?;
    linker.func_wrap(of, "environ_sizes_get", |mut c: Caller<()>, count: i32, size: i32| {
        if let Some(m) = c.get_export("memory").and_then(Extern::into_memory) {
            let _ = m.write(&mut c, count as u32 as usize, &[0; 4]);
            let _ = m.write(&mut c, size as u32 as usize, &[0; 4]);
        }
        0
    })?;
    linker.func_wrap(of, "fd_write", move |mut c: Caller<()>, _: i32, list: i32, count: i32, done: i32| {
        let Some(m) = c.get_export("memory").and_then(Extern::into_memory) else { return 8 };
        let mut all = 0;
        for k in 0..count {
            let data = m.data(&c);
            let (at, len) = (word(data, list + k * 8) as usize, word(data, list + k * 8 + 4) as usize);
            print!("{}", String::from_utf8_lossy(data.get(at..at + len).unwrap_or_default()));
            all += len as u32;
        }
        let _ = m.write(&mut c, done as u32 as usize, &all.to_le_bytes());
        0
    })?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let guest = std::fs::read(args.get(1).context("GUEST SECONDS [SEED]")?)?;
    let time = Duration::from_secs(args.get(2).map_or(Ok(60), |v| v.parse())?);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
    let mut seed = args.get(3).map_or(Ok(now << 20), |v| v.parse::<u64>())?;
    let mut config = Config::new();
    // (as OpenKumite runs a pak)
    config.cranelift_nan_canonicalization(true).consume_fuel(true);
    let engine = Engine::new(&config)?;
    let start = Instant::now();
    let (mut ran, mut endless, mut plain) = (0, 0, 0);
    while start.elapsed() < time {
        let mut r = Random(seed);
        // (the units take turns)
        let first = seed % 2 == 1;
        let programs: Vec<Vec<u8>> = (0..32).map(|_| program(&mut r)).collect();
        let (module, lists) = vector(&guest, &programs, first)?;
        let module = Module::new(&engine, module).map_err(|e| anyhow!("seed {seed}: a bad module: {e:#}"))?;
        let mut linker = Linker::new(&engine);
        wasi(&mut linker)?;
        linker.define_unknown_imports_as_traps(&module)?;
        let mut store = Store::new(&engine, ());
        store.set_fuel(u64::MAX)?;
        let i = linker.instantiate(&mut store, &module)?;
        let memory = i.get_memory(&mut store, "memory").context("no memory")?;
        let room = i.get_typed_func::<u32, u32>(&mut store, "room")?;
        let run = i.get_typed_func::<(), u32>(&mut store, "run")?;
        let said = i.get_typed_func::<(), u32>(&mut store, "said")?;
        for (n, (program, list)) in programs.iter().zip(&lists).enumerate() {
            if list.is_empty() {
                plain += 1;
                continue;
            }
            for numbers in 0..4 {
                let words = program.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b));
                let mut case = vec![seed as u32 ^ (n as u32) << 8 ^ numbers, first.into(), program.len() as u32 / 4];
                case.extend(words.clone());
                case.extend(list);
                let to = room.call(&mut store, case.len() as u32)?;
                memory.write(
                    &mut store,
                    to as usize,
                    &case.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>(),
                )?;
                store.set_fuel(2_000_000_000)?;
                let done = run.call(&mut store, ());
                let wrong = match done {
                    Ok(0) => None,
                    Ok(1) => {
                        endless += 1;
                        None
                    }
                    Ok(len) => {
                        let at = said.call(&mut store, ())? as usize;
                        Some(String::from_utf8_lossy(&memory.data(&store)[at..at + len as usize]).into_owned())
                    }
                    Err(e) => Some(format!("{e:#}")),
                };
                if let Some(wrong) = wrong {
                    for (k, p) in words.collect::<Vec<u32>>().as_chunks::<2>().0.iter().enumerate() {
                        println!("{k:3x}: {:08x} {:08x}", p[1], p[0]);
                    }
                    bail!("seed {seed}, program {n}, numbers {numbers}: {wrong}");
                }
                ran += 1;
            }
        }
        seed += 1;
    }
    println!("vector: {ran} runs alike ({endless} did not end; {plain} programs were not translated)");
    ensure!(ran > endless * 2, "too few of the programs end");
    Ok(())
}
