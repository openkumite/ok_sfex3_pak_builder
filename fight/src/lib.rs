//! Fighters of Street Fighter EX3 for a match with those of other games. The converter's pack has what the disc says of
//! them: motions, blows, how fast they walk and jump. How a fight goes by that is ours, and so is `moves.txt`: which
//! command leads to which motion.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::HashMap;

pub mod fx;
pub mod guest;
pub mod model;
pub mod moves;
pub mod pose;

use pose::{NUMBERS, Pose};

/// Motions all fighters have, and where the own ones begin.
pub mod common {
    pub const STAND: u16 = 0x100;
    pub const CROUCH: u16 = 0x101;
    pub const SINK: u16 = 0x102;
    pub const AHEAD: u16 = 0x105;
    pub const BACK: u16 = 0x107;
    pub const SPRING: u16 = 0x108;
    /// Upwards, ahead, back.
    pub const JUMP: u16 = 0x109;
    pub const LAND: u16 = 0x10c;
    /// Raises the guard, and stands a blow: upright, and four on crouched.
    pub const GUARD: u16 = 0x110;
    /// Three each of the head, the body, the legs and crouched: light, medium, heavy.
    pub const STAGGER: u16 = 0;
    pub const TRIP: u16 = 12;
    pub const FLY: u16 = 13;
    pub const DROP: u16 = 17;
    pub const LIE: u16 = 0x116;
    pub const RISE: u16 = 0x117;
    pub const OWN: u16 = 0x300;
}

/// A ball: its place on a bone of the disc's, that bone, and how large it is.
pub type Ball = [f32; 5];

#[derive(Clone, Deserialize)]
pub struct Hit {
    pub from: u16,
    pub long: u16,
    pub damage: u16,
    /// Bits, bits, 0 normal 1 special 5 super, how strong, which button's.
    pub kind: [u8; 5],
    /// What it does to who is hit: a light, medium or heavy blow (four on each) to the head, the body, or the legs;
    /// 12 a trip; and from 13 on they fly.
    pub reaction: u8,
    pub guard: u8,
    pub push: u8,
    pub group: u8,
    pub balls: Vec<Ball>,
}
impl Hit {
    /// Leaves the fighter.
    pub fn flies(&self) -> bool {
        self.kind[0] & 0x10 != 0
    }
    pub fn fells(&self) -> bool {
        (12..65).contains(&self.reaction) && !matches!(self.reaction, 28 | 29)
    }
    /// 0 light, 1 medium, 2 heavy.
    pub fn weight(&self) -> usize {
        usize::from(self.reaction / 4).min(2)
    }
}

#[derive(Clone, Deserialize)]
pub struct Motion {
    /// Ticks and the pose shown for them.
    pub keys: Vec<(u16, usize)>,
    #[serde(default)]
    pub smooth: bool,
    pub next: Option<u16>,
    #[serde(default)]
    pub hits: Vec<Hit>,
    /// From, how long, and which parts nothing touches.
    #[serde(default)]
    pub safe: Option<Vec<(u16, u16, u8)>>,
}
impl Motion {
    pub fn ticks(&self) -> u16 {
        self.keys.iter().map(|k| k.0).sum::<u16>().max(1)
    }
    /// Until its last blow is over.
    pub fn whole(&self) -> u16 {
        self.hits.iter().map(|h| h.from + h.long).fold(self.ticks(), u16::max)
    }
}

#[derive(Deserialize)]
struct File {
    id: u8,
    body: Vec<Ball>,
    blows: Vec<u16>,
    walk: [f32; 2],
    jumps: [[f32; 3]; 3],
    motions: HashMap<u16, Motion>,
    #[serde(default)]
    sounds: Vec<String>,
}

pub struct Fighter {
    pub id: String,
    /// Where they are hit.
    pub body: Vec<Ball>,
    /// Ahead and back, a tick.
    pub walk: [f32; 2],
    /// Upwards, ahead and back: how fast they rise, how that changes, and how fast they go.
    pub jumps: [[f32; 3]; 3],
    pub motions: HashMap<u16, Motion>,
    pub poses: Vec<Pose>,
    /// How many shouts they have for blows.
    pub shouts: usize,
    pub sounds: Vec<String>,
    pub book: moves::Book,
}

impl Fighter {
    /// Of the pack's `fighters/NN.json` and `NN.poses`.
    pub fn read(about: &[u8], poses: &[u8]) -> Result<Self> {
        let f: File = serde_json::from_slice(about)?;
        let (all, rest) = poses.as_chunks::<{ 2 * NUMBERS }>();
        ensure!(rest.is_empty(), "poses end too early");
        let pose = |p: &[u8; 2 * NUMBERS]| std::array::from_fn(|i| i16::from_le_bytes([p[2 * i], p[2 * i + 1]]));
        let poses: Vec<Pose> = all.iter().map(pose).collect();
        for (id, m) in &f.motions {
            ensure!(m.keys.iter().all(|k| k.1 < poses.len()), "motion {id} has a pose that is not there");
        }
        ensure!(f.blows.len() == 18, "{} blows", f.blows.len());
        let mut fighter = Self {
            book: moves::Book::default(),
            shouts: f.sounds.iter().filter(|s| s.starts_with("0_")).count(),
            id: format!("{:02x}", f.id),
            // (the last ones of some are far off and tiny)
            body: f.body.into_iter().filter(|b| b[4] > 1.).collect(),
            walk: f.walk,
            jumps: f.jumps,
            motions: f.motions,
            poses,
            sounds: f.sounds,
        };
        fighter.book = moves::Book::read(&fighter, &f.blows).with_context(|| format!("moves of {}", fighter.id))?;
        for id in [common::STAND, common::CROUCH, common::JUMP, common::GUARD, common::LIE, common::RISE, common::FLY] {
            ensure!(fighter.motions.get(&id).is_some_and(|m| !m.keys.is_empty()), "no motion {id}");
        }
        Ok(fighter)
    }
    /// The numbers of a motion's pose at a tick, which stays at its end.
    pub fn pose(&self, id: u16, tick: f32) -> [f32; NUMBERS] {
        let Some(m) = self.motions.get(&id).filter(|m| !m.keys.is_empty()) else {
            return if id == common::STAND { [0.; NUMBERS] } else { self.pose(common::STAND, 0.) };
        };
        let mut start = 0.;
        for (k, (long, pose)) in m.keys.iter().enumerate() {
            let long = f32::from(*long);
            if tick < start + long || k + 1 == m.keys.len() {
                let next = m.keys.get(k + 1).filter(|_| m.smooth).map_or(*pose, |n| n.1);
                let t = if long > 0. { ((tick - start) / long).clamp(0., 1.) } else { 0. };
                return pose::between(&self.poses[*pose], &self.poses[next], t);
            }
            start += long;
        }
        [0.; NUMBERS]
    }
}
