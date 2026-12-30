//! How balls and flashes look: the disc's models of them where a fighter has one, else one of its pictures that turns to
//! the eye. Which picture is whose was told from the names of the files; how large and what colour, by eye.
use crate::{
    guest::{Ball, Guest},
    model::Model,
};
use glam::{Mat3, Vec3};

#[derive(Clone, Copy)]
enum Shape {
    /// The parts of the fighter's own model with this number, times so much.
    Model(usize, f32),
    /// A picture, how many metres wide, and how many pictures it has beside and under each other, one after another.
    Flat(&'static str, f32, u32),
}
use Shape::*;

#[derive(Clone, Copy)]
struct Look {
    shape: Shape,
    tint: [f32; 3],
    /// Turns a tick, in radians.
    spin: f32,
}
const fn look(shape: Shape, tint: [f32; 3], spin: f32) -> Look {
    Look { shape, tint, spin }
}
const WHITE: [f32; 3] = [1.; 3];
const BLUE: [f32; 3] = [0.3, 0.55, 1.];
const FIRE: Look = look(Flat("ef10a", 0.9, 2), WHITE, 0.);

/// `motion`: of its own ones, the one the ball is from.
fn ball(id: &str, motion: u16, large: bool) -> Look {
    let grow = if large { 1.5 } else { 1. };
    match (id, motion) {
        ("00", _) => look(Model(0, 0.6 * grow), WHITE, 0.2),
        ("01", _) => look(Flat("01_ef01a", 0.9, 1), WHITE, 0.1),
        ("02", _) => look(Flat("02_ef22c", 0.8, 1), WHITE, 0.05),
        ("03", 9 | 10 | 47) => look(Flat("ef06a", 0.3, 1), WHITE, 0.),
        ("04", _) => look(Flat("04_ef37a", 0.6, 1), WHITE, 0.1),
        ("07", 86..=88) => look(Model(0, 0.5), WHITE, 0.3),
        ("07", _) => look(Flat("07_ef12d", 1.1, 1), WHITE, 0.2),
        ("09", _) => look(Model(0, 1.1 * grow), WHITE, 0.),
        ("0b", _) => look(Flat("0b_ef23a", 1.1, 4), WHITE, 0.),
        ("0c" | "0d" | "1e", _) => look(Model(0, 1.3 * grow), BLUE, 0.25),
        ("0e", _) => look(Model(0, 0.5 * grow), WHITE, 0.2),
        ("15", _) => look(Flat("15_ef29d", 0.9, 1), WHITE, 0.15),
        ("16", _) if large => look(Model(0, 1.6), WHITE, 0.2),
        ("16", _) => look(Model(0, 1.1), WHITE, 0.2),
        ("19", _) => look(Flat("19_ef26d", 0.7, 1), WHITE, 0.),
        ("1f", 92) => look(Model(2, 1.1), WHITE, 0.),
        ("1f", 91 | 160) => look(Model(1, 1.1), WHITE, 0.2),
        ("1f", 68) => look(Model(0, 1.3), BLUE, 0.25),
        _ => Look { shape: Flat("ef10a", 0.9 * grow, 2), ..FIRE },
    }
}

/// Triangles that shine: a picture, and corners in the world with the picture's coordinates and the colour.
pub struct Glow {
    pub picture: Picture,
    pub corners: Vec<(Vec3, [f32; 2], [f32; 3])>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    /// Of the fighter's own model.
    Own(usize),
    /// A file of `effects/`.
    File(&'static str),
}

/// `cells`: how many pictures it has beside and under each other, and which one.
fn flat(
    name: &'static str,
    wide: f32,
    [cells, cell]: [u32; 2],
    at: Vec3,
    view: [Vec3; 2],
    roll: f32,
    tint: [f32; 3],
) -> Glow {
    let (sin, cos) = roll.sin_cos();
    let share = 1. / cells as f32;
    let [left, top] = [cell % cells, cell / cells % cells].map(|n| n as f32 * share);
    let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 0.), (1., 1.), (0., 1.)].map(|(u, v): (f32, f32)| {
        let (x, y) = ((u - 0.5) * wide, (0.5 - v) * wide);
        let out = view[0] * (x * cos - y * sin) + view[1] * (x * sin + y * cos);
        (at + out, [left + u * share, top + v * share], tint)
    });
    Glow { picture: Picture::File(name), corners: corners.into() }
}

