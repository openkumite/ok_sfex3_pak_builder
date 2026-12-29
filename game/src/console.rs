//! What the program asked the console for: its libraries' functions, replaced at their addresses, and its hardware.
use crate::{
    card::Card,
    ee::{Ee, Host, Then},
    gif::Gif,
    gs::Gs,
    picture::Picture,
    royal::{Royal, STOPS},
    spu::Spu,
    vif::{Sieve, Vif, pieces},
    vu::{Fast, Vu},
};
use anyhow::{Context, Result, bail, ensure};
use std::collections::VecDeque;

/// The console's buttons, as the pad sends them.
pub mod pad {
    pub const SELECT: u16 = 0x0100;
    pub const START: u16 = 0x0800;
    pub const UP: u16 = 0x1000;
    pub const RIGHT: u16 = 0x2000;
    pub const DOWN: u16 = 0x4000;
    pub const LEFT: u16 = 0x8000;
    pub const L2: u16 = 0x0001;
    pub const R2: u16 = 0x0002;
    pub const L1: u16 = 0x0004;
    pub const R1: u16 = 0x0008;
    pub const TRIANGLE: u16 = 0x0010;
    pub const CIRCLE: u16 = 0x0020;
    pub const CROSS: u16 = 0x0040;
    pub const SQUARE: u16 = 0x0080;
}

/// The game's files, by their names in its archive.
pub trait Disc {
    fn read(&self, name: &str) -> Option<Vec<u8>>;
    /// A part of a large one.
    fn part(&self, name: &str, from: u64, len: u32) -> Option<Vec<u8>>;
}

/// Functions of the program that the host answers instead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
enum Hook {
    /// Done, with this result.
    Zero,
    One,
    Two,
    WaitPicture,
    WaitSwap,
    Bind,
    Rpc,
    PadTap,
    PadState,
    PadMode,
    PadRead,
    PadShake,
    Card,
    AddIntc,
    AddDmac,
    Print,
    Fill,
    Copy,
    Length,
    /// Of two texts or, with a limit, of their beginnings.
    Compare,
    CompareSome,
    CompareBytes,
    CopyText,
    CopySome,
    Join,
    JoinSome,
}
const HOOKS: &[(&str, Hook)] = &[
    ("printf", Hook::Print),
    ("scePrintf", Hook::Print),
    ("memset", Hook::Fill),
    ("memcpy", Hook::Copy),
    ("memmove", Hook::Copy),
    ("strlen", Hook::Length),
    ("strcmp", Hook::Compare),
    ("strncmp", Hook::CompareSome),
    ("memcmp", Hook::CompareBytes),
    ("strcpy", Hook::CopyText),
    ("strncpy", Hook::CopySome),
    ("strcat", Hook::Join),
    ("strncat", Hook::JoinSome),
    ("sceSifInitRpc", Hook::Zero),
    ("sceSifRebootIop", Hook::One),
    ("sceSifSyncIop", Hook::One),
    ("sceSifLoadModule", Hook::One),
    ("sceSifBindRpc", Hook::Bind),
    ("sceSifCallRpc", Hook::Rpc),
    ("sceSifCheckStatRpc", Hook::Zero),
    ("sceFsReset", Hook::Zero),
    ("sceCdInit", Hook::One),
    ("sceCdMmode", Hook::One),
    ("FlushCache", Hook::Zero),
    ("sceGsSyncPath", Hook::Zero),
    ("sceGsResetPath", Hook::Zero),
    ("sceGsResetGraph", Hook::Zero),
    ("sceGsSyncV", Hook::WaitPicture),
    ("sceDmaReset", Hook::Zero),
    ("AddIntcHandler", Hook::AddIntc),
    ("AddDmacHandler", Hook::AddDmac),
    ("EnableIntc", Hook::One),
    ("EnableDmac", Hook::One),
    ("scePadInit", Hook::One),
    ("scePadPortOpen", Hook::One),
    ("scePadPortClose", Hook::One),
    ("scePadGetSlotMax", Hook::One),
    ("scePadGetState", Hook::PadState),
    ("scePadGetReqState", Hook::Zero),
    ("scePadInfoAct", Hook::Two),
    ("scePadInfoMode", Hook::PadMode),
    ("scePadInfoPressMode", Hook::One),
    ("scePadEnterPressMode", Hook::One),
    ("scePadSetMainMode", Hook::One),
    ("scePadSetActDirect", Hook::PadShake),
    ("scePadSetActAlign", Hook::One),
    ("scePadRead", Hook::PadRead),
    ("sceMtapInit", Hook::One),
    ("sceMtapPortOpen", Hook::One),
    ("sceMtapPortClose", Hook::One),
    ("sceMtapGetConnection", Hook::PadTap),
    ("sceMcInit", Hook::Zero),
    ("sceMcOpen", Hook::Card),
    ("sceMcMkdir", Hook::Card),
    ("sceMcClose", Hook::Card),
    ("sceMcSeek", Hook::Card),
    ("sceMcRead", Hook::Card),
    ("sceMcWrite", Hook::Card),
    ("sceMcSync", Hook::Card),
    ("sceMcGetInfo", Hook::Card),
    ("sceMcGetDir", Hook::Card),
    ("sceMcChdir", Hook::Card),
    ("sceMcFormat", Hook::Card),
    ("sceMcDelete", Hook::Card),
    ("sceMcUnformat", Hook::Card),
];

