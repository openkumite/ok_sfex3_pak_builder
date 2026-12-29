//! A vector unit: the program's drawing programs run on the second one, some of its arithmetic on the first.
//!
//! The pipelines count: a division's result and the flags come cycles after their instruction, and the programs rely on
//! reading the older ones. When that is does not depend on the numbers, so it is found out once for each run of
//! instructions, which is then kept as simple steps ([`Block`]).
#![allow(clippy::indexing_slicing)] // registers are masked to 5 bits, addresses to the size of the memory

use crate::four::{self, F4};
use anyhow::{Context, Result, bail};
use std::{collections::HashMap, rc::Rc};

/// Registers after the 32 real ones: Q and I in all four parts, the accumulator, and one for a value about to go.
pub(crate) const Q: u8 = 32;
pub(crate) const I: u8 = 33;
pub(crate) const ACC: u8 = 34;
const OLD: u8 = 35;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum K {
    // arithmetic; the second number is a register, or (L) one part of it
    Add,
    AddL,
    Sub,
    SubL,
    Madd,
    MaddL,
    Msub,
    MsubL,
    Max,
    MaxL,
    Min,
    MinL,
    Mul,
    MulL,
    OpMula,
    OpMsub,
    /// `x`: the power of two.
    ToFloat,
    ToInt,
    Abs,
    Clip,
    // moves
    Move,
    Turn,
    Load,
    LoadUp,
    LoadDown,
    Store,
    StoreUp,
    StoreDown,
    /// The part `m` of a register to a whole number, and a whole number to a register.
    ToWhole,
    FromWhole,
    LoadWhole,
    StoreWhole,
    /// A whole number and `x`.
    Plus,
    WholeAdd,
    WholeSub,
    WholeAnd,
    WholeOr,
    // divisions and others that take their time: `m`: the parts
    Div,
    Sqrt,
    Rsqrt,
    TakeQ,
    SetI,
    P(u8),
    TakeP,
    GetP,
    // random numbers
    RandNext,
    RandGet,
    RandSet,
    RandXor,
    // flags; `t`: how many newer ones are not seen yet
    ClipSet,
    ClipEq,
    ClipAnd,
    ClipOr,
    ClipGet,
    MacEq,
    MacAnd,
    MacOr,
    StatusEq,
    StatusAnd,
    StatusOr,
    /// The flags that stay until this sets them.
    StickSet,
    // the rest
    Top,
    Itop,
    Kick,
    /// Keeps a whole number that a jump reads after its change.
    KeepWhole,
    JumpIf(u8),
    JumpTo,
    Link,
}

/// One step: to `d` from `s` and `t`, the parts `m`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    pub k: K,
    pub d: u8,
    pub s: u8,
    pub t: u8,
    pub m: u8,
    /// Its flags may be asked for.
    pub noted: bool,
    pub x: u32,
}

/// What is still on its way, in cycles from now.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub(crate) struct Pipe {
    q: Option<u32>,
    p: Option<u32>,
    ready: Vec<(u8, [u32; 4])>,
    clips: Vec<u32>,
    macs: Vec<u32>,
}

#[derive(Clone, Copy)]
pub(crate) enum End {
    /// The program is over; where it would go on.
    Stop(u32),
    /// Where to if the last condition held, and if not.
    Either(u32, u32),
    Register,
}
pub(crate) struct Block {
    /// Instructions in it.
    #[cfg_attr(not(feature = "translate"), expect(dead_code))]
    pub len: u32,
    pub steps: Vec<Step>,
    pub end: End,
    pub after: Pipe,
    /// The blocks after it, once known.
    next: [usize; 2],
}
/// What was made of the programs that are in the memory.
#[derive(Default)]
struct Code {
    blocks: Vec<Block>,
    known: HashMap<(u32, Pipe), usize>,
    noted: bool,
    sticks: bool,
    /// Where translated programs start.
    fast: HashMap<u32, u32>,
}

/// Translated code reaches the first part by its place, up to `itop` ([`crate::translate`]).
#[repr(C)]
pub struct Vu {
    /// As bits: they may be integers.
    pub vf: [F4; 64],
    /// The last results, for their flags, and which parts of them count.
    pub results: [F4; 8],
    pub counted: [u32; 8],
    /// The flags that stay, after each of them, and now; only kept where something reads them.
    pub stuck: [u32; 8],
    pub clips: [u32; 8],
    /// The last one is a value from before a change.
    pub vi: [u16; 18],
    pub sticky: u32,
    pub result_at: u32,
    pub clip_at: u32,
    pub q_next: f32,
    pub p: f32,
    pub p_next: f32,
    pub r: u32,
    pub pc: u32,
    pub top: u32,
    pub itop: u32,
    sticks: bool,
    yes: bool,
    to: u32,
    pub mem: Vec<u8>,
    pub size: usize,
    pub micro: Vec<u8>,
    /// The micro memory changed since `code` was made.
    pub stale: bool,
    code: Code,
    /// Which programs `code` is of, and what was made of others.
    of: u64,
    others: HashMap<u64, Code>,
    /// The translated programs.
    pub fast: Rc<Vec<Fast>>,
    /// The drawing lists that the program kicked off.
    pub kicks: Vec<u8>,
    /// What went wrong in a program that translated code started.
    pub failed: Option<anyhow::Error>,
}

/// A translated program: its place in the module's table, its start, and what it was made of.
pub struct Fast {
    pub table: u32,
    pub start: u32,
    pub of: Vec<(u32, u64)>,
}

fn parts(w: u32) -> (u8, u8, u8, u8) {
    ((w >> 21 & 15) as u8, (w >> 16 & 31) as u8, (w >> 11 & 31) as u8, (w >> 6 & 31) as u8)
}

