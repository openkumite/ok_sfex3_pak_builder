//! What feeds a vector unit: puts data into its memory, programs into its other one, and starts them.
#![allow(clippy::indexing_slicing)] // parts of arrays of a fixed size

use crate::{gif::Gif, gs::Gs, vu::Vu};
use anyhow::{Result, bail};

pub struct Vif {
    /// Words that wait for the rest of their command.
    waiting: Vec<[u8; 4]>,
    cycle: [u32; 2],
    mode: u32,
    mask: u32,
    row: [u32; 4],
    col: [u32; 4],
    base: u32,
    offset: u32,
    tops: u32,
    second: bool,
    itops: u32,
    /// The programs do not run: nobody sees what they draw.
    pub idle: bool,
    /// Stops where a picture is whole; the rest waits.
    pub until: bool,
    /// How many programs ran.
    pub runs: u64,
}

impl Default for Vif {
    fn default() -> Self {
        Self {
            waiting: vec![],
            // as the library's reset leaves it: every row is written
            cycle: [1; 2],
            mode: 0,
            mask: 0,
            row: [0; 4],
            col: [0; 4],
            base: 0,
            offset: 0,
            tops: 0,
            second: false,
            itops: 0,
            idle: false,
            until: false,
            runs: 0,
        }
    }
}

impl Vif {
    /// `gs`: the second unit's way to the picture's processor.
    pub fn feed(&mut self, vu: &mut Vu, mut gs: Option<(&mut Gif, &mut Gs)>, data: &[[u8; 4]]) -> Result<()> {
        let joined;
        let all = if self.waiting.is_empty() {
            data
        } else {
            joined = [std::mem::take(&mut self.waiting), data.to_vec()].concat();
            &joined[..]
        };
        let mut at = 0;
        while let Some(code) = all.get(at) {
            let code = u32::from_le_bytes(*code);
            let (imm, num, cmd) = (code & 0xffff, code >> 16 & 0xff, code >> 24 & 0x7f);
            // (nearly half of the commands do nothing)
            if cmd == 0 {
                at += 1;
                continue;
            }
            let count = if num == 0 { 256 } else { num };
            let need = need(self.cycle, code);
            let Some(body) = all.get(at + 1..at + 1 + need) else {
                self.waiting = all.get(at..).unwrap_or_default().to_vec();
                break;
            };
            at += 1 + need;
            let word = |k: usize| body.get(k).map_or(0, |b| u32::from_le_bytes(*b));
            match cmd {
                1 => self.cycle = [imm & 0xff, imm >> 8],
                2 => (self.offset, self.second, self.tops) = (imm & 0x3ff, false, self.base),
                3 => self.base = imm & 0x3ff,
                4 => self.itops = imm & 0x3ff,
                5 => self.mode = imm & 3,
                // nothing to wait for: everything is done at once
                6 | 7 | 0x10 | 0x11 | 0x13 => {}
                0x20 => self.mask = word(0),
                0x30 => self.row = std::array::from_fn(word),
                0x31 => self.col = std::array::from_fn(word),
                0x14 | 0x15 | 0x17 => {
                    vu.itop = self.itops;
                    vu.top = self.tops;
                    self.second = !self.second;
                    self.tops = if self.second { self.base + self.offset } else { self.base };
                    self.runs += 1;
                    if self.idle {
                        continue;
                    }
                    if cmd == 0x17 {
                        vu.go_on()?
                    } else {
                        vu.start(imm)?
                    }
                    if let Some((gif, gs)) = &mut gs {
                        gif.feed(gs, &vu.kicks);
                    }
                    vu.kicks.clear();
                    if self.until && gs.as_ref().is_some_and(|g| g.1.whole.is_some()) {
                        self.waiting = all.get(at..).unwrap_or_default().to_vec();
                        break;
                    }
                }
                0x4a => {
                    let from = imm as usize * 8;
                    let bytes = body.as_flattened();
                    let to = vu.micro.get_mut(from..from + bytes.len());
                    if let Some(to) = to
                        && to != bytes
                    {
                        to.copy_from_slice(bytes);
                        vu.stale = true;
                    }
                }
                0x50 | 0x51 => {
                    if let Some((gif, gs)) = &mut gs {
                        gif.feed(gs, body.as_flattened());
                        if self.until && gs.whole.is_some() {
                            self.waiting = all.get(at..).unwrap_or_default().to_vec();
                            break;
                        }
                    }
                }
                0x60.. if self.idle && passing(code, self.mode) => {}
                0x60.. => self.unpack(vu, cmd, imm, count, body),
                _ => bail!("unknown vector transfer {code:08x}"),
            }
        }
        Ok(())
    }

