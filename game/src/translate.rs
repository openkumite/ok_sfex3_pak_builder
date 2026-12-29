//! Turns the disc's program and its drawing programs into functions of the pak's own module, while the pak is built:
//! run one instruction at a time they take twice the time a picture has.
//!
//! A function of the program becomes one here, with its registers as local variables. It is left where the program calls,
//! returns or does what is not translated: it says where to go on, and [`crate::ee`] goes on there. So every part can be
//! done either way, with the same result.
#![allow(clippy::indexing_slicing)] // registers are masked to 5 bits

use crate::{
    ee::{self, Ee, RAM},
    vu::{self, End, Pipe, Step, Vu},
};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::HashMap, mem::offset_of};
use wasm_encoder::{BlockType, Function, InstructionSink, MemArg, MemArgTarget, ValType};

const EE: u32 = 0;
const MEM: u32 = 1;
const SCRATCH: u32 = 2;
const VU: u32 = 3;
const PART: u32 = 4;
/// These only build what is drawn: skin, body parts, the stage's parts, shadows. A beat that nobody will see goes
/// without them, and the game goes on just the same: its memory stays alike but for the lists that they build.
const ONLY_SEEN: [&str; 5] = [
    "createSkinning__FP4_PLWP6_PLMDL",
    "plTrans__FP4_PLWP4_PPW",
    "drawExPrts__FP4_PLWP4_PPW",
    "JStgTrans__FP5STG_Wi",
    "kage_trans_parts__FP4_PLWP4_PPWUsP6_PLMDL",
];
/// Larger functions take the engine too long.
const LARGEST: usize = 5000;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Var {
    /// A register's lower half, a float, how many instructions were done.
    R(u8),
    F(u8),
    Acc,
    Cond,
    Ran,
    /// A vector unit's.
    V(u8),
    I(u8),
    Sticky,
}
impl Var {
    fn kind(self) -> ValType {
        match self {
            Self::R(_) | Self::Ran => ValType::I64,
            Self::F(_) | Self::Acc => ValType::F32,
            Self::V(_) => ValType::V128,
            Self::I(_) | Self::Cond | Self::Sticky => ValType::I32,
        }
    }
    fn place(self) -> (u32, usize) {
        match self {
            Self::R(n) => (EE, offset_of!(Ee, r) + usize::from(n) * 16),
            Self::F(n) => (EE, offset_of!(Ee, f) + usize::from(n) * 4),
            Self::Acc => (EE, offset_of!(Ee, acc)),
            Self::Cond => (EE, offset_of!(Ee, cond)),
            Self::Ran => (EE, offset_of!(Ee, ran)),
            Self::V(n) => (VU, offset_of!(Vu, vf) + usize::from(n) * 16),
            Self::I(n) => (VU, offset_of!(Vu, vi) + usize::from(n) * 2),
            Self::Sticky => (VU, offset_of!(Vu, sticky)),
        }
    }
}

fn arg(offset: usize) -> MemArg {
    MemArg { offset: offset as u64, align: 0, target: MemArgTarget::Memory(0), ordering: None }
}
fn mask(m: u8) -> i128 {
    (0..4).filter(|k| m & 8 >> k != 0).fold(0_u128, |v, k| v | 0xffff_ffff << (k * 32)) as i128
}
fn four(v: f32) -> i128 {
    (0..4).fold(0_u128, |a, k| a | u128::from(v.to_bits()) << (k * 32)) as i128
}

/// The functions in the module that translated code calls.
#[derive(Clone, Copy)]
struct Calls {
    micro: u32,
    kick: u32,
    control: u32,
    set_control: u32,
}

/// A function that is being written. `$f` in the comments: the way out.
struct Body {
    out: Vec<u8>,
    kinds: Vec<ValType>,
    vars: HashMap<Var, (u32, bool)>,
    /// The order they came in, so that the same disc always gives the same pak.
    order: Vec<Var>,
    /// Locals for the instruction at hand.
    spare: Vec<(ValType, u32, bool)>,
    /// Blocks around the code at hand, down to the one that is left by the way out.
    depth: u32,
    /// Floats that are as the unit keeps them.
    clean: Vec<Var>,
    calls: Calls,
    to: u32,
    /// Where and after how many instructions the interpreter takes over if an address is not in memory.
    here: (u32, i64),
    /// Flags are noted.
    flags: bool,
    /// All variables and whether they change, from writing the same function before.
    known: Vec<(Var, bool)>,
}

/// Instructions in a row.
macro_rules! w {
    ($b:expr; $($op:ident $(($($a:expr),*))?),* $(,)?) => {{ $( { $( let args = ($($a,)*); )? w!(@ $b, $op $(, args, $($a),*)?); } )* }};
    (@ $b:expr, $op:ident) => { InstructionSink::new(&mut $b.out).$op() };
    (@ $b:expr, $op:ident, $args:ident, ) => { { let () = $args; InstructionSink::new(&mut $b.out).$op() } };
    (@ $b:expr, $op:ident, $args:ident, $a:expr) => { InstructionSink::new(&mut $b.out).$op($args.0) };
    (@ $b:expr, $op:ident, $args:ident, $a:expr, $c:expr) => { InstructionSink::new(&mut $b.out).$op($args.0, $args.1) };
}

impl Body {
    fn new(calls: Calls, depth: u32) -> Self {
        let mut b = Self {
            out: vec![],
            kinds: vec![],
            vars: HashMap::new(),
            order: vec![],
            spare: vec![],
            depth,
            clean: vec![],
            calls,
            to: 0,
            here: (0, 0),
            flags: false,
            known: vec![],
        };
        b.to = b.local(ValType::I32);
        b
    }
    fn local(&mut self, kind: ValType) -> u32 {
        self.kinds.push(kind);
        PART + self.kinds.len() as u32
    }
    /// A local until the next instruction.
    fn tmp(&mut self, kind: ValType) -> u32 {
        if let Some(s) = self.spare.iter_mut().find(|s| s.0 == kind && !s.2) {
            s.2 = true;
            return s.1;
        }
        let n = self.local(kind);
        self.spare.push((kind, n, true));
        n
    }
    fn next(&mut self) {
        self.spare.iter_mut().for_each(|s| s.2 = false);
    }
    /// Takes what is on the stack.
    fn keep(&mut self, kind: ValType) -> u32 {
        let n = self.tmp(kind);
        w!(self; local_set(n));
        n
    }
    fn var(&mut self, v: Var, written: bool) -> u32 {
        if let Some(l) = self.vars.get_mut(&v) {
            l.1 |= written;
            return l.0;
        }
        let n = self.local(v.kind());
        self.vars.insert(v, (n, written));
        self.order.push(v);
        n
    }
    fn get(&mut self, v: Var) {
        match v {
            Var::R(0) => w!(self; i64_const(0)),
            Var::I(0) => w!(self; i32_const(0)),
            _ => {
                let n = self.var(v, false);
                w!(self; local_get(n));
            }
        }
    }
    fn set(&mut self, v: Var) {
        if matches!(v, Var::R(0) | Var::I(0) | Var::V(0)) {
            w!(self; drop);
            return;
        }
        let n = self.var(v, true);
        self.clean.retain(|c| *c != v);
        w!(self; local_set(n));
    }
    fn begin(&mut self, kind: BlockType) {
        self.depth += 1;
        w!(self; if_(kind));
    }
    fn end(&mut self) {
        self.depth -= 1;
        w!(self; end);
    }
    /// Counts instructions.
    fn count(&mut self, n: i64) {
        if n > 0 {
            self.get(Var::Ran);
            w!(self; i64_const(n), i64_add);
            self.set(Var::Ran);
        }
    }
    /// Leaves the function; where to go on is on the stack.
    fn leave(&mut self) {
        let (to, depth) = (self.to, self.depth);
        w!(self; local_set(to), br(depth));
    }
    fn leave_to(&mut self, to: u32) {
        w!(self; i32_const(to as i32));
        self.leave();
    }
    /// The interpreter does this instruction.
    fn give_up(&mut self) {
        let (at, done) = self.here;
        self.count(done);
        self.leave_to(at | 2);
    }

    /// Variables from memory, or back to it.
    fn load_all(&mut self, vars: &[Var]) {
        for v in vars {
            let ((base, at), to) = (v.place(), self.var(*v, false));
            w!(self; local_get(base));
            match (v, v.kind()) {
                (Var::I(_), _) => w!(self; i32_load16_u(arg(at))),
                (_, ValType::I64) => w!(self; i64_load(arg(at))),
                (_, ValType::F32) => w!(self; f32_load(arg(at))),
                (_, ValType::V128) => w!(self; v128_load(arg(at))),
                _ => w!(self; i32_load(arg(at))),
            }
            w!(self; local_set(to));
        }
    }
    fn store_all(&mut self, vars: &[Var]) {
        for v in vars {
            let ((base, at), from) = (v.place(), self.var(*v, false));
            w!(self; local_get(base), local_get(from));
            match (v, v.kind()) {
                (Var::I(_), _) => w!(self; i32_store16(arg(at))),
                (_, ValType::I64) => w!(self; i64_store(arg(at))),
                (_, ValType::F32) => w!(self; f32_store(arg(at))),
                (_, ValType::V128) => w!(self; v128_store(arg(at))),
                _ => w!(self; i32_store(arg(at))),
            }
        }
    }
    /// All variables, and those that change.
    fn all(&self) -> Vec<(Var, bool)> {
        self.order.iter().map(|v| (*v, self.vars[v].1)).collect()
    }
    /// Calls another function of the program. Where it does not simply come back, all go back to the interpreter.
    fn call(&mut self, function: u32, back: u32) {
        let known = std::mem::take(&mut self.known);
        let changed: Vec<Var> = known.iter().filter(|v| v.1).map(|v| v.0).collect();
        let all: Vec<Var> = known.iter().map(|v| v.0).collect();
        self.known = known;
        self.store_all(&changed);
        let to = self.to;
        w!(self; local_get(EE), local_get(MEM), local_get(SCRATCH), local_get(VU), i32_const(0), call(function), local_tee(to));
        w!(self; i32_const((back | 1) as i32), i32_ne, local_get(EE), i32_load(arg(offset_of!(Ee, irq))), i32_or);
        // (nothing is left to store)
        w!(self; if_(BlockType::Empty), local_get(to), return_, end);
        self.load_all(&all);
        self.clean.clear();
    }

