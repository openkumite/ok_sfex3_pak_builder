//! Runs the disc's own program: the PlayStation 2's main processor (R5900) without its hardware. Its instructions are
//! decoded once, when the program is loaded: the program never changes itself.
#![allow(clippy::indexing_slicing)] // registers are masked to 5 bits, addresses to the size of the memory

use crate::vu::Vu;
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;

pub const RAM: usize = 0x200_0000;
/// Where a call by the host returns to.
const HOME: u32 = 0x40;

/// What a replaced function does.
pub enum Then {
    /// Its result is in register 2.
    Return,
    /// It is called again when the program goes on: this picture is done.
    Wait,
    /// The program goes on at this address.
    Go(u32),
}

/// The functions replaced by the host, and the hardware's registers.
pub trait Host {
    fn call(&mut self, ee: &mut Ee, hook: u32) -> Result<Then>;
    fn port(&mut self, ee: &mut Ee, at: u32) -> u32;
    fn set_port(&mut self, ee: &mut Ee, at: u32, value: u64) -> Result<()>;
    /// Something ended for which the program wants to be interrupted.
    fn interrupts(&mut self, ee: &mut Ee) -> Result<()>;
}

/// A decoded instruction.
#[derive(Clone, Copy)]
pub(crate) struct Op {
    pub k: K,
    /// rd, rs, rt (or the float registers of these places) and the shift.
    pub d: u8,
    pub s: u8,
    pub t: u8,
    /// The number in it, a jump's target or a hook's number.
    pub i: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum K {
    Nop,
    Sll,
    Srl,
    Sra,
    Sllv,
    Srlv,
    Srav,
    Jr,
    Jalr,
    Movz,
    Movn,
    Syscall,
    Mfhi,
    Mthi,
    Mflo,
    Mtlo,
    Dsllv,
    Dsrlv,
    Dsrav,
    Mult,
    Multu,
    Div,
    Divu,
    Addu,
    Subu,
    And,
    Or,
    Xor,
    Nor,
    Mfsa,
    Mtsa,
    Slt,
    Sltu,
    Daddu,
    Dsubu,
    Dsll,
    Dsrl,
    Dsra,
    Bltz,
    Bgez,
    Bltzl,
    Bgezl,
    J,
    Jal,
    Beq,
    Bne,
    Blez,
    Bgtz,
    Beql,
    Bnel,
    Blezl,
    Bgtzl,
    Addiu,
    Slti,
    Sltiu,
    Andi,
    Ori,
    Xori,
    Lui,
    Daddiu,
    Ldl,
    Ldr,
    Lq,
    Sq,
    Lb,
    Lh,
    Lwl,
    Lw,
    Lbu,
    Lhu,
    Lwr,
    Lwu,
    Sb,
    Sh,
    Swl,
    Sw,
    Sdl,
    Sdr,
    Swr,
    Lwc1,
    Lqc2,
    Ld,
    Swc1,
    Sqc2,
    Sd,
    Mfc1,
    Mtc1,
    Cfc1,
    Bc1f,
    Bc1t,
    Bc1fl,
    Bc1tl,
    Bc0f,
    Bc0t,
    Mfc0,
    AddS,
    SubS,
    MulS,
    DivS,
    SqrtS,
    AbsS,
    MovS,
    NegS,
    RsqrtS,
    AddaS,
    SubaS,
    MulaS,
    MaddS,
    MsubS,
    MaddaS,
    MsubaS,
    CvtW,
    MaxS,
    MinS,
    CvtS,
    CF,
    CEq,
    CLt,
    CLe,
    Madd1,
    Madd,
    Mult1,
    Mfhi1,
    Mflo1,
    Mtlo1,
    Mthi1,
    Div1,
    Divu1,
    Pextlw,
    Pextuw,
    Pcpyld,
    Pcpyud,
    Por,
    Qmfc2,
    Cfc2,
    Qmtc2,
    Ctc2,
    Cop2,
    Hook,
    Bad,
}

fn decode(w: u32, at: u32) -> Op {
    use K::*;
    let (s, t, d, sh, f) = (w >> 21 & 31, w >> 16 & 31, w >> 11 & 31, w >> 6 & 31, w & 63);
    let imm = w as u16 as i16 as i32;
    let low = (w & 0xffff) as i32;
    let to = at.wrapping_add(4).wrapping_add((imm << 2) as u32) as i32;
    let op = |k, d: u32, s: u32, t: u32, i| Op { k, d: d as u8, s: s as u8, t: t as u8, i };
    let r = |k| op(k, d, s, t, sh as i32);
    // the number's result goes to rt
    let n = |k, i| op(k, t, s, t, i);
    if w == 0 {
        return r(Nop);
    }
    match w >> 26 {
        0 => match f {
            0 => r(Sll),
            2 => r(Srl),
            3 => r(Sra),
            4 => r(Sllv),
            6 => r(Srlv),
            7 => r(Srav),
            8 => r(Jr),
            9 => r(Jalr),
            10 => r(Movz),
            11 => r(Movn),
            12 => r(Syscall),
            15 => r(Nop),
            16 => r(Mfhi),
            17 => r(Mthi),
            18 => r(Mflo),
            19 => r(Mtlo),
            20 => r(Dsllv),
            22 => r(Dsrlv),
            23 => r(Dsrav),
            24 => r(Mult),
            25 => r(Multu),
            26 => r(Div),
            27 => r(Divu),
            32 | 33 => r(Addu),
            34 | 35 => r(Subu),
            36 => r(And),
            37 => r(Or),
            38 => r(Xor),
            39 => r(Nor),
            40 => r(Mfsa),
            41 => r(Mtsa),
            42 => r(Slt),
            43 => r(Sltu),
            44 | 45 => r(Daddu),
            46 | 47 => r(Dsubu),
            56 => r(Dsll),
            58 => r(Dsrl),
            59 => r(Dsra),
            60 => op(Dsll, d, s, t, sh as i32 + 32),
            62 => op(Dsrl, d, s, t, sh as i32 + 32),
            63 => op(Dsra, d, s, t, sh as i32 + 32),
            _ => op(Bad, 0, 0, 0, w as i32),
        },
        1 => match t {
            0 => n(Bltz, to),
            1 => n(Bgez, to),
            2 => n(Bltzl, to),
            3 => n(Bgezl, to),
            _ => op(Bad, 0, 0, 0, w as i32),
        },
        o @ (2 | 3) => {
            op(if o == 2 { J } else { Jal }, 0, 0, 0, ((w & 0x3ff_ffff) << 2 | at.wrapping_add(4) & 0xf000_0000) as i32)
        }
        4 => n(Beq, to),
        5 => n(Bne, to),
        6 => n(Blez, to),
        7 => n(Bgtz, to),
        8 | 9 => n(Addiu, imm),
        10 => n(Slti, imm),
        11 => n(Sltiu, imm),
        12 => n(Andi, low),
        13 => n(Ori, low),
        14 => n(Xori, low),
        15 => n(Lui, (w << 16) as i32),
        16 => match s {
            0 => r(Mfc0),
            8 if t & 1 == 0 => n(Bc0f, to),
            8 => n(Bc0t, to),
            // interrupts on and off
            16 => r(Nop),
            4 => r(Nop),
            _ => op(Bad, 0, 0, 0, w as i32),
        },
        17 => match s {
            0 => op(Mfc1, t, d, 0, 0),
            4 => op(Mtc1, d, t, 0, 0),
            2 => op(Cfc1, t, d, 0, 0),
            6 => r(Nop),
            8 => n([Bc1f, Bc1t, Bc1fl, Bc1tl][t as usize & 3], to),
            20 => op(CvtS, sh, d, 0, 0),
            16 => {
                let k = match f {
                    0 => AddS,
                    1 => SubS,
                    2 => MulS,
                    3 => DivS,
                    4 => SqrtS,
                    5 => AbsS,
                    6 => MovS,
                    7 => NegS,
                    22 => RsqrtS,
                    24 => AddaS,
                    25 => SubaS,
                    26 => MulaS,
                    28 => MaddS,
                    29 => MsubS,
                    30 => MaddaS,
                    31 => MsubaS,
                    36 => CvtW,
                    40 => MaxS,
                    41 => MinS,
                    48 => CF,
                    50 => CEq,
                    52 => CLt,
                    54 => CLe,
                    _ => return op(Bad, 0, 0, 0, w as i32),
                };
                op(k, sh, d, t, 0)
            }
            _ => op(Bad, 0, 0, 0, w as i32),
        },
        18 => match s {
            1 => op(Qmfc2, t, d, 0, 0),
            2 => op(Cfc2, t, d, 0, 0),
            5 => op(Qmtc2, d, t, 0, 0),
            6 => op(Ctc2, d, t, 0, 0),
            16.. => op(Cop2, 0, 0, 0, w as i32),
            _ => op(Bad, 0, 0, 0, w as i32),
        },
        20 => n(Beql, to),
        21 => n(Bnel, to),
        22 => n(Blezl, to),
        23 => n(Bgtzl, to),
        24 | 25 => n(Daddiu, imm),
        26 => n(Ldl, imm),
        27 => n(Ldr, imm),
        28 => match (f, sh) {
            (0, _) => r(Madd),
            (32, _) => r(Madd1),
            (16, _) => r(Mfhi1),
            (17, _) => r(Mthi1),
            (18, _) => r(Mflo1),
            (19, _) => r(Mtlo1),
            (24, _) => r(Mult1),
            (26, _) => r(Div1),
            (27, _) => r(Divu1),
            (8, 18) => r(Pextlw),
            (40, 18) => r(Pextuw),
            (9, 14) => r(Pcpyld),
            (41, 14) => r(Pcpyud),
            (41, 18) => r(Por),
            _ => op(Bad, 0, 0, 0, w as i32),
        },
        30 => n(Lq, imm),
        31 => n(Sq, imm),
        32 => n(Lb, imm),
        33 => n(Lh, imm),
        34 => n(Lwl, imm),
        35 => n(Lw, imm),
        36 => n(Lbu, imm),
        37 => n(Lhu, imm),
        38 => n(Lwr, imm),
        39 => n(Lwu, imm),
        40 => n(Sb, imm),
        41 => n(Sh, imm),
        42 => n(Swl, imm),
        43 => n(Sw, imm),
        44 => n(Sdl, imm),
        45 => n(Sdr, imm),
        46 => n(Swr, imm),
        // the cache's
        47 | 51 => r(Nop),
        49 => n(Lwc1, imm),
        54 => n(Lqc2, imm),
        55 => n(Ld, imm),
        57 => n(Swc1, imm),
        62 => n(Sqc2, imm),
        63 => n(Sd, imm),
        _ => op(Bad, 0, 0, 0, w as i32),
    }
}

/// The unit has neither infinity nor NaN: its largest numbers instead. Nor the numbers next to zero.
#[inline(always)]
pub fn real(bits: u32) -> f32 {
    match bits & 0x7f80_0000 {
        0 => f32::from_bits(bits & 0x8000_0000),
        0x7f80_0000 => f32::from_bits(bits & 0x8000_0000 | 0x7f7f_ffff),
        _ => f32::from_bits(bits),
    }
}
/// A result as the unit keeps it.
#[inline(always)]
pub fn kept(v: f32) -> u32 {
    let bits = v.to_bits();
    match bits & 0x7f80_0000 {
        0 => bits & 0x8000_0000,
        0x7f80_0000 => bits & 0x8000_0000 | 0x7f7f_ffff,
        _ => bits,
    }
}

/// Translated code reaches the first part by its place, up to `dark` ([`crate::translate`]).
#[repr(C)]
pub struct Ee {
    pub r: [[u64; 2]; 32],
    pub hi: [u64; 2],
    pub lo: [u64; 2],
    pub f: [u32; 32],
    pub acc: f32,
    pub cond: u32,
    /// How many instructions translated code did since the last look.
    pub ran: u64,
    /// The host has something for [`Host::interrupts`]: 1.
    pub irq: u32,
    /// Nobody will see this beat: translated code does not build the figures and the stage.
    pub dark: u32,
    sa: u32,
    pub pc: u32,
    pub ram: Vec<u8>,
    pub scratch: Vec<u8>,
    /// The first vector unit: the program uses it as a part of the processor.
    pub vu0: Vu,
    pub(crate) code: Vec<Op>,
    pub(crate) base: u32,
    /// Where functions and data are.
    pub names: HashMap<String, u32>,
    /// Where all functions start; several may have one name.
    pub(crate) functions: Vec<u32>,
    pub steps: u64,
    inside: bool,
    /// The translated function an instruction may start, and at which of its parts; none: 0.
    pub fast: Vec<[u32; 2]>,
}

macro_rules! access {
    ($get:ident, $set:ident, $t:ty) => {
        #[inline(always)]
        pub fn $get(&self, a: u32) -> $t {
            const N: usize = size_of::<$t>();
            let mut b = [0; N];
            let at = a as usize;
            if at < RAM {
                b.copy_from_slice(&self.ram[at..at + N]);
            } else {
                b.copy_from_slice(&self.far(a)[..N]);
            }
            <$t>::from_le_bytes(b)
        }
        #[inline(always)]
        pub fn $set(&mut self, a: u32, v: $t) {
            const N: usize = size_of::<$t>();
            let at = a as usize;
            if at < RAM {
                self.ram[at..at + N].copy_from_slice(&v.to_le_bytes());
            } else {
                self.far_mut(a)[..N].copy_from_slice(&v.to_le_bytes());
            }
        }
    };
}

/// A 32-bit result fills the register with its sign.
#[inline(always)]
fn wide(v: u32) -> u64 {
    v as i32 as i64 as u64
}
/// The hardware's registers: 0x10000000 to 0x13ffffff.
#[inline(always)]
fn port(a: u32) -> bool {
    a >> 26 == 4 && a >> 24 != 0x11
}

impl Ee {
    /// Ready to run a program (an ELF file with its symbols).
    pub fn new(elf: &[u8]) -> Result<Self> {
        ensure!(elf.starts_with(b"\x7fELF\x01\x01"), "no program");
        let word = |at: usize| -> Result<u32> {
            Ok(u32::from_le_bytes(elf.get(at..at + 4).context("the program is cut off")?.try_into()?))
        };
        let head = word(28)? as usize;
        let (from, to, len) = (word(head + 4)? as usize, word(head + 8)?, word(head + 16)? as usize);
        let body = elf.get(from..from + len).context("the program is cut off")?;
        ensure!((to as usize) < RAM && body.len() < RAM - to as usize, "the program is too large");
        // a few bytes more: an access never runs over the end
        let mut ram = vec![0; RAM + 16];
        ram[to as usize..to as usize + len].copy_from_slice(body);
        let (names, functions) = names(elf)?;
        // the code ends where the data begins
        let end = 0x30_6f20;
        let code = (to..end)
            .step_by(4)
            .map(|at| {
                let k = at as usize;
                decode(u32::from_le_bytes([ram[k], ram[k + 1], ram[k + 2], ram[k + 3]]), at)
            })
            .collect();
        Ok(Self {
            ram,
            scratch: vec![0; 0x4010],
            r: [[0; 2]; 32],
            hi: [0; 2],
            lo: [0; 2],
            sa: 0,
            f: [0; 32],
            acc: 0.,
            cond: 0,
            ran: 0,
            irq: 0,
            dark: 0,
            pc: word(24)?,
            vu0: Vu::new(0x1000),
            code,
            base: to,
            names,
            functions,
            steps: 0,
            inside: false,
            fast: vec![],
        })
    }
    /// The host answers at this address.
    pub fn hooked(&self, at: u32) -> bool {
        self.code.get((at.wrapping_sub(self.base) / 4) as usize).is_some_and(|op| op.k == K::Hook)
    }
    /// The host answers in place of the instruction at this address.
    pub fn hook(&mut self, at: u32, id: u32) -> Result<()> {
        let op = self.code.get_mut((at.wrapping_sub(self.base) / 4) as usize).context("no code to replace")?;
        *op = Op { k: K::Hook, d: 0, s: 0, t: 0, i: id as i32 };
        Ok(())
    }
    /// The memory that is not the main one, from an address on: at least sixteen bytes.
    fn far(&self, a: u32) -> &[u8] {
        let at = a as usize;
        match a >> 24 {
            0x70..0x80 => &self.scratch[at & 0x3fff..],
            0x11 if at >> 14 & 1 == 1 => &self.vu0.mem[at & 0xfff..],
            _ => &self.ram[at & (RAM - 1)..],
        }
    }
    fn far_mut(&mut self, a: u32) -> &mut [u8] {
        let at = a as usize;
        match a >> 24 {
            0x70..0x80 => &mut self.scratch[at & 0x3fff..],
            0x11 if at >> 14 & 1 == 1 => &mut self.vu0.mem[at & 0xfff..],
            _ => &mut self.ram[at & (RAM - 1)..],
        }
    }
    access!(u8, set_u8, u8);
    access!(u16, set_u16, u16);
    access!(u32, set_u32, u32);
    access!(u64, set_u64, u64);
    access!(u128, set_u128, u128);
    pub fn arg(&self, n: usize) -> u32 {
        self.r[4 + n][0] as u32
    }
    pub fn answer(&mut self, v: u32) {
        self.r[2][0] = wide(v);
    }
    pub fn text(&self, at: u32) -> String {
        (at..).map(|a| self.u8(a)).take_while(|&b| b != 0).take(256).map(char::from).collect()
    }
    /// A text's bytes, up to its end.
    pub fn until_zero(&self, at: u32) -> &[u8] {
        let all = self.bytes(at, RAM);
        &all[..all.iter().position(|b| *b == 0).unwrap_or(all.len())]
    }
    pub fn bytes(&self, at: u32, len: usize) -> &[u8] {
        let (m, at) = if at >> 28 == 7 || at >> 31 == 1 {
            (&self.scratch[..0x4000], at as usize & 0x3fff)
        } else {
            (&self.ram[..RAM], at as usize & (RAM - 1))
        };
        &m[at..at.saturating_add(len).min(m.len())]
    }
    pub fn write(&mut self, at: u32, data: &[u8]) {
        let (m, at) = if at >> 28 == 7 || at >> 31 == 1 {
            (&mut self.scratch[..0x4000], at as usize & 0x3fff)
        } else {
            (&mut self.ram[..RAM], at as usize & (RAM - 1))
        };
        let end = (at + data.len()).min(m.len());
        m[at..end].copy_from_slice(&data[..end - at]);
    }