/// The upper half as a step, if it does something.
pub(crate) fn upper(w: u32) -> Result<Option<Step>> {
    let ((m, t, s, d), f) = (parts(w), w & 63);
    let vector = [K::Add, K::Sub, K::Madd, K::Msub, K::Max, K::Min, K::Mul];
    let lane = [K::AddL, K::SubL, K::MaddL, K::MsubL, K::MaxL, K::MinL, K::MulL];
    let step = |k, d, t, x| Step { k, d, s, t, m, noted: false, x };
    let bad = || anyhow::anyhow!("unknown vector instruction {w:08x}");
    Ok(Some(match f {
        0..=27 => step(lane[(f >> 2) as usize], d, t, f & 3),
        28..=39 => {
            let k =
                [K::Mul, K::Max, K::Mul, K::Min, K::Add, K::Madd, K::Add, K::Madd, K::Sub, K::Msub, K::Sub, K::Msub];
            step(k[(f - 28) as usize], d, if matches!(f, 28 | 32 | 33 | 36 | 37) { Q } else { I }, 0)
        }
        46 => step(K::OpMsub, d, t, 0),
        40..=47 => {
            step([K::Add, K::Madd, K::Mul, K::Max, K::Sub, K::Msub, K::OpMsub, K::Min][(f - 40) as usize], d, t, 0)
        }
        60.. => match u32::from(d) << 2 | f & 3 {
            g @ (0..=15 | 24..=27) => step(lane[(g >> 2) as usize], ACC, t, g & 3),
            g @ 16..=19 => step(K::ToFloat, t, t, [0, 4, 12, 15][(g & 3) as usize]),
            g @ 20..=23 => step(K::ToInt, t, t, [0, 4, 12, 15][(g & 3) as usize]),
            28 => step(K::Mul, ACC, Q, 0),
            29 => step(K::Abs, t, t, 0),
            30 => step(K::Mul, ACC, I, 0),
            31 => step(K::Clip, 0, t, 0),
            g @ 32..=39 => {
                let k = vector[[0, 2, 0, 2, 1, 3, 1, 3][(g - 32) as usize]];
                step(k, ACC, if g & 2 == 0 { Q } else { I }, 0)
            }
            40 => step(K::Add, ACC, t, 0),
            41 => step(K::Madd, ACC, t, 0),
            42 => step(K::Mul, ACC, t, 0),
            44 => step(K::Sub, ACC, t, 0),
            45 => step(K::Msub, ACC, t, 0),
            46 => step(K::OpMula, ACC, t, 0),
            47 | 48 => return Ok(None),
            _ => return Err(bad()),
        },
        _ => return Err(bad()),
    }))
}

/// An instruction of the main processor as a step.
pub(crate) fn macro_step(w: u32) -> Result<Option<Step>> {
    let (f, g) = (w & 63, (w >> 6 & 31) << 2 | w & 3);
    let step = match f {
        48..=53 => common(w)?,
        60.. if g >= 48 => common(w)?,
        _ => upper(w)?.map(|s| Step { noted: s.flags(), ..s }),
    };
    Ok(step.filter(|s| s.writes() != 0 || s.noted || !matches!(s.k, K::Move | K::Turn)))
}

/// What both a program's lower half and the main processor have.
pub(crate) fn common(w: u32) -> Result<Option<Step>> {
    let (m, t, s, d) = parts(w);
    let (fsf, ftf) = ((w >> 21 & 3) as u8, (w >> 23 & 3) as u8);
    let step = |k, d, s, t, m, x| Some(Step { k, d, s, t, m, noted: false, x });
    let (id, is, it) = (d & 15, s & 15, t & 15);
    Ok(match w & 63 {
        48 => step(K::WholeAdd, id, is, it, 0, 0),
        49 => step(K::WholeSub, id, is, it, 0, 0),
        50 => step(K::Plus, it, is, 0, 0, ((u32::from(d) << 27) as i32 >> 27) as u32),
        52 => step(K::WholeAnd, id, is, it, 0, 0),
        53 => step(K::WholeOr, id, is, it, 0, 0),
        60.. => match u32::from(d) << 2 | w & 3 {
            48 => step(K::Move, t, s, 0, m, 0),
            49 => step(K::Turn, t, s, 0, m, 0),
            52 => step(K::LoadUp, t, is, 0, m, 0),
            53 => step(K::StoreUp, 0, s, it, m, 0),
            54 => step(K::LoadDown, t, is, 0, m, 0),
            55 => step(K::StoreDown, 0, s, it, m, 0),
            56 => step(K::Div, 0, s, t, fsf | ftf << 2, 0),
            57 => step(K::Sqrt, 0, s, t, fsf | ftf << 2, 0),
            58 => step(K::Rsqrt, 0, s, t, fsf | ftf << 2, 0),
            47 | 59 => None,
            60 => step(K::ToWhole, it, s, 0, fsf, 0),
            61 => step(K::FromWhole, t, is, 0, m, 0),
            62 => step(K::LoadWhole, it, is, 0, m, 0),
            63 => step(K::StoreWhole, 0, is, it, m, 0),
            64 => step(K::RandNext, t, 0, 0, m, 0),
            65 => step(K::RandGet, t, 0, 0, m, 0),
            66 => step(K::RandSet, 0, s, 0, fsf, 0),
            67 => step(K::RandXor, 0, s, 0, fsf, 0),
            _ => bail!("unknown vector instruction {w:08x}"),
        },
        _ => bail!("unknown vector instruction {w:08x}"),
    })
}