    /// The vector unit runs one of its own programs.
    fn micro(&mut self, w: u32) {
        let its = |v: &Var| v.place().0 == VU;
        let all: Vec<Var> = self.known.iter().map(|v| v.0).filter(its).collect();
        let changed: Vec<Var> = self.known.iter().filter(|v| v.1).map(|v| v.0).filter(its).collect();
        self.store_all(&changed);
        w!(self; local_get(VU));
        match w & 63 {
            56 => w!(self; i32_const((w >> 6 & 0x7fff) as i32)),
            _ => self.get(Var::I((w >> 11 & 15) as u8)),
        }
        let f = self.calls.micro;
        w!(self; call(f));
        self.load_all(&all);
    }

    /// The code with what goes around it: all variables come from memory, and the changed ones go back.
    fn finish(mut self) -> Function {
        let code = std::mem::take(&mut self.out);
        let all = self.order.clone();
        self.load_all(&all);
        self.out.extend(code);
        let changed: Vec<Var> = all.into_iter().filter(|v| self.vars[v].1).collect();
        self.store_all(&changed);
        let to = self.to;
        w!(self; local_get(to), end);
        let mut f = Function::new_with_locals_types(self.kinds);
        f.raw(self.out);
        f
    }
}

// The main processor.
impl Body {
    /// A register's low 32 bits.
    fn word(&mut self, n: u8) {
        self.get(Var::R(n));
        w!(self; i32_wrap_i64);
    }
    /// A 32-bit result fills the register with its sign.
    fn set_wide(&mut self, n: u8) {
        w!(self; i64_extend_i32_s);
        self.set(Var::R(n));
    }
    /// The address of an instruction's memory, as a pointer. What is not memory is given up.
    fn address(&mut self, base: u8, i: i32, low: i32) -> u32 {
        let (a, p) = (self.tmp(ValType::I32), self.tmp(ValType::I32));
        self.word(base);
        w!(self; i32_const(i), i32_add);
        if low != 0 {
            w!(self; i32_const(!low), i32_and);
        }
        w!(self; local_tee(a), local_get(MEM), i32_add, local_set(p), local_get(a), i32_const(RAM as i32), i32_ge_u);
        self.begin(BlockType::Empty);
        w!(self; local_get(a), i32_const(28), i32_shr_u, i32_const(7), i32_ne);
        self.begin(BlockType::Empty);
        self.give_up();
        self.end();
        w!(self; local_get(a), i32_const(0x3fff), i32_and, local_get(SCRATCH), i32_add, local_set(p));
        self.end();
        p
    }
    /// The number on the stack as the unit has it: neither infinite nor next to zero.
    fn as_kept(&mut self) {
        let (v, b) = (self.tmp(ValType::F32), self.tmp(ValType::I32));
        w!(self; local_tee(v), i32_reinterpret_f32, local_tee(b), i32_const(0x7fff_ffff), i32_and, i32_const(0x80_0000), i32_sub,
            i32_const(0x7f00_0000), i32_lt_u);
        self.begin(BlockType::Result(ValType::F32));
        w!(self; local_get(v), else_, i32_const(i32::MIN), i32_const(0x7f7f_ffff), local_get(b), i32_const(0x7f80_0000), i32_and,
            i32_eqz, i32_eqz, i32_mul, i32_or, local_get(b), i32_const(0x7f7f_ffff), i32_or, i32_and);
        // (the sign, and for the largest exponent all below it)
        w!(self; f32_reinterpret_i32);
        self.end();
    }
    fn float(&mut self, n: u8) {
        self.get(Var::F(n));
        if !self.clean.contains(&Var::F(n)) {
            self.as_kept();
        }
    }
    fn set_float(&mut self, v: Var) {
        self.as_kept();
        self.set(v);
        self.clean.push(v);
    }
    /// Both numbers of a float instruction, and an operation.
    fn floats(&mut self, s: u8, t: u8) {
        self.float(s);
        self.float(t);
    }
    /// `a / b`, or the largest number.
    fn quotient(&mut self, op: &ee::Op, b: u32) {
        let a = self.tmp(ValType::F32);
        self.float(op.s);
        w!(self; local_set(a), local_get(b), f32_const(0_f32.into()), f32_eq);
        self.begin(BlockType::Result(ValType::F32));
        self.get(Var::F(op.s));
        w!(self; i32_reinterpret_f32);
        self.get(Var::F(op.t));
        w!(self; i32_reinterpret_f32, i32_xor, i32_const(i32::MIN), i32_and, i32_const(0x7f7f_ffff), i32_or, f32_reinterpret_i32, else_,
            local_get(a), local_get(b), f32_div);
        self.as_kept();
        self.end();
        self.set(Var::F(op.d));
        self.clean.push(Var::F(op.d));
    }
    fn high(n: u8) -> MemArg {
        arg(offset_of!(Ee, r) + usize::from(n) * 16 + 8)
    }