    /// Calls a function of the program between two of its instructions, as an interrupt.
    pub fn interrupt(&mut self, host: &mut impl Host, pc: u32, args: &[u32]) -> Result<()> {
        let (r, hi, lo, sa, f, acc, cond, at) =
            (self.r, self.hi, self.lo, self.sa, self.f, self.acc, self.cond, self.pc);
        self.r[31][0] = HOME.into();
        self.r[29][0] = wide((self.r[29][0] as u32).wrapping_sub(0x200) & !15);
        for (k, a) in args.iter().enumerate() {
            self.r[4 + k][0] = wide(*a);
        }
        self.pc = pc;
        let inside = std::mem::replace(&mut self.inside, true);
        self.run(host)?;
        self.inside = inside;
        ensure!(self.pc == HOME, "an interrupt waits");
        (self.r, self.hi, self.lo, self.sa, self.f, self.acc, self.cond, self.pc) = (r, hi, lo, sa, f, acc, cond, at);
        Ok(())
    }

    /// Until the program waits for the next picture.
    pub fn run(&mut self, host: &mut impl Host) -> Result<()> {
        use K::*;
        let mut pc = self.pc;
        let mut left = 400_000_000_u64;
        // the next instruction is not to be found translated
        let mut plain = false;
        // after a function: interrupts come here (inside of one they wait)
        macro_rules! returned {
            () => {
                if self.irq != 0 && !self.inside {
                    self.irq = 0;
                    self.pc = pc;
                    if let Err(e) = host.interrupts(self) {
                        break Err(e);
                    }
                }
            };
        }
        let result = loop {
            let at = (pc.wrapping_sub(self.base) >> 2) as usize;
            let Some(&op) = self.code.get(at) else {
                if pc == HOME {
                    break Ok(());
                }
                break Err(anyhow::anyhow!("the program left its code"));
            };
            if !std::mem::take(&mut plain)
                && let Some([table, part]) = self.fast.get(at)
                && *table != 0
            {
                let (table, part, me) = (*table, *part, std::ptr::from_mut(self));
                let to =
                    crate::fast::call(table, me, self.ram.as_mut_ptr(), self.scratch.as_mut_ptr(), &mut self.vu0, part);
                pc = to & !3;
                if let Some(e) = self.vu0.failed.take() {
                    break Err(e);
                }
                plain = to & 2 != 0;
                left = left.saturating_sub(std::mem::take(&mut self.ran));
                if left == 0 {
                    break Err(anyhow::anyhow!("the program does not come to an end"));
                }
                if to & 1 == 1 {
                    returned!();
                }
                continue;
            }
            left -= 1;
            if left == 0 {
                break Err(anyhow::anyhow!("the program does not come to an end"));
            }
            let (s, t) = (self.r[op.s as usize & 31][0], self.r[op.t as usize & 31][0]);
            macro_rules! branch {
                ($when:expr) => {{
                    let to = if $when { op.i as u32 } else { pc.wrapping_add(8) };
                    let slot = self.code[at + 1];
                    if let Err(e) = self.step(slot, host) {
                        break Err(e);
                    }
                    pc = to;
                    continue;
                }};
            }
            // the instruction after it runs only when it jumps
            macro_rules! likely {
                ($when:expr) => {{
                    if $when {
                        branch!(true)
                    }
                    pc = pc.wrapping_add(8);
                    continue;
                }};
            }
            macro_rules! jump {
                ($to:expr) => {{
                    let to = $to;
                    let slot = self.code[at + 1];
                    if let Err(e) = self.step(slot, host) {
                        break Err(e);
                    }
                    pc = to;
                    continue;
                }};
            }
            match op.k {
                Beq => branch!(s == t),
                Bne => branch!(s != t),
                Blez => branch!(s as i64 <= 0),
                Bgtz => branch!(s as i64 > 0),
                Bltz => branch!((s as i64) < 0),
                Bgez => branch!(s as i64 >= 0),
                Beql => likely!(s == t),
                Bnel => likely!(s != t),
                Blezl => likely!(s as i64 <= 0),
                Bgtzl => likely!(s as i64 > 0),
                Bltzl => likely!((s as i64) < 0),
                Bgezl => likely!(s as i64 >= 0),
                Bc1f => branch!(self.cond == 0),
                Bc1t => branch!(self.cond != 0),
                Bc1fl => likely!(self.cond == 0),
                Bc1tl => likely!(self.cond != 0),
                // a transfer is always done
                Bc0f => branch!(false),
                Bc0t => branch!(true),
                J => jump!(op.i as u32),
                Jal => {
                    self.r[31][0] = pc.wrapping_add(8).into();
                    jump!(op.i as u32)
                }
                Jr => {
                    let slot = self.code[at + 1];
                    if let Err(e) = self.step(slot, host) {
                        break Err(e);
                    }
                    pc = s as u32;
                    returned!();
                    continue;
                }
                Jalr => {
                    self.r[op.d as usize & 31][0] = pc.wrapping_add(8).into();
                    jump!(s as u32)
                }
                Hook | Syscall => {
                    self.pc = pc;
                    let id = if op.k == Hook { op.i as u32 } else { u32::MAX };
                    match host.call(self, id) {
                        Ok(Then::Return) if op.k == Hook => pc = self.r[31][0] as u32,
                        Ok(Then::Return) => pc = pc.wrapping_add(4),
                        Ok(Then::Go(to)) => pc = to,
                        Ok(Then::Wait) => break Ok(()),
                        Err(e) => break Err(e),
                    }
                    continue;
                }
                _ => {}
            }
            if let Err(e) = self.step(op, host) {
                break Err(e);
            }
            pc = pc.wrapping_add(4);
        };
        self.steps += 400_000_000 - left;
        self.pc = pc;
        result.with_context(|| self.place(pc))
    }