/// A transfer's registers.
#[derive(Clone, Copy, Default)]
struct Channel {
    control: u32,
    address: u32,
    count: u32,
    tag: u32,
    back: [u32; 2],
    scratch: u32,
}

/// Where the channels' registers begin.
const CHANNELS: [u32; 10] = [
    0x1000_8000,
    0x1000_9000,
    0x1000_a000,
    0x1000_b000,
    0x1000_b400,
    0x1000_c000,
    0x1000_c400,
    0x1000_c800,
    0x1000_d000,
    0x1000_d400,
];

/// What was sent to be drawn.
enum Sent {
    /// To the picture's processor.
    Picture(Vec<u8>),
    /// To the second vector unit. `light`: without what counts only when its programs run.
    Vectors { all: Vec<u8>, light: Option<Vec<u8>> },
    /// The same of a beat that nobody will see: only the light part.
    Dark(Vec<u8>),
}

/// Everything but the processor.
pub struct Machine {
    disc: Box<dyn Disc>,
    pub gs: Gs,
    pub vu1: Vu,
    vif0: Vif,
    pub vif1: Vif,
    gif1: Gif,
    gif3: Gif,
    channels: [Channel; 10],
    /// What was sent to be drawn and waits until a picture is asked for: by beat, the way it came and the data.
    later: VecDeque<Vec<Sent>>,
    /// How many beats ago the last dark one was.
    lit: usize,
    sieve: Sieve,
    /// Nobody will see this beat.
    dark: bool,
    /// How much each way's last transfer brought.
    sizes: [usize; 10],
    dma_control: u32,
    dma_status: u32,
    /// The functions called after a picture and after a transfer: which, and where.
    beats: Vec<u32>,
    done: Vec<(u32, u32)>,
    /// Transfers that ended, and whose functions wait to be called.
    ended: Vec<u32>,
    waits: bool,
    field: bool,
    /// The registers of what is shown: DISPFB and DISPLAY, twice, and PMODE.
    pub shown: [u64; 5],
    /// Who has a pad, and the buttons they hold.
    pub pads: [Option<u16>; 4],
    /// How strongly the pads shake: the light and the heavy motor.
    pub shakes: [[u8; 2]; 4],
    pub spu: Spu,
    pub royal: Royal,
    pub card: Card,
    heap: [u32; 2],
    pub log: bool,
}