/// The lower half as a step, if it does something. Jumps: their target is `x`.
fn lower(w: u32, pc: u32) -> Result<Option<Step>> {
    if w == 0x8000_033c {
        return Ok(None);
    }
    let (m, t, s, _) = parts(w);
    let (is, it) = (s & 15, t & 15);
    let imm = ((w as i32) << 21 >> 21) as u32;
    let wide = w & 0x7ff | (w >> 21 & 15) << 11;
    let small = w & 0x7ff | w >> 10 & 0x800;
    let to = pc.wrapping_add(1).wrapping_add(imm);
    let step = |k, d, s, t, m, x| Ok(Some(Step { k, d, s, t, m, noted: false, x }));
    match w >> 25 {
        0 => step(K::Load, t, is, 0, m, imm),
        1 => step(K::Store, 0, s, it, m, imm),
        4 => step(K::LoadWhole, it, is, 0, m, imm),
        5 => step(K::StoreWhole, 0, is, it, m, imm),
        8 => step(K::Plus, it, is, 0, 0, wide),
        9 => step(K::Plus, it, is, 0, 0, wide.wrapping_neg()),
        0x10 => step(K::ClipEq, 1, 0, 0, 0, w & 0xff_ffff),
        0x11 => step(K::ClipSet, 0, 0, 0, 0, w & 0xff_ffff),
        0x12 => step(K::ClipAnd, 1, 0, 0, 0, w & 0xff_ffff),
        0x13 => step(K::ClipOr, 1, 0, 0, 0, w & 0xff_ffff),
        0x14 => step(K::StatusEq, it, 0, 0, 0, small),
        0x15 => step(K::StickSet, 0, 0, 0, 0, small >> 6),
        0x16 => step(K::StatusAnd, it, 0, 0, 0, small),
        0x17 => step(K::StatusOr, it, 0, 0, 0, small),
        0x18 => step(K::MacEq, it, is, 0, 0, 0),
        0x1a => step(K::MacAnd, it, is, 0, 0, 0),
        0x1b => step(K::MacOr, it, is, 0, 0, 0),
        0x1c => step(K::ClipGet, it, 0, 0, 0, 0),
        0x20 => step(K::JumpIf(0), 0, 0, 0, 0, to),
        0x21 => step(K::Link, it, 0, 0, 0, to),
        0x24 => step(K::JumpTo, 0, is, 0, 0, 0),
        0x25 => step(K::JumpTo, it, is, 0, 0, 0),
        0x28 => step(K::JumpIf(1), 0, is, it, 0, to),
        0x29 => step(K::JumpIf(2), 0, is, it, 0, to),
        0x2c => step(K::JumpIf(3), 0, is, 0, 0, to),
        0x2d => step(K::JumpIf(4), 0, is, 0, 0, to),
        0x2e => step(K::JumpIf(5), 0, is, 0, 0, to),
        0x2f => step(K::JumpIf(6), 0, is, 0, 0, to),
        0x40 => match (w >> 6 & 31) << 2 | w & 3 {
            _ if w & 63 < 60 => common(w),
            100 => step(K::GetP, t, 0, 0, m, 0),
            104 => step(K::Top, it, 0, 0, 0, 0),
            105 => step(K::Itop, it, 0, 0, 0, 0),
            108 => step(K::Kick, 0, is, 0, 0, 0),
            g @ (112..=118 | 120..=122 | 124..=126) => step(K::P(g as u8 - 112), 0, s, 0, (w >> 21 & 3) as u8, 0),
            123 => Ok(None),
            _ => common(w),
        },
        _ => bail!("unknown vector instruction {w:08x} at {pc:x}"),
    }
}

impl Step {
    /// The registers it reads, and which parts.
    fn reads(&self) -> [(u8, u8); 2] {
        let (s, t, m) = (self.s, self.t, self.m);
        let one = |n: u32| 8_u8 >> (n & 3);
        match self.k {
            K::AddL | K::SubL | K::MaddL | K::MsubL | K::MaxL | K::MinL | K::MulL => [(s, m), (t, one(self.x))],
            K::Add | K::Sub | K::Madd | K::Msub | K::Max | K::Min | K::Mul => [(s, m), (t, m)],
            K::OpMula | K::OpMsub => [(s, 14), (t, 14)],
            K::Clip => [(s, 14), (t, 1)],
            K::ToFloat | K::ToInt | K::Abs | K::Move | K::Store | K::StoreUp | K::StoreDown => [(s, m), (0, 0)],
            K::Turn => [(s, 15), (0, 0)],
            K::Div | K::Rsqrt => [(s, one(m.into())), (t, one((m >> 2).into()))],
            K::Sqrt => [(t, one((m >> 2).into())), (0, 0)],
            K::ToWhole | K::RandSet | K::RandXor => [(s, one(m.into())), (0, 0)],
            K::P(0..=6) => [(s, 15), (0, 0)],
            K::P(_) => [(s, one(m.into())), (0, 0)],
            _ => [(0, 0); 2],
        }
    }
    /// The register it writes, 0 for none.
    pub fn writes(&self) -> u8 {
        match self.k {
            K::Add
            | K::AddL
            | K::Sub
            | K::SubL
            | K::Madd
            | K::MaddL
            | K::Msub
            | K::MsubL
            | K::Max
            | K::MaxL
            | K::Min
            | K::MinL
            | K::Mul
            | K::MulL
            | K::OpMula
            | K::OpMsub
            | K::ToFloat
            | K::ToInt
            | K::Abs
            | K::Move
            | K::Turn
            | K::Load
            | K::LoadUp
            | K::LoadDown
            | K::FromWhole
            | K::GetP
            | K::RandNext
            | K::RandGet => self.d,
            _ => 0,
        }
    }
    /// The whole number it writes, 0 for none.
    fn whole(&self) -> u8 {
        match self.k {
            K::Plus | K::WholeAdd | K::WholeSub | K::WholeAnd | K::WholeOr | K::ToWhole => self.d,
            K::LoadUp | K::LoadDown => self.s,
            K::StoreUp | K::StoreDown => self.t,
            _ => 0,
        }
    }
    pub fn flags(&self) -> bool {
        !matches!(self.k, K::Max | K::MaxL | K::Min | K::MinL | K::ToFloat | K::ToInt | K::Abs | K::Clip)
    }
}

