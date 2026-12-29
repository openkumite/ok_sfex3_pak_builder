//! Collects the picture processor's shapes as triangles for the engine's own (`kumite_sdk::console::GsFrame`).
use crate::gs::{Gs, Texture, Vertex, format::*};
use kumite_sdk::console::{GsBlend, GsDepth, GsDraw, GsLook, GsVertex};
use std::rc::Rc;

/// The picture's size in the program's own points: the screen shows each line twice.
pub const SIZE: [f32; 2] = [640., 224.];

/// Triangles drawn alike.
#[derive(Clone)]
pub struct Draw {
    /// (its texture's id and its scissor are not filled in)
    pub draw: GsDraw,
    pub texture: Option<Rc<Texture>>,
    /// Left, top, right and bottom, 0 to 1 over the picture.
    pub scissor: Option<[f32; 4]>,
    /// What is there is first dimmed by the shapes' alpha: a floor over what it reflects.
    dims: bool,
}
impl Draw {
    fn same(&self, o: &Self) -> bool {
        let texture = match (&self.texture, &o.texture) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        texture
            && self.scissor == o.scissor
            && self.dims == o.dims
            && self.draw == GsDraw { first: self.draw.first, count: self.draw.count, ..o.draw }
    }
}

#[derive(Clone, Default)]
pub struct Picture {
    pub vertices: Vec<GsVertex>,
    pub indices: Vec<u32>,
    pub draws: Vec<Draw>,
    /// Which part of the memory it would be drawn into.
    pub page: Option<u32>,
}

/// The program's own lettering and the stone behind its menus.
#[derive(Clone)]
pub struct Letters {
    font: Rc<Texture>,
    stone: Rc<Texture>,
}
impl Letters {
    /// From a picture of a menu.
    pub fn of(picture: &Picture) -> Option<Self> {
        let of = |size| picture.draws.iter().filter_map(|d| d.texture.as_ref()).find(|t| t.size == size).cloned();
        Some(Self { font: of([256, 64])?, stone: of([128, 128])? })
    }
}
/// How wide a character is, in points of a screen of 640 x 448.
pub const LETTER: f32 = 15.;

impl Picture {
    /// A rectangle of a texture, or a plain one, over the picture: where on a screen of 640 x 448, and which part.
    fn put(&mut self, texture: Option<&Rc<Texture>>, [x, y, w, h]: [f32; 4], from: [f32; 4], color: [u8; 4]) {
        let draw = Draw {
            draw: GsDraw {
                first: self.indices.len() as u32,
                count: 0,
                texture: None,
                clamp: [false; 2],
                nearest: false,
                blend: GsBlend::Over,
                fix: None,
                once: false,
                depth: GsDepth::Always,
                depth_write: false,
                scissor: None,
            },
            texture: texture.cloned(),
            scissor: None,
            dims: false,
        };
        if !self.draws.last().is_some_and(|d| d.same(&draw)) {
            self.draws.push(draw);
        }
        let size = texture.map_or([1.; 2], |t| t.size.map(|v| v as f32));
        let look = GsLook { texture: texture.map(|_| 0), texture_alpha: true, above: None }.bytes();
        let first = self.vertices.len() as u32;
        for (a, b) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
            let pos = [(x + a * w) / 320. - 1., 1. - (y + b * h) / 224., 1., 1.];
            let uv = [(from[0] + a * from[2]) / size[0], (from[1] + b * from[3]) / size[1]];
            self.vertices.push(GsVertex { pos, uv, color, fog: [0; 4], look });
        }
        self.indices.extend([0, 1, 2, 2, 1, 3].map(|k| first + k));
        if let Some(d) = self.draws.last_mut() {
            d.draw.count += 6;
        }
    }
    /// The stone of the menus with its light edge.
    pub fn stone(&mut self, letters: &Letters, [x, y, w, h]: [f32; 4]) {
        self.put(Some(&letters.stone), [x, y, w, h], [0., 0., w / 2., h / 2.], [128; 4]);
        for (edge, light) in
            [([x, y, w, 2.], 150), ([x, y, 2., h], 150), ([x, y + h - 2., w, 2.], 60), ([x + w - 2., y, 2., h], 60)]
        {
            self.put(None, edge, [0.; 4], [light, light, light, 128]);
        }
    }
    /// The lettering has no small letters. `marked`: one of the characters, in another color.
    pub fn write(&mut self, letters: &Letters, [x, y]: [f32; 2], text: &str, color: [u8; 4], marked: Option<usize>) {
        for (k, c) in text.chars().enumerate() {
            let c = c.to_ascii_uppercase();
            let n = if (' '..='Z').contains(&c) || c == '_' { c as usize - 32 } else { '?' as usize - 32 };
            let from = [(n % 16 * 16) as f32, (n / 16 * 16) as f32, 16., 16.];
            let color = if marked == Some(k) { [128, 128, 128, 128] } else { color };
            if n > 0 {
                self.put(Some(&letters.font), [x + k as f32 * LETTER, y, 20., 20.], from, color);
            }
        }
    }
}