    /// An instruction that neither jumps nor calls. False: it is not translated (and nothing was written).
    fn instruction(&mut self, op: &ee::Op) -> Result<bool> {
        use ValType::{F32, I32, I64};
        use ee::K::*;
        let (d, s, t, i) = (op.d & 31, op.s & 31, op.t & 31, op.i);
        let (rd, rs, rt) = (Var::R(d), Var::R(s), Var::R(t));
        self.next();
        // two registers and an operation on all 64 bits, or on the lower ones
        macro_rules! long {
            ($($op:ident),*) => {{
                self.get(rs);
                self.get(rt);
                w!(self; $($op),*);
                self.set(rd);
            }};
        }
        macro_rules! short {
            ($op:ident) => {{
                self.word(s);
                self.word(t);
                w!(self; $op);
                self.set_wide(d);
            }};
        }
        macro_rules! by {
            ($op:ident) => {{
                self.word(t);
                w!(self; i32_const(i), $op);
                self.set_wide(d);
            }};
        }
        macro_rules! shift {
            ($op:ident) => {{
                self.word(t);
                self.word(s);
                w!(self; $op);
                self.set_wide(d);
            }};
        }
        macro_rules! long_by {
            ($op:ident) => {{
                self.get(rt);
                w!(self; i64_const(i.into()), $op);
                self.set(rd);
            }};
        }
        macro_rules! long_shift {
            ($op:ident) => {{
                self.get(rt);
                self.get(rs);
                w!(self; $op);
                self.set(rd);
            }};
        }
        macro_rules! number {
            ($($op:ident),*) => {{
                self.get(rs);
                w!(self; i64_const(i.into()), $($op),*);
                self.set(rd);
            }};
        }
        macro_rules! load {
            ($op:ident) => {{
                let p = self.address(s, i, 0);
                w!(self; local_get(p), $op(arg(0)));
                self.set(rd);
            }};
        }
        macro_rules! store {
            ($op:ident) => {{
                let p = self.address(s, i, 0);
                w!(self; local_get(p));
                self.get(rt);
                w!(self; $op(arg(0)));
            }};
        }
        macro_rules! compare {
            ($op:ident) => {{
                self.floats(s, t);
                w!(self; $op);
                self.set(Var::Cond);
            }};
        }
        let (hi, lo) = (offset_of!(Ee, hi), offset_of!(Ee, lo));
        match op.k {
            Nop => {}
            Sll => by!(i32_shl),
            Srl => by!(i32_shr_u),
            Sra => by!(i32_shr_s),
            Sllv => shift!(i32_shl),
            Srlv => shift!(i32_shr_u),
            Srav => shift!(i32_shr_s),
            Dsllv => long_shift!(i64_shl),
            Dsrlv => long_shift!(i64_shr_u),
            Dsrav => long_shift!(i64_shr_s),
            Dsll => long_by!(i64_shl),
            Dsrl => long_by!(i64_shr_u),
            Dsra => long_by!(i64_shr_s),
            Movz | Movn => {
                self.get(rs);
                self.get(rd);
                self.get(rt);
                w!(self; i64_eqz);
                if op.k == Movn {
                    w!(self; i32_eqz);
                }
                w!(self; select);
                self.set(rd);
            }
            Mfhi | Mflo | Mfhi1 | Mflo1 => {
                let at = if matches!(op.k, Mfhi | Mfhi1) { hi } else { lo }
                    + if matches!(op.k, Mfhi1 | Mflo1) { 8 } else { 0 };
                w!(self; local_get(EE), i64_load(arg(at)));
                self.set(rd);
            }
            Mthi | Mtlo | Mthi1 | Mtlo1 => {
                let at = if matches!(op.k, Mthi | Mthi1) { hi } else { lo }
                    + if matches!(op.k, Mthi1 | Mtlo1) { 8 } else { 0 };
                w!(self; local_get(EE));
                self.get(rs);
                w!(self; i64_store(arg(at)));
            }
            Mult | Mult1 | Madd | Madd1 | Multu => {
                let p = if matches!(op.k, Mult1 | Madd1) { 8 } else { 0 };
                for n in [s, t] {
                    self.word(n);
                    if op.k == Multu { w!(self; i64_extend_i32_u) } else { w!(self; i64_extend_i32_s) }
                }
                w!(self; i64_mul);
                if matches!(op.k, Madd | Madd1) {
                    w!(self; local_get(EE), i64_load(arg(hi + p)), i64_const(32), i64_shl, local_get(EE), i64_load32_u(arg(lo + p)),
                        i64_or, i64_add);
                }
                let v = self.keep(I64);
                w!(self; local_get(EE), local_get(v), i64_extend32_s, i64_store(arg(lo + p)));
                w!(self; local_get(EE), local_get(v), i64_const(32), i64_shr_s, i64_store(arg(hi + p)));
                w!(self; local_get(v), i64_extend32_s);
                self.set(rd);
            }
            Div | Div1 | Divu | Divu1 => {
                let p = if matches!(op.k, Div1 | Divu1) { 8 } else { 0 };
                let signed = matches!(op.k, Div | Div1);
                let [a, b] = [s, t].map(|n| {
                    self.word(n);
                    if signed {
                        w!(self; i64_extend_i32_s)
                    } else {
                        w!(self; i64_extend_i32_u)
                    }
                    self.keep(I64)
                });
                w!(self; local_get(b), i64_eqz);
                self.begin(BlockType::Empty);
                w!(self; local_get(EE), i64_const(1), i64_const(-1), local_get(a), i64_const(0), i64_lt_s, select, i64_store(arg(lo + p)));
                w!(self; local_get(EE), local_get(a), i64_extend32_s, i64_store(arg(hi + p)), else_);
                w!(self; local_get(EE), local_get(a), local_get(b));
                if signed {
                    w!(self; i64_div_s)
                } else {
                    w!(self; i64_div_u)
                }
                w!(self; i64_extend32_s, i64_store(arg(lo + p)), local_get(EE), local_get(a), local_get(b));
                if signed {
                    w!(self; i64_rem_s)
                } else {
                    w!(self; i64_rem_u)
                }
                w!(self; i64_extend32_s, i64_store(arg(hi + p)));
                self.end();
            }
            Addu => short!(i32_add),
            Subu => short!(i32_sub),
            And => long!(i64_and),
            Or => long!(i64_or),
            Xor => long!(i64_xor),
            Nor => {
                self.get(rs);
                self.get(rt);
                w!(self; i64_or, i64_const(-1), i64_xor);
                self.set(rd);
            }
            Slt => long!(i64_lt_s, i64_extend_i32_u),
            Sltu => long!(i64_lt_u, i64_extend_i32_u),
            Daddu => long!(i64_add),
            Dsubu => long!(i64_sub),
            Addiu => {
                self.word(s);
                w!(self; i32_const(i), i32_add);
                self.set_wide(d);
            }
            Slti => number!(i64_lt_s, i64_extend_i32_u),
            Sltiu => number!(i64_lt_u, i64_extend_i32_u),
            Andi => number!(i64_and),
            Ori => number!(i64_or),
            Xori => number!(i64_xor),
            Daddiu => number!(i64_add),
            Lui => {
                w!(self; i64_const(i.into()));
                self.set(rd);
            }
            Lb => load!(i64_load8_s),
            Lbu => load!(i64_load8_u),
            Lh => load!(i64_load16_s),
            Lhu => load!(i64_load16_u),
            Lw => load!(i64_load32_s),
            Lwu => load!(i64_load32_u),
            Ld => load!(i64_load),
            Lq => {
                let p = self.address(s, i, 15);
                if d != 0 {
                    w!(self; local_get(EE), local_get(p), i64_load(arg(8)), i64_store(Self::high(d)), local_get(p), i64_load(arg(0)));
                    self.set(rd);
                }
            }
            Sb => store!(i64_store8),
            Sh => store!(i64_store16),
            Sw => store!(i64_store32),
            Sd => store!(i64_store),
            Sq => {
                let p = self.address(s, i, 15);
                w!(self; local_get(p));
                self.get(rt);
                w!(self; i64_store(arg(0)), local_get(p), local_get(EE), i64_load(Self::high(t)), i64_store(arg(8)));
            }
            Lwl | Lwr | Ldl | Ldr | Swl | Swr | Sdl | Sdr => {
                let size = if matches!(op.k, Lwl | Lwr | Swl | Swr) { 4_i32 } else { 8 };
                let left = matches!(op.k, Lwl | Ldl | Swl | Sdl);
                let p = self.address(s, i, size - 1);
                // how far it is moved
                self.word(s);
                w!(self; i32_const(i), i32_add, i32_const(size - 1), i32_and);
                if left {
                    w!(self; i32_const(size - 1), i32_xor);
                }
                w!(self; i32_const(3), i32_shl, i64_extend_i32_u);
                let by = self.keep(I64);
                let all = if size == 4 { 0xffff_ffff } else { -1 };
                w!(self; local_get(p));
                if size == 4 {
                    w!(self; i64_load32_u(arg(0)))
                } else {
                    w!(self; i64_load(arg(0)))
                }
                let m = self.keep(I64);
                self.get(rt);
                if size == 4 {
                    w!(self; i64_const(all), i64_and);
                }
                let v = self.keep(I64);
                if matches!(op.k, Swl | Swr | Sdl | Sdr) {
                    w!(self; local_get(p), local_get(m));
                    if left {
                        w!(self; i64_const(all), local_get(by), i64_shr_u, i64_const(-1), i64_xor, i64_and, local_get(v), local_get(by), i64_shr_u);
                    } else {
                        w!(self; i64_const(1), local_get(by), i64_shl, i64_const(1), i64_sub, i64_and, local_get(v), local_get(by), i64_shl);
                    }
                    w!(self; i64_or);
                    if size == 4 { w!(self; i64_store32(arg(0))) } else { w!(self; i64_store(arg(0))) }
                } else if left {
                    w!(self; local_get(m), local_get(by), i64_shl, local_get(v), i64_const(1), local_get(by), i64_shl, i64_const(1), i64_sub,
                        i64_and, i64_or);
                    if size == 4 {
                        w!(self; i64_extend32_s);
                    }
                    self.set(rd);
                } else {
                    w!(self; local_get(m), local_get(by), i64_shr_u, local_get(v), i64_const(all), local_get(by), i64_shr_u, i64_const(-1),
                        i64_xor, i64_and, i64_or);
                    if size == 4 {
                        // (only a whole word has a sign)
                        let w = self.keep(I64);
                        w!(self; local_get(w), i64_extend32_s);
                        self.get(rt);
                        w!(self; i64_const(!0xffff_ffff), i64_and, local_get(w), i64_or, local_get(by), i64_eqz, select);
                    }
                    self.set(rd);
                }
            }
            Lwc1 => {
                let p = self.address(s, i, 0);
                w!(self; local_get(p), f32_load(arg(0)));
                self.set(Var::F(t));
            }
            Swc1 => {
                let p = self.address(s, i, 0);
                w!(self; local_get(p));
                self.get(Var::F(t));
                w!(self; f32_store(arg(0)));
            }
            Lqc2 => {
                let p = self.address(s, i, 15);
                w!(self; local_get(p), v128_load(arg(0)));
                self.set(Var::V(t));
            }
            Sqc2 => {
                let p = self.address(s, i, 15);
                w!(self; local_get(p));
                self.get(Var::V(t));
                w!(self; v128_store(arg(0)));
            }
            Mfc1 => {
                self.get(Var::F(s));
                w!(self; i32_reinterpret_f32);
                self.set_wide(d);
            }
            Mtc1 => {
                self.word(s);
                w!(self; f32_reinterpret_i32);
                self.set(Var::F(d));
            }
            AddS | SubS | MulS | AddaS | SubaS | MulaS => {
                self.floats(s, t);
                match op.k {
                    AddS | AddaS => w!(self; f32_add),
                    SubS | SubaS => w!(self; f32_sub),
                    _ => w!(self; f32_mul),
                }
                self.set_float(if matches!(op.k, AddS | SubS | MulS) { Var::F(d) } else { Var::Acc });
            }
            MaddS | MsubS | MaddaS | MsubaS => {
                self.floats(s, t);
                w!(self; f32_mul);
                self.as_kept();
                let v = self.keep(F32);
                self.get(Var::Acc);
                w!(self; local_get(v));
                if matches!(op.k, MaddS | MaddaS) {
                    w!(self; f32_add)
                } else {
                    w!(self; f32_sub)
                }
                self.set_float(if matches!(op.k, MaddS | MsubS) { Var::F(d) } else { Var::Acc });
            }
            DivS => {
                self.float(t);
                let b = self.keep(F32);
                self.quotient(op, b);
            }
            RsqrtS => {
                self.float(t);
                w!(self; f32_abs, f32_sqrt);
                let b = self.keep(F32);
                self.quotient(op, b);
            }
            SqrtS => {
                self.float(t);
                w!(self; f32_abs, f32_sqrt);
                self.set_float(Var::F(d));
            }
            AbsS | MovS | NegS => {
                let clean = self.clean.contains(&Var::F(s));
                self.get(Var::F(s));
                match op.k {
                    AbsS => w!(self; f32_abs),
                    NegS => w!(self; f32_neg),
                    _ => {}
                }
                self.set(Var::F(d));
                if clean {
                    self.clean.push(Var::F(d));
                }
            }
            CvtW => {
                self.float(s);
                w!(self; i32_trunc_sat_f32_s, f32_reinterpret_i32);
                self.set(Var::F(d));
            }
            CvtS => {
                self.get(Var::F(s));
                w!(self; i32_reinterpret_f32, f32_convert_i32_s);
                self.set(Var::F(d));
                self.clean.push(Var::F(d));
            }
            MaxS | MinS => {
                self.get(Var::F(s));
                self.get(Var::F(t));
                self.floats(s, t);
                if op.k == MaxS {
                    w!(self; f32_gt)
                } else {
                    w!(self; f32_lt)
                }
                w!(self; select);
                self.set(Var::F(d));
            }
            CF => {
                w!(self; i32_const(0));
                self.set(Var::Cond);
            }
            CEq => compare!(f32_eq),
            CLt => compare!(f32_lt),
            CLe => compare!(f32_le),
            Pextlw | Pextuw | Pcpyld | Pcpyud | Por => {
                if d == 0 {
                    return Ok(true);
                }
                let half = |b: &mut Self, n: u8, upper: bool| {
                    if upper {
                        w!(b; local_get(EE), i64_load(Self::high(n)))
                    } else {
                        b.get(Var::R(n))
                    }
                    b.keep(I64)
                };
                let (low, high) = match op.k {
                    Pextlw | Pextuw => {
                        let (a, b) = (half(self, s, op.k == Pextuw), half(self, t, op.k == Pextuw));
                        w!(self; local_get(b), i64_const(0xffff_ffff), i64_and, local_get(a), i64_const(32), i64_shl, i64_or);
                        let low = self.keep(I64);
                        w!(self; local_get(b), i64_const(32), i64_shr_u, local_get(a), i64_const(!0xffff_ffff), i64_and, i64_or);
                        (low, self.keep(I64))
                    }
                    Pcpyld => (half(self, t, false), half(self, s, false)),
                    Pcpyud => (half(self, s, true), half(self, t, true)),
                    _ => {
                        let [low, high] = [false, true].map(|upper| {
                            let (a, b) = (half(self, s, upper), half(self, t, upper));
                            w!(self; local_get(a), local_get(b), i64_or);
                            self.keep(I64)
                        });
                        (low, high)
                    }
                };
                w!(self; local_get(EE), local_get(high), i64_store(Self::high(d)), local_get(low));
                self.set(rd);
            }
            Qmfc2 => {
                if d != 0 {
                    w!(self; local_get(EE));
                    self.get(Var::V(s));
                    w!(self; i64x2_extract_lane(1), i64_store(Self::high(d)));
                    self.get(Var::V(s));
                    w!(self; i64x2_extract_lane(0));
                    self.set(rd);
                }
            }
            Qmtc2 => {
                self.get(rs);
                w!(self; i64x2_splat, local_get(EE), i64_load(Self::high(s)), i64x2_replace_lane(1));
                self.set(Var::V(d));
            }
            Cfc2 | Ctc2 => {
                let n = if op.k == Cfc2 { s } else { d };
                let var = match n {
                    1..=15 => Some(Var::I(n)),
                    // (the vector unit's helpers do these)
                    16 => None,
                    _ => return Ok(false),
                };
                match (op.k, var) {
                    (Cfc2, Some(v)) => {
                        self.get(v);
                        self.set_wide(d);
                    }
                    (Cfc2, None) => {
                        let f = self.calls.control;
                        w!(self; local_get(VU), i32_const(16), call(f));
                        self.set_wide(d);
                    }
                    (_, Some(v)) => {
                        self.word(s);
                        w!(self; i32_const(0xffff), i32_and);
                        self.set(v);
                    }
                    (_, None) => {
                        let f = self.calls.set_control;
                        w!(self; local_get(VU), i32_const(16));
                        self.word(s);
                        w!(self; call(f), local_get(VU), i32_load(arg(offset_of!(Vu, sticky))));
                        self.set(Var::Sticky);
                    }
                }
            }
            Cop2 => {
                if matches!(i as u32 & 63, 56 | 57) {
                    self.micro(i as u32);
                    return Ok(true);
                }
                let Some(step) = vu::macro_step(i as u32)? else { return Ok(true) };
                // (this unit's memory is not at hand)
                if !known(&step) || reaches(&step) || step.k == vu::K::Kick {
                    return Ok(false);
                }
                let stays = if self.flags { Asked::ALL.stay } else { 0 };
                self.step(&Step { noted: step.noted && self.flags, ..step }, stays, 0)?;
                if matches!(step.k, vu::K::Div | vu::K::Sqrt | vu::K::Rsqrt) {
                    self.step(&Step { k: vu::K::TakeQ, ..step }, 0, 0)?;
                }
            }
            _ => return Ok(false),
        }
        let _ = I32;
        Ok(true)
    }
}