/// Makes the steps of a program from `pc` to its next jump or its end.
pub(crate) fn block(micro: &[u8], first: u32, pipe: &Pipe, noted: bool) -> Result<Block> {
    let last = (micro.len() / 8) as u32 - 1;
    let pair = |pc: u32| -> [u32; 2] {
        let b = &micro[(pc & last) as usize * 8..][..8];
        [u32::from_le_bytes([b[0], b[1], b[2], b[3]]), u32::from_le_bytes([b[4], b[5], b[6], b[7]])]
    };
    let half = |pc: u32| -> Result<Option<Step>> {
        let [lo, up] = pair(pc);
        if up >> 31 == 1 { Ok(None) } else { lower(lo, pc & last) }
    };
    let (mut now, mut pc) = (0_u32, first);
    let mut ready = [[0_u32; 4]; 36];
    for (reg, r) in &pipe.ready {
        ready[usize::from(*reg)] = *r;
    }
    let (mut q, mut p, mut clips, mut macs) = (pipe.q, pipe.p, pipe.clips.clone(), pipe.macs.clone());
    let mut steps: Vec<Step> = vec![];
    let step = |k, d, s, x| Step { k, d, s, t: 0, m: 15, noted: false, x };
    // the jump or the end that waits for one more pair
    let mut ending: Option<End> = None;
    let mut kept_whole: Option<u8> = None;
    loop {
        let [lo, up] = pair(pc);
        now += 1;
        let a = upper(up)?;
        let mut b = half(pc)?;
        for (reg, parts) in a.iter().chain(&b).flat_map(Step::reads) {
            for (k, at) in ready[usize::from(reg)].iter().enumerate() {
                if reg != 0 && parts & 8 >> k != 0 {
                    now = now.max(*at);
                }
            }
        }
        // a second division waits for the first one, and so does who asks to
        let takes = match b.map(|b| b.k) {
            Some(K::Div | K::Sqrt) => Some(7),
            Some(K::Rsqrt) => Some(13),
            _ => None,
        };
        let waits = up >> 31 == 0 && lo >> 25 == 0x40 && lo & 0x7ff == 0x3bf;
        // (the upper half of this pair does not see what the lower one waits for)
        let (mut late_q, mut late_p) = (false, false);
        if q.is_some_and(|at| at <= now) {
            steps.push(step(K::TakeQ, 0, 0, 0));
            q = None;
        }
        if p.is_some_and(|at| at <= now) {
            steps.push(step(K::TakeP, 0, 0, 0));
            p = None;
        }
        if let (true, Some(at)) = (takes.is_some() || waits, q) {
            now = now.max(at);
            (q, late_q) = (None, true);
        }
        let takes_p = match b.map(|b| b.k) {
            Some(K::P(k)) => Some([11, 18, 18, 24, 54, 54, 12, 0, 12, 18, 12, 0, 29, 54, 44][usize::from(k)]),
            _ => None,
        };
        let waits_p = up >> 31 == 0 && lo >> 25 == 0x40 && lo & 0x7ff == 0x7bf;
        if let (true, Some(at)) = (takes_p.is_some() || waits_p, p) {
            now = now.max(at);
            (p, late_p) = (None, true);
        }
        // both halves read what was there before either wrote
        let mut lower_first = false;
        if let (Some(a), Some(l)) = (&a, &mut b) {
            let (da, dl) = (a.writes(), l.writes());
            let reads = |s: &Step, d: u8| d != 0 && s.reads().iter().any(|r| r.0 == d && r.1 != 0);
            if reads(l, da) || da != 0 && da == dl {
                lower_first = true;
                if reads(a, dl) {
                    // (only what goes to the upper half's own register, or a turn of two)
                    lower_first = false;
                    // (what both write is the upper half's)
                    if da == dl {
                        l.m &= !a.m;
                    }
                    steps.push(step(K::Move, OLD, da, 0));
                    // (the same number may be a whole number's, too)
                    if l.s == da && reads(l, da) {
                        l.s = OLD;
                    }
                    if l.t == da && matches!(l.k, K::Div | K::Sqrt | K::Rsqrt) {
                        l.t = OLD;
                    }
                }
            }
        }
        let mut order = [(true, a), (false, b)];
        if lower_first {
            order.reverse();
        }
        for (is_upper, s) in order {
            if !is_upper {
                if late_q {
                    steps.push(step(K::TakeQ, 0, 0, 0));
                }
                if late_p {
                    steps.push(step(K::TakeP, 0, 0, 0));
                }
            }
            let Some(mut s) = s else { continue };
            if is_upper {
                if s.k == K::Clip {
                    clips.insert(0, now + 4);
                } else if s.flags() {
                    s.noted = noted;
                    macs.insert(0, now + 4);
                }
            }
            let unseen = |l: &[u32]| l.iter().filter(|at| **at > now).count() as u8;
            match s.k {
                K::ClipSet => clips.insert(0, now + 4),
                K::StickSet => macs.insert(0, now + 4),
                K::ClipEq | K::ClipAnd | K::ClipOr | K::ClipGet => s.t = unseen(&clips),
                K::MacEq | K::MacAnd | K::MacOr | K::StatusEq | K::StatusAnd | K::StatusOr => s.t = unseen(&macs),
                K::Link => {
                    ending = Some(End::Either(s.x & last, s.x & last));
                    (s.k, s.s, s.x) = (K::Plus, 0, pc + 2);
                }
                K::JumpTo => {
                    ending = Some(End::Register);
                    if s.d != 0 {
                        steps.push(s);
                        (s.k, s.s, s.x) = (K::Plus, 0, pc + 2);
                    }
                }
                K::JumpIf(how) => {
                    ending = Some(End::Either(s.x & last, (pc + 2) & last));
                    if let Some(n) = kept_whole {
                        for r in [&mut s.s, &mut s.t] {
                            if *r == n {
                                *r = 16;
                            }
                        }
                    }
                    if how == 0 {
                        ending = Some(End::Either(s.x & last, s.x & last));
                        continue;
                    }
                }
                _ => {}
            }
            // a jump right after the change of a whole number still sees its old value
            if s.whole() != 0
                && let Some(Step { k: K::JumpIf(_), s: x, t: y, .. }) = half(pc + 1)?
                && [x, y].contains(&s.whole())
            {
                steps.push(step(K::KeepWhole, 0, s.whole(), 0));
                kept_whole = Some(s.whole());
            }
            let to = s.writes();
            if to != 0 && to != ACC {
                for (k, at) in ready[usize::from(to)].iter_mut().enumerate() {
                    if s.m & 8 >> k != 0 {
                        *at = now + 4;
                    }
                }
            }
            // (register 0 always holds the same)
            if to != 0 || s.noted || s.writes() == 0 && !is_upper || s.k == K::Clip {
                steps.push(s);
            }
        }
        if b.is_none_or(|b| b.whole() == 0) {
            kept_whole = None;
        }
        if up >> 31 == 1 {
            steps.push(step(K::SetI, 0, 0, lo));
        }
        if let Some(n) = takes {
            q = Some(now + n);
        }
        if let Some(n) = takes_p {
            p = Some(now + n);
        }
        clips.retain(|at| *at > now);
        macs.retain(|at| *at > now);
        let here = pc;
        pc = (pc + 1) & last;
        // this pair was the one after the jump or the end
        let set_here = matches!(b.map(|b| b.k), Some(K::JumpIf(_) | K::JumpTo | K::Link));
        let stop = up >> 30 & 1 == 1;
        if stop {
            // one more pair, whatever it is
            ending = Some(End::Stop(0));
        }
        if !set_here
            && !stop
            && let Some(end) = ending
        {
            let end = match end {
                End::Stop(_) => {
                    if q.is_some() {
                        steps.push(step(K::TakeQ, 0, 0, 0));
                    }
                    if p.is_some() {
                        steps.push(step(K::TakeP, 0, 0, 0));
                    }
                    End::Stop(pc)
                }
                e => e,
            };
            let rest = |at: u32| at.saturating_sub(now);
            let after = Pipe {
                q: q.map(rest),
                p: p.map(rest),
                ready: (1..32_u8).map(|n| (n, ready[usize::from(n)].map(rest))).filter(|r| r.1 != [0; 4]).collect(),
                clips: clips.into_iter().map(rest).collect(),
                macs: if noted { macs.into_iter().map(rest).collect() } else { vec![] },
            };
            return Ok(Block { len: here.wrapping_sub(first) + 1, steps, end, after, next: [usize::MAX; 2] });
        }
        if here.wrapping_sub(first) & last == last {
            bail!("a vector program without a jump or an end at {first:x}");
        }
    }
}

