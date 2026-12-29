//! Runs a vector program twice, once translated and once not, and says where the results are not the same.
use sfex3_pak::vu::{Fast, Vu};
use std::cell::RefCell;

thread_local!(static ROOM: RefCell<Vec<u32>> = const { RefCell::new(vec![]) });
thread_local!(static SAID: RefCell<String> = const { RefCell::new(String::new()) });

/// Where a case is to be written: this many words.
#[unsafe(no_mangle)]
extern "C" fn room(words: u32) -> *mut u32 {
    ROOM.with_borrow_mut(|r| {
        *r = vec![0; words as usize];
        r.as_mut_ptr()
    })
}
#[unsafe(no_mangle)]
extern "C" fn said() -> *const u8 {
    SAID.with_borrow(|s| s.as_ptr())
}

struct Random(u64);
impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
    }
    /// Common numbers, the ends of what there is, and any bits.
    fn number(&mut self) -> u32 {
        const SPECIAL: [u32; 12] = [
            0,
            0x8000_0000,
            1,
            0x8000_0001,
            0x7f_ffff,
            0x80_0000,
            0x7f7f_ffff,
            0xff7f_ffff,
            0x7f80_0000,
            0xff80_0000,
            0x7fc0_0000,
            0xffff_ffff,
        ];
        match self.next() % 8 {
            0 => SPECIAL[(self.next() % 12) as usize],
            1 => self.next(),
            2 => self.next() % 1024,
            _ => ((self.next() as i32 >> 16) as f32 / 256.).to_bits(),
        }
    }
}

/// The case: the numbers' seed, whether it is for the first unit, the program's length and its words, and the list of what is translated. 0: the same,
/// 1: the program does not end, more: the length of what is to say.
#[unsafe(no_mangle)]
extern "C" fn run() -> u32 {
    let case = ROOM.take();
    let (seed, first, count) = (case[0], case[1] == 1, case[2] as usize);
    let (program, mut list) = case[3..].split_at(count);
    let mut fast = vec![];
    while let [table, start, of, rest @ ..] = list {
        let (words, rest) = rest.split_at(*of as usize * 3);
        let of = words.as_chunks().0.iter().map(|[a, l, h]| (*a, u64::from(*l) | u64::from(*h) << 32)).collect();
        fast.push(Fast { table: *table, start: *start, of });
        list = rest;
    }
    let unit = |fast: Vec<Fast>| {
        let mut r = Random(u64::from(seed) << 1 | 1);
        let mut vu = Vu::new(if first { 0x1000 } else { 0x4000 });
        for (to, w) in vu.micro.as_chunks_mut::<4>().0.iter_mut().zip(program) {
            *to = w.to_le_bytes();
        }
        let size = vu.size;
        for w in vu.mem[..size].as_chunks_mut::<4>().0 {
            *w = r.number().to_le_bytes();
        }
        for n in 1..32 {
            vu.set_vf(n, (0..4).fold(0, |v, k| v | u128::from(r.number()) << (k * 32)));
        }
        (1..16).for_each(|n| vu.set_control(n, r.next() % 1024));
        (vu.top, vu.itop) = (r.next() % 1024, r.next() % 1024);
        vu.fast = fast.into();
        vu
    };
    let (mut one, mut other) = (unit(vec![]), unit(fast));
    let mut wrong = String::new();
    // the program, and the one after it
    for turn in 0..2 {
        if one.go_on().is_err() {
            return 1;
        }
        if let Err(e) = other.go_on() {
            wrong = format!("{e:#}");
        }
        for n in 0..35 {
            // (what is after the real ones: Q, I, the accumulator)
            let [a, b] = [&one, &other].map(|v| v.vf[n].bits());
            if a != b {
                wrong += &format!(" vf{n} {a:x?} {b:x?}");
            }
        }
        for n in 0..16 {
            if one.vi[n] != other.vi[n] {
                wrong += &format!(" vi{n} {:x} {:x}", one.vi[n], other.vi[n]);
            }
        }
        // (the main processor may read the flags of the first unit)
        let flags = [("status", 16), ("mac", 17)].into_iter().filter(|_| first);
        for (name, n) in [("clip", 18), ("r", 20), ("pc", 26)].into_iter().chain(flags) {
            if one.control(n) != other.control(n) {
                wrong += &format!(" {name} {:x} {:x}", one.control(n), other.control(n));
            }
        }
        if one.p.to_bits() != other.p.to_bits() {
            wrong += " p";
        }
        if one.kicks != other.kicks {
            wrong += " kicks";
        }
        if let Some(at) = one.mem.iter().zip(&other.mem).position(|(a, b)| a != b) {
            wrong += &format!(" memory at {at:x}");
        }
        if !wrong.is_empty() {
            let wrong = format!("run {turn}:{wrong}");
            let len = wrong.len() as u32;
            SAID.set(wrong);
            return len;
        }
    }
    0
}