/// The places of the flags in their short form.
const ZERO: i32 = 0;
const NEGATIVE: i32 = 1;
const LARGE: i32 = 3;

/// Which flags are asked for from here on: how many of the last results', and which of those that stay.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Asked {
    last: u8,
    stay: u8,
}
impl Asked {
    /// (results only change three of the six that stay, but a program sets all)
    const ALL: Self = Self { last: 5, stay: 0x3f };
    fn or(self, o: Self) -> Self {
        Self { last: self.last.max(o.last), stay: self.stay | o.stay }
    }
    /// Before these steps, if this is after them. Results are noted only where they are asked for; `stays` takes the
    /// flags that stay, for each step.
    fn before(self, steps: &mut [Step], stays: &mut Vec<u8>) -> Self {
        use vu::K::*;
        let mut now = self;
        stays.clear();
        for s in steps.iter_mut().rev() {
            let mut stay = 0;
            match s.k {
                // (the newer results that it does not see yet are counted, so they are noted, too)
                MacEq | MacAnd | MacOr => now.last = now.last.max(s.t + 1),
                StatusEq | StatusAnd | StatusOr => {
                    now.last = now.last.max(s.t + 1);
                    now.stay |= if s.k == StatusAnd { (s.x >> 6) as u8 & Self::ALL.stay } else { Self::ALL.stay };
                }
                StickSet => {
                    s.noted = now.last > 0;
                    // (who asks may still see the flags from before)
                    now.stay = if now.last > 1 { now.stay } else { 0 };
                    now.last = if now.last > 0 { (now.last - 1).max(1) } else { 0 };
                }
                _ if s.noted => {
                    stay = now.stay;
                    s.noted = now.last > 0;
                    now.last = now.last.saturating_sub(u8::from(s.noted));
                }
                _ => {}
            }
            stays.push(stay);
        }
        stays.reverse();
        now
    }
}

/// Its memory is read or written.
fn reaches(s: &Step) -> bool {
    use vu::K::*;
    matches!(s.k, Load | LoadUp | LoadDown | Store | StoreUp | StoreDown | LoadWhole | StoreWhole)
}
/// It is translated.
fn known(s: &Step) -> bool {
    !matches!(s.k, vu::K::P(4 | 5 | 7 | 11..))
}

// The vector units.
impl Body {
    fn part(&mut self, n: u8, k: u8) {
        self.get(Var::V(n));
        w!(self; i32x4_extract_lane(k & 3));
    }
    /// One number of a register: what would be infinite or no number is a large one.
    fn one(&mut self, n: u8, k: u8) {
        let b = self.tmp(ValType::I32);
        self.part(n, k);
        w!(self; local_tee(b), i32_const(i32::MIN), i32_and, i32_const(0x7f7f_ffff), i32_or, local_get(b), local_get(b),
            i32_const(0x7f80_0000), i32_and, i32_const(0x7f80_0000), i32_eq, select, f32_reinterpret_i32);
    }
    fn lane(&mut self, n: u8, k: u32) {
        let at = (k & 3) as u8 * 4;
        self.get(Var::V(n));
        self.get(Var::V(n));
        w!(self; i8x16_shuffle(std::array::from_fn(|b| at + b as u8 % 4)));
    }
    /// The parts `m` of a register from the stack.
    fn put(&mut self, n: u8, m: u8) {
        if m != 15 && n != 0 {
            self.get(Var::V(n));
            w!(self; v128_const(mask(m)), v128_bitselect);
        }
        self.set(Var::V(n));
    }
    /// Within what the console can count to.
    fn four_kept(&mut self) {
        // (as whole numbers the bits of what is too large are beyond those of the largest number, on either side of zero)
        w!(self; v128_const(four(f32::MAX)), i32x4_min_s, v128_const(four(-f32::MAX)), i32x4_min_u);
    }
    fn divided(&mut self, a: u32, b: u32) {
        w!(self; local_get(b), f32_const(0_f32.into()), f32_eq);
        self.begin(BlockType::Result(ValType::F32));
        w!(self; f32_const(f32::MAX.into()), local_get(a), i32_reinterpret_f32, local_get(b), i32_reinterpret_f32, i32_xor,
            f32_reinterpret_i32, f32_copysign, else_);
        w!(self; local_get(a), local_get(b), f32_div, f32_const((-f32::MAX).into()), f32_max, f32_const(f32::MAX.into()), f32_min);
        self.end();
    }
    /// A place in a ring of eight, `newer` before the last.
    fn ring(&mut self, last: usize, newer: u8, size: i32) -> u32 {
        w!(self; local_get(VU), i32_load(arg(last)), i32_const(newer.into()), i32_sub, i32_const(7), i32_and, i32_const(size), i32_mul,
            local_get(VU), i32_add);
        self.keep(ValType::I32)
    }
    /// The same for the next one.
    fn ring_next(&mut self, last: usize, size: i32) -> (u32, u32) {
        w!(self; local_get(VU), i32_load(arg(last)), i32_const(1), i32_add, i32_const(7), i32_and);
        let k = self.keep(ValType::I32);
        w!(self; local_get(VU), local_get(k), i32_store(arg(last)));
        w!(self; local_get(k), i32_const(size), i32_mul, local_get(VU), i32_add);
        (self.keep(ValType::I32), k)
    }
    /// A result's flags, from its numbers and which of them count.
    fn mac(&mut self, newer: u8) {
        let at = offset_of!(Vu, result_at);
        let (v, m) = (self.ring(at, newer, 16), self.ring(at, newer, 4));
        w!(self; local_get(v), v128_load(arg(offset_of!(Vu, results))), local_get(v), v128_load(arg(offset_of!(Vu, results))));
        // (the first part's flag is the highest)
        w!(self; i8x16_shuffle([12, 13, 14, 15, 8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3]));
        let v = self.keep(ValType::V128);
        w!(self; local_get(m), i32_load(arg(offset_of!(Vu, counted))));
        let m = self.keep(ValType::I32);
        w!(self; local_get(v), v128_const(0), f32x4_eq, i32x4_bitmask, local_get(m), i32_and);
        w!(self; local_get(v), i32x4_bitmask, local_get(m), i32_and, i32_const(4), i32_shl, i32_or);
        w!(self; local_get(v), f32x4_abs, v128_const(four(f32::MAX)), f32x4_eq, i32x4_bitmask, local_get(m), i32_and, i32_const(12),
            i32_shl, i32_or);
    }
    /// The short form of what is on the stack.
    fn short_flags(&mut self) {
        let f = self.keep(ValType::I32);
        for (bits, by) in [(15, 0), (0xf0, 1), (0xf000, 3)] {
            w!(self; local_get(f), i32_const(bits), i32_and, i32_const(0), i32_ne, i32_const(by), i32_shl);
        }
        w!(self; i32_or, i32_or);
    }
    fn status(&mut self, newer: u8) {
        self.mac(newer);
        self.short_flags();
        let k = self.ring(offset_of!(Vu, result_at), newer, 4);
        w!(self; local_get(k), i32_load(arg(offset_of!(Vu, stuck))), i32_const(6), i32_shl, i32_or);
    }
    /// Notes in the ring what is in the local `v`, of which the parts `m` count. Gives the place for its other flags.
    fn note(&mut self, v: u32, m: impl FnOnce(&mut Self)) -> u32 {
        let (to, k) = self.ring_next(offset_of!(Vu, result_at), 16);
        w!(self; local_get(to), local_get(v), v128_store(arg(offset_of!(Vu, results))));
        w!(self; local_get(k), i32_const(4), i32_mul, local_get(VU), i32_add);
        let k = self.keep(ValType::I32);
        w!(self; local_get(k));
        m(self);
        w!(self; i32_store(arg(offset_of!(Vu, counted))));
        k
    }
    /// The result on the stack goes to the step's register, and the flags that are asked for later to theirs.
    fn done(&mut self, s: &Step, stays: u8) {
        self.four_kept();
        if s.noted || stays != 0 {
            let v = self.keep(ValType::V128);
            for (bit, flag) in [(1, ZERO), (2, NEGATIVE), (8, LARGE)] {
                if stays & bit == 0 {
                    continue;
                }
                self.get(Var::Sticky);
                w!(self; local_get(v));
                match flag {
                    ZERO => w!(self; v128_const(0), f32x4_eq),
                    LARGE => w!(self; f32x4_abs, v128_const(four(f32::MAX)), f32x4_eq),
                    _ => {}
                }
                // (here the first part's bit is the lowest)
                w!(self; i32x4_bitmask, i32_const((s.m.reverse_bits() >> 4).into()), i32_and, i32_const(0), i32_ne);
                w!(self; i32_const(flag), i32_shl, i32_or);
                self.set(Var::Sticky);
            }
            if s.noted {
                let k = self.note(v, |b| w!(b; i32_const(s.m.into())));
                if stays != 0 {
                    w!(self; local_get(k));
                    self.get(Var::Sticky);
                    w!(self; i32_store(arg(offset_of!(Vu, stuck))));
                }
            }
            w!(self; local_get(v));
        }
        if s.d == 0 {
            w!(self; drop);
        } else {
            self.put(s.d, s.m);
        }
    }
    /// A register plus a number, as a place in the memory of `size` bytes.
    fn place(&mut self, n: u8, x: u32, size: usize) -> u32 {
        self.get(Var::I(n));
        w!(self; i32_const(x as i32), i32_add, i32_const(4), i32_shl, i32_const((size - 16) as i32), i32_and, local_get(MEM), i32_add);
        self.keep(ValType::I32)
    }
    fn move_whole(&mut self, n: u8, by: i32) {
        if n != 0 {
            self.get(Var::I(n));
            w!(self; i32_const(by), i32_add);
            self.set_whole(n);
        }
    }
    fn set_whole(&mut self, n: u8) {
        w!(self; i32_const(0xffff), i32_and);
        self.set(Var::I(n));
    }
    fn load(&mut self, s: &Step, x: u32, size: usize) {
        let p = self.place(s.s, x, size);
        w!(self; local_get(p), v128_load(arg(0)));
        self.put(s.d, s.m);
    }
    /// What is on the stack goes to the parts `m` there.
    fn store(&mut self, p: u32, m: u8) {
        if m != 15 {
            w!(self; local_get(p), v128_load(arg(0)), v128_const(mask(m)), v128_bitselect);
        }
        let v = self.keep(ValType::V128);
        w!(self; local_get(p), local_get(v), v128_store(arg(0)));
    }