    /// The usual ways, with nothing to add and at most one mask for all: four numbers of 32, 16 or 8 bits, or fewer
    /// whole ones.
    fn unpack_plain(&self, vu: &mut Vu, cmd: u32, imm: u32, count: u32, body: &[u8]) -> bool {
        let [cl, wl] = self.cycle;
        let masked = cmd >> 4 & 1 == 1;
        if masked && wl != 1 || self.mode != 0 || wl == 0 || wl > cl {
            return false;
        }
        // for each part: the number itself, the row's or the column's, or what is there
        let how = |k: usize| if masked { self.mask >> (k * 2) & 3 } else { 0 };
        let lanes = |f: &dyn Fn(usize) -> u32| (0..4).fold(0, |v, k| v | u128::from(f(k)) << (k * 32));
        let mix = Mix {
            new: lanes(&|k| if how(k) == 0 { u32::MAX } else { 0 }),
            old: lanes(&|k| if how(k) == 3 { u32::MAX } else { 0 }),
            fixed: lanes(&|k| [0, self.row[k], self.col[0], 0][how(k) as usize]),
        };
        let first = (imm & 0x3ff) + if imm >> 15 & 1 == 1 { self.tops } else { 0 };
        let signed = imm >> 14 & 1 == 0;
        let word = |b: &[u8]| -> [u8; 4] { [b[0], b[1], b[2], b[3]] };
        let at = (first as usize * 16) & (vu.size - 1);
        if cmd & 15 == 12
            && cl == wl
            && !masked
            && at + body.len() <= vu.size
            && let Some(to) = vu.mem.get_mut(at..at + body.len())
        {
            to.copy_from_slice(body);
            return true;
        }
        // (most by far: rows without a gap, and nothing of what was there stays)
        let end = at + count as usize * 16;
        if cl == wl
            && mix.old == 0
            && let Some(to) = vu.mem[..vu.size].get_mut(at..end)
        {
            let to = to.as_chunks_mut().0;
            match cmd & 15 {
                8 => {
                    fill(to, body, &mix, |b: &[u8; 12]| {
                        [low(b), u32::from_le_bytes([b[8], b[9], b[10], b[11]]).into()]
                    });
                    return true;
                }
                4 => {
                    fill(to, body, &mix, |b: &[u8; 8]| [low(b); 2]);
                    return true;
                }
                _ => {}
            }
        }
        let place = |k: u32| ((first + k / wl * cl + k % wl) as usize * 16) & (vu.size - 1);
        let to = &mut vu.mem[..];
        match cmd & 15 {
            12 => rows(to, count, place, body, &mix, |b: &[u8; 16]| {
                [word(b), word(&b[4..]), word(&b[8..]), word(&b[12..])]
            }),
            8 => rows(to, count, place, body, &mix, |b: &[u8; 12]| [word(b), word(&b[4..]), word(&b[8..]), [0; 4]]),
            4 => rows(to, count, place, body, &mix, |b: &[u8; 8]| [word(b), word(&b[4..]), word(b), word(&b[4..])]),
            0 => rows(to, count, place, body, &mix, |b: &[u8; 4]| [*b; 4]),
            13 => rows(to, count, place, body, &mix, |b: &[u8; 8]| {
                [0, 2, 4, 6].map(|k| {
                    let v = u16::from_le_bytes([b[k], b[k + 1]]);
                    if signed { i32::from(v as i16) as u32 } else { v.into() }.to_le_bytes()
                })
            }),
            14 => rows(to, count, place, body, &mix, |b: &[u8; 4]| {
                b.map(|v| if signed { i32::from(v as i8) as u32 } else { v.into() }.to_le_bytes())
            }),
            _ => return false,
        }
        true
    }

