//! What the program's menus have besides its own: a free for all and, in the first one, the way to [`crate::network`].
//!
//! The free for all, which the program has nearly whole: with a flag of its own each fighter is of another team, strikes
//! all the others and turns to the nearest. What no menu of its leads to is added here: its row, that it ends with the
//! last one standing, and that this one has the winner's scene. Two sides of two remain below, as in a dramatic battle.
use crate::ee::{Ee, Then};
use anyhow::{Context, Result};

/// Where the program is stopped, and the instruction there, which is done here.
#[derive(Clone, Copy, Debug)]
pub enum At {
    MenuRows,
    MenuChosen,
    MenuLabel,
    Title,
    Sheet,
    LineUps,
    Over,
    Judged,
    Winner,
    Again,
    Score,
    Target,
    Fallen,
    View,
    LastRow,
    RowChosen,
    MainSheet,
    MoreBelow,
    MainLabel,
}
pub const STOPS: [(u32, u32, At); 19] = [
    // setMultiModeSelect, moveMultiModeSelect, dispMultiModeSelect, sel_trans_moji0, dispBattleModeSelect
    (0x26_5bbc, 0xa083_0001, At::MenuRows),
    (0x26_5d08, 0xa271_019e, At::MenuChosen),
    (0x26_5e90, 0x02a0_302d, At::MenuLabel),
    (0x26_64f4, 0x00ca_3021, At::Title),
    (0x26_52f0, 0x0080_902d, At::Sheet),
    // setPlayModeSelect
    (0x26_55e0, 0xa542_0010, At::LineUps),
    // fight_mv, round_end_sub, stage_win_mv, round_init, score_add_tm
    (0x13_a4f4, 0x10c0_000c, At::Over),
    (0x13_c2e8, 0x1462_000a, At::Judged),
    (0x13_ac70, 0x2402_00f0, At::Winner),
    (0x13_9748, 0x2402_0063, At::Again),
    (0x13_bf6c, 0x3c03_00e6, At::Score),
    // player, sleep, game_main
    (0x22_f6f0, 0x9242_357b, At::Target),
    (0x22_03e8, 0x5065_001f, At::Fallen),
    (0x13_e8f4, 0xaf82_0594, At::View),
    // the first menu: demo_move twice, set8a_move
    (0x11_f568, 0x2c42_0004, At::LastRow),
    (0x11_f4d8, 0x8c85_0184, At::RowChosen),
    (0x28_9614, 0x3c0c_0038, At::MainSheet),
    (0x28_96e4, 0x1051_0013, At::MoreBelow),
    (0x28_977c, 0x02e0_302d, At::MainLabel),
];

const GAME: u32 = 0xe5_9300;
const FLAGS: u32 = GAME + 0x188;
/// All four fight at once, each for themselves.
const ROYAL: u32 = 0x9a;
/// The sides' records, and what is in them.
const SIDE: u32 = 0x9c;
const MEMBERS: u32 = 0x10;
const ACTIVE: u32 = 0x86;
const COUNT: u32 = 0x8f;
const FIGHTERS: u32 = 0xc1_9e90;
const FIGHTER: u32 = 0x35b0;
const LIFE: u32 = 0x357d;
const OUT: u8 = 0xff;

/// The label: 192 x 32 places in the colours of the sheet that has the others.
/// (drawn with the free font Nimbus Roman; the numbers are places in the palette of the disc's sheet)
const LABEL: &[u8; 192 * 32] = include_bytes!("../assets/free_for_all.label");

/// Where the program reads the label's place on its sheet from: the system's part of the memory, which nobody uses here.
const PLACE: u32 = 0xf_ff00;

/// The first menu's sixth row, for its own sheet, of 256 x 256.
const NETWORK: &[u8; 256 * 32] = include_bytes!("../assets/network_mode.label");
const NETWORK_PLACE: u32 = PLACE + 16;
const NETWORK_ROW: u32 = 5;
const MENU_ROW: u32 = 0x30_8605;

/// What the winner's scene changed: the side, and where its winner was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Changed {
    side: u32,
    at: u32,
    count: u8,
}
#[derive(Default)]
pub struct Royal {
    changed: Option<Changed>,
    /// Whom each has turned to.
    target: [Option<u32>; 4],
    /// The first menu's last row was chosen.
    pub network: bool,
}

fn low(ee: &Ee, n: usize) -> u32 {
    ee.r[n][0] as u32
}
fn set(ee: &mut Ee, n: usize, v: u32) {
    ee.r[n][0] = v as i32 as i64 as u64;
}
fn plays(ee: &Ee) -> bool {
    ee.u32(FLAGS) & 0x10 != 0
}
fn side(n: u32) -> u32 {
    GAME + n * SIDE
}
fn fighter(n: u32) -> u32 {
    FIGHTERS + n * FIGHTER
}
/// Those who still stand, and how much life they have.
fn standing(ee: &Ee) -> Vec<(u32, u8)> {
    (0..4).map(|n| (n, ee.u8(fighter(n) + LIFE))).filter(|f| f.1 != OUT).collect()
}
/// The one with the most life, unless another has as much.
fn first(all: &[(u32, u8)]) -> Option<u32> {
    let most = all.iter().map(|f| f.1).max()?;
    let mut best = all.iter().filter(|f| f.1 == most);
    best.next().filter(|_| best.next().is_none()).map(|f| f.0)
}