    /// One step, as [`Vu`]'s own `step` does it.
    fn step(&mut self, o: &Step, stays: u8, size: usize) -> Result<()> {
        use ValType::{F32, I32};
        use vu::K::*;
        self.next();
        let (s, t, acc) = (Var::V(o.s), Var::V(o.t), Var::V(vu::ACC));
        let at = |v: usize| arg(v);
        // a whole number's flag test
        macro_rules! flag {
            ($what:expr; $($rest:tt)*) => {{
                $what;
                w!(self; $($rest)*);
                self.set_whole(o.d);
            }};
        }
        macro_rules! wholes {
            ($op:ident) => {{
                self.get(Var::I(o.s));
                self.get(Var::I(o.t));
                w!(self; $op);
                self.set_whole(o.d);
            }};
        }
        match o.k {
            Add | Sub | Mul | AddL | SubL | MulL => {
                self.get(s);
                if matches!(o.k, AddL | SubL | MulL) {
                    self.lane(o.t, o.x)
                } else {
                    self.get(t)
                }
                match o.k {
                    Add | AddL => w!(self; f32x4_add),
                    Sub | SubL => w!(self; f32x4_sub),
                    _ => w!(self; f32x4_mul),
                }
                self.done(o, stays);
            }
            Madd | Msub | MaddL | MsubL => {
                self.get(acc);
                self.get(s);
                if matches!(o.k, MaddL | MsubL) {
                    self.lane(o.t, o.x)
                } else {
                    self.get(t)
                }
                w!(self; f32x4_mul);
                if matches!(o.k, Madd | MaddL) {
                    w!(self; f32x4_add)
                } else {
                    w!(self; f32x4_sub)
                }
                self.done(o, stays);
            }
            Max | Min | MaxL | MinL => {
                self.get(s);
                if matches!(o.k, MaxL | MinL) {
                    self.lane(o.t, o.x)
                } else {
                    self.get(t)
                }
                if matches!(o.k, Max | MaxL) {
                    w!(self; f32x4_pmax)
                } else {
                    w!(self; f32x4_pmin)
                }
                self.put(o.d, o.m);
            }
            OpMula | OpMsub => {
                if o.k == OpMsub {
                    self.get(acc);
                }
                self.get(s);
                self.get(s);
                w!(self; i8x16_shuffle([4, 5, 6, 7, 8, 9, 10, 11, 0, 1, 2, 3, 12, 13, 14, 15]));
                self.get(t);
                self.get(t);
                w!(self; i8x16_shuffle([8, 9, 10, 11, 0, 1, 2, 3, 4, 5, 6, 7, 12, 13, 14, 15]), f32x4_mul);
                if o.k == OpMsub {
                    w!(self; f32x4_sub);
                }
                self.done(o, stays);
            }
            ToFloat => {
                self.get(s);
                w!(self; f32x4_convert_i32x4_s, v128_const(four(1. / (1_u32 << o.x) as f32)), f32x4_mul);
                self.put(o.d, o.m);
            }
            ToInt => {
                self.get(s);
                self.four_kept();
                w!(self; v128_const(four((1_u32 << o.x) as f32)), f32x4_mul, i32x4_trunc_sat_f32x4_s);
                self.put(o.d, o.m);
            }
            Abs => {
                self.get(s);
                w!(self; f32x4_abs);
                self.put(o.d, o.m);
            }
            Clip => {
                self.one(o.t, 3);
                w!(self; f32_abs);
                let limit = self.keep(F32);
                let old = self.ring(offset_of!(Vu, clip_at), 0, 4);
                w!(self; local_get(old), i32_load(at(offset_of!(Vu, clips))), i32_const(6), i32_shl);
                for k in 0..3 {
                    self.one(o.s, k);
                    let v = self.keep(F32);
                    w!(self; local_get(v), local_get(limit), f32_gt, i32_const(i32::from(k) * 2), i32_shl, i32_or);
                    w!(self; local_get(v), local_get(limit), f32_neg, f32_lt, i32_const(i32::from(k) * 2 + 1), i32_shl, i32_or);
                }
                w!(self; i32_const(0xff_ffff), i32_and);
                self.clipped();
            }
            ClipSet => {
                w!(self; i32_const(o.x as i32));
                self.clipped();
            }
            Move => {
                self.get(s);
                self.put(o.d, o.m);
            }
            Turn => {
                self.get(s);
                self.get(s);
                w!(self; i8x16_shuffle([4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 3]));
                self.put(o.d, o.m);
            }
            Load => self.load(o, o.x, size),
            LoadUp => {
                self.load(o, 0, size);
                self.move_whole(o.s, 1);
            }
            LoadDown => {
                self.move_whole(o.s, -1);
                self.load(o, 0, size);
            }
            Store | StoreUp | StoreDown => {
                if o.k == StoreDown {
                    self.move_whole(o.t, -1);
                }
                let p = self.place(o.t, if o.k == Store { o.x } else { 0 }, size);
                self.get(s);
                self.store(p, o.m);
                if o.k == StoreUp {
                    self.move_whole(o.t, 1);
                }
            }
            ToWhole => {
                self.part(o.s, o.m);
                self.set_whole(o.d);
            }
            FromWhole => {
                self.get(Var::I(o.s));
                w!(self; i32_extend16_s, i32x4_splat);
                self.put(o.d, o.m);
            }
            LoadWhole => {
                let p = self.place(o.s, o.x, size);
                w!(self; local_get(p), i32_load16_u(at((o.m.leading_zeros() as usize - 4).min(3) * 4)));
                self.set(Var::I(o.d));
            }
            StoreWhole => {
                let p = self.place(o.s, o.x, size);
                self.get(Var::I(o.t));
                w!(self; i32x4_splat);
                self.store(p, o.m);
            }
            Plus => {
                self.get(Var::I(o.s));
                w!(self; i32_const(o.x as i32), i32_add);
                self.set_whole(o.d);
            }
            WholeAdd => wholes!(i32_add),
            WholeSub => wholes!(i32_sub),
            WholeAnd => wholes!(i32_and),
            WholeOr => wholes!(i32_or),
            Div | Sqrt | Rsqrt => {
                w!(self; local_get(VU));
                if o.k != Sqrt {
                    self.one(o.s, o.m);
                }
                let a = if o.k == Sqrt { 0 } else { self.keep(F32) };
                self.one(o.t, o.m >> 2);
                if o.k != Div {
                    w!(self; f32_abs, f32_sqrt);
                }
                if o.k != Sqrt {
                    let b = self.keep(F32);
                    self.divided(a, b);
                }
                w!(self; f32_store(at(offset_of!(Vu, q_next))));
            }
            TakeQ => {
                w!(self; local_get(VU), v128_load32_splat(at(offset_of!(Vu, q_next))));
                self.set(Var::V(vu::Q));
            }
            SetI => {
                w!(self; v128_const(four(f32::from_bits(o.x))));
                self.set(Var::V(vu::I));
            }
            P(k) => {
                w!(self; local_get(VU));
                let one = |b: &mut Self| {
                    b.one(o.s, o.m);
                    b.keep(F32)
                };
                match k {
                    0..=3 => {
                        for k in 0..3 {
                            self.one(o.s, k);
                            let v = self.keep(F32);
                            w!(self; local_get(v), local_get(v), f32_mul);
                            if k > 0 {
                                w!(self; f32_add);
                            }
                        }
                        if k >= 2 {
                            w!(self; f32_sqrt);
                        }
                    }
                    6 => {
                        for k in 0..4 {
                            self.one(o.s, k);
                            if k > 0 {
                                w!(self; f32_add);
                            }
                        }
                    }
                    8 | 9 => {
                        let v = one(self);
                        w!(self; local_get(v), f32_abs, f32_sqrt);
                    }
                    10 => {
                        let v = one(self);
                        w!(self; local_get(v));
                    }
                    _ => bail!("not translated"),
                }
                if matches!(k, 1 | 3 | 9 | 10) {
                    let b = self.keep(F32);
                    w!(self; f32_const(1_f32.into()));
                    let a = self.keep(F32);
                    self.divided(a, b);
                }
                w!(self; f32_store(at(offset_of!(Vu, p_next))));
            }
            TakeP => {
                w!(self; local_get(VU), local_get(VU), f32_load(at(offset_of!(Vu, p_next))), f32_store(at(offset_of!(Vu, p))))
            }
            GetP => {
                w!(self; local_get(VU), v128_load32_splat(at(offset_of!(Vu, p))));
                self.put(o.d, o.m);
            }
            RandNext | RandSet | RandXor => {
                let r = at(offset_of!(Vu, r));
                w!(self; local_get(VU));
                match o.k {
                    RandNext => {
                        w!(self; local_get(VU), i32_load(r));
                        let v = self.keep(I32);
                        w!(self; local_get(v), i32_const(1), i32_shl, local_get(v), i32_const(4), i32_shr_u, local_get(v), i32_const(22),
                            i32_shr_u, i32_xor, i32_const(1), i32_and, i32_or);
                    }
                    RandSet => self.part(o.s, o.m),
                    _ => {
                        self.part(o.s, o.m);
                        w!(self; local_get(VU), i32_load(r), i32_xor);
                    }
                }
                w!(self; i32_const(0x7f_ffff), i32_and, i32_const(0x3f80_0000), i32_or, i32_store(r));
                if o.k == RandNext {
                    w!(self; local_get(VU), v128_load32_splat(r));
                    self.put(o.d, o.m);
                }
            }
            RandGet => {
                w!(self; local_get(VU), v128_load32_splat(at(offset_of!(Vu, r))));
                self.put(o.d, o.m);
            }
            ClipEq => flag!(self.clip_seen(o.t); i32_const(o.x as i32), i32_eq),
            ClipAnd => flag!(self.clip_seen(o.t); i32_const(o.x as i32), i32_and, i32_const(0), i32_ne),
            ClipOr => flag!(self.clip_seen(o.t); i32_const(o.x as i32), i32_or, i32_const(0xff_ffff), i32_eq),
            ClipGet => flag!(self.clip_seen(o.t); i32_const(0xfff), i32_and),
            MacEq | MacAnd | MacOr => {
                self.mac(o.t);
                w!(self; i32_const(0xffff), i32_and);
                self.get(Var::I(o.s));
                match o.k {
                    MacEq => w!(self; i32_eq),
                    MacAnd => w!(self; i32_and),
                    _ => w!(self; i32_or),
                }
                self.set_whole(o.d);
            }
            StatusEq => flag!(self.status(o.t); i32_const(o.x as i32), i32_eq),
            StatusAnd => flag!(self.status(o.t); i32_const(o.x as i32), i32_and),
            StatusOr => flag!(self.status(o.t); i32_const(o.x as i32), i32_or),
            StickSet => {
                w!(self; i32_const(o.x as i32));
                self.set(Var::Sticky);
                if o.noted {
                    // what is noted of the last result is noted once more
                    let at = offset_of!(Vu, result_at);
                    let (last, m) = (self.ring(at, 0, 16), self.ring(at, 0, 4));
                    w!(self; local_get(last), v128_load(arg(offset_of!(Vu, results))));
                    let v = self.keep(ValType::V128);
                    let k = self.note(v, |b| w!(b; local_get(m), i32_load(arg(offset_of!(Vu, counted)))));
                    w!(self; local_get(k), i32_const(o.x as i32), i32_store(arg(offset_of!(Vu, stuck))));
                }
            }
            Top => flag!(w!(self; local_get(VU), i32_load(at(offset_of!(Vu, top)))); nop),
            Itop => flag!(w!(self; local_get(VU), i32_load(at(offset_of!(Vu, itop)))); nop),
            Kick => {
                let f = self.calls.kick;
                w!(self; local_get(VU));
                self.get(Var::I(o.s));
                w!(self; call(f));
            }
            KeepWhole => {
                self.get(Var::I(o.s));
                self.set(Var::I(16));
            }
            JumpIf(_) | JumpTo | Link => bail!("a jump is not a step"),
        }
        Ok(())
    }
    fn clipped(&mut self) {
        let v = self.keep(ValType::I32);
        let (to, _) = self.ring_next(offset_of!(Vu, clip_at), 4);
        w!(self; local_get(to), local_get(v), i32_store(arg(offset_of!(Vu, clips))));
    }
    fn clip_seen(&mut self, newer: u8) {
        let k = self.ring(offset_of!(Vu, clip_at), newer, 4);
        w!(self; local_get(k), i32_load(arg(offset_of!(Vu, clips))));
    }
}