    fn unpack(&mut self, vu: &mut Vu, cmd: u32, imm: u32, count: u32, body: &[[u8; 4]]) {
        if self.unpack_plain(vu, cmd, imm, count, body.as_flattened()) {
            return;
        }
        let word = |k: usize| body.get(k).map_or(0, |b| u32::from_le_bytes(*b));
        let (parts, size) = ((cmd >> 2 & 3) + 1, 32 >> (cmd & 3));
        let (masked, signed) = (cmd >> 4 & 1 == 1, imm >> 14 & 1 == 0);
        let mut to = (imm & 0x3ff) + if imm >> 15 & 1 == 1 { self.tops } else { 0 };
        let mut at = 0_usize;
        let mut take = |bits: u32| {
            let v = word(at / 32) >> (at % 32);
            at += bits as usize;
            let v = if bits == 32 { v } else { v & ((1 << bits) - 1) };
            if signed && bits < 32 { ((v << (32 - bits)) as i32 >> (32 - bits)) as u32 } else { v }
        };
        let [cl, wl] = self.cycle;
        let (cl, wl) = (cl.max(1), if wl == 0 { 256 } else { wl });
        for k in 0..count {
            let turn = k % wl;
            let mut v = [0; 4];
            let fill = turn >= cl;
            if !fill {
                if cmd & 15 == 15 {
                    // 5, 5, 5 and 1 bits
                    let c = word(k as usize / 2) >> (k % 2 * 16);
                    v = [(c & 31) << 3, (c >> 5 & 31) << 3, (c >> 10 & 31) << 3, (c >> 15 & 1) << 7];
                } else {
                    match parts {
                        1 => v = [take(size); 4],
                        2 => {
                            let (x, y) = (take(size), take(size));
                            v = [x, y, x, y];
                        }
                        3 => v = [take(size), take(size), take(size), 0],
                        _ => v = [take(size), take(size), take(size), take(size)],
                    }
                }
            }
            let row = turn.min(3);
            let addr = (to as usize * 16) & (vu.size - 1);
            for (i, v) in v.into_iter().enumerate() {
                let how = if masked { self.mask >> (row * 8 + i as u32 * 2) & 3 } else { 0 };
                let old = self.row.get(i).copied().unwrap_or(0);
                let v = match how {
                    0 if fill => old,
                    0 => match self.mode {
                        1 => v.wrapping_add(old),
                        2 => {
                            let v = v.wrapping_add(old);
                            if let Some(r) = self.row.get_mut(i) {
                                *r = v;
                            }
                            v
                        }
                        _ => v,
                    },
                    1 => old,
                    2 => self.col.get(row as usize).copied().unwrap_or(0),
                    _ => continue,
                };
                if let Some(m) = vu.mem.get_mut(addr + i * 4..addr + i * 4 + 4) {
                    m.copy_from_slice(&v.to_le_bytes());
                }
            }
            to += 1;
            // fewer writes than the cycle has: the rest is stepped over
            if turn + 1 == wl && cl > wl {
                to += cl - wl;
            }
        }
    }
}

/// Adds what is mostly short: for that, asking the engine to copy takes longer than the copying.
#[inline]
pub fn pieces(to: &mut Vec<u8>, from: &[u8]) {
    if from.len() > 512 {
        to.extend_from_slice(from);
        return;
    }
    let (all, rest) = from.as_chunks::<16>();
    all.iter().for_each(|b| to.extend_from_slice(b));
    let (all, rest) = rest.as_chunks::<4>();
    all.iter().for_each(|b| to.extend_from_slice(b));
    rest.iter().for_each(|b| to.push(*b));
}

/// How many words follow a command.
#[inline(always)]
fn need([cl, wl]: [u32; 2], code: u32) -> usize {
    let (imm, num, cmd) = (code & 0xffff, code >> 16 & 0xff, code >> 24 & 0x7f);
    let count = if num == 0 { 256 } else { num };
    let words = match cmd {
        0x20 => 1,
        0x30 | 0x31 => 4,
        0x4a => count * 2,
        0x50 | 0x51 => (if imm == 0 { 0x1_0000 } else { imm }) * 4,
        0x60.. => {
            let bits = (32 >> (cmd & 3)) * ((cmd >> 2 & 3) + 1);
            let bits = if cmd & 15 == 15 { 16 } else { bits };
            let loads = if wl <= cl || wl == 0 { count } else { cl * (count / wl) + (count % wl).min(cl) };
            (loads * bits).div_ceil(32)
        }
        _ => 0,
    };
    words as usize
}
/// Whether only the next program reads what this command brings: the half of the memory that it is given is filled
/// anew for each. Without a program it is for none.
fn passing(code: u32, mode: u32) -> bool {
    code >> 24 & 0x7f >= 0x60 && code >> 15 & 1 == 1 && mode != 2
}