fn flying(b: &Ball, id: &str, model: Option<&Model>, view: [Vec3; 2], out: &mut Vec<Glow>) {
    let l = ball(id, b.motion, b.large);
    let turn = b.age as f32 * l.spin;
    // (it opens in the hands)
    let open = ((b.age + 2) as f32 / 8.).min(1.);
    match (l.shape, model) {
        (Model(part, size), Some(model)) => {
            let ahead = b.way.normalize_or(Vec3::Z);
            let side = Vec3::Y.cross(ahead).normalize_or(Vec3::X);
            let turn = Mat3::from_cols(side, ahead.cross(side), ahead) * Mat3::from_rotation_z(turn);
            for g in model.groups.iter().filter(|g| g.part == part) {
                let corner = |i: &u32| {
                    let p = &g.points[*i as usize];
                    (b.at + turn * p.pos * size * open, p.uv, l.tint)
                };
                out.push(Glow { picture: Picture::Own(g.picture), corners: g.faces.iter().map(corner).collect() });
            }
        }
        (Flat(name, wide, cells), _) => {
            out.push(flat(name, wide * open, [cells, b.age / 2], b.at, view, turn, l.tint));
            out.push(flat("ef06a", wide * 1.6 * open, [1, 0], b.at, view, 0., l.tint.map(|c| c * 0.35)));
        }
        _ => {}
    }
}

/// All that shines about a fighter now, as seen from `eye`.
pub fn glows(g: &Guest, model: Option<&Model>, eye: Vec3, target: Vec3) -> Vec<Glow> {
    let ahead = (target - eye).normalize_or(Vec3::Z);
    let side = ahead.cross(Vec3::Y).normalize_or(Vec3::X);
    let view = [side, side.cross(ahead)];
    let mut out = vec![];
    for b in g.balls() {
        flying(&b, &g.fighter().id, model, view, &mut out);
    }
    if let Some(s) = g.spark() {
        // (before whom it struck)
        let at = s.at - ahead * 0.25;
        let left = 1. - s.age as f32 / 14.;
        let wide = [0.55, 0.8, 1.1][s.weight.min(2)] * (0.6 + 0.6 * (1. - left));
        let name = if s.blocked { "ef19c" } else { "ef19f" };
        out.push(flat(name, wide, [1, 0], at, view, s.age as f32 * 0.03, [left; 3]));
        if !s.blocked {
            out.push(flat("ef06a", wide * 1.3, [1, 0], at, view, 0., [left * left * 0.6; 3]));
        }
    }
    if let Some(age) = g.flash() {
        let left = 1. - age as f32 / 24.;
        out.push(flat(
            "ef44b",
            0.5 + age as f32 * 0.07,
            [1, 0],
            g.middle() - ahead * 0.3,
            view,
            age as f32 * 0.05,
            [left * 0.9; 3],
        ));
    }
    out
}

/// The files of `effects/` this fighter needs.
pub fn files(id: &str) -> Vec<&'static str> {
    let own = (0..200).flat_map(|m| [false, true].map(|l| ball(id, m, l)));
    let own = own.filter_map(|l| if let Flat(name, ..) = l.shape { Some(name) } else { None });
    let mut all: Vec<_> = own.chain(["ef06a", "ef19c", "ef19f", "ef44b"]).collect();
    all.sort_unstable();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_turns_to_the_eye() {
        let g = flat("ef06a", 2., [2, 3], Vec3::Y, [Vec3::X, Vec3::Y], 0., WHITE);
        assert!(g.corners[0].0 == Vec3::new(-1., 2., 0.) && g.corners[0].1 == [0.5, 0.5]);
        assert!(g.corners[2].0 == Vec3::new(1., 0., 0.) && g.corners[2].1 == [1., 1.]);
    }
    #[test]
    fn each_file_is_loaded_once() {
        assert_eq!(files("0f"), ["ef06a", "ef10a", "ef19c", "ef19f", "ef44b"]);
        assert!(files("15").contains(&"15_ef29d") && !files("0c").contains(&"ef10a"));
    }
}