/// Results are noted only where their flags can be asked for: by these steps, or (the last `wanted`) by those after
/// them. Gives how many from before these are.
pub(crate) fn only_seen(steps: &mut [Step], mut wanted: u8) -> u8 {
    for s in steps.iter_mut().rev() {
        if matches!(s.k, K::MacEq | K::MacAnd | K::MacOr | K::StatusEq | K::StatusAnd | K::StatusOr) {
            // the newer ones that it does not see yet are counted, so they stay, too
            wanted = wanted.max(s.t + 1);
        } else if s.noted {
            s.noted = wanted > 0;
            wanted = wanted.saturating_sub(1);
        }
    }
    wanted
}

fn divide(a: f32, b: f32) -> f32 {
    if b == 0. {
        return f32::MAX.copysign(if a.is_sign_negative() == b.is_sign_negative() { 1. } else { -1. });
    }
    (a / b).clamp(-f32::MAX, f32::MAX)
}
/// A result's flags: which parts are zero, negative and too large.
fn mac(v: F4, m: u8) -> u32 {
    let of = |bits: u8| u32::from((bits & 15).reverse_bits() >> 4 & m);
    let [zero, negative, large] = v.signs();
    of(zero) | of(negative) << 4 | of(large) << 12
}
fn status(mac: u32) -> u32 {
    u32::from(mac & 15 != 0) | u32::from(mac & 0xf0 != 0) << 1 | u32::from(mac & 0xf000 != 0) << 3
}

/// Whether both halves of an instruction are known ones.
#[cfg(fuzzing)]
pub fn good(low: u32, up: u32) -> bool {
    upper(up).is_ok() && (up >> 31 == 1 || lower(low, 0).is_ok())
}

/// How many blocks a program may run through. (Fuzzing makes many that never end.)
const LONGEST: u32 = if cfg!(fuzzing) { 1000 } else { 1_000_000 };

impl Vu {
    /// With as much memory for data as for its program.
    pub fn new(size: usize) -> Self {
        let mut vf = [F4::all(0); 64];
        vf[0] = F4::from_bits([0, 0, 0, 1_f32.to_bits()]);
        Self {
            // a few bytes more: an access never runs over the end
            mem: vec![0; size + 16],
            size,
            micro: vec![0; size],
            stale: true,
            code: Code::default(),
            of: 0,
            others: HashMap::new(),
            fast: Rc::default(),
            vf,
            vi: [0; 18],
            q_next: 0.,
            p: 0.,
            p_next: 0.,
            r: 0x3f80_0000,
            clips: [0; 8],
            clip_at: 0,
            results: [F4::all(0); 8],
            counted: [0; 8],
            stuck: [0; 8],
            sticky: 0,
            sticks: true,
            result_at: 0,
            top: 0,
            itop: 0,
            pc: 0,
            yes: false,
            to: 0,
            kicks: vec![],
            failed: None,
        }
    }
    pub fn vf_bits(&self, n: usize) -> u128 {
        let v = self.vf[n & 31].bits();
        u128::from(v[0]) | u128::from(v[1]) << 32 | u128::from(v[2]) << 64 | u128::from(v[3]) << 96
    }
    pub fn set_vf(&mut self, n: usize, v: u128) {
        if n & 31 != 0 {
            self.vf[n & 31] = F4::load(&v.to_le_bytes());
        }
    }
    pub fn control(&self, n: usize) -> u32 {
        match n {
            0..=15 => self.vi[n].into(),
            16 => self.status_at(0),
            17 => self.mac_at(0),
            18 => self.clip_seen(0),
            20 => self.r,
            21 => self.vf[usize::from(I)].bits()[0],
            22 => self.vf[usize::from(Q)].bits()[0],
            26 => self.pc,
            _ => 0,
        }
    }
    pub fn set_control(&mut self, n: usize, v: u32) {
        match n {
            1..=15 => self.vi[n] = v as u16,
            16 => self.stick(v >> 6 & 0x3f),
            18 => self.clip(v & 0xff_ffff),
            20 => self.r = v & 0x7f_ffff | 0x3f80_0000,
            21 => self.vf[usize::from(I)] = F4::all(v),
            22 => self.vf[usize::from(Q)] = F4::all(v),
            _ => {}
        }
    }
    fn mac_at(&self, newer: u8) -> u32 {
        let k = (self.result_at.wrapping_sub(newer.into()) & 7) as usize;
        mac(self.results[k], self.counted[k] as u8)
    }
    fn status_at(&self, newer: u8) -> u32 {
        status(self.mac_at(newer)) | self.stuck[(self.result_at.wrapping_sub(newer.into()) & 7) as usize] << 6
    }
    /// (counts as a result with the flags of the last one)
    fn stick(&mut self, v: u32) {
        let last = (self.result_at & 7) as usize;
        self.result_at = (self.result_at + 1) & 7;
        let k = self.result_at as usize;
        (self.results[k], self.counted[k]) = (self.results[last], self.counted[last]);
        (self.sticky, self.stuck[k]) = (v, v);
    }
    fn clip_seen(&self, newer: u8) -> u32 {
        self.clips[(self.clip_at.wrapping_sub(newer.into()) & 7) as usize]
    }
    fn clip(&mut self, v: u32) {
        self.clip_at = (self.clip_at + 1) & 7;
        self.clips[self.clip_at as usize] = v;
    }