/// Parts of a function that jump to each other: `block`s in blocks, the first part innermost, all in a loop that starts
/// at the part named by [`PART`]. A part's code follows the end of its block, so later parts are left to directly.
struct Parts {
    count: u32,
    /// The part that is being written.
    now: u32,
}
impl Parts {
    fn open(b: &mut Body, count: u32) -> Self {
        w!(b; block(BlockType::Empty), loop_(BlockType::Empty));
        for _ in 0..count {
            w!(b; block(BlockType::Empty));
        }
        w!(b; local_get(PART), br_table(0..count, 0));
        Self { count, now: 0 }
    }
    fn start(&mut self, b: &mut Body, n: u32) {
        w!(b; end);
        (self.now, b.depth) = (n, self.count - n);
        b.clean.clear();
    }
    /// Goes to another part, from within so many `if`s.
    fn go(&self, b: &mut Body, to: u32) {
        let inner = b.depth - (self.count - self.now);
        if to > self.now {
            w!(b; br(inner + to - self.now - 1));
        } else {
            w!(b; i32_const(to as i32), local_set(PART), br(inner + self.count - 1 - self.now));
        }
    }
    fn close(b: &mut Body) {
        w!(b; end, end);
    }
}

/// A function of the program: its parts' addresses, and its code. `others`: the functions that can be called directly.
fn function(ee: &Ee, from: u32, len: usize, calls: Calls, others: &HashMap<u32, u32>) -> Result<(Vec<u32>, Function)> {
    // (which variables it has is known once it is written)
    let (_, first) = write_function(ee, from, len, calls, others, vec![])?;
    let (parts, body) = write_function(ee, from, len, calls, others, first.all())?;
    Ok((parts, body.finish()))
}
fn write_function(
    ee: &Ee,
    from: u32,
    len: usize,
    calls: Calls,
    others: &HashMap<u32, u32>,
    known: Vec<(Var, bool)>,
) -> Result<(Vec<u32>, Body)> {
    use ee::K::*;
    let first = ((from - ee.base) / 4) as usize;
    let ops = ee.code.get(first..first + len).context("a function outside the program")?;
    let place = |k: usize| from + k as u32 * 4;
    let inside = |to: u32| (from..place(len)).contains(&to).then(|| ((to - from) / 4) as usize);
    let branches = |op: &ee::Op| {
        matches!(op.k, Beq | Bne | Blez | Bgtz | Bltz | Bgez | Beql | Bnel | Blezl | Bgtzl | Bltzl | Bgezl)
            || matches!(op.k, Bc1f | Bc1t | Bc1fl | Bc1tl | Bc0f | Bc0t)
    };
    let mut body = Body::new(calls, 0);
    body.known = known;
    body.flags = ops.iter().any(|o| o.k == Cfc2 && o.s == 16);
    // which instructions are not translated is known after they were tried
    let mut trial = Body::new(calls, 0);
    trial.flags = body.flags;
    let mut plain = vec![];
    for op in ops {
        let jumps = branches(op) || matches!(op.k, J | Jal | Jr | Jalr);
        plain.push(jumps || trial.instruction(op)?);
    }
    let mut starts = vec![false; len + 2];
    starts[0] = true;
    for (k, op) in ops.iter().enumerate() {
        if branches(op) || matches!(op.k, J | Jal | Jr | Jalr) {
            starts[k + 2] = true;
            if let Some(to) = inside(op.i as u32).filter(|_| !matches!(op.k, Jal | Jr | Jalr)) {
                starts[to] = true;
            }
        } else if !plain[k] {
            starts[k + 1] = true;
        }
    }
    starts.truncate(len);
    let list: Vec<usize> = (0..len).filter(|k| starts[*k]).collect();
    let part = |k: usize| list.binary_search(&k).ok().map(|n| n as u32);
    let mut parts = Parts::open(&mut body, list.len() as u32);
    for (n, first) in list.iter().enumerate() {
        parts.start(&mut body, n as u32);
        if n == 0 && ONLY_SEEN.iter().any(|name| ee.names.get(*name) == Some(&from)) {
            // back at once
            let b = &mut body;
            w!(b; local_get(EE), i32_load(arg(offset_of!(Ee, dark))));
            b.begin(BlockType::Empty);
            b.word(31);
            w!(b; i32_const(1), i32_or);
            b.leave();
            b.end();
        }
        let mut done = 0;
        let mut k = *first;
        loop {
            let b = &mut body;
            if k >= len || k != *first && starts[k] {
                b.count(done);
                match part(k) {
                    // (its code follows)
                    Some(_) => {}
                    None => b.leave_to(place(k)),
                }
                break;
            }
            let op = &ops[k];
            b.here = (place(k), done);
            if !plain[k] {
                b.give_up();
                break;
            }
            if !(branches(op) || matches!(op.k, J | Jal | Jr | Jalr)) {
                b.instruction(op)?;
                (done, k) = (done + 1, k + 1);
                continue;
            }
            let slot = ops.get(k + 1).filter(|s| plain[k + 1] && !branches(s) && !matches!(s.k, J | Jal | Jr | Jalr));
            let Some(slot) = slot.filter(|_| op.k != Jalr || op.d != op.s) else {
                b.give_up();
                break;
            };
            b.next();
            let go = |b: &mut Body, to: u32| match inside(to).and_then(part) {
                Some(n) => parts.go(b, n),
                None => b.leave_to(to),
            };
            match op.k {
                J | Jal => {
                    if op.k == Jal {
                        w!(b; i64_const(i64::from(place(k + 2))));
                        b.set(Var::R(31));
                    }
                    b.instruction(slot)?;
                    b.count(done + 1);
                    match others.get(&(op.i as u32)) {
                        _ if op.k == J => go(b, op.i as u32),
                        Some(f) => {
                            b.call(*f, place(k + 2));
                            go(b, place(k + 2));
                        }
                        None => b.leave_to(op.i as u32),
                    }
                }
                Jr | Jalr => {
                    let to = b.local(ValType::I32);
                    b.word(op.s);
                    w!(b; local_set(to));
                    if op.k == Jalr {
                        w!(b; i64_const(i64::from(place(k + 2))));
                        b.set(Var::R(op.d));
                    }
                    b.instruction(slot)?;
                    b.count(done + 1);
                    w!(b; local_get(to));
                    if op.k == Jr {
                        w!(b; i32_const(1), i32_or);
                    }
                    b.leave();
                }
                _ => {
                    let when = b.local(ValType::I32);
                    match op.k {
                        Beq | Bne | Beql | Bnel => {
                            b.get(Var::R(op.s));
                            b.get(Var::R(op.t));
                            if matches!(op.k, Beq | Beql) { w!(b; i64_eq) } else { w!(b; i64_ne) }
                        }
                        Bc1f | Bc1fl => {
                            b.get(Var::Cond);
                            w!(b; i32_eqz);
                        }
                        Bc1t | Bc1tl => b.get(Var::Cond),
                        Bc0f => w!(b; i32_const(0)),
                        Bc0t => w!(b; i32_const(1)),
                        _ => {
                            b.get(Var::R(op.s));
                            w!(b; i64_const(0));
                            match op.k {
                                Blez | Blezl => w!(b; i64_le_s),
                                Bgtz | Bgtzl => w!(b; i64_gt_s),
                                Bltz | Bltzl => w!(b; i64_lt_s),
                                _ => w!(b; i64_ge_s),
                            }
                        }
                    }
                    w!(b; local_set(when));
                    // (the slot of these runs only when they jump)
                    let likely = matches!(op.k, Beql | Bnel | Blezl | Bgtzl | Bltzl | Bgezl | Bc1fl | Bc1tl);
                    if !likely {
                        b.instruction(slot)?;
                    }
                    if !likely {
                        b.count(done + 1);
                    }
                    w!(b; local_get(when));
                    b.begin(BlockType::Empty);
                    if likely {
                        b.instruction(slot)?;
                        b.count(done + 1);
                    }
                    go(b, op.i as u32);
                    b.end();
                    if likely {
                        b.count(done + 1);
                    }
                    go(b, place(k + 2));
                }
            }
            break;
        }
    }
    Parts::close(&mut body);
    Ok((list.into_iter().map(place).collect(), body))
}