impl Machine {
    /// Four play at one port.
    fn tap(&self) -> bool {
        self.pads[2].is_some() || self.pads[3].is_some()
    }
    /// Whose pad a function is about.
    fn player(&self, ee: &Ee) -> Option<usize> {
        match (ee.arg(0) as usize, ee.arg(1) as usize) {
            (0, slot @ 0..4) if self.tap() => Some(slot),
            (port @ 0..2, 0) if !self.tap() => Some(port),
            _ => None,
        }
    }
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        // cdrom0:\STG\ST00.MDT;1 or stg/st00.mdt
        let name = name.rsplit(':').next()?.trim_start_matches(['\\', '/']).replace('\\', "/").to_lowercase();
        self.disc.read(name.split(';').next()?)
    }

    fn rpc(&mut self, ee: &mut Ee) -> Result<()> {
        let (client, cmd, send, answer) = (ee.arg(0), ee.arg(1), ee.arg(3), ee.arg(5));
        let base = ee.names.get("CltData").copied().context("no CltData")?;
        let part = client.wrapping_sub(base) / 0x28;
        if part == 2 && (cmd == 3 || cmd == 4) {
            let name = ee.text(send + 8);
            let data = self.file(&name);
            if self.log {
                eprintln!("file {cmd} {name}: {:?} to {:x}", data.as_ref().map(Vec::len), ee.u32(send));
            }
            let size = data.as_ref().map_or(0, |d| d.len() as u32);
            if cmd == 3 {
                ee.write(ee.u32(send), &data.with_context(|| format!("the disc has no {name}"))?);
            }
            ee.set_u32(answer, size);
            ee.set_u32(answer + 4, size);
            return Ok(());
        }
        let data = ee.bytes(send, 64);
        if self.log {
            eprintln!("rpc {part} {cmd} {data:x?}");
        }
        self.spu.ask(part, cmd, data, &*self.disc)
    }

    /// Draws what the first beat that waits has sent. `seen`: else only the textures and the vector unit's memory are
    /// kept up to date. `until`: only until a picture is whole; the rest waits on.
    fn catch_up(&mut self, seen: bool, until: bool) -> Result<()> {
        self.gs.blind = !seen;
        (self.vif1.idle, self.vif1.until) = (!seen, until);
        let mut all = self.later.pop_front().unwrap_or_default().into_iter();
        for sent in all.by_ref() {
            match &sent {
                Sent::Picture(data) => self.gif3.feed(&mut self.gs, data),
                Sent::Vectors { .. } | Sent::Dark(_) => {
                    let data = match &sent {
                        Sent::Vectors { light: Some(light), .. } if !seen => light,
                        Sent::Vectors { all, .. } | Sent::Dark(all) | Sent::Picture(all) => all,
                    };
                    self.vif1.feed(&mut self.vu1, Some((&mut self.gif1, &mut self.gs)), data.as_chunks().0)?;
                }
            }
            if until && self.gs.whole.is_some() {
                // (what is left of this transfer comes before the next ones)
                let rest = Sent::Vectors { all: vec![], light: None };
                self.later.push_front([rest].into_iter().chain(all).collect());
                break;
            }
        }
        Ok(())
    }

    /// Goes along a chain of transfers. `part` is given their data.
    fn chain(ee: &Ee, c: &mut Channel, n: usize, mut part: impl FnMut(&[u8])) -> Result<()> {
        let (mut tag, mut depth) = (c.tag, 0_usize);
        for turn in 0.. {
            if turn > 200_000 {
                bail!("a transfer without an end from {:x}", c.tag);
            }
            let head = ee.bytes(tag, 16);
            let low = u64::from_le_bytes(head.get(..8).context("a bad transfer")?.try_into()?);
            let (count, id, at) = ((low & 0xffff) as usize * 16, low >> 28 & 7, (low >> 32) as u32);
            // only the vector units are given the rest of the tag
            if n < 2 && c.control >> 6 & 1 == 1 {
                part(head.last_chunk::<8>().context("a bad transfer")?);
            }
            let here = tag.wrapping_add(16);
            let (from, next) = match id {
                0 | 3 | 4 => (at, Some(here)),
                1 => (here, Some(here.wrapping_add(count as u32))),
                2 => (here, Some(at)),
                5 => {
                    *c.back.get_mut(depth).context("a bad transfer")? = here.wrapping_add(count as u32);
                    depth += 1;
                    (here, Some(at))
                }
                6 if depth > 0 => {
                    depth -= 1;
                    (here, c.back.get(depth).copied())
                }
                _ => (here, None),
            };
            part(ee.bytes(from, count));
            match next {
                Some(to) if id != 0 && !(low >> 31 & 1 == 1 && c.control >> 7 & 1 == 1) => tag = to,
                _ => break,
            }
        }
        Ok(())
    }
    /// Runs a whole transfer.
    fn transfer(&mut self, ee: &mut Ee, n: usize) -> Result<()> {
        let mut c = self.channels.get(n).copied().context("no such transfer")?;
        let chained = c.control >> 2 & 3 == 1 && n != 8;
        let mut sent = None;
        if n == 1 && self.dark && chained {
            // (in place: nothing of it is kept but what counts later)
            let (before, mut to) = (self.sieve.clone(), c);
            Self::chain(ee, &mut to, n, |p| self.sieve.part(p))?;
            match self.sieve.end() {
                Some(light) => {
                    c = to;
                    sent = Some(Sent::Dark(light));
                }
                None => self.sieve = before,
            }
        }
        if sent.is_none() {
            // (as much as the last one had: growing is copying)
            let mut data: Vec<u8> = Vec::with_capacity(self.sizes.get(n).copied().unwrap_or(0));
            if chained {
                Self::chain(ee, &mut c, n, |p| {
                    pieces(&mut data, p);
                    if n == 1 {
                        self.sieve.part(p);
                    }
                })?;
            } else {
                let from = if n == 8 { 0x7000_0000 | c.scratch & 0x3fff } else { c.address };
                data.extend_from_slice(ee.bytes(from, c.count as usize * 16));
                if n == 1 {
                    self.sieve.part(&data);
                }
            }
            if let Some(size) = self.sizes.get_mut(n) {
                *size = data.len();
            }
            match n {
                0 => self.vif0.feed(&mut ee.vu0, None, data.as_chunks().0)?,
                1 => sent = Some(Sent::Vectors { all: data, light: self.sieve.end() }),
                2 => sent = Some(Sent::Picture(data)),
                8 => ee.write(c.address, &data),
                9 => ee.write(0x7000_0000 | c.scratch & 0x3fff, &data),
                _ => {}
            }
        }
        // (nothing of these comes back to the program)
        if let (Some(sent), Some(now)) = (sent, self.later.back_mut()) {
            now.push(sent);
        }
        (c.count, c.control) = (0, c.control & !0x100);
        if let Some(to) = self.channels.get_mut(n) {
            *to = c;
        }
        self.dma_status |= 1 << n;
        self.ended.push(n as u32);
        ee.irq = 1;
        Ok(())
    }
}
impl Host for Machine {
    fn call(&mut self, ee: &mut Ee, hook: u32) -> Result<Then> {
        if hook == u32::MAX {
            return self.system(ee);
        }
        if let Some((.., at)) = (hook as usize).checked_sub(HOOKS.len() + 1).and_then(|k| STOPS.get(k)) {
            return self.royal.stop(ee, *at);
        }
        let (name, hook) = HOOKS.get(hook as usize).unwrap_or(&("", Hook::WaitSwap));
        match hook {
            Hook::Zero => ee.answer(0),
            Hook::One => ee.answer(1),
            Hook::Two => ee.answer(2),
            Hook::WaitPicture => {
                self.waits = !self.waits;
                if self.waits {
                    return Ok(Then::Wait);
                }
                ee.answer(self.field.into());
            }
            Hook::WaitSwap => {
                let count = ee.names.get("syncVCount").copied().context("no syncVCount")?;
                return Ok(if ee.u16(count) == 0 { Then::Wait } else { Then::Go(ee.pc + 0x20) });
            }
            Hook::Bind => {
                let client = ee.arg(0);
                ee.set_u32(client + 0x24, 1);
                ee.answer(0);
            }
            Hook::Rpc => {
                self.rpc(ee)?;
                ee.answer(0);
            }
            Hook::PadTap => ee.answer(u32::from(self.tap() && ee.arg(0) == 0)),
            Hook::PadState => {
                let there = self.player(ee).is_some_and(|p| self.pads[p].is_some());
                ee.answer(if there { 6 } else { 0 });
            }
            Hook::PadShake => {
                if let Some(p) = self.player(ee) {
                    self.shakes[p] = [ee.u8(ee.arg(2)), ee.u8(ee.arg(2) + 1)];
                }
                ee.answer(1);
            }
            Hook::Card => self.card.ask(ee, name),
            Hook::PadMode => {
                let v = match (ee.arg(2), ee.arg(3) as i32) {
                    (1 | 2, _) => 7,
                    (4, -1) => 2,
                    (4, 0) => 4,
                    (4, 1) => 7,
                    _ => 1,
                };
                ee.answer(v);
            }
            Hook::PadRead => {
                let to = ee.arg(2);
                let Some(held) = self.player(ee).and_then(|p| self.pads[p]) else {
                    ee.answer(0);
                    return Ok(Then::Return);
                };
                let mut data = [0; 32];
                data[1] = 0x79;
                data[2..4].copy_from_slice(&(!held).to_be_bytes());
                data[4..8].fill(0x80);
                ee.write(to, &data);
                ee.answer(32);
            }
            Hook::AddIntc => {
                self.beats.push(ee.arg(1));
                ee.answer(1);
            }
            Hook::AddDmac => {
                self.done.push((ee.arg(0), ee.arg(1)));
                ee.answer(1);
            }
            Hook::Fill => {
                let (to, v, len) = (ee.arg(0), ee.arg(1) as u8, ee.arg(2) as usize);
                ee.write(to, &vec![v; len.min(crate::ee::RAM)]);
                ee.answer(to);
            }
            Hook::Copy => {
                let to = ee.arg(0);
                let data = ee.bytes(ee.arg(1), ee.arg(2) as usize).to_vec();
                ee.write(to, &data);
                ee.answer(to);
            }
            Hook::Length => {
                let len = ee.until_zero(ee.arg(0)).len();
                ee.answer(len as u32);
            }
            Hook::Compare | Hook::CompareSome | Hook::CompareBytes => {
                let most = if *hook == Hook::Compare { usize::MAX } else { ee.arg(2) as usize };
                let (a, b) = if *hook == Hook::CompareBytes {
                    (ee.bytes(ee.arg(0), most), ee.bytes(ee.arg(1), most))
                } else {
                    (ee.until_zero(ee.arg(0)), ee.until_zero(ee.arg(1)))
                };
                let order = a.iter().take(most).cmp(b.iter().take(most)) as i32;
                ee.answer(order as u32);
            }
            Hook::CopyText | Hook::Join | Hook::JoinSome => {
                let to = ee.arg(0);
                let mut data = ee.until_zero(ee.arg(1)).to_vec();
                if *hook == Hook::JoinSome {
                    data.truncate(ee.arg(2) as usize);
                }
                data.push(0);
                let at = if *hook == Hook::CopyText { 0 } else { ee.until_zero(to).len() as u32 };
                ee.write(to + at, &data);
                ee.answer(to);
            }
            Hook::CopySome => {
                let (to, len) = (ee.arg(0), ee.arg(2) as usize);
                let mut data = ee.until_zero(ee.arg(1)).to_vec();
                data.resize(len, 0);
                ee.write(to, &data);
                ee.answer(to);
            }
            Hook::Print => {
                if self.log {
                    eprintln!("{name}: {:?} {:x} {:x}", ee.text(ee.arg(0)), ee.arg(1), ee.arg(2));
                }
                ee.answer(0);
            }
        }
        Ok(Then::Return)
    }

