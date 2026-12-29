//! The picture's processor: its registers and its 4 MB of memory, where pictures lie in the console's own order.
#![allow(clippy::indexing_slicing)] // addresses are masked to the size of the memory

use crate::picture::{Corner, Look, Picture};
use std::{collections::HashMap, rc::Rc};

pub const WORDS: usize = 0x10_0000;

/// How a picture's points lie in the memory.
pub mod format {
    pub const C32: u8 = 0;
    pub const C24: u8 = 1;
    pub const C16: u8 = 2;
    pub const C16S: u8 = 0xa;
    pub const T8: u8 = 0x13;
    pub const T4: u8 = 0x14;
    pub const T8H: u8 = 0x1b;
    pub const T4HL: u8 = 0x24;
    pub const T4HH: u8 = 0x2c;
    pub const Z32: u8 = 0x30;
    pub const Z24: u8 = 0x31;
    pub const Z16: u8 = 0x32;
    pub const Z16S: u8 = 0x3a;
}
use format::*;

/// Where each point of a page is, in points from the page's start.
pub struct Order {
    pub w32: Vec<u16>,
    pub z32: Vec<u16>,
    h16: Vec<u16>,
    h16s: Vec<u16>,
    z16: Vec<u16>,
    z16s: Vec<u16>,
    b8: Vec<u16>,
    n4: Vec<u16>,
}
impl Order {
    fn new() -> Self {
        // the blocks of a page, from bits of the column and the row
        let wide = |x: usize, y: usize| x & 1 | (y & 1) << 1 | (x & 2) << 1 | (y & 2) << 2 | (x & 4) << 2;
        let tall = |x: usize, y: usize| y & 1 | (x & 1) << 1 | (y & 2) << 1 | (x & 2) << 2 | (y & 4) << 2;
        let tall_s = |x: usize, y: usize| y & 1 | (x & 1) << 1 | (y & 4) | (y & 2) << 2 | (x & 2) << 3;
        let page = |w: usize,
                    h: usize,
                    bw: usize,
                    bh: usize,
                    block: &dyn Fn(usize, usize) -> usize,
                    point: &dyn Fn(usize, usize) -> usize| {
            (0..w * h)
                .map(|k| (k % w, k / w))
                .map(|(x, y)| (block(x / bw, y / bh) * bw * bh + point(x % bw, y % bh)) as u16)
                .collect::<Vec<u16>>()
        };
        let p32 = |x: usize, y: usize| (y >> 1) * 16 + (x & 1 | (y & 1) << 1 | (x & 6) << 1);
        let p16 = |x: usize, y: usize| (y >> 1) * 32 + ((x & 1 | (y & 1) << 1 | (x & 6) << 1) << 1 | x >> 3);
        // in the lower half of each column's rows the words are turned
        let turned = |x: usize, y: usize| if (y >> 1 ^ y >> 2) & 1 == 1 { x ^ 4 } else { x };
        let p8 = move |x: usize, y: usize| {
            let t = turned(x & 7, y);
            (y >> 2) * 64 + ((t & 1 | (y & 1) << 1 | (t & 6) << 1) << 2 | x >> 3 << 1 | y >> 1 & 1)
        };
        let p4 = move |x: usize, y: usize| {
            let t = turned(x & 7, y);
            (y >> 2) * 128 + ((t & 1 | (y & 1) << 1 | (t & 6) << 1) << 3 | x >> 3 << 1 | y >> 1 & 1)
        };
        Self {
            w32: page(64, 32, 8, 8, &wide, &p32),
            z32: page(64, 32, 8, 8, &|x, y| wide(x, y) ^ 24, &p32),
            h16: page(64, 64, 16, 8, &tall, &p16),
            h16s: page(64, 64, 16, 8, &tall_s, &p16),
            z16: page(64, 64, 16, 8, &|x, y| tall(x, y) ^ 24, &p16),
            z16s: page(64, 64, 16, 8, &|x, y| tall_s(x, y) ^ 24, &p16),
            b8: page(128, 64, 16, 16, &wide, &p8),
            n4: page(128, 128, 32, 16, &tall, &p4),
        }
    }
}