/// Everything the registers say of how to draw, taken apart once.
pub struct Look {
    /// None: these shapes do not make the picture.
    draw: Option<Draw>,
    bytes: [u8; 4],
    page: u32,
    offset: [f32; 2],
    smooth: bool,
    /// Texture coordinates are given in points, and this much of the texture is one.
    by_point: Option<[f32; 2]>,
    deepest: f32,
    /// A blended layer often lies on the same triangles: this much nearer, rounding cannot hide parts of it.
    nearer: f32,
    fog: Option<[u8; 3]>,
}

/// The form, its fixed alpha, and [`Draw::dims`].
fn blend(alpha: u64) -> (GsBlend, Option<u8>, bool) {
    let [a, b, c, d] = [0, 2, 4, 6].map(|k| alpha >> k & 3);
    // shortcut: the picture's own alpha counts as 1, until a stage is found that blends by it
    let fix = match c {
        0 => None,
        1 => Some(128),
        _ => Some((alpha >> 32) as u8),
    };
    let (form, fix) = match (a, b, d) {
        (a, b, 1) if a == b => (GsBlend::Keep, None),
        (0, 2.., 1) => (GsBlend::Add, fix),
        (2.., 0, 1) => (GsBlend::Sub, fix),
        (1, 2.., 2..) => (GsBlend::Scale, fix),
        (1, 2.., 0) if fix.is_none() => return (GsBlend::Add, Some(128), true),
        (0, 1, 1) => (GsBlend::Over, fix),
        // shortcut: the other forms are drawn plainly, until a stage is found that uses one
        _ => (GsBlend::Opaque, None),
    };
    (form, fix, false)
}

/// Which part of the memory shapes are drawn into, and whether they are part of the picture.
fn target(gs: &Gs) -> (u32, bool) {
    let x = gs.context((gs.mode() >> 9 & 1) as usize);
    let never = x.test & 0xf == 1 || x.test >> 16 & 7 == 1;
    ((x.frame & 0x1ff) as u32, matches!((x.frame >> 24 & 0x3f) as u8, C32 | C24) && !never)
}