    fn interrupts(&mut self, ee: &mut Ee) -> Result<()> {
        while let Some(n) = self.ended.pop() {
            for (_, f) in self.done.clone().into_iter().filter(|d| d.0 == n) {
                ee.interrupt(self, f, &[n])?;
            }
        }
        Ok(())
    }

    fn port(&mut self, _: &mut Ee, at: u32) -> u32 {
        match at {
            0x1000_8000..0x1000_e000 => {
                let c = CHANNELS.iter().position(|c| at & !0xff == *c).and_then(|n| self.channels.get(n));
                let Some(c) = c else { return 0 };
                match at & 0xff {
                    0 => c.control,
                    0x10 => c.address,
                    0x20 => c.count,
                    0x30 => c.tag,
                    0x40 => c.back[0],
                    0x50 => c.back[1],
                    _ => c.scratch,
                }
            }
            0x1000_e000 => self.dma_control,
            0x1000_e010 => self.dma_status,
            // everything drawn, and which half of the lines is next
            0x1200_1000 => 0xa | u32::from(self.field) << 13,
            _ => 0,
        }
    }

    fn set_port(&mut self, ee: &mut Ee, at: u32, value: u64) -> Result<()> {
        let v = value as u32;
        match at {
            0x1000_8000..0x1000_e000 => {
                let Some(n) = CHANNELS.iter().position(|c| at & !0xff == *c) else { return Ok(()) };
                let Some(c) = self.channels.get_mut(n) else { return Ok(()) };
                match at & 0xff {
                    0 => {
                        c.control = v;
                        if v >> 8 & 1 == 1 {
                            return self.transfer(ee, n);
                        }
                    }
                    0x10 => c.address = v,
                    0x20 => c.count = v & 0xffff,
                    0x30 => c.tag = v,
                    0x40 => c.back[0] = v,
                    0x50 => c.back[1] = v,
                    _ => c.scratch = v,
                }
            }
            0x1000_e000 => self.dma_control = v,
            // a written one takes the mark away
            0x1000_e010 => self.dma_status = (self.dma_status & !(v & 0xffff)) ^ (v & 0xffff_0000),
            0x1200_0000 => self.shown[4] = value,
            0x1200_0070 => self.shown[0] = value,
            0x1200_0080 => self.shown[1] = value,
            0x1200_0090 => self.shown[2] = value,
            0x1200_00a0 => self.shown[3] = value,
            _ => {}
        }
        Ok(())
    }
}