    #[inline(always)]
    fn get(&self, n: u8) -> F4 {
        self.vf[usize::from(n & 63)]
    }
    /// (register 0 always holds the same)
    #[inline(always)]
    fn put(&mut self, n: u8, m: u8, v: F4) {
        if n == 0 {
            return;
        }
        let to = &mut self.vf[usize::from(n & 63)];
        *to = if m == 15 { v } else { v.over(*to, m) };
    }
    /// The bits of one part of a register, and its number.
    #[inline(always)]
    fn part(&self, n: u8, k: u8) -> u32 {
        self.get(n).bits()[usize::from(k & 3)]
    }
    #[inline(always)]
    fn one(&self, n: u8, k: u8) -> f32 {
        four::real(self.part(n, k))
    }
    #[inline(always)]
    fn at(&self, n: u8, x: u32) -> usize {
        (usize::from(self.vi[usize::from(n)].wrapping_add(x as u16)) * 16) & (self.size - 1)
    }
    #[inline(always)]
    fn load(&mut self, d: u8, m: u8, at: usize) {
        if let Some(b) = self.mem[at..].first_chunk() {
            self.put(d, m, F4::load(b));
        }
    }
    #[inline(always)]
    fn store(&mut self, m: u8, at: usize, v: F4) {
        if let Some(to) = self.mem[at..].first_chunk_mut() {
            let v = if m == 15 { v } else { v.over(F4::load(to), m) };
            v.store(to);
        }
    }
    #[inline(always)]
    fn set_whole(&mut self, n: u8, v: u16) {
        if n != 0 {
            self.vi[usize::from(n)] = v;
        }
    }