    /// The function an address is in.
    pub fn place(&self, pc: u32) -> String {
        let of = |pc: u32| {
            self.names
                .iter()
                .filter(|(_, a)| **a <= pc && **a >= self.base)
                .max_by_key(|(_, a)| **a)
                .map_or_else(|| format!("{pc:x}"), |(n, a)| format!("{n}+{:x}", pc - a))
        };
        format!("at {pc:x} {} from {}", of(pc), of(self.r[31][0] as u32))
    }

    #[inline(always)]
    fn step(&mut self, op: Op, host: &mut impl Host) -> Result<()> {
        use K::*;
        let (di, si, ti) = (op.d as usize & 31, op.s as usize & 31, op.t as usize & 31);
        let (s, t) = (self.r[si][0], self.r[ti][0]);
        let at = (s as u32).wrapping_add(op.i as u32);
        let (fs, ft) = (self.f[si], self.f[ti]);
        macro_rules! set {
            ($v:expr) => {{
                let v = $v;
                if di != 0 {
                    self.r[di][0] = v;
                }
            }};
        }
        macro_rules! float {
            ($v:expr) => {{
                let v = $v;
                self.f[di] = kept(v);
            }};
        }
        match op.k {
            Nop => {}
            Sll => set!(wide((t as u32) << op.i)),
            Srl => set!(wide(t as u32 >> op.i)),
            Sra => set!(wide((t as i32 >> op.i) as u32)),
            Sllv => set!(wide((t as u32) << (s & 31))),
            Srlv => set!(wide(t as u32 >> (s & 31))),
            Srav => set!(wide((t as i32 >> (s & 31)) as u32)),
            Movz => {
                if t == 0 {
                    set!(s)
                }
            }
            Movn => {
                if t != 0 {
                    set!(s)
                }
            }
            Mfhi => set!(self.hi[0]),
            Mthi => self.hi[0] = s,
            Mflo => set!(self.lo[0]),
            Mtlo => self.lo[0] = s,
            Mfhi1 => set!(self.hi[1]),
            Mthi1 => self.hi[1] = s,
            Mflo1 => set!(self.lo[1]),
            Mtlo1 => self.lo[1] = s,
            Dsllv => set!(t << (s & 63)),
            Dsrlv => set!(t >> (s & 63)),
            Dsrav => set!((t as i64 >> (s & 63)) as u64),
            Mult | Mult1 | Madd | Madd1 => {
                let p = usize::from(matches!(op.k, Mult1 | Madd1));
                let mut v = s as i32 as i64 * t as i32 as i64;
                if matches!(op.k, Madd | Madd1) {
                    v = v.wrapping_add((self.hi[p] << 32 | self.lo[p] & 0xffff_ffff) as i64);
                }
                (self.lo[p], self.hi[p]) = (wide(v as u32), wide((v >> 32) as u32));
                set!(self.lo[p]);
            }
            Multu => {
                let v = (s & 0xffff_ffff) * (t & 0xffff_ffff);
                (self.lo[0], self.hi[0]) = (wide(v as u32), wide((v >> 32) as u32));
                set!(self.lo[0]);
            }
            Div | Div1 => {
                let p = usize::from(op.k == Div1);
                let (a, b) = (s as i32, t as i32);
                let (q, m) =
                    if b == 0 { (if a < 0 { 1 } else { -1 }, a) } else { (a.wrapping_div(b), a.wrapping_rem(b)) };
                (self.lo[p], self.hi[p]) = (wide(q as u32), wide(m as u32));
            }
            Divu | Divu1 => {
                let p = usize::from(op.k == Divu1);
                let (a, b) = (s as u32, t as u32);
                let (q, m) = (a.checked_div(b).unwrap_or(u32::MAX), a.checked_rem(b).unwrap_or(a));
                (self.lo[p], self.hi[p]) = (wide(q), wide(m));
            }
            Addu => set!(wide((s as u32).wrapping_add(t as u32))),
            Subu => set!(wide((s as u32).wrapping_sub(t as u32))),
            And => set!(s & t),
            Or => set!(s | t),
            Xor => set!(s ^ t),
            Nor => set!(!(s | t)),
            Mfsa => set!(self.sa.into()),
            Mtsa => self.sa = s as u32,
            Slt => set!(((s as i64) < t as i64).into()),
            Sltu => set!((s < t).into()),
            Daddu => set!(s.wrapping_add(t)),
            Dsubu => set!(s.wrapping_sub(t)),
            Dsll => set!(t << op.i),
            Dsrl => set!(t >> op.i),
            Dsra => set!((t as i64 >> op.i) as u64),
            Addiu => set!(wide(at)),
            Slti => set!(((s as i64) < i64::from(op.i)).into()),
            Sltiu => set!((s < i64::from(op.i) as u64).into()),
            Andi => set!(s & op.i as u64),
            Ori => set!(s | op.i as u64),
            Xori => set!(s ^ op.i as u64),
            Lui => set!(wide(op.i as u32)),
            Daddiu => set!(s.wrapping_add(i64::from(op.i) as u64)),
            Lb => set!(self.u8(at) as i8 as i64 as u64),
            Lbu => set!(self.u8(at).into()),
            Lh => set!(self.u16(at) as i16 as i64 as u64),
            Lhu => set!(self.u16(at).into()),
            Lw | Lwu => {
                let v = if port(at) { host.port(self, at) } else { self.u32(at) };
                set!(if op.k == Lw { wide(v) } else { v.into() });
            }
            Ld => {
                let v = if port(at) { host.port(self, at).into() } else { self.u64(at) };
                set!(v);
            }
            Lq => {
                let v = self.u128(at & !15);
                if di != 0 {
                    self.r[di] = [v as u64, (v >> 64) as u64];
                }
            }
            Lwl => {
                let (m, by) = (self.u32(at & !3), 24 - (at & 3) * 8);
                set!(wide(m << by | t as u32 & ((1_u64 << by) - 1) as u32));
            }
            Lwr => {
                let (m, by) = (self.u32(at & !3), (at & 3) * 8);
                let v = m >> by | t as u32 & !(u32::MAX >> by);
                // (only a whole word has a sign)
                set!(if by == 0 { wide(v) } else { t & 0xffff_ffff_0000_0000 | u64::from(v) });
            }
            Ldl => {
                let (m, by) = (self.u64(at & !7), 56 - (at & 7) * 8);
                set!(m << by | t & ((1_u64 << by) - 1));
            }
            Ldr => {
                let (m, by) = (self.u64(at & !7), (at & 7) * 8);
                set!(m >> by | t & !(u64::MAX >> by));
            }
            Sb => self.set_u8(at, t as u8),
            Sh => self.set_u16(at, t as u16),
            Sw => {
                if port(at) {
                    return host.set_port(self, at, t);
                }
                self.set_u32(at, t as u32);
            }
            Sd => {
                if port(at) {
                    return host.set_port(self, at, t);
                }
                self.set_u64(at, t);
            }
            Sq => {
                if port(at) {
                    bail!("sixteen bytes to the hardware at {at:x}");
                }
                self.set_u128(at & !15, u128::from(self.r[ti][1]) << 64 | u128::from(t));
            }
            Swl => {
                let (a, by) = (at & !3, 24 - (at & 3) * 8);
                let keep = !(u32::MAX >> by);
                self.set_u32(a, self.u32(a) & keep | t as u32 >> by);
            }
            Swr => {
                let (a, by) = (at & !3, (at & 3) * 8);
                self.set_u32(a, self.u32(a) & ((1_u64 << by) - 1) as u32 | (t as u32) << by);
            }
            Sdl => {
                let (a, by) = (at & !7, 56 - (at & 7) * 8);
                self.set_u64(a, self.u64(a) & !(u64::MAX >> by) | t >> by);
            }
            Sdr => {
                let (a, by) = (at & !7, (at & 7) * 8);
                self.set_u64(a, self.u64(a) & ((1_u64 << by) - 1) | t << by);
            }
            Lwc1 => self.f[ti] = self.u32(at),
            Swc1 => self.set_u32(at, ft),
            Lqc2 => {
                let v = self.u128(at & !15);
                self.vu0.set_vf(ti, v);
            }
            Sqc2 => {
                let v = self.vu0.vf_bits(ti);
                self.set_u128(at & !15, v);
            }
            Mfc1 => set!(wide(fs)),
            Mtc1 => self.f[di] = s as u32,
            Cfc1 => set!(if si == 31 { u64::from(self.cond) << 23 | 0x0100_0001 } else { 0x2e00 }),
            Mfc0 => set!(if op.d == 9 { wide(self.steps as u32) } else { 0 }),
            AddS => float!(real(fs) + real(ft)),
            SubS => float!(real(fs) - real(ft)),
            MulS => float!(real(fs) * real(ft)),
            DivS => {
                let (a, b) = (real(fs), real(ft));
                self.f[di] = if b == 0. { (fs ^ ft) & 0x8000_0000 | 0x7f7f_ffff } else { kept(a / b) };
            }
            SqrtS => float!(real(ft).abs().sqrt()),
            RsqrtS => {
                let b = real(ft).abs().sqrt();
                self.f[di] = if b == 0. { (fs ^ ft) & 0x8000_0000 | 0x7f7f_ffff } else { kept(real(fs) / b) };
            }
            AbsS => self.f[di] = fs & 0x7fff_ffff,
            MovS => self.f[di] = fs,
            NegS => self.f[di] = fs ^ 0x8000_0000,
            AddaS => self.acc = f32::from_bits(kept(real(fs) + real(ft))),
            SubaS => self.acc = f32::from_bits(kept(real(fs) - real(ft))),
            MulaS => self.acc = f32::from_bits(kept(real(fs) * real(ft))),
            MaddS => float!(self.acc + f32::from_bits(kept(real(fs) * real(ft)))),
            MsubS => float!(self.acc - f32::from_bits(kept(real(fs) * real(ft)))),
            MaddaS => self.acc = f32::from_bits(kept(self.acc + f32::from_bits(kept(real(fs) * real(ft))))),
            MsubaS => self.acc = f32::from_bits(kept(self.acc - f32::from_bits(kept(real(fs) * real(ft))))),
            CvtW => self.f[di] = real(fs) as i32 as u32,
            CvtS => self.f[di] = (fs as i32 as f32).to_bits(),
            MaxS => self.f[di] = if real(fs) > real(ft) { fs } else { ft },
            MinS => self.f[di] = if real(fs) < real(ft) { fs } else { ft },
            CF => self.cond = 0,
            CEq => self.cond = (real(fs) == real(ft)).into(),
            CLt => self.cond = (real(fs) < real(ft)).into(),
            CLe => self.cond = (real(fs) <= real(ft)).into(),
            Pextlw | Pextuw => {
                let p = usize::from(op.k == Pextuw);
                let (a, b) = (self.r[si][p], self.r[ti][p]);
                if di != 0 {
                    self.r[di] = [b & 0xffff_ffff | a << 32, b >> 32 | a & 0xffff_ffff_0000_0000];
                }
            }
            Pcpyld => {
                if di != 0 {
                    self.r[di] = [t, s];
                }
            }
            Pcpyud => {
                if di != 0 {
                    self.r[di] = [self.r[si][1], self.r[ti][1]];
                }
            }
            Por => {
                if di != 0 {
                    self.r[di] = [s | t, self.r[si][1] | self.r[ti][1]];
                }
            }
            Qmfc2 => {
                let v = self.vu0.vf_bits(si);
                if di != 0 {
                    self.r[di] = [v as u64, (v >> 64) as u64];
                }
            }
            Qmtc2 => self.vu0.set_vf(di, u128::from(self.r[si][1]) << 64 | u128::from(s)),
            Cfc2 => set!(wide(self.vu0.control(si))),
            Ctc2 => self.vu0.set_control(di, s as u32),
            Cop2 => self.vu0.macro_mode(op.i as u32)?,
            Bad => bail!("unknown instruction {:08x}", op.i),
            other => bail!("{other:?} after a jump"),
        }
        Ok(())
    }
}

/// The program's own names, from its debug symbols.
fn names(elf: &[u8]) -> Result<(HashMap<String, u32>, Vec<u32>)> {
    let half = |at: usize| elf.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let word = |at: usize| elf.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let read = || {
        let (table, count) = (word(32)?, half(48)? as usize);
        let head = (0..count).map(|k| table + k * 40).find(|h| word(h + 4) == Some(0x7000_0005))?;
        let at = word(head + 16)?;
        let (count, list, text) = (word(at + 88)?, word(at + 92)?, word(at + 68)?);
        let (mut all, mut functions) = (HashMap::new(), vec![]);
        for k in 0..count {
            let e = list + k * 16;
            let name = elf.get(text + word(e + 4)?..)?;
            let name = &name[..name.iter().position(|b| *b == 0)?];
            let at = word(e + 8)? as u32;
            // (a kind of 6 or 14: a function of the program, or of one file)
            if matches!(word(e + 12)? & 63, 6 | 14) {
                functions.push(at);
            }
            all.insert(String::from_utf8_lossy(name).into_owned(), at);
        }
        Some((all, functions))
    };
    read().filter(|n| !n.0.is_empty()).context("the program has no symbols")
}

#[cfg(test)]
pub(crate) mod tests {
    /// A program file with one name in it and no code.
    pub fn program() -> Vec<u8> {
        let mut f = vec![0; 0x200];
        let words = [
            (0, 0x464c_457f_u32),
            (4, 0x101),
            (28, 0x40),
            (0x44, 0x1f0),
            (0x48, 0x30_6f00),
            (0x50, 0x10),
            (32, 0x80),
            (48, 1),
            (0x84, 0x7000_0005),
            (0x90, 0x100),
            (0x158, 1),
            (0x15c, 0x180),
            (0x144, 0x190),
            (0x188, 0x30_6f00),
            (0x18c, 6),
            (0x190, 0x61),
        ];
        words.iter().for_each(|(at, v)| f[*at..at + 4].copy_from_slice(&v.to_le_bytes()));
        f
    }
}