impl Machine {
    /// The system's own functions, by number.
    fn system(&mut self, ee: &mut Ee) -> Result<Then> {
        let n = (ee.r[3][0] as i32).unsigned_abs();
        match n {
            // the stack, and the memory that is left
            60 => {
                let top = ee.arg(1);
                ee.answer(if top == u32::MAX { 0x200_0000 - 0x100 } else { top + ee.arg(2) });
            }
            61 => {
                self.heap = [ee.arg(0), 0x200_0000 - ee.arg(2).min(0x10_0000) - 0x100];
                ee.answer(self.heap[1]);
            }
            62 => ee.answer(self.heap[1]),
            4 => bail!("the program ended"),
            _ => {
                if self.log {
                    eprintln!("system {n} {:x} {:x}", ee.arg(0), ee.arg(1));
                }
                ee.answer(0);
            }
        }
        Ok(Then::Return)
    }
}

/// The console, with the game's program in it.
pub struct Console {
    pub ee: Ee,
    pub machine: Machine,
}
/// The processor with the program in it, and the functions that are answered here.
pub fn load(program: &[u8]) -> Result<Ee> {
    let mut ee = Ee::new(program)?;
    let named = |name: &str| ee.names.get(name).copied().with_context(|| format!("the program has no {name}"));
    let mut hooks =
        HOOKS.iter().zip(0..).map(|((name, _), k)| Ok((named(name)?, k))).collect::<Result<Vec<(u32, u32)>>>()?;
    // where the program waits for the next picture
    let swap = HOOKS.len() as u32;
    hooks.push((named("dblb_Swap__Fv")? + 0x20, swap));
    for ((at, there, _), k) in STOPS.iter().zip(swap + 1..) {
        ensure!(ee.u32(*at) == *there, "the program has other code at {at:x}");
        hooks.push((*at, k));
    }
    for (at, k) in hooks {
        ee.hook(at, k)?;
    }
    Ok(ee)
}
/// A picture is sent within so many beats.
pub const SEEN: usize = 2;