/// A drawing program: its start, all its instructions, and its code.
struct Program {
    start: u32,
    of: Vec<(u32, u64)>,
    code: Function,
}
/// A drawing program's runs of steps.
struct Runs {
    start: u32,
    /// Where each starts, and which can follow it.
    at: Vec<u32>,
    blocks: Vec<vu::Block>,
    next: Vec<Vec<(u32, usize)>>,
}
fn runs(micro: &[u8], used: &[bool], start: u32) -> Result<Runs> {
    let words: Vec<u64> = micro.as_chunks().0.iter().map(|b| u64::from_le_bytes(*b)).collect();
    // (the main processor may ask for the first unit's flags)
    let noted =
        micro.len() < 0x4000 || words.iter().any(|w| w >> 63 == 0 && (0x14..=0x1b).contains(&((*w as u32) >> 25)));
    // every run of steps, by where it starts and what is on its way then
    let mut keys = vec![(start, Pipe::default())];
    let mut known_at = HashMap::from([(keys[0].clone(), 0)]);
    let mut blocks = vec![];
    let mut next: Vec<Vec<(u32, usize)>> = vec![];
    let links: Vec<u32> = (0..words.len() as u32)
        .filter(|k| words[*k as usize] >> 63 == 0 && matches!((words[*k as usize] as u32) >> 25, 0x21 | 0x25))
        .map(|k| k + 2)
        .collect();
    while blocks.len() < keys.len() {
        ensure!(keys.len() < 3000, "a drawing program is too large");
        let (pc, pipe) = keys[blocks.len()].clone();
        let b = vu::block(micro, pc, &pipe, noted)?;
        ensure!(
            (pc..pc + b.len).all(|k| used.get(k as usize) == Some(&true)),
            "a drawing program leaves its memory at {pc:x}"
        );
        ensure!(b.steps.iter().all(known), "a drawing program is not translated");
        let to = match b.end {
            End::Stop(_) => vec![],
            End::Either(x, y) if x == y => vec![x],
            End::Either(x, y) => vec![x, y],
            // only calls come back, so it is after one of these
            End::Register => links.clone(),
        };
        let mut ways = vec![];
        for pc in to {
            let key = (pc, b.after.clone());
            let n = *known_at.entry(key.clone()).or_insert_with(|| {
                keys.push(key);
                keys.len() - 1
            });
            ways.push((pc, n));
        }
        next.push(ways);
        blocks.push(b);
    }
    Ok(Runs { start, at: keys.into_iter().map(|k| k.0).collect(), blocks, next })
}
impl Runs {
    /// Which flags each run's end and the program's start ask for. `after`: what the program that goes on at an address
    /// does.
    fn asked(&self, after: &impl Fn(u32) -> Asked) -> (Vec<Asked>, Asked) {
        let mut before = vec![Asked::default(); self.blocks.len()];
        let end = |before: &[Asked], k: usize| match self.blocks[k].end {
            End::Stop(pc) => after(pc),
            _ => self.next[k].iter().fold(Asked::default(), |a, (_, n)| a.or(before[*n])),
        };
        loop {
            let old = before.clone();
            for k in (0..self.blocks.len()).rev() {
                before[k] = end(&before, k).before(&mut self.blocks[k].steps.clone(), &mut vec![]);
            }
            if before == old {
                break;
            }
        }
        ((0..self.blocks.len()).map(|k| end(&before, k)).collect(), before[0])
    }
}
fn program(micro: &[u8], runs: Runs, asked: &[Asked], calls: Calls) -> Result<Program> {
    let words: Vec<u64> = micro.as_chunks().0.iter().map(|b| u64::from_le_bytes(*b)).collect();
    let Runs { start, at, mut blocks, next } = runs;
    let mut b = Body::new(calls, 0);
    let (yes, to) = (b.local(ValType::I32), b.local(ValType::I32));
    let mut parts = Parts::open(&mut b, blocks.len() as u32);
    let mut all = vec![false; words.len()];
    let mut stays = vec![];
    for (n, block) in blocks.iter_mut().enumerate() {
        asked[n].before(&mut block.steps, &mut stays);
        parts.start(&mut b, n as u32);
        all[at[n] as usize..][..block.len as usize].fill(true);
        for (s, stays) in block.steps.iter().zip(&stays) {
            match s.k {
                vu::K::JumpIf(how) => {
                    b.get(Var::I(s.s));
                    w!(b; i32_extend16_s);
                    match how {
                        1 | 2 => {
                            b.get(Var::I(s.t));
                            w!(b; i32_extend16_s);
                        }
                        _ => w!(b; i32_const(0)),
                    }
                    match how {
                        1 => w!(b; i32_eq),
                        2 => w!(b; i32_ne),
                        3 => w!(b; i32_lt_s),
                        4 => w!(b; i32_gt_s),
                        5 => w!(b; i32_le_s),
                        _ => w!(b; i32_ge_s),
                    }
                    w!(b; local_set(yes));
                }
                vu::K::JumpTo => {
                    b.get(Var::I(s.s));
                    w!(b; local_set(to));
                }
                _ => b.step(s, *stays, micro.len())?,
            }
        }
        match block.end {
            End::Stop(pc) => {
                w!(b; local_get(VU), i32_const(pc as i32), i32_store(arg(offset_of!(Vu, pc))));
                b.leave_to(0);
            }
            End::Register => {
                for (pc, n) in &next[n] {
                    w!(b; local_get(to), i32_const(*pc as i32), i32_eq);
                    b.begin(BlockType::Empty);
                    parts.go(&mut b, *n as u32);
                    b.end();
                }
                w!(b; unreachable);
            }
            End::Either(..) => {
                if let [first, second] = next[n][..] {
                    w!(b; local_get(yes));
                    b.begin(BlockType::Empty);
                    parts.go(&mut b, first.1 as u32);
                    b.end();
                    parts.go(&mut b, second.1 as u32);
                } else {
                    parts.go(&mut b, next[n][0].1 as u32);
                }
            }
        }
    }
    Parts::close(&mut b);
    let of = (0..).zip(&words).filter(|(k, _)| all[*k as usize]).map(|(k, w)| (k, *w)).collect();
    Ok(Program { start, of, code: b.finish() })
}

/// The programs that are in the memory together. `starts`: where one may start. `all`: any flags may be asked for later.
fn group(micro: &[u8], used: &[bool], mut starts: Vec<u32>, calls: Calls, all: bool) -> Vec<Program> {
    starts.sort_unstable();
    starts.dedup();
    starts.retain(|pc| used.get(*pc as usize) == Some(&true));
    // each start for itself: parts of a group are replaced by other groups. What is no start is not always a program
    let group: Vec<Runs> = starts.iter().filter_map(|pc| runs(micro, used, *pc).ok()).collect();
    // one may ask for the flags of the one before it
    let mut firsts: HashMap<u32, Asked> = group.iter().map(|r| (r.start, Asked::default())).collect();
    loop {
        let after = |pc: u32| if all { Asked::ALL } else { firsts.get(&pc).copied().unwrap_or(Asked::ALL) };
        let new = group.iter().map(|r| (r.start, r.asked(&after).1)).collect();
        if new == firsts {
            break;
        }
        firsts = new;
    }
    let after = |pc: u32| if all { Asked::ALL } else { firsts.get(&pc).copied().unwrap_or(Asked::ALL) };
    group
        .into_iter()
        .filter_map(|r| {
            let asked = r.asked(&after).0;
            program(micro, r, &asked, calls).ok()
        })
        .collect()
}

