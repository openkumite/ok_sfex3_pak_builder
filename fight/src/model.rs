//! The pack's models: bodies and what they throw, on the bones of [`crate::pose`], and arenas.
use crate::pose::UNIT;
use anyhow::{Context, Result, ensure};
use glam::Vec3;

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
    pub colour: [f32; 4],
    pub joint: u32,
}

pub struct Group {
    pub picture: usize,
    /// The disc's number of it.
    pub part: usize,
    /// How its picture covers what is behind.
    pub clear: [u32; 2],
    pub points: Vec<Point>,
    pub faces: Vec<u32>,
}

/// A model and its pictures, which are PNG files.
pub struct Model {
    pub groups: Vec<Group>,
    pub pictures: Vec<Vec<u8>>,
}

impl Model {
    /// `body`: in the disc's units and upside down, as fighters are; an arena is in metres already.
    pub fn read(d: &[u8], body: bool) -> Result<Self> {
        let mut rest = d;
        let mut take = |n: usize| -> Result<&[u8]> {
            let (a, b) = rest.split_at_checked(n).context("a model ends too early")?;
            rest = b;
            Ok(a)
        };
        let words = |b: &[u8]| b.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect::<Vec<_>>();
        let head = words(take(8)?);
        let (pictures, groups) = (head[0] as usize, head[1] as usize);
        let heads = words(take(groups.checked_mul(24).context("too many groups")?)?);
        let mut all = vec![];
        for h in heads.as_chunks::<6>().0 {
            let [picture, part, a, b, points, faces] = *h;
            let points = words(take((points as usize).checked_mul(52).context("too many points")?)?);
            let faces = words(take((faces as usize).checked_mul(12).context("too many faces")?)?);
            let point = |p: &[u32; 13]| {
                let f = |i: usize| f32::from_bits(p[i]);
                let (pos, normal) = (Vec3::new(f(0), f(1), f(2)), Vec3::new(f(3), f(4), f(5)));
                let up = Vec3::new(1., -1., -1.);
                Point {
                    pos: if body { pos * up * UNIT } else { pos },
                    normal: if body { normal * up } else { normal },
                    uv: [f(6), f(7)],
                    colour: [f(8), f(9), f(10), f(11)],
                    joint: p[12],
                }
            };
            let points: Vec<_> = points.as_chunks::<13>().0.iter().map(point).collect();
            ensure!(faces.iter().all(|i| (*i as usize) < points.len()), "a face of points that are not there");
            ensure!((picture as usize) < pictures, "a group without its picture");
            all.push(Group { picture: picture as usize, part: part as usize, clear: [a, b], points, faces });
        }
        let mut files = vec![];
        for _ in 0..pictures {
            let n = words(take(4)?)[0] as usize;
            files.push(take(n)?.to_vec());
        }
        Ok(Self { groups: all, pictures: files })
    }
}