impl Console {
    pub fn new(program: &[u8], disc: Box<dyn Disc>) -> Result<Self> {
        Ok(Self {
            ee: load(program)?,
            machine: Machine {
                disc,
                gs: Gs::new(),
                vu1: Vu::new(0x4000),
                vif0: Vif::default(),
                vif1: Vif::default(),
                gif1: Gif::default(),
                gif3: Gif::default(),
                channels: [Channel::default(); 10],
                later: VecDeque::new(),
                lit: SEEN,
                sieve: Sieve::default(),
                dark: false,
                sizes: [0; 10],
                dma_control: 0,
                dma_status: 0,
                beats: vec![],
                done: vec![],
                ended: vec![],
                waits: false,
                field: false,
                shown: [0; 5],
                pads: [None; 4],
                shakes: [[0; 2]; 4],
                spu: Spu::default(),
                royal: Royal::default(),
                card: Card::default(),
                heap: [0; 2],
                log: false,
            },
        })
    }
    /// Uses the functions that were translated while the pak was built; `list` names them.
    pub fn fast(&mut self, list: &[u8]) -> Result<()> {
        let mut words = list.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b));
        let mut next = || words.next().context("the list of translated functions is cut off");
        let ee = &mut self.ee;
        ee.fast = vec![[0; 2]; ee.code.len()];
        for _ in 0..next()? {
            let (at, table, part) = (next()?, next()?, next()?);
            *ee.fast.get_mut((at.wrapping_sub(ee.base) / 4) as usize).context("a bad translated function")? =
                [table, part];
        }
        for unit in [&mut ee.vu0, &mut self.machine.vu1] {
            let mut programs = vec![];
            for _ in 0..next()? {
                let (table, start, of) = (next()?, next()?, next()?);
                let of = (0..of)
                    .map(|_| Ok((next()?, u64::from(next()?) | u64::from(next()?) << 32)))
                    .collect::<Result<_>>()?;
                programs.push(Fast { table, start, of });
            }
            unit.fast = programs.into();
        }
        Ok(())
    }
    /// The next frames of the sound, `rate` of them a second.
    pub fn sound(&mut self, rate: u32, out: &mut [[f32; 2]]) {
        self.machine.spu.mix(rate, &*self.machine.disc, out);
    }
    /// A sixtieth of a second. `dark`: it is not one of the last [`SEEN`] before a picture is asked for.
    pub fn beat(&mut self, pads: [Option<u16>; 4], dark: bool) -> Result<()> {
        let Self { ee, machine } = self;
        (machine.dark, ee.dark) = (dark, dark.into());
        machine.pads = pads;
        machine.field = !machine.field;
        // (pictures nobody asked for, but the last beats of the one to come)
        while machine.later.len() >= SEEN {
            machine.catch_up(false, false)?;
        }
        machine.later.push_back(vec![]);
        machine.lit = if dark { 0 } else { machine.lit.saturating_add(1) };
        machine.spu.beat(&*machine.disc);
        for f in machine.beats.clone() {
            ee.interrupt(machine, f, &[2])?;
        }
        ee.run(machine)
    }
    /// The last whole picture, if there is a new one.
    pub fn picture(&mut self) -> Result<Option<Picture>> {
        let m = &mut self.machine;
        // (one of them came sooner than expected: the next picture shows it)
        if m.lit < SEEN {
            return Ok(None);
        }
        while m.later.len() > 1 {
            m.catch_up(true, false)?;
        }
        // the last beat's own picture is whole with the next beat; what it begins with ends the one before
        let before = m.gs.whole.take();
        if !m.later.is_empty() {
            m.catch_up(true, true)?;
        }
        Ok(m.gs.whole.take().or(before))
    }
}