    #[inline(always)]
    fn step(&mut self, o: &Step) {
        macro_rules! math {
            (|$a:ident, $b:ident| $e:expr) => {{
                let ($a, $b) = (self.get(o.s), self.get(o.t));
                self.done(o, $e);
            }};
            (lane |$a:ident, $b:ident| $e:expr) => {{
                let ($a, $b) = (self.get(o.s), self.get(o.t).lane(o.x));
                self.done(o, $e);
            }};
        }
        let acc = self.get(ACC);
        let whole = |s: &Self, n: u8| s.vi[usize::from(n)];
        match o.k {
            K::Add => math!(|a, b| a.add(b)),
            K::AddL => math!(lane | a, b | a.add(b)),
            K::Sub => math!(|a, b| a.sub(b)),
            K::SubL => math!(lane | a, b | a.sub(b)),
            K::Madd => math!(|a, b| acc.add(a.mul(b))),
            K::MaddL => math!(lane | a, b | acc.add(a.mul(b))),
            K::Msub => math!(|a, b| acc.sub(a.mul(b))),
            K::MsubL => math!(lane | a, b | acc.sub(a.mul(b))),
            K::Mul => math!(|a, b| a.mul(b)),
            K::MulL => math!(lane | a, b | a.mul(b)),
            K::Max => self.put(o.d, o.m, self.get(o.s).max(self.get(o.t))),
            K::Min => self.put(o.d, o.m, self.get(o.s).min(self.get(o.t))),
            K::MaxL => self.put(o.d, o.m, self.get(o.s).max(self.get(o.t).lane(o.x))),
            K::MinL => self.put(o.d, o.m, self.get(o.s).min(self.get(o.t).lane(o.x))),
            K::OpMula => math!(|a, b| a.turned(1).mul(b.turned(2))),
            K::OpMsub => math!(|a, b| acc.sub(a.turned(1).mul(b.turned(2)))),
            K::ToFloat => self.put(o.d, o.m, self.get(o.s).unwhole(1. / (1_u32 << o.x) as f32)),
            K::ToInt => self.put(o.d, o.m, self.get(o.s).whole((1_u32 << o.x) as f32)),
            K::Abs => self.put(o.d, o.m, F4::from_bits(self.get(o.s).bits().map(|v| v & 0x7fff_ffff))),
            K::Clip => {
                let limit = self.one(o.t, 3).abs();
                let c = (0..3).fold(0, |c, k| {
                    let v = self.one(o.s, k);
                    c | u32::from(v > limit) << (k * 2) | u32::from(v < -limit) << (k * 2 + 1)
                });
                self.clip((self.clip_seen(0) << 6 | c) & 0xff_ffff);
            }
            K::Move => self.put(o.d, o.m, self.get(o.s)),
            K::Turn => {
                let v = self.get(o.s).bits();
                self.put(o.d, o.m, F4::from_bits([v[1], v[2], v[3], v[0]]));
            }
            K::Load => self.load(o.d, o.m, self.at(o.s, o.x)),
            K::LoadUp => {
                self.load(o.d, o.m, self.at(o.s, 0));
                self.set_whole(o.s, whole(self, o.s).wrapping_add(1));
            }
            K::LoadDown => {
                self.set_whole(o.s, whole(self, o.s).wrapping_sub(1));
                self.load(o.d, o.m, self.at(o.s, 0));
            }
            K::Store => self.store(o.m, self.at(o.t, o.x), self.get(o.s)),
            K::StoreUp => {
                self.store(o.m, self.at(o.t, 0), self.get(o.s));
                self.set_whole(o.t, whole(self, o.t).wrapping_add(1));
            }
            K::StoreDown => {
                self.set_whole(o.t, whole(self, o.t).wrapping_sub(1));
                self.store(o.m, self.at(o.t, 0), self.get(o.s));
            }
            K::ToWhole => self.set_whole(o.d, self.part(o.s, o.m) as u16),
            K::FromWhole => self.put(o.d, o.m, F4::all(whole(self, o.s) as i16 as i32 as u32)),
            K::LoadWhole => {
                let at = self.at(o.s, o.x) + (o.m.leading_zeros() as usize - 4).min(3) * 4;
                self.set_whole(o.d, u16::from_le_bytes([self.mem[at], self.mem[at + 1]]));
            }
            K::StoreWhole => self.store(o.m, self.at(o.s, o.x), F4::all(whole(self, o.t).into())),
            K::Plus => self.set_whole(o.d, whole(self, o.s).wrapping_add(o.x as u16)),
            K::WholeAdd => self.set_whole(o.d, whole(self, o.s).wrapping_add(whole(self, o.t))),
            K::WholeSub => self.set_whole(o.d, whole(self, o.s).wrapping_sub(whole(self, o.t))),
            K::WholeAnd => self.set_whole(o.d, whole(self, o.s) & whole(self, o.t)),
            K::WholeOr => self.set_whole(o.d, whole(self, o.s) | whole(self, o.t)),
            K::Div => self.q_next = divide(self.one(o.s, o.m), self.one(o.t, o.m >> 2)),
            K::Sqrt => self.q_next = self.one(o.t, o.m >> 2).abs().sqrt(),
            K::Rsqrt => self.q_next = divide(self.one(o.s, o.m), self.one(o.t, o.m >> 2).abs().sqrt()),
            K::TakeQ => self.vf[usize::from(Q)] = F4::all(self.q_next.to_bits()),
            K::SetI => self.vf[usize::from(I)] = F4::all(o.x),
            K::P(k) => {
                let ([x, y, z, w], one) = ([0, 1, 2, 3].map(|k| self.one(o.s, k)), self.one(o.s, o.m));
                let square = x * x + y * y + z * z;
                self.p_next = match k {
                    0 => square,
                    1 => divide(1., square),
                    2 => square.sqrt(),
                    3 => divide(1., square.sqrt()),
                    4 => y.atan2(x),
                    5 => z.atan2(x),
                    6 => x + y + z + w,
                    8 => one.abs().sqrt(),
                    9 => divide(1., one.abs().sqrt()),
                    10 => divide(1., one),
                    12 => one.sin(),
                    13 => one.atan(),
                    _ => (-one).exp(),
                };
            }
            K::TakeP => self.p = self.p_next,
            K::GetP => self.put(o.d, o.m, F4::all(self.p.to_bits())),
            K::RandNext => {
                self.r = 0x3f80_0000 | (self.r << 1 | (self.r >> 4 ^ self.r >> 22) & 1) & 0x7f_ffff;
                self.put(o.d, o.m, F4::all(self.r));
            }
            K::RandGet => self.put(o.d, o.m, F4::all(self.r)),
            K::RandSet => self.r = 0x3f80_0000 | self.part(o.s, o.m) & 0x7f_ffff,
            K::RandXor => self.r = 0x3f80_0000 | (self.r ^ self.part(o.s, o.m)) & 0x7f_ffff,
            K::ClipSet => self.clip(o.x),
            K::ClipEq => self.set_whole(o.d, (self.clip_seen(o.t) == o.x).into()),
            K::ClipAnd => self.set_whole(o.d, (self.clip_seen(o.t) & o.x != 0).into()),
            K::ClipOr => self.set_whole(o.d, (self.clip_seen(o.t) | o.x == 0xff_ffff).into()),
            K::ClipGet => self.set_whole(o.d, self.clip_seen(o.t) as u16 & 0xfff),
            K::MacEq => self.set_whole(o.d, (self.mac_at(o.t) as u16 == whole(self, o.s)).into()),
            K::MacAnd => self.set_whole(o.d, self.mac_at(o.t) as u16 & whole(self, o.s)),
            K::MacOr => self.set_whole(o.d, self.mac_at(o.t) as u16 | whole(self, o.s)),
            K::StatusEq => self.set_whole(o.d, (self.status_at(o.t) == o.x).into()),
            K::StatusAnd => self.set_whole(o.d, (self.status_at(o.t) & o.x) as u16),
            K::StatusOr => self.set_whole(o.d, (self.status_at(o.t) | o.x) as u16),
            K::StickSet => self.stick(o.x),
            K::Top => self.set_whole(o.d, self.top as u16),
            K::Itop => self.set_whole(o.d, self.itop as u16),
            K::Kick => self.kick(whole(self, o.s).into()),
            K::KeepWhole => self.vi[16] = whole(self, o.s),
            K::JumpIf(how) => {
                let (a, b) = (whole(self, o.s) as i16, whole(self, o.t) as i16);
                self.yes = match how {
                    1 => a == b,
                    2 => a != b,
                    3 => a < 0,
                    4 => a > 0,
                    5 => a <= 0,
                    _ => a >= 0,
                };
            }
            K::JumpTo => self.to = whole(self, o.s).into(),
            K::Link => {}
        }
    }
    #[inline(always)]
    fn done(&mut self, o: &Step, v: F4) {
        let v = v.kept();
        if o.noted {
            self.result_at = (self.result_at + 1) & 7;
            let k = self.result_at as usize;
            (self.results[k], self.counted[k]) = (v, o.m.into());
            if self.sticks {
                self.sticky |= status(mac(v, o.m));
                self.stuck[k] = self.sticky;
            }
        }
        self.put(o.d, o.m, v);
    }