/// How a format's pages lie: where each point is, a page's width and height as powers of two, its points.
struct Layout<'a>(&'a [u16], u32, u32, usize);
impl Order {
    fn layout(&self, format: u8) -> Layout<'_> {
        match format {
            C16 => Layout(&self.h16, 6, 6, 4096),
            C16S => Layout(&self.h16s, 6, 6, 4096),
            Z16 => Layout(&self.z16, 6, 6, 4096),
            Z16S => Layout(&self.z16s, 6, 6, 4096),
            T8 => Layout(&self.b8, 7, 6, 8192),
            T4 => Layout(&self.n4, 7, 7, 16384),
            Z32 | Z24 => Layout(&self.z32, 6, 5, 2048),
            _ => Layout(&self.w32, 6, 5, 2048),
        }
    }
}
impl Layout<'_> {
    /// The addresses of points next to each other in a row, in units of their own size.
    #[inline(always)]
    fn places(&self, (base, width): (u32, u32), (x, y): (u32, u32), count: u32, mut f: impl FnMut(usize)) {
        let Self(table, w, h, per) = *self;
        // (a page's width counts in units of 64 points)
        let across = if w == 7 { width.div_ceil(2).max(1) } else { width.max(1) };
        let row = &table[((y & ((1 << h) - 1)) << w) as usize..][..1 << w];
        let (mut x, end) = (x, x + count);
        while x < end {
            // (columns go on at 0 after 2047)
            let page = (y >> h) * across + ((x & 2047) >> w);
            // the base counts in blocks of 256 bytes
            let start = base as usize * (per / 32) + page as usize * per;
            let from = x & ((1 << w) - 1);
            let n = ((1 << w) - from).min(end - x);
            for place in &row[from as usize..][..n as usize] {
                f((start + usize::from(*place)) & (WORDS / 2048 * per - 1));
            }
            x += n;
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Vertex {
    pub x: i32,
    pub y: i32,
    pub z: u32,
    pub color: u32,
    pub s: f32,
    pub t: f32,
    pub q: f32,
    pub u: u16,
    pub v: u16,
    pub fog: u8,
}

/// The registers of which the processor has two sets.
#[derive(Clone, Copy, Default)]
pub struct Context {
    pub tex0: u64,
    pub tex1: u64,
    pub clamp: u64,
    pub offset: u64,
    pub scissor: u64,
    pub alpha: u64,
    pub test: u64,
    pub fba: u64,
    pub frame: u64,
    pub zbuf: u64,
}

/// A texture, its points in rows.
pub struct Texture {
    pub size: [usize; 2],
    pub rgba: Vec<u32>,
    /// The engine's copy, once it has one.
    pub made: std::cell::OnceCell<Option<kumite_sdk::console::GsTexture>>,
}

struct Kept {
    used: u64,
    texture: Rc<Texture>,
}

/// A picture on its way into the memory or within it.
#[derive(Default)]
struct Move {
    buf: u64,
    pos: u64,
    size: u64,
    x: u32,
    y: u32,
    on: bool,
    /// Bytes that are not yet a whole point.
    rest: Vec<u8>,
}

pub struct Gs {
    pub vram: Vec<u32>,
    order: Order,
    ctx: [Context; 2],
    pub prim: u64,
    prmode: u64,
    prmode_cont: bool,
    pub now: Vertex,
    pub queue: [Corner; 3],
    queued: usize,
    pub texa: u64,
    pub fog_color: u32,
    pub colclamp: bool,
    pub clut: Vec<u32>,
    clut_from: [u64; 2],
    /// The last palette, where it came from and its age.
    clut_is: (u64, usize),
    clut_age: u64,
    /// Palettes that nobody has looked at: they are read when somebody does, or before the memory changes.
    unread: Vec<u64>,
    moving: Move,
    /// When each page was last written.
    pages: Vec<u64>,
    pub age: u64,
    /// By what the registers say, the palette's colors, and what the memory holds there.
    cache: HashMap<(u64, u64, u64, u64), Kept>,
    /// What the memory holds, by place and size, and its age when that was looked up.
    held: HashMap<u64, (u64, u64)>,
    /// The parts of pictures that were sent, by where they went: what they held and the memory's age after that.
    sent: HashMap<[u64; 4], (u64, usize, u64)>,
    /// Every point for itself, to compare with.
    #[cfg(fuzzing)]
    plain: bool,
    /// Shapes and new textures: how much was drawn.
    pub drawn: [u64; 2],
    /// How the next shapes are drawn, until a register changes.
    pub look: Option<Rc<Look>>,
    /// The last shape was drawn as this look says.
    pub goes_on: bool,
    /// The picture that is being drawn, and the last whole one.
    pub picture: Picture,
    pub whole: Option<Picture>,
    /// Shapes are not collected: this picture is not looked at.
    pub blind: bool,
}

pub fn expand(c: u32, texa: u64) -> u32 {
    let a = if c & 0x8000 != 0 {
        (texa >> 32 & 0xff) as u32
    } else if texa >> 15 & 1 == 1 && c & 0x7fff == 0 {
        0
    } else {
        (texa & 0xff) as u32
    };
    (c & 0x1f) << 3 | (c & 0x3e0) << 6 | (c & 0x7c00) << 9 | a << 24
}

impl Default for Gs {
    fn default() -> Self {
        Self::new()
    }
}
impl Gs {
    pub fn new() -> Self {
        Self::with(Order::new())
    }
    /// As new, with the tables of an old one: making them takes long.
    #[cfg(fuzzing)]
    pub fn again(self) -> Self {
        Self::with(self.order)
    }
    fn with(order: Order) -> Self {
        Self {
            vram: vec![0; WORDS],
            order,
            ctx: [Context::default(); 2],
            prim: 0,
            prmode: 0,
            prmode_cont: true,
            now: Vertex { q: 1., ..Vertex::default() },
            queue: [Corner::default(); 3],
            queued: 0,
            texa: 0,
            fog_color: 0,
            colclamp: true,
            clut: vec![0; 512],
            clut_from: [u64::MAX; 2],
            clut_is: (u64::MAX, 0),
            clut_age: 0,
            unread: vec![],
            moving: Move::default(),
            pages: vec![0; 512],
            age: 1,
            cache: HashMap::new(),
            held: HashMap::new(),
            sent: HashMap::new(),
            #[cfg(fuzzing)]
            plain: false,
            drawn: [0; 2],
            look: None,
            goes_on: false,
            picture: Picture::default(),
            whole: None,
            blind: false,
        }
    }
    /// Whether the memories are alike.
    #[cfg(fuzzing)]
    pub fn same(&mut self, other: &mut Self) -> bool {
        self.read_cluts();
        other.read_cluts();
        self.vram == other.vram && self.clut == other.clut
    }
    /// Without what it does only to save time: the memory and the registers stay.
    #[cfg(fuzzing)]
    pub fn forget(&mut self) {
        self.plain = true;
        self.sent.clear();
        self.held.clear();
        self.cache.clear();
        self.clut_is = (u64::MAX, 0);
        self.look = None;
        self.queue.iter_mut().for_each(|c| c.index = None);
    }
    pub fn start_list(&mut self) {
        self.now.q = 1.;
    }
    pub fn color(&mut self, c: u32) {
        self.now.color = c;
    }
    pub fn q(&mut self, q: f32) {
        self.now.q = q;
    }
    /// What the current shape's mode is: textured, blended and so on.
    pub fn mode(&self) -> u64 {
        if self.prmode_cont { self.prim } else { self.prim & 7 | self.prmode & !7 }
    }

    /// Whether the way to draw is another one with this in a register.
    fn changes(&self, reg: u8, v: u64) -> bool {
        let c = &self.ctx[usize::from(reg & 1)];
        match reg {
            0 => self.prim != v & 0x7ff,
            6 | 7 => c.tex0 != v,
            8 | 9 => c.clamp != v,
            0x14 | 0x15 => c.tex1 != v,
            0x18 | 0x19 => c.offset != v,
            0x40 | 0x41 => c.scissor != v,
            0x42 | 0x43 => c.alpha != v,
            0x47 => self.ctx[0].test != v,
            0x48 => self.ctx[1].test != v,
            0x4c | 0x4d => c.frame != v,
            0x4e | 0x4f => c.zbuf != v,
            1..=5 | 0xa | 0xc | 0xd | 0x50..=0x54 | 0x60..=0x62 => false,
            _ => true,
        }
    }
    fn look_again(&mut self) {
        self.look = None;
        self.goes_on = false;
        self.queue.iter_mut().for_each(|c| c.index = None);
    }

    pub fn set(&mut self, reg: u8, v: u64) {
        if self.changes(reg, v) {
            self.look_again();
        }
        let c = usize::from(reg & 1);
        match reg {
            0 => {
                self.prim = v & 0x7ff;
                self.queued = 0;
            }
            1 => {
                self.now.color = v as u32;
                self.now.q = f32::from_bits((v >> 32) as u32);
            }
            2 => (self.now.s, self.now.t) = (f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32)),
            3 => (self.now.u, self.now.v) = (v as u16 & 0x3fff, (v >> 16) as u16 & 0x3fff),
            4 | 0xc => {
                self.now.z = (v >> 32) as u32 & 0xff_ffff;
                self.now.fog = (v >> 56) as u8;
                self.vertex(v, reg == 4);
            }
            5 | 0xd => {
                self.now.z = (v >> 32) as u32;
                self.vertex(v, reg == 5);
            }
            6 | 7 => {
                self.ctx[c].tex0 = v;
                self.load_clut(v);
            }
            8 | 9 => self.ctx[c].clamp = v,
            0xa => self.now.fog = (v >> 56) as u8,
            0x14 | 0x15 => self.ctx[c].tex1 = v,
            0x16 | 0x17 => {
                // the format and the colors only
                let mask = 0x3f << 20 | 0x7ffffff_u64 << 37;
                self.ctx[c].tex0 = self.ctx[c].tex0 & !mask | v & mask;
                self.load_clut(self.ctx[c].tex0);
            }
            0x18 | 0x19 => self.ctx[c].offset = v,
            0x1a => self.prmode_cont = v & 1 == 1,
            0x1b => self.prmode = v,
            0x3b => self.texa = v,
            0x3d => self.fog_color = v as u32 & 0xff_ffff,
            0x40 | 0x41 => self.ctx[c].scissor = v,
            0x42 | 0x43 => self.ctx[c].alpha = v,
            0x46 => self.colclamp = v & 1 == 1,
            0x47 => self.ctx[0].test = v,
            0x48 => self.ctx[1].test = v,
            0x4a | 0x4b => self.ctx[c].fba = v,
            0x4c | 0x4d => self.ctx[c].frame = v,
            0x4e | 0x4f => self.ctx[c].zbuf = v,
            0x50 => self.moving.buf = v,
            0x51 => self.moving.pos = v,
            0x52 => self.moving.size = v,
            0x53 => self.transfer(v & 3),
            0x54 => self.image(&v.to_le_bytes()),
            _ => {}
        }
    }

    pub fn vertex(&mut self, v: u64, draw: bool) {
        self.now.x = (v & 0xffff) as i32;
        self.now.y = (v >> 16 & 0xffff) as i32;
        let kind = self.prim & 7;
        let need = match kind {
            0 => 1,
            1 | 2 | 6 => 2,
            3..=5 => 3,
            _ => return,
        };
        self.queue[self.queued.min(2)] = Corner { at: self.now, index: None };
        self.queued += 1;
        if self.queued < need {
            return;
        }
        if draw {
            self.shape(need, kind == 6);
        }
        let q = self.queue;
        match kind {
            2 => (self.queue[0], self.queued) = (q[1], 1),
            4 => (self.queue[0], self.queue[1], self.queued) = (q[1], q[2], 2),
            5 => (self.queue[1], self.queued) = (q[2], 2),
            _ => self.queued = 0,
        }
    }
    pub fn context(&self, c: usize) -> Context {
        self.ctx[c & 1]
    }

    /// The memory was written from this page on.
    pub fn touch(&mut self, page: usize, count: usize) {
        self.age += 1;
        self.look_again();
        for k in page..page + count {
            self.pages[k & 511] = self.age;
        }
    }

    /// The address of a point, in units of its own size.
    fn at(&self, base: u32, width: u32, format: u8, x: u32, y: u32) -> usize {
        let mut at = 0;
        self.order.layout(format).places((base, width), (x, y), 1, |k| at = k);
        at
    }
    /// Base in blocks, width in 64 points.
    pub fn read(&self, base: u32, width: u32, format: u8, x: u32, y: u32) -> u32 {
        let k = self.at(base, width, format, x, y);
        match format {
            C32 | Z32 => self.vram[k],
            C24 | Z24 => self.vram[k] & 0xff_ffff,
            C16 | C16S | Z16 | Z16S => self.vram[k / 2] >> (k % 2 * 16) & 0xffff,
            T8 => self.vram[k / 4] >> (k % 4 * 8) & 0xff,
            T4 => self.vram[k / 8] >> (k % 8 * 4) & 15,
            T8H => self.vram[k] >> 24,
            T4HL => self.vram[k] >> 24 & 15,
            T4HH => self.vram[k] >> 28,
            _ => 0,
        }
    }
    pub fn write(&mut self, base: u32, width: u32, format: u8, x: u32, y: u32, v: u32) {
        let k = self.at(base, width, format, x, y);
        let (word, mask, by) = match format {
            C32 | Z32 => (k, u32::MAX, 0),
            C24 | Z24 => (k, 0xff_ffff, 0),
            C16 | C16S | Z16 | Z16S => (k / 2, 0xffff, k % 2 * 16),
            T8 => (k / 4, 0xff, k % 4 * 8),
            T4 => (k / 8, 15, k % 8 * 4),
            T8H => (k, 0xff, 24),
            T4HL => (k, 15, 24),
            T4HH => (k, 15, 28),
            _ => return,
        };
        self.vram[word] = self.vram[word] & !(mask << by) | (v & mask) << by;
    }

    fn transfer(&mut self, way: u64) {
        let m = &mut self.moving;
        (m.x, m.y, m.on) = (0, 0, way == 0);
        m.rest.clear();
        if way != 2 {
            return;
        }
        let (buf, pos, size) = (m.buf, m.pos, m.size);
        self.read_cluts();
        let part = |v: u64, at: u32, bits: u32| (v >> at) as u32 & ((1 << bits) - 1);
        let (w, h) = (part(size, 0, 12), part(size, 32, 12));
        let (sb, sw, sf) = (part(buf, 0, 14), part(buf, 16, 6), part(buf, 24, 6) as u8);
        let (db, dw, df) = (part(buf, 32, 14), part(buf, 48, 6), part(buf, 56, 6) as u8);
        let (sx, sy, dx, dy) = (part(pos, 0, 11), part(pos, 16, 11), part(pos, 32, 11), part(pos, 48, 11));
        let points: Vec<u32> =
            (0..w * h).map(|k| self.read(sb, sw, sf, (sx + k % w) & 2047, (sy + k / w) & 2047)).collect();
        for (k, v) in (0..).zip(points) {
            self.write(db, dw, df, (dx + k % w) & 2047, (dy + k / w) & 2047, v);
        }
        self.touched(db, dw, df, dy + h);
    }
    fn touched(&mut self, base: u32, width: u32, format: u8, end: u32) {
        let (first, count) = pages(base, width, format, end);
        self.touch(first, count);
    }
    /// The next part of a picture for the memory.
    pub fn image(&mut self, data: &[u8]) {
        if !self.moving.on {
            return;
        }
        let part = |v: u64, at: u32, bits: u32| (v >> at) as u32 & ((1 << bits) - 1);
        let (base, width, format) =
            (part(self.moving.buf, 32, 14), part(self.moving.buf, 48, 6), part(self.moving.buf, 56, 6) as u8);
        let (dx, dy) = (part(self.moving.pos, 32, 11), part(self.moving.pos, 48, 11));
        let (w, h) = (part(self.moving.size, 0, 12), part(self.moving.size, 32, 12));
        // the game sends most of its textures anew for every picture: what is there already need not be written
        let place = [
            self.moving.buf,
            self.moving.pos,
            self.moving.size,
            u64::from(self.moving.y) << 32 | u64::from(self.moving.x),
        ];
        let (first, count) = pages(base, width, format, dy + h);
        let held = self.moving.rest.is_empty().then(|| hashed(data));
        if let (Some(new), Some((old, len, age))) = (held, self.sent.get(&place))
            && (new, data.len()) == (*old, *len)
            && w > 0
            && let Some(points) = points(format, data.len())
            && (first..first + count).all(|p| self.pages[p & 511] <= *age)
        {
            let next = u64::from(self.moving.y) * u64::from(w) + u64::from(self.moving.x) + points as u64;
            (self.moving.x, self.moving.y) = ((next % u64::from(w)) as u32, ((next / u64::from(w)) as u32).min(h));
            self.moving.on = self.moving.y < h;
            return;
        }
        self.read_cluts();
        let bits = match format {
            C32 | Z32 => 32,
            C24 | Z24 => 24,
            C16 | C16S | Z16 | Z16S => 16,
            T8 | T8H => 8,
            _ => 4,
        };
        let (mut x, mut y) = (self.moving.x, self.moving.y);
        let data_len = data.len();
        let joined;
        let data = if self.moving.rest.is_empty() {
            data
        } else {
            joined = [std::mem::take(&mut self.moving.rest), data.to_vec()].concat();
            &joined[..]
        };
        #[cfg(fuzzing)]
        let whole = !self.plain;
        #[cfg(not(fuzzing))]
        let whole = true;
        if whole && self.moving.x < w && matches!(format, C32 | C16 | C16S | T8 | T4) {
            let layout = self.order.layout(format);
            let (vram, mut left, mut k) = (&mut self.vram, data.len() * 8 / bits, 0);
            while left > 0 && y < h {
                let n = (w - x).min(left.try_into().unwrap_or(u32::MAX));
                let (to, from) = ((base, width), ((dx + x) & 2047, (dy + y) & 2047));
                match format {
                    C32 => {
                        let mut row = data[k * 4..].as_chunks::<4>().0.iter();
                        layout.places(to, from, n, |at| {
                            vram[at & (WORDS - 1)] = row.next().map_or(0, |b| u32::from_le_bytes(*b));
                        });
                    }
                    T8 => {
                        let mut row = data[k..].iter();
                        layout.places(to, from, n, |at| {
                            let (word, by) = (&mut vram[(at / 4) & (WORDS - 1)], at % 4 * 8);
                            *word = *word & !(0xff << by) | row.next().map_or(0, |b| u32::from(*b)) << by;
                        });
                    }
                    T4 => {
                        let mut k = k;
                        layout.places(to, from, n, |at| {
                            let (word, by) = (&mut vram[(at / 8) & (WORDS - 1)], at % 8 * 4);
                            *word = *word & !(15 << by) | (u32::from(data[k / 2]) >> (k % 2 * 4) & 15) << by;
                            k += 1;
                        });
                    }
                    _ => {
                        let mut row = data[k * 2..].as_chunks::<2>().0.iter();
                        layout.places(to, from, n, |at| {
                            let (word, by) = (&mut vram[(at / 2) & (WORDS - 1)], at % 2 * 16);
                            let v = row.next().map_or(0, |b| u32::from(u16::from_le_bytes(*b)));
                            *word = *word & !(0xffff << by) | v << by;
                        });
                    }
                }
                (left, k, x) = (left - n as usize, k + n as usize, x + n);
                if x == w {
                    (x, y) = (0, y + 1);
                }
            }
            (self.moving.x, self.moving.y) = (x, y);
            return self.came(place, held, data_len, (first, count), h);
        }
        let mut put = |gs: &mut Self, v: u32| {
            if y < h {
                gs.write(base, width, format, (dx + x) & 2047, (dy + y) & 2047, v);
                x += 1;
                if x == w {
                    (x, y) = (0, y + 1);
                }
            }
        };
        match bits {
            32 => data.as_chunks::<4>().0.iter().for_each(|b| put(self, u32::from_le_bytes(*b))),
            24 => {
                let (all, rest) = data.as_chunks::<3>();
                all.iter().for_each(|b| put(self, u32::from_le_bytes([b[0], b[1], b[2], 0])));
                self.moving.rest = rest.to_vec();
            }
            16 => data.as_chunks::<2>().0.iter().for_each(|b| put(self, u16::from_le_bytes(*b).into())),
            8 => data.iter().for_each(|b| put(self, (*b).into())),
            _ => data.iter().for_each(|b| {
                put(self, (b & 15).into());
                put(self, (b >> 4).into());
            }),
        }
        (self.moving.x, self.moving.y) = (x, y);
        self.came(place, held, data_len, (first, count), h);
    }
    /// A part of a picture is in the memory.
    fn came(&mut self, place: [u64; 4], held: Option<u64>, len: usize, (first, count): (usize, usize), h: u32) {
        if self.moving.y >= h {
            self.moving.on = false;
        }
        self.touch(first, count);
        if let Some(held) = held {
            if self.sent.len() >= 4096 {
                self.sent.clear();
            }
            self.sent.insert(place, (held, len, self.age));
        }
    }

    /// The colors of a texture with a palette are read when it is set.
    fn load_clut(&mut self, tex0: u64) {
        let from = tex0 >> 37 & 0x3fff;
        let how = tex0 >> 61;
        let load = match how {
            0 | 6 | 7 => false,
            1 => true,
            2 | 3 => {
                self.clut_from[how as usize - 2] = from;
                true
            }
            _ => std::mem::replace(&mut self.clut_from[how as usize - 4], from) != from,
        };
        let format = (tex0 >> 20 & 0x3f) as u8;
        if !load || !matches!(format, T8 | T4 | T8H | T4HL | T4HH) {
            return;
        }
        if self.blind {
            // where it goes, and how much
            let to = |t: u64| (t >> 56 & 31, matches!((t >> 20 & 0x3f) as u8, T8 | T8H));
            self.unread.retain(|t| to(*t) != to(tex0));
            self.unread.push(tex0);
        } else {
            self.read_cluts();
            self.read_clut(tex0);
        }
    }
    fn read_cluts(&mut self) {
        for tex0 in std::mem::take(&mut self.unread) {
            self.read_clut(tex0);
        }
    }
    fn read_clut(&mut self, tex0: u64) {
        let from = tex0 >> 37 & 0x3fff;
        let format = (tex0 >> 20 & 0x3f) as u8;
        let kind = (tex0 >> 51 & 15) as u8;
        let start = (tex0 >> 56 & 31) as usize * 16;
        let count: u32 = if matches!(format, T8 | T8H) { 256 } else { 16 };
        // (most are set again and again; a palette is within one page)
        let (page, what) = ((from / 32) as usize & 511, tex0 >> 37 & 0xff_ffff | u64::from(count) << 32);
        if self.clut_is == (what, page) && self.pages[page] <= self.clut_age {
            return;
        }
        self.age += 1;
        (self.clut_is, self.clut_age) = ((what, page), self.age);
        for i in 0..count {
            let (x, y) = if tex0 >> 55 & 1 == 1 {
                (i, 0)
            } else if count == 256 {
                (i & 7 | (i & 16) >> 1, i >> 4 & !1 | i >> 3 & 1)
            } else {
                (i & 7, i >> 3)
            };
            // (within the first page of a buffer the general way is only this)
            let c = if kind == C32 {
                self.vram[(from as usize * 64 + usize::from(self.order.w32[(y * 64 + x) as usize])) & (WORDS - 1)]
            } else {
                self.read(from as u32, 1, kind, x, y)
            };
            if self.clut[(start + i as usize) & 511] != c {
                self.clut[(start + i as usize) & 511] = c;
                self.look_again();
            }
        }
    }

    /// The texture that this set of registers names.
    pub fn texture(&mut self, c: usize) -> Rc<Texture> {
        self.read_cluts();
        let tex0 = self.ctx[c].tex0;
        let format = (tex0 >> 20 & 0x3f) as u8;
        let paletted = matches!(format, T8 | T4 | T8H | T4HL | T4HH);
        let colors = if paletted { self.clut_hash(tex0) } else { 0 };
        // (how it was loaded does not matter)
        let (w, h) = (1_u32 << (tex0 >> 26 & 15).min(10), 1_u32 << (tex0 >> 30 & 15).min(10));
        let (base, width) = ((tex0 & 0x3fff) as u32, (tex0 >> 14 & 63) as u32);
        let used = self.age;
        // the game sends most textures anew for every picture, so what is there counts, not when it came
        let place = tex0 & 0x3_ffff_ffff;
        let (first, count) = pages(base, width, format, h);
        let held = match self.held.get(&place) {
            Some((age, held)) if (first..first + count).all(|p| self.pages[p & 511] <= *age) => *held,
            _ => {
                let held = (first..first + count).fold(0, |h, p| mixed(h, &self.vram[(p & 511) * 2048..][..2048]));
                self.held.insert(place, (used, held));
                held
            }
        };
        let key = (tex0 & 0x1fff_ffff_ffff_ffff & !(1 << 34 | 3 << 35), self.texa, colors, held);
        if let Some(k) = self.cache.get_mut(&key) {
            k.used = used;
            return k.texture.clone();
        }
        let (kind, start) = ((tex0 >> 51 & 15) as u8, (tex0 >> 56 & 31) as usize * 16);
        let color = |v: u32, f: u8| match f {
            C32 | Z32 => v,
            C24 | Z24 => {
                let a = if self.texa >> 15 & 1 == 1 && v & 0xff_ffff == 0 { 0 } else { (self.texa & 0xff) as u32 };
                v & 0xff_ffff | a << 24
            }
            _ => expand(v, self.texa),
        };
        let mut rgba = Vec::with_capacity((w * h) as usize);
        #[cfg(fuzzing)]
        let whole = !self.plain;
        #[cfg(not(fuzzing))]
        let whole = true;
        if whole && matches!(format, T8 | T4) {
            let colors: Vec<u32> = (0..256).map(|v| color(self.clut[(start + v) & 511], kind)).collect();
            let layout = self.order.layout(format);
            let vram = &self.vram;
            for y in 0..h {
                if format == T8 {
                    layout.places((base, width), (0, y), w, |at| {
                        rgba.push(colors[(vram[(at / 4) & (WORDS - 1)] >> (at % 4 * 8) & 0xff) as usize]);
                    });
                } else {
                    layout.places((base, width), (0, y), w, |at| {
                        rgba.push(colors[(vram[(at / 8) & (WORDS - 1)] >> (at % 8 * 4) & 15) as usize]);
                    });
                }
            }
        } else {
            for y in 0..h {
                for x in 0..w {
                    let v = self.read(base, width, format, x, y);
                    let c =
                        if paletted { color(self.clut[(start + v as usize) & 511], kind) } else { color(v, format) };
                    rgba.push(c);
                }
            }
        }
        let texture = Rc::new(Texture { size: [w as usize, h as usize], rgba, made: Default::default() });
        self.drawn[1] += 1;
        if self.cache.len() >= 1024 {
            // the older half
            let mut ages: Vec<u64> = self.cache.values().map(|k| k.used).collect();
            let middle = ages.len() / 2;
            let (_, middle, _) = ages.select_nth_unstable(middle);
            let middle = *middle;
            self.cache.retain(|_, k| k.used > middle);
        }
        self.cache.insert(key, Kept { used, texture: texture.clone() });
        texture
    }
    fn clut_hash(&self, tex0: u64) -> u64 {
        let start = (tex0 >> 56 & 31) as usize * 16;
        let count = if matches!((tex0 >> 20 & 0x3f) as u8, T8 | T8H) { 256 } else { 16 };
        let first = &self.clut[start..(start + count).min(512)];
        mixed(mixed(0, first), &self.clut[..count - first.len()])
    }
}

/// A number that is another one for other words.
fn mixed(start: u64, words: &[u32]) -> u64 {
    // (four at once, each step reversible, so one changed word always shows)
    let mut lanes = [start ^ 0xcbf2_9ce4_8422_2325, 1, 2, 3];
    for w in words.as_chunks::<8>().0 {
        for (k, l) in lanes.iter_mut().enumerate() {
            let v = u64::from(w[k * 2]) | u64::from(w[k * 2 + 1]) << 32;
            *l = (*l ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
        }
    }
    lanes.iter().fold(words.len() as u64, |h, l| (h ^ l).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(31))
}

/// The same of bytes.
fn hashed(data: &[u8]) -> u64 {
    let (all, rest) = data.as_chunks::<32>();
    let mut lanes = [0xcbf2_9ce4_8422_2325, 1, 2, 3];
    for b in all {
        for (l, b) in lanes.iter_mut().zip(b.as_chunks::<8>().0) {
            *l = (*l ^ u64::from_le_bytes(*b)).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
        }
    }
    let ends = rest.iter().fold(data.len() as u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    lanes.iter().fold(ends, |h, l| (h ^ l).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(31))
}

/// How many points so many bytes are, if they are whole ones.
fn points(format: u8, bytes: usize) -> Option<usize> {
    match format {
        C32 | Z32 => bytes.is_multiple_of(4).then_some(bytes / 4),
        C24 | Z24 => bytes.is_multiple_of(3).then_some(bytes / 3),
        C16 | C16S | Z16 | Z16S => bytes.is_multiple_of(2).then_some(bytes / 2),
        T8 | T8H => Some(bytes),
        _ => Some(bytes * 2),
    }
}

/// The pages a picture may touch: the first, and how many.
fn pages(base: u32, width: u32, format: u8, end: u32) -> (usize, usize) {
    let (h, across) = match format {
        C16 | C16S | Z16 | Z16S => (64, width.max(1)),
        T8 => (64, width.div_ceil(2).max(1)),
        T4 => (128, width.div_ceil(2).max(1)),
        _ => (32, width.max(1)),
    };
    let count = end.div_ceil(h) * across + u32::from(!base.is_multiple_of(32));
    ((base / 32) as usize, count.min(512) as usize)
}