/// Takes out of transfers what an idle [`Vif`] would only step over.
#[derive(Clone)]
pub struct Sieve {
    cycle: [u32; 2],
    mode: u32,
    /// Words of the last command that are still to come, and what to do with them.
    owed: usize,
    with: With,
    /// A mask that no command has asked for yet.
    mask: Option<[u8; 4]>,
    /// What stays of this transfer.
    left: Vec<u8>,
    /// This transfer began with a command.
    alone: bool,
}
#[derive(Clone, Copy)]
enum With {
    Drop,
    Keep,
    Mask,
}
impl Default for Sieve {
    fn default() -> Self {
        let Vif { cycle, mode, .. } = Vif::default();
        Self { cycle, mode, owed: 0, with: With::Drop, mask: None, left: vec![], alone: true }
    }
}
impl Sieve {
    /// The next part of a transfer.
    pub fn part(&mut self, data: &[u8]) {
        let mut all = data.as_chunks::<4>().0;
        loop {
            if self.owed > 0 {
                let (now, rest) = all.split_at(self.owed.min(all.len()));
                match self.with {
                    With::Drop => {}
                    With::Keep => pieces(&mut self.left, now.as_flattened()),
                    With::Mask => self.mask = now.first().copied().or(self.mask),
                }
                all = rest;
                self.owed -= now.len();
            }
            let Some((code, rest)) = all.split_first() else { return };
            all = rest;
            let (code, bytes) = (u32::from_le_bytes(*code), code);
            let cmd = code >> 24 & 0x7f;
            // (more than half of the commands do nothing, or set a mask for the next one)
            if cmd == 0 {
                continue;
            }
            self.owed = need(self.cycle, code);
            self.with = match cmd {
                0x20 => With::Mask,
                _ if passing(code, self.mode) => With::Drop,
                _ => {
                    match cmd {
                        1 => self.cycle = [code & 0xff, code >> 8 & 0xff],
                        5 => self.mode = code & 3,
                        0x60.. => self.set_mask(),
                        _ => {}
                    }
                    self.left.extend_from_slice(bytes);
                    With::Keep
                }
            };
        }
    }
    fn set_mask(&mut self) {
        if let Some(mask) = self.mask.take() {
            self.left.extend_from_slice(&0x2000_0000_u32.to_le_bytes());
            self.left.extend_from_slice(&mask);
        }
    }
    /// The transfer is whole. What is left of it, unless a command goes on from the last one or in the next one.
    pub fn end(&mut self) -> Option<Vec<u8>> {
        self.set_mask();
        let left = std::mem::take(&mut self.left);
        let alone = std::mem::replace(&mut self.alone, self.owed == 0);
        (alone && self.alone).then_some(left)
    }
}

/// Which parts of a row are new, which stay, and what the others are.
struct Mix {
    new: u128,
    old: u128,
    fixed: u128,
}

/// The first eight bytes as a number.
fn low(b: &[u8]) -> u64 {
    b.first_chunk().map_or(0, |b| u64::from_le_bytes(*b))
}
/// Rows that follow each other.
#[inline(always)]
fn fill<const N: usize>(to: &mut [[u8; 16]], body: &[u8], mix: &Mix, row: impl Fn(&[u8; N]) -> [u64; 2]) {
    // (in halves: whole ones become multiplications)
    let halves = |v: u128| [v as u64, (v >> 64) as u64];
    let (new, fixed) = (halves(mix.new), halves(mix.fixed));
    for (to, b) in to.iter_mut().zip(body.as_chunks().0) {
        let [a, b] = row(b);
        let (l, h) = to.split_at_mut(8);
        l.copy_from_slice(&(a & new[0] | fixed[0]).to_le_bytes());
        h.copy_from_slice(&(b & new[1] | fixed[1]).to_le_bytes());
    }
}
fn rows<const N: usize>(
    mem: &mut [u8],
    count: u32,
    place: impl Fn(u32) -> usize,
    body: &[u8],
    mix: &Mix,
    row: impl Fn(&[u8; N]) -> [[u8; 4]; 4],
) {
    for (k, b) in (0..count).zip(body.as_chunks().0) {
        if let Some(to) = mem.get_mut(place(k)..).and_then(|m| m.first_chunk_mut::<16>()) {
            let mut new = [0; 16];
            new.copy_from_slice(row(b).as_flattened());
            *to = (u128::from_le_bytes(new) & mix.new | u128::from_le_bytes(*to) & mix.old | mix.fixed).to_le_bytes();
        }
    }
}