/// The vector units' programs in the program's data: each is a list of transfers. Which unit one is for is not to be
/// seen there, so each is made for both. `first`: for the first one, whose memories are smaller, and whose flags the
/// main processor may read.
fn programs(ee: &Ee, calls: Calls, first: bool) -> Vec<Program> {
    let mut all = vec![];
    let mut names: Vec<(&String, u32)> =
        ee.names.iter().filter(|n| n.0.starts_with("MPG_")).map(|(n, a)| (n, *a)).collect();
    names.sort_by_key(|n| (n.1, n.0.clone()));
    let size: usize = if first { 0x1000 } else { 0x4000 };
    for (_, from) in names.iter().filter(|n| !n.0.to_lowercase().ends_with("end")) {
        // (some have no end of their own)
        let Some((_, end)) = names.iter().find(|n| n.1 > *from) else {
            continue;
        };
        let (mut micro, mut used) = (vec![0; size], vec![false; size / 8]);
        let mut starts = vec![];
        let mut at = *from;
        while at < *end {
            let code = ee.u32(at);
            at += 4;
            if code >> 24 & 0x7f == 0x4a {
                let (to, count) = (
                    code as usize & (size / 8 - 1),
                    if code >> 16 & 255 == 0 { 256 } else { code as usize >> 16 & 255 },
                );
                let Some(used) = used.get_mut(to..to + count) else { continue };
                used.fill(true);
                micro[to * 8..][..count * 8].copy_from_slice(ee.bytes(at, count * 8));
                starts.push(to as u32);
                // the pair after an end is its last, and the next one goes on from there
                let ends = (0..count).filter(|k| micro[(to + k) * 8 + 7] >> 6 & 1 == 1).map(|k| (to + k + 2) as u32);
                starts.extend(ends);
                at += count as u32 * 8;
            }
        }
        all.extend(group(&micro, &used, starts, calls, first));
    }
    all
}

/// The pak's module with the translated functions in it, and the list of them for [`crate::console::Console::fast`].
pub fn translate(logic: &[u8], ee: &Ee) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut module = Module::read(logic)?;
    let calls = Calls {
        micro: module.export("fast_micro")?,
        kick: module.export("fast_kick")?,
        control: module.export("fast_control")?,
        set_control: module.export("fast_set_control")?,
    };
    let end = ee.base + ee.code.len() as u32 * 4;
    // (some written by hand are not marked as functions, but they are called)
    let called = ee.code.iter().filter(|o| o.k == ee::K::Jal).map(|o| o.i as u32);
    let mut starts: Vec<u32> =
        ee.functions.iter().copied().chain(called).filter(|a| (ee.base..end).contains(a)).collect();
    starts.sort_unstable();
    starts.dedup();
    let (mut list, mut count) = (vec![], 0);
    let ends = starts.iter().skip(1).chain([&end]);
    let functions: Vec<(u32, usize)> =
        starts.iter().zip(ends).map(|(a, b)| (*a, ((b - a) / 4) as usize)).filter(|f| f.1 <= LARGEST).collect();
    let others = functions.iter().map(|f| f.0).zip(module.first..).filter(|(at, _)| !ee.hooked(*at)).collect();
    for (from, len) in functions {
        let (parts, code) =
            function(ee, from, len, calls, &others).with_context(|| format!("the function at {from:x}"))?;
        let table = module.add(&code);
        for (n, at) in (0..).zip(parts) {
            list.extend([at, table, n]);
            count += 1;
        }
    }
    let mut all = vec![count];
    all.append(&mut list);
    for first in [true, false] {
        let programs = programs(ee, calls, first);
        all.push(programs.len() as u32);
        for p in programs {
            all.extend([module.add(&p.code), p.start, p.of.len() as u32]);
            all.extend(p.of.iter().flat_map(|(a, w)| [*a, *w as u32, (*w >> 32) as u32]));
        }
    }
    Ok((module.write(), all.iter().flat_map(|v| v.to_le_bytes()).collect()))
}

/// The module with these programs translated, each from its first instruction and after each end, and the list of them:
/// each with its place in the table, its start, and what it was made of. `first`: for the first unit.
#[cfg(fuzzing)]
pub fn vector(logic: &[u8], programs: &[Vec<u8>], first: bool) -> Result<(Vec<u8>, Vec<Vec<u32>>)> {
    let mut module = Module::read(logic)?;
    let calls = Calls {
        micro: module.export("fast_micro")?,
        kick: module.export("fast_kick")?,
        control: module.export("fast_control")?,
        set_control: module.export("fast_set_control")?,
    };
    let mut lists = vec![];
    for p in programs {
        let mut micro = p.clone();
        micro.resize(if first { 0x1000 } else { 0x4000 }, 0);
        let count = p.len() / 8;
        let used: Vec<bool> = (0..micro.len() / 8).map(|k| k < count).collect();
        let ends = (0..count).filter(|k| micro[k * 8 + 7] >> 6 & 1 == 1).map(|k| k as u32 + 2);
        let mut list = vec![];
        for p in group(&micro, &used, [0].into_iter().chain(ends).collect(), calls, first) {
            list.extend([module.add(&p.code), p.start, p.of.len() as u32]);
            list.extend(p.of.iter().flat_map(|(a, w)| [*a, *w as u32, (*w >> 32) as u32]));
        }
        lists.push(list);
    }
    Ok((module.write(), lists))
}

/// A module's sections, to which functions of one type are added.
struct Module<'a> {
    sections: Vec<(u8, &'a [u8])>,
    /// The new functions' type and first number, and the first free place in the table.
    kind: u32,
    first: u32,
    table: u32,
    code: Vec<Vec<u8>>,
}
fn number(data: &mut &[u8]) -> Result<u32> {
    let mut v = 0;
    for by in (0..35).step_by(7) {
        let (b, rest) = data.split_first().context("the module is cut off")?;
        *data = rest;
        v |= u32::from(b & 127) << by;
        if b >> 7 == 0 {
            return Ok(v);
        }
    }
    bail!("a bad number in the module")
}
fn put(out: &mut Vec<u8>, mut v: u32) {
    while v > 127 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8);
}
impl<'a> Module<'a> {
    fn read(logic: &'a [u8]) -> Result<Self> {
        let mut data = logic.strip_prefix(b"\0asm\x01\0\0\0").context("no module")?;
        let mut sections = vec![];
        while let Some((id, rest)) = data.split_first() {
            data = rest;
            let len = number(&mut data)? as usize;
            let (body, rest) = data.split_at_checked(len).context("the module is cut off")?;
            data = rest;
            sections.push((*id, body));
        }
        let mut m = Self { sections, kind: 0, first: 0, table: 0, code: vec![] };
        m.kind = number(&mut m.section(1)?)?;
        let mut imports = m.section(2)?;
        for _ in 0..number(&mut imports)? {
            for _ in 0..2 {
                let len = number(&mut imports)? as usize;
                imports = imports.get(len..).context("the module is cut off")?;
            }
            // (Rust's modules import nothing but functions)
            ensure!(imports.split_off_first() == Some(&0), "an import that is no function");
            number(&mut imports)?;
            m.first += 1;
        }
        m.first += number(&mut m.section(3)?)?;
        let mut table = m.section(4)?;
        ensure!(table.starts_with(&[1, 0x70]), "not one table of functions");
        table = &table[2..];
        number(&mut table)?;
        m.table = number(&mut table)?;
        Ok(m)
    }
    fn section(&self, id: u8) -> Result<&'a [u8]> {
        self.sections.iter().find(|s| s.0 == id).map(|s| s.1).with_context(|| format!("the module has no section {id}"))
    }
    fn export(&self, name: &str) -> Result<u32> {
        let mut data = self.section(7)?;
        for _ in 0..number(&mut data)? {
            let len = number(&mut data)? as usize;
            let (this, rest) = data.split_at_checked(len).context("the module is cut off")?;
            data = rest;
            let kind = data.split_off_first();
            let n = number(&mut data)?;
            if this == name.as_bytes() && kind == Some(&0) {
                return Ok(n);
            }
        }
        bail!("the module has no {name}")
    }
    /// Gives its place in the table.
    fn add(&mut self, f: &Function) -> u32 {
        self.code.push(f.clone().into_raw_body());
        self.table + self.code.len() as u32 - 1
    }
    fn write(&self) -> Vec<u8> {
        let count = self.code.len() as u32;
        // more entries at the end of a section's list
        let longer = |body: &[u8], more: u32, add: &dyn Fn(&mut Vec<u8>)| {
            let mut rest = body;
            let old = number(&mut rest).unwrap_or(0);
            let mut out = vec![];
            put(&mut out, old + more);
            out.extend_from_slice(rest);
            add(&mut out);
            out
        };
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        for (id, body) in &self.sections {
            let new = match id {
                // (five numbers to one)
                1 => longer(body, 1, &|o| o.extend([0x60, 5, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 1, 0x7f])),
                3 => longer(body, count, &|o| (0..count).for_each(|_| put(o, self.kind))),
                4 => {
                    let mut o = vec![1, 0x70, 1];
                    put(&mut o, self.table + count);
                    put(&mut o, self.table + count);
                    o
                }
                9 => longer(body, 1, &|o| {
                    o.extend([0, 0x41]);
                    // (a constant has a sign)
                    let mut v = self.table;
                    while v > 63 {
                        o.push(v as u8 | 128);
                        v >>= 7;
                    }
                    o.extend([v as u8, 0x0b]);
                    put(o, count);
                    (0..count).for_each(|k| put(o, self.first + k));
                }),
                10 => longer(body, count, &|o| {
                    for f in &self.code {
                        put(o, f.len() as u32);
                        o.extend_from_slice(f);
                    }
                }),
                _ => body.to_vec(),
            };
            out.push(*id);
            put(&mut out, new.len() as u32);
            out.extend(new);
        }
        out
    }
}