impl Look {
    fn new(gs: &mut Gs) -> Self {
        let mode = gs.mode();
        let c = (mode >> 9 & 1) as usize;
        let x = gs.context(c);
        let part = |v: u64, at: u32, bits: u32| v >> at & ((1 << bits) - 1);
        let ((page, drawn), format) = (target(gs), part(x.frame, 24, 6) as u8);
        let test = x.test;
        // (the alpha test: never, always, less, less or equal, equal, greater or equal, greater, not equal)
        let reference = part(test, 4, 8) as u8;
        let above = match part(test, 1, 3) {
            _ if test & 1 == 0 => None,
            5 => reference.checked_sub(1),
            6 => Some(reference),
            7 if reference == 0 => Some(0),
            _ => None,
        };
        let tested = test >> 16 & 1 == 1;
        let (blend, fix, dims) = if mode >> 6 & 1 == 1 { blend(x.alpha) } else { (GsBlend::Opaque, None, false) };
        let texture = (mode >> 4 & 1 == 1 && matches!(format, C32 | C24)).then(|| gs.texture(c));
        let clamp = [0, 2].map(|k| part(x.clamp, k, 2) != 0 && part(x.clamp, k, 2) != 3);
        let [w, h] = SIZE;
        let scissor = [
            part(x.scissor, 0, 11) as f32 / w,
            part(x.scissor, 32, 11) as f32 / h,
            (part(x.scissor, 16, 11) + 1) as f32 / w,
            (part(x.scissor, 48, 11) + 1) as f32 / h,
        ];
        let whole = scissor[0] <= 0. && scissor[1] <= 0. && scissor[2] >= 1. && scissor[3] >= 1.;
        let bytes = GsLook {
            texture: texture.as_ref().map(|_| part(x.tex0, 35, 2) as u8),
            texture_alpha: part(x.tex0, 34, 1) == 1,
            above,
        }
        .bytes();
        let size = texture.as_ref().map_or([1; 2], |t| t.size);
        let draw = drawn.then(|| Draw {
            draw: GsDraw {
                first: 0,
                count: 0,
                texture: None,
                clamp,
                nearest: x.tex1 >> 5 & 1 == 0,
                blend,
                fix,
                once: test >> 14 & 3 == 1,
                depth: match part(test, 17, 2) {
                    2 if tested => GsDepth::GreaterEqual,
                    3 if tested => GsDepth::Greater,
                    _ => GsDepth::Always,
                },
                depth_write: tested && x.zbuf >> 32 & 1 == 0,
                scissor: None,
            },
            texture,
            scissor: (!whole).then_some(scissor),
            dims,
        });
        Self {
            draw,
            bytes,
            page,
            // (every other picture is half a line lower, for the lines between: here all lines are shown at once)
            offset: [part(x.offset, 0, 16) as f32, (part(x.offset, 32, 16) & !15) as f32],
            smooth: mode >> 3 & 1 == 1,
            by_point: (mode >> 8 & 1 == 1).then(|| size.map(|n| 1. / (n as f32 * 16.))),
            deepest: match 0x30 | part(x.zbuf, 24, 4) as u8 {
                Z32 => u32::MAX as f32,
                Z24 => 16_777_215.,
                _ => 65535.,
            },
            nearer: if mode >> 6 & 1 == 1 { 4. } else { 0. },
            fog: (mode >> 5 & 1 == 1).then(|| [0, 8, 16].map(|k| (gs.fog_color >> k) as u8)),
        }
    }
    fn place(&self, x: f32, y: f32) -> [f32; 2] {
        [(x - self.offset[0]) / (8. * SIZE[0]) - 1., 1. - (y - self.offset[1]) / (8. * SIZE[1])]
    }
    fn vertex(&self, p: &Vertex, color: u32) -> GsVertex {
        let [x, y] = self.place(p.x as f32, p.y as f32);
        let z = ((p.z as f32 + self.nearer) / self.deepest).min(1.);
        let (w, uv) = match self.by_point {
            Some([u, v]) => (1., [f32::from(p.u) * u, f32::from(p.v) * v]),
            None => {
                let far = if p.q > 0. { 1. / p.q } else { 1. };
                // (flat smoke has the largest number there is as its nearness, too much for a graphics card)
                let w = if (1e-18..1e18).contains(&far) { far } else { 1. };
                (w, [p.s * far, p.t * far])
            }
        };
        let fog = self.fog.map_or([0; 4], |[r, g, b]| [r, g, b, 255 - p.fog]);
        GsVertex { pos: [x * w, y * w, z * w, w], uv, color: color.to_le_bytes(), fog, look: self.bytes }
    }
}

/// A shape's corner that waits for the others, and where it is in the picture once it is.
#[derive(Clone, Copy, Default)]
pub struct Corner {
    pub at: Vertex,
    pub index: Option<u32>,
}