impl Royal {
    pub fn stop(&mut self, ee: &mut Ee, at: At) -> Result<Then> {
        let next = ee.pc + 4;
        match at {
            // (the rows' number, the first one's place and how far they are apart)
            At::MenuRows => {
                ee.set_u8(ee.arg(0) + 1, 3);
                set(ee, 2, 16);
                set(ee, 5, 24);
            }
            At::MenuChosen => {
                ee.set_u8(GAME + 0x19e, low(ee, 17) as u8);
                if ee.u8(low(ee, 16)) == 2 {
                    // for all that follows it is a dramatic battle with other flags
                    ee.set_u8(GAME + 0x19a, 1);
                    ee.set_u32(FLAGS, ROYAL);
                }
            }
            At::MenuLabel => {
                ee.r[6] = ee.r[21];
                if low(ee, 17) == 2 {
                    set(ee, 6, PLACE);
                }
            }
            At::Title => {
                let place = if plays(ee) { PLACE } else { low(ee, 6).wrapping_add(low(ee, 10)) };
                set(ee, 6, place);
            }
            At::Sheet => {
                ee.r[18] = ee.r[4];
                let sheets = ee.names.get("select_tex_ptr").copied().context("no select_tex_ptr")?;
                put(ee, sheets + 0x10, 512, [192, 96, 192, 32], LABEL, PLACE);
            }
            At::MainSheet => {
                set(ee, 12, 0x38_0000);
                let sheets = ee.names.get("op_demo_tex_ptr").copied().context("no op_demo_tex_ptr")?;
                put(ee, sheets + 0xd0, 256, [0, 224, 256, 32], NETWORK, NETWORK_PLACE);
            }
            At::LastRow => {
                let more = low(ee, 2) < NETWORK_ROW;
                set(ee, 2, more.into());
            }
            At::RowChosen => {
                set(ee, 5, ee.u32(low(ee, 4) + 0x184));
                if u32::from(ee.u8(MENU_ROW)) == NETWORK_ROW {
                    self.network = true;
                    // the menu stays as it is
                    return Ok(Then::Go(ee.pc + 0xb4));
                }
            }
            At::MoreBelow => {
                ee.r[5] = ee.r[16];
                return Ok(Then::Go(if low(ee, 2) == 3 { ee.pc + 0x50 } else { next + 4 }));
            }
            At::MainLabel => {
                ee.r[6] = ee.r[23];
                if low(ee, 17) == NETWORK_ROW {
                    set(ee, 16, NETWORK_PLACE);
                }
            }
            At::LineUps => {
                let menu = low(ee, 10);
                ee.set_u16(menu + 0x10, low(ee, 2) as u16);
                if plays(ee) {
                    // from "1P COM vs COM x 2" on: the chosen row and the first one to be seen
                    ee.set_u8(menu, 6);
                    ee.set_u8(menu + 2, 6);
                }
            }
            At::Over => {
                let over = if plays(ee) { standing(ee).len() < 2 } else { low(ee, 6) != 0 };
                set(ee, 3, 6);
                return Ok(Then::Go(if over { next + 4 } else { ee.pc + 0x34 }));
            }
            At::Judged => {
                let sides = if plays(ee) {
                    // the best one's side has won
                    first(&standing(ee)).map(|n| ee.u8(fighter(n) + 0x15) == 0)
                } else {
                    let (one, other) = (low(ee, 3) as i32, low(ee, 2) as i32);
                    (one != other).then_some(one > other)
                };
                let Some(won) = sides else { return Ok(Then::Go(next + 4)) };
                set(ee, 3, won.into());
                return Ok(Then::Go(ee.pc + 0x2c));
            }
            At::Winner => {
                set(ee, 2, 240);
                if plays(ee) && ee.u32(GAME + 0x184) & 2 == 0 {
                    self.alone(ee);
                }
            }
            At::Again => {
                set(ee, 2, 99);
                self.back(ee);
            }
            At::Score => {
                set(ee, 3, 0xe6_0000);
                if let Some(n) = ee.arg(0).checked_sub(2).filter(|n| *n < 4) {
                    set(ee, 4, ee.u8(fighter(n) + 0x15).into());
                }
            }
            // (all others are set by now: the other side's first, the nearest and the nearest in front; the fallen too)
            At::Target => {
                let who = low(ee, 18);
                if plays(ee) {
                    self.turn(ee, who);
                }
                set(ee, 2, ee.u8(who + 0x357b).into());
            }
            At::Fallen => {
                // the last of a side stays otherwise: the fight would be over
                if low(ee, 3) == low(ee, 5) && !plays(ee) {
                    ee.set_u8(low(ee, 16) + 0x16, OUT);
                    return Ok(Then::Go(ee.pc + 0x80));
                }
                return Ok(Then::Go(next + 4));
            }
            At::View => {
                if plays(ee) {
                    let mut seen = [low(ee, 2), low(ee, 3)];
                    for k in 0..2 {
                        if ee.u8(seen[k] + LIFE) == OUT {
                            let other = standing(ee).into_iter().map(|f| fighter(f.0)).find(|f| *f != seen[1 - k]);
                            seen[k] = other.unwrap_or(seen[k]);
                        }
                    }
                    set(ee, 2, seen[0]);
                    set(ee, 3, seen[1]);
                }
                ee.set_u32(low(ee, 28).wrapping_add(0x594), low(ee, 2));
            }
        }
        Ok(Then::Go(next))
    }
    /// Each has to do with the nearest who still stands, and leaves them only for one who is clearly nearer.
    fn turn(&mut self, ee: &mut Ee, who: u32) {
        let Some(own) = (0..4).find(|n| fighter(*n) == who) else { return };
        let place = |ee: &Ee, n: u32| [0x20, 0x28].map(|at| f32::from_bits(ee.u32(fighter(n) + at)));
        let [x, z] = place(ee, own);
        let near = standing(ee).into_iter().map(|f| f.0).filter(|n| *n != own).map(|n| {
            let [a, b] = place(ee, n);
            (n, (a - x).hypot(b - z))
        });
        let near: Vec<(u32, f32)> = near.collect();
        let Some(best) = near.iter().min_by(|a, b| a.1.total_cmp(&b.1)) else { return };
        let old = near.iter().find(|n| Some(n.0) == self.target[own as usize]);
        let (n, far) = *old.filter(|n| n.1 * 0.7 <= best.1).unwrap_or(best);
        self.target[own as usize] = Some(n);
        ee.set_u32(who + 0x88, fighter(n));
        for (whom, distance) in [(0x90, 0x32bc), (0x94, 0x32c0)] {
            if ee.u8(ee.u32(who + whom) + LIFE) == OUT {
                ee.set_u32(who + whom, fighter(n));
                ee.set_u32(who + distance, far.to_bits());
            }
        }
    }
    /// The winner is the only one of the side.
    fn alone(&mut self, ee: &mut Ee) {
        let Some(best) = first(&standing(ee)) else { return };
        let n = u32::from(ee.u8(GAME + 0x19f) & 1);
        let side = side(n);
        let count = ee.u8(side + COUNT);
        let member = |k: u32| side + MEMBERS + k * 4;
        let Some(at) = (0..count.min(4).into()).find(|k| u32::from(ee.u8(member(*k))) == best) else { return };
        for k in (0..u32::from(count)).filter(|k| *k != at) {
            // out of the picture
            let other = fighter(u32::from(ee.u8(member(k)) & 3));
            ee.set_u8(other + 1, ee.u8(other + 1) | 1);
            ee.set_u64(other + 0x18, ee.u64(other + 0x18) & !2);
        }
        swap(ee, member(0), member(at));
        ee.set_u8(side + ACTIVE, best as u8);
        ee.set_u8(side + COUNT, 1);
        self.changed = Some(Changed { side: n, at, count });
    }
    /// The sides are whole again for the next fight.
    fn back(&mut self, ee: &mut Ee) {
        let Some(Changed { side: n, at, count }) = self.changed.take() else { return };
        let side = side(n);
        // (other fighters may have been chosen since)
        if ee.u8(side + COUNT) == 1 && plays(ee) {
            swap(ee, side + MEMBERS, side + MEMBERS + at * 4);
            ee.set_u8(side + COUNT, count);
        }
    }
}
/// A label goes on a sheet of others, where nothing is, and what says where to its place in the memory.
fn put(ee: &mut Ee, sheet: u32, wide: u32, at: [u32; 4], label: &[u8], place: u32) {
    let list = ee.u32(ee.u32(sheet) + 4);
    let points = (ee.u32(list) & 0x1ff_ffff) + 0x20;
    let [x, y, w, h] = at;
    let row = |k: u32| points + (y + k) * wide + x;
    for (k, v) in (0..).zip(at) {
        ee.set_u32(place + k * 4, v);
    }
    if (0..h).all(|k| ee.bytes(row(k), w as usize).iter().all(|p| *p == 0)) {
        for (k, line) in (0..).zip(label.chunks(w as usize)) {
            ee.write(row(k), line);
        }
    }
}
fn swap(ee: &mut Ee, a: u32, b: u32) {
    let (x, y) = (ee.u32(a), ee.u32(b));
    ee.set_u32(a, y);
    ee.set_u32(b, x);
}