    /// An instruction of the main processor: its results are there at once.
    pub fn macro_mode(&mut self, w: u32) -> Result<()> {
        match w & 63 {
            56 => return self.start(w >> 6 & 0x7fff),
            57 => return self.start(self.vi[(w >> 11 & 15) as usize].into()),
            _ => {}
        }
        if let Some(s) = macro_step(w)? {
            self.step(&s);
            if matches!(s.k, K::Div | K::Sqrt | K::Rsqrt) {
                self.vf[usize::from(Q)] = F4::all(self.q_next.to_bits());
            }
        }
        Ok(())
    }

    /// Other programs are in the memory: what was made of them before is taken up again.
    fn renew(&mut self) {
        let words = self.micro.as_chunks::<8>().0;
        let of = words
            .iter()
            .fold(1, |h: u64, w| (h ^ u64::from_le_bytes(*w)).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23));
        self.stale = false;
        if of == self.of {
            return;
        }
        // (the main processor may ask for the first unit's flags)
        let first = self.size < 0x4000;
        let new = self.others.remove(&of).unwrap_or_else(|| Code {
            noted: first || words.iter().any(|w| w[7] >> 7 == 0 && matches!(w[3] >> 1, 0x14..=0x1b)),
            sticks: first || words.iter().any(|w| w[7] >> 7 == 0 && matches!(w[3] >> 1, 0x14..=0x17)),
            fast: (self.fast.iter())
                .filter(|f| {
                    f.of.iter().all(|(pc, w)| words.get(*pc as usize).is_some_and(|b| u64::from_le_bytes(*b) == *w))
                })
                .map(|f| (f.start, f.table))
                .collect(),
            ..Code::default()
        });
        let old = std::mem::replace(&mut self.code, new);
        if self.others.len() > 64 {
            self.others.clear();
        }
        self.others.insert(self.of, old);
        self.of = of;
    }
    /// Goes on where the last program ended.
    pub fn go_on(&mut self) -> Result<()> {
        self.start(self.pc)
    }
    /// Runs a program to its end.
    pub fn start(&mut self, at: u32) -> Result<()> {
        if self.stale {
            self.renew();
        }
        if let Some(table) = self.code.fast.get(&at) {
            let (table, mem) = (*table, self.mem.as_mut_ptr());
            crate::fast::call(table, std::ptr::null_mut(), mem, std::ptr::null_mut(), self, 0);
            return Ok(());
        }
        let mut code = std::mem::take(&mut self.code);
        // (the main processor may ask for them, too)
        self.sticks = code.sticks;
        let done = self.run(&mut code, at);
        self.sticks = true;
        self.code = code;
        done
    }
    fn run(&mut self, code: &mut Code, at: u32) -> Result<()> {
        let last = (self.size / 8) as u32 - 1;
        let find = |code: &mut Code, micro: &[u8], pc: u32, pipe: &Pipe| -> Result<usize> {
            let key = (pc & last, pipe.clone());
            if let Some(n) = code.known.get(&key) {
                return Ok(*n);
            }
            let mut new = block(micro, pc & last, pipe, code.noted)?;
            if !code.sticks {
                only_seen(&mut new.steps, 5);
            }
            code.blocks.push(new);
            code.known.insert(key, code.blocks.len() - 1);
            Ok(code.blocks.len() - 1)
        };
        let mut n = find(code, &self.micro, at, &Pipe::default())?;
        for _ in 0..LONGEST {
            let b = code.blocks.get(n).context("no such block")?;
            for s in &b.steps {
                self.step(s);
            }
            let (way, pc) = match b.end {
                End::Stop(pc) => {
                    self.pc = pc;
                    return Ok(());
                }
                End::Either(a, b) => {
                    if self.yes || a == b {
                        (0, a)
                    } else {
                        (1, b)
                    }
                }
                End::Register => {
                    let after = b.after.clone();
                    n = find(code, &self.micro, self.to, &after)?;
                    continue;
                }
            };
            let next = b.next[way];
            if next != usize::MAX {
                n = next;
                continue;
            }
            let after = b.after.clone();
            let next = find(code, &self.micro, pc, &after)?;
            code.blocks[n].next[way] = next;
            n = next;
        }
        bail!("a vector program does not come to an end")
    }

    /// Copies a drawing list out of the memory: its lists follow each other until one says it is the last.
    pub fn kick(&mut self, at: u32) {
        let size = self.size;
        let mut at = (at as usize * 16) & (size - 1);
        // (no list is longer than the memory: a bad one ends there)
        let mut left = size;
        while left > 0 {
            let mut tag = [0; 8];
            tag.copy_from_slice(&self.mem[at..at + 8]);
            let tag = u64::from_le_bytes(tag);
            let len = (16 + crate::gif::length(tag)).min(left);
            left -= len;
            if at + len <= size {
                self.kicks.extend_from_slice(&self.mem[at..at + len]);
            } else {
                for k in 0..len / 16 {
                    let from = (at + k * 16) & (size - 1);
                    self.kicks.extend_from_slice(&self.mem[from..from + 16]);
                }
            }
            at = (at + len) & (size - 1);
            if tag >> 15 & 1 == 1 {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs one instruction (the lower half first), an end, and the pair after it.
    fn ran(low: u32, up: u32) -> Vu {
        let mut vu = Vu::new(0x4000);
        for (to, w) in
            vu.micro.as_chunks_mut::<4>().0.iter_mut().zip([low, up, 0x8000_033c, 0x4000_02ff, 0x8000_033c, 0x2ff])
        {
            *to = w.to_le_bytes();
        }
        vu.mem[..64].fill(1);
        vu.start(0).unwrap();
        vu
    }

    #[test]
    fn register_0_stays_as_it_is() {
        // LQ vf0, 0(vi0)
        assert_eq!(ran(0x01e0_0000, 0x2ff).vf[0].bits(), [0, 0, 0, 1_f32.to_bits()]);
    }

    #[test]
    fn whole_numbers_are_not_taken_for_vectors_of_the_same_number() {
        // ADD vf5, vf5, vf0 and LQ vf5, 0(vi5): the upper half's result counts
        assert_eq!(ran(0x01e5_2800, 0x01e0_2968).vf[5].bits(), [0, 0, 0, 1_f32.to_bits()]);
    }
}