impl Gs {
    /// A shape of one corner, two (`sprite`: a rectangle, else a line) or three.
    pub fn shape(&mut self, need: usize, sprite: bool) {
        if self.blind {
            let (page, drawn) = target(self);
            if !drawn || self.picture.page.is_some_and(|p| p != page) {
                self.finish();
            }
            if drawn {
                self.picture.page = Some(page);
            }
            return;
        }
        let look = self.look.take().unwrap_or_else(|| Rc::new(Look::new(self)));
        self.shape_as(&look, need, sprite);
        self.look = Some(look);
    }
    fn shape_as(&mut self, look: &Look, need: usize, sprite: bool) {
        let Some(draw) = &look.draw else {
            // the finished picture is copied on its way to the screen
            self.finish();
            return;
        };
        if self.picture.page.is_some_and(|p| p != look.page) {
            self.finish();
        }
        self.picture.page = Some(look.page);
        let corners = [self.queue[0].at, self.queue[1].at, self.queue[2].at];
        let last = corners[need - 1].color;
        let to = &mut self.picture;
        let first = to.indices.len() as u32;
        if need == 3 {
            let [a, b, c] = corners.map(|p| [p.x, p.y]);
            let area =
                i64::from(b[0] - a[0]) * i64::from(c[1] - a[1]) - i64::from(c[0] - a[0]) * i64::from(b[1] - a[1]);
            let [left, top] = look.offset.map(|v| v as i32);
            let far = [left + SIZE[0] as i32 * 16, top + SIZE[1] as i32 * 16];
            let beside =
                |k: usize, near: i32, far: i32| a[k].max(b[k]).max(c[k]) <= near || a[k].min(b[k]).min(c[k]) >= far;
            if area == 0 || beside(0, left, far[0]) || beside(1, top, far[1]) {
                return;
            }
            for corner in &mut self.queue {
                let index = match corner.index.filter(|_| look.smooth) {
                    Some(k) => k,
                    None => {
                        let color = if look.smooth { corner.at.color } else { last };
                        to.vertices.push(look.vertex(&corner.at, color));
                        to.vertices.len() as u32 - 1
                    }
                };
                corner.index = Some(index);
                to.indices.push(index);
            }
        } else {
            let (mut a, mut b) = (look.vertex(&corners[0], last), look.vertex(&corners[need - 1], last));
            // (flat on the screen)
            for v in [&mut a, &mut b] {
                let w = v.pos[3];
                v.pos = v.pos.map(|p| p / w);
            }
            let n = to.vertices.len() as u32;
            let point = [2. / SIZE[0], 2. / SIZE[1]];
            if need == 2 && !sprite {
                if look.smooth {
                    a.color = corners[0].color.to_le_bytes();
                }
                // a line is one point wide, across the way it goes
                let steep = (corners[0].x - corners[1].x).abs() < (corners[0].y - corners[1].y).abs() * 2;
                let k = usize::from(!steep);
                for (v, side) in [(a, 0.5), (a, -0.5), (b, 0.5), (b, -0.5)] {
                    let mut v = v;
                    v.pos[k] += side * point[k];
                    to.vertices.push(v);
                }
            } else {
                a.pos[2] = b.pos[2];
                if need == 1 {
                    b.pos[0] += point[0];
                    b.pos[1] -= point[1];
                }
                for (x, y) in [(&a, &a), (&b, &a), (&a, &b), (&b, &b)] {
                    let mut v = b;
                    (v.pos[0], v.pos[1], v.uv) = (x.pos[0], y.pos[1], [x.uv[0], y.uv[1]]);
                    to.vertices.push(v);
                }
            }
            to.indices.extend([0, 1, 2, 2, 1, 3].map(|k| n + k));
        }
        let count = to.indices.len() as u32 - first;
        self.drawn[0] += 1;
        let goes_on = std::mem::replace(&mut self.goes_on, true);
        match to.draws.last_mut() {
            Some(d) if goes_on || d.same(draw) => d.draw.count += count,
            _ => to.draws.push(Draw { draw: GsDraw { first, count, ..draw.draw }, ..draw.clone() }),
        }
    }
    /// The picture is whole: what comes next is another one.
    pub fn finish(&mut self) {
        if self.picture.page.is_none() {
            return;
        }
        self.goes_on = false;
        let mut old = std::mem::take(&mut self.picture);
        if old.draws.iter().any(|d| d.dims) {
            let first = |d: &Draw| Draw {
                draw: GsDraw { blend: GsBlend::Scale, fix: None, depth_write: false, ..d.draw },
                ..d.clone()
            };
            old.draws =
                old.draws.iter().flat_map(|d| d.dims.then(|| first(d)).into_iter().chain([d.clone()])).collect();
        }
        if !old.draws.is_empty() {
            self.whole = Some(old);
        }
        for c in &mut self.queue {
            c.index = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blends_as_the_registers_say() {
        // A | B << 2 | C << 4 | D << 6
        let form = |a: u64, b: u64, c: u64, d: u64| blend(a | b << 2 | c << 4 | d << 6 | 64 << 32);
        assert_eq!(form(0, 1, 0, 1), (GsBlend::Over, None, false));
        assert_eq!(form(0, 2, 2, 1), (GsBlend::Add, Some(64), false));
        assert_eq!(form(2, 0, 0, 1), (GsBlend::Sub, None, false));
        assert_eq!(form(1, 2, 0, 0), (GsBlend::Add, Some(128), true), "over what it dims");
        assert_eq!(form(0, 0, 0, 1).0, GsBlend::Keep);
        assert_eq!(form(1, 0, 0, 0).0, GsBlend::Opaque, "an unknown form still draws");
    }

    #[test]
    fn a_dimming_draw_is_two() {
        let mut gs = Gs::new();
        let draw = GsDraw {
            first: 3,
            count: 6,
            texture: None,
            clamp: [false; 2],
            nearest: false,
            blend: GsBlend::Add,
            fix: Some(128),
            once: false,
            depth: GsDepth::GreaterEqual,
            depth_write: true,
            scissor: None,
        };
        gs.picture.page = Some(0);
        gs.picture.draws = vec![Draw { draw, texture: None, scissor: None, dims: true }];
        gs.finish();
        let draws: Vec<GsDraw> = gs.whole.iter().flat_map(|p| p.draws.iter().map(|d| d.draw)).collect();
        assert_eq!(draws, [GsDraw { blend: GsBlend::Scale, fix: None, depth_write: false, ..draw }, draw]);
    }
}
