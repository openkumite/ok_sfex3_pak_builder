//! A fighter of this game in a match with those of others, who are known here only by what a `View` says of them.
use crate::{
    Fighter, Hit, common,
    moves::{self, Class, MEMORY, Step},
    pose::{self, JOINTS, Turns, UNIT},
};
use glam::{Mat4, Quat, Vec2, Vec3, Vec3Swizzles};
use ok_pak_common::{
    input::Pad,
    rig::Rig,
    versus::{Attack, Contact, Grab, Impulse, Level, Phase, Sweep, View},
};
use std::{collections::VecDeque, sync::Arc};

/// Points of this game that a match's 10000 stand for.
pub const LIFE: i32 = 300;
/// What each next blow of a combo does, and what one does to who strikes themselves.
const SCALE: [f32; 6] = [1., 0.9, 0.8, 0.7, 0.6, 0.5];
const COUNTER: f32 = 1.2;
/// By a blow's weight: how long it holds, in ticks, and when it is guarded.
const STUN: [u32; 3] = [15, 20, 27];
const GUARDED: [u32; 3] = [12, 16, 22];
/// How fast a blow's push begins (units in a tick), by its number.
const PUSH: [f32; 16] = [16., 18., 20., 22., 25., 27., 29., 32., 34., 36., 52., 56., 60., 64., 68., 72.];
/// How fast a fall goes faster, a tick.
const PULL: f32 = 1.6;
/// How far they sink under the height they fly at before they lie.
const SINK: f32 = 200.;
/// How long two buttons may be apart and count as pressed together, and how long after a contact a blow may go on
/// into a move.
const TOGETHER: u32 = 3;
const CANCEL: u32 = 16;
/// Until when a throw can be broken.
const BREAK: u32 = 12;
const POWER: f32 = 3.;
/// How long it takes from a walk or a guard into what has no motion of its own to lead there.
const EASE: u32 = 6;

/// A sound of this game's and how loud it is, 1 being as it was recorded.
pub type Call = (String, f32);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Stand,
    Crouch,
    /// 1 ahead, -1 back.
    Walk(i8),
    /// Before a jump upwards (0), ahead or back.
    Spring(usize),
    Jump,
    Land,
    Strike,
    Hurt,
    Guard,
    Fly,
    Lie,
    Rise,
    Win,
}
use Act::*;

/// What is thrown.
#[derive(Clone)]
struct Shot {
    at: Vec3,
    was: Vec3,
    way: Vec3,
    left: u32,
    age: u32,
    /// Of which motion the blow is.
    hit: (u16, usize),
    hits: u8,
    rest: u8,
    large: bool,
}

/// How it is drawn.
#[derive(Clone, Copy, Debug)]
pub struct Ball {
    pub at: Vec3,
    pub way: Vec3,
    pub age: u32,
    pub large: bool,
    /// Of its own ones.
    pub motion: u16,
}
/// Where a blow met somebody.
#[derive(Clone, Copy, Debug)]
pub struct Spark {
    pub at: Vec3,
    pub age: u32,
    pub blocked: bool,
    /// 0 to 2.
    pub weight: usize,
}

#[derive(Clone)]
struct Pair {
    throw: usize,
    tick: u32,
    /// When it hurts: as they meet the floor.
    when: u32,
    had: i32,
    broken: bool,
}

#[derive(Clone)]
pub struct Guest {
    data: Arc<Fighter>,
    health: i32,
    floor: f32,
    /// Over the floor.
    at: Vec3,
    face: Vec3,
    act: Act,
    /// The motions of what they do, the one they are in, and since when.
    steps: Vec<Step>,
    step: usize,
    frame: u32,
    /// Since they began, and how fast a motion goes by.
    age: u32,
    pace: f32,
    /// The pose they come from.
    from: Option<Turns>,
    /// Ahead and up, units a tick, and what each loses.
    speed: Vec2,
    slow: Vec2,
    /// Under the height a motion of one who flies has.
    sink: f32,
    push: Vec3,
    stun: u32,
    /// The move of [`moves::Book::moves`], and whether light, medium or heavy.
    doing: Option<(usize, usize)>,
    /// The group of the blow that met somebody last in this motion (only one of another group does next), and how
    /// long ago.
    struck: Option<u8>,
    met: Option<u32>,
    dirs: VecDeque<u8>,
    held: u8,
    power: f32,
    combo: usize,
    chain: u32,
    shots: Vec<Shot>,
    /// The throw whose hands are out, and how long for.
    wants: Option<(usize, u32)>,
    pair: Option<Pair>,
    /// Where the other is.
    foe: Vec3,
    shown: [[Mat4; JOINTS]; 2],
    previous: Vec<Vec3>,
    /// How far the head is turned to the other, to the side and up.
    gaze: Vec2,
    spark: Option<Spark>,
    calls: Vec<Call>,
    mind: Option<Mind>,
}

/// Plays by itself.
#[derive(Clone, Copy)]
struct Mind {
    seed: u32,
    /// Holds this direction for so long.
    dir: u8,
    ticks: u32,
}
impl Mind {
    fn chance(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1 << 24) as f32
    }
    fn of(&mut self, n: usize) -> usize {
        ((self.chance() * n as f32) as usize).min(n.saturating_sub(1))
    }
}

/// What is out.
#[derive(Clone, Copy)]
enum Out {
    Limb,
    Shot(usize),
}

fn still(motion: u16) -> Vec<Step> {
    vec![Step { motion, from: 0, long: u16::MAX, land: false }]
}
fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0., v.z)
}

impl Guest {
    pub fn load(data: Arc<Fighter>) -> Self {
        let mut guest = Self {
            data,
            health: 10000,
            floor: 0.,
            at: Vec3::ZERO,
            face: Vec3::X,
            act: Stand,
            steps: still(common::STAND),
            step: 0,
            frame: 0,
            age: 0,
            pace: 1.,
            from: None,
            speed: Vec2::ZERO,
            slow: Vec2::ZERO,
            sink: 0.,
            push: Vec3::ZERO,
            stun: 0,
            doing: None,
            struck: None,
            met: None,
            dirs: VecDeque::new(),
            held: 0,
            power: 1.,
            combo: 0,
            chain: 0,
            shots: vec![],
            wants: None,
            pair: None,
            foe: Vec3::X,
            shown: [[Mat4::IDENTITY; JOINTS]; 2],
            previous: vec![],
            gaze: Vec2::ZERO,
            spark: None,
            calls: vec![],
            mind: None,
        };
        guest.reset(Vec3::ZERO, Vec3::X);
        guest
    }
    pub fn fighter(&self) -> &Fighter {
        &self.data
    }
    pub fn rig(&self) -> Rig {
        pose::rig()
    }
    pub fn position(&self) -> Vec3 {
        self.at + Vec3::Y * self.floor
    }
    /// The motion they are in, and the tick of it.
    fn now(&self) -> (u16, f32) {
        let s = self.steps[self.step];
        let frame = f32::from(s.from) + self.frame as f32 * self.pace;
        let Some(m) = self.data.motions.get(&s.motion) else { return (s.motion, frame) };
        // (that they breathe and lie on and on the disc does not say)
        let round = m.next == Some(s.motion) || matches!(s.motion, common::STAND | common::CROUCH | common::LIE);
        (s.motion, if round && s.long == u16::MAX { frame % f32::from(m.ticks()) } else { frame })
    }
    pub fn motion(&self) -> String {
        format!("sfex3_{}", self.now().0)
    }
    pub fn checksum(&self) -> u64 {
        let mut all = 0xcbf2_9ce4_8422_2325_u64;
        let places =
            [self.at.x, self.at.y, self.at.z, self.face.x, self.face.z, self.power, self.speed.x, self.speed.y];
        let numbers = [self.health as u32, u32::from(self.now().0), self.frame, self.stun, self.shots.len() as u32];
        for n in places.map(f32::to_bits).into_iter().chain(numbers).chain(self.mind.map(|m| m.seed)) {
            all = (all ^ u64::from(n)).wrapping_mul(0x100_0000_01b3);
        }
        all
    }
    pub fn set_cpu(&mut self, on: bool) {
        if on && self.mind.is_none() {
            // two of them in one match do not think alike
            let seed = 9029 ^ (self.at.x * 1000.) as i32 as u32;
            self.mind = Some(Mind { seed, dir: 5, ticks: 30 });
        } else if !on {
            self.mind = None;
        }
    }
    fn neutral(&self) -> bool {
        matches!(self.act, Stand | Crouch | Walk(_))
    }
    /// They stand and may do as they please.
    pub fn free(&self) -> bool {
        self.health > 0 && self.neutral()
    }
    fn air(&self) -> bool {
        self.at.y > 0. || self.speed.y > 0.
    }
    pub fn shift(&mut self, d: Vec3) {
        self.at += flat(d);
        self.floor += d.y;
        self.foe += d;
        self.shots.iter_mut().for_each(|s| {
            s.at += d;
            s.was += d;
        });
        self.spark.iter_mut().for_each(|s| s.at += d);
        self.shown.iter_mut().flatten().for_each(|m| m.w_axis += d.extend(0.));
        self.previous.iter_mut().for_each(|p| *p += d);
    }
    pub fn set_floor(&mut self, y: f32) {
        self.shift(Vec3::Y * (y - self.floor));
    }

    fn start(&mut self, act: Act, steps: Vec<Step>) {
        (self.act, self.steps, self.step, self.frame, self.age, self.pace) = (act, steps, 0, 0, 0, 1.);
        (self.doing, self.struck, self.met, self.wants, self.from) = (None, None, None, None, None);
    }
    /// Unless they do it already, and first what leads there. Hands that are out for a throw stay out.
    fn stay(&mut self, act: Act, motion: u16) {
        let last = self.steps.last().map_or(0, |s| s.motion);
        if self.act == act && last == motion {
            return;
        }
        let before = match motion {
            common::AHEAD | common::BACK => Some(motion - 1),
            common::CROUCH if self.act != Crouch => Some(common::SINK),
            common::STAND if last == common::CROUCH => Some(common::STRETCH),
            _ => None,
        };
        let first = before.and_then(|motion| {
            let long = self.data.motions.get(&motion)?.ticks();
            Some(Step { motion, from: 0, long, land: false })
        });
        let (wants, (was, tick)) = (self.wants, self.now());
        self.start(act, first.into_iter().chain(still(motion)).collect());
        (self.wants, self.from) = (wants, Some(self.data.pose(was, tick)));
    }
    /// From a motion that is over into the next.
    fn onward(&mut self) {
        if self.frame >= u32::from(self.steps[self.step].long) && self.step + 1 < self.steps.len() {
            (self.step, self.frame) = (self.step + 1, 0);
        }
    }
    fn turn(&self) -> Quat {
        Quat::from_rotation_y(self.face.x.atan2(self.face.z))
    }
    pub fn pose(&mut self, at: Vec3, forward: Vec3) {
        self.start(Stand, still(common::STAND));
        self.floor = at.y;
        self.at = flat(at);
        self.face = flat(forward).normalize_or(Vec3::X);
        self.foe = at + self.face * 2.;
        (self.speed, self.slow, self.sink, self.push, self.stun) = (Vec2::ZERO, Vec2::ZERO, 0., Vec3::ZERO, 0);
        (self.combo, self.chain, self.pair, self.spark) = (0, 0, None, None);
        self.gaze = Vec2::ZERO;
        self.shots.clear();
        self.dirs.clear();
        self.calls.clear();
        self.settle(None);
        self.previous = self.body_balls().map(|b| b.0).collect();
    }
    /// How long it takes, in ticks.
    pub fn win(&mut self, at: Vec3, forward: Vec3) -> u32 {
        self.pose(at, forward);
        let mut steps = self.data.book.win.clone();
        let long = steps.iter().map(|s| u32::from(s.long)).sum::<u32>();
        if let Some(last) = steps.last_mut() {
            last.long = u16::MAX;
        }
        self.start(Win, steps);
        self.settle(None);
        long.max(120) + 60
    }
    pub fn reset(&mut self, at: Vec3, other: Vec3) {
        (self.health, self.power) = (10000, 1.);
        self.pose(at, other - at);
    }

    /// Takes the picture of this tick. `foe`: the other's head.
    fn settle(&mut self, foe: Option<Vec3>) {
        let place = |at: Vec3, face: Vec3| {
            Mat4::from_rotation_translation(Quat::from_rotation_y(face.x.atan2(face.z)), at + Vec3::Y * self.floor)
        };
        let data = Arc::clone(&self.data);
        let picture = |pose: Turns, m: Mat4| pose::bones(&pose).map(|b| m * b);
        let Some(pair) = &self.pair else {
            let (motion, tick) = self.now();
            let mut pose = data.pose(motion, tick);
            if let Some(from) = self.from.filter(|_| self.age < EASE) {
                pose = from.between(&pose, (self.age + 1) as f32 / (EASE + 1) as f32);
            }
            let mut now = picture(pose, place(self.at + Vec3::Y * self.sink * UNIT, self.face));
            let head = now[pose::HEAD].w_axis.truncate();
            let face = self.face.xz();
            let wish = foe.filter(|_| self.neutral()).map_or(Vec2::ZERO, |foe| {
                let way = foe - head;
                let side = -face.perp_dot(way.xz()).atan2(way.xz().dot(face));
                Vec2::new(side.clamp(-0.7, 0.7), way.y.atan2(way.xz().length().max(0.3)).clamp(-0.45, 0.45))
            });
            self.gaze += (wish - self.gaze) * 0.15;
            let across = self.face.cross(Vec3::Y);
            let turn = Quat::from_rotation_y(self.gaze.x) * Quat::from_axis_angle(across, self.gaze.y);
            let turn = Mat4::from_translation(head) * Mat4::from_quat(turn) * Mat4::from_translation(-head);
            now[pose::HEAD] = turn * now[pose::HEAD];
            self.shown[0] = now;
            return;
        };
        let throw = &data.book.throws[pair.throw];
        let side = if throw.same { self.face } else { -self.face };
        let other = self.at + self.face * throw.ahead(pair.tick) * UNIT;
        self.shown = [(0, self.at, self.face), (1, other, side)].map(|(i, at, face)| {
            let gone = Mat4::from_translation(pose::flip(data.gone(&throw.steps[i], pair.tick)));
            let (motion, tick) = moves::at(&throw.steps[i], pair.tick);
            picture(data.pose(motion, tick), place(at, face) * gone)
        });
    }
    pub fn matrices(&self) -> Vec<Mat4> {
        self.shown[0].to_vec()
    }
    pub fn partner_pose(&self) -> Vec<Mat4> {
        self.shown[1].to_vec()
    }
    fn head(&self, i: usize) -> Vec3 {
        // (the bone is the neck; its x goes ahead and its z down)
        self.shown[i][pose::HEAD].transform_point3(pose::flip(Vec3::new(5., 0., -38.)))
    }
    /// Whether a part of the model is seen now: what they hold (from 100 on) only at times.
    pub fn holds(&self, part: usize) -> bool {
        part < 100 || self.data.book.holds(part, self.now().0)
    }
    pub fn balls(&self) -> impl Iterator<Item = Ball> + '_ {
        self.shots.iter().map(|s| Ball {
            at: s.at,
            way: s.way,
            age: s.age,
            large: s.large,
            motion: s.hit.0.wrapping_sub(common::OWN),
        })
    }
    /// How long ago they began a super move, for a moment.
    pub fn flash(&self) -> Option<u32> {
        let m = &self.data.book.moves[self.doing?.0];
        (m.class == Class::Super && self.step == 0 && self.age < 24).then_some(self.age)
    }
    /// Of the body.
    pub fn middle(&self) -> Vec3 {
        self.shown[0][1].w_axis.truncate()
    }
    pub fn spark(&self) -> Option<Spark> {
        self.spark
    }

    /// Makes no sound, for whoever does not step now.
    pub fn hush(&mut self) {
        self.calls.clear();
    }
    pub fn calls(&self) -> &[Call] {
        &self.calls
    }
    fn hear(&mut self, common: &str, volume: f32) {
        self.calls.push((format!("play_{common}"), volume));
    }
    /// One of their own sounds, if there is such a one.
    fn say(&mut self, which: &str, volume: f32) {
        if self.data.sounds.iter().any(|s| s == which) {
            self.calls.push((format!("{}s_{which}", self.data.id), volume));
        }
    }

    pub fn step(&mut self, pad: Pad, other: &View, axis: Vec3, phase: Phase) {
        self.previous = self.body_balls().map(|b| b.0).collect();
        self.calls.clear();
        self.pair = None;
        self.foe = other.position;
        self.chain = self.chain.saturating_sub(1);
        if self.chain == 0 {
            self.combo = 0;
        }
        self.spark = self.spark.map(|s| Spark { age: s.age + 1, ..s }).filter(|s| s.age < 14);
        let to = flat(other.position - self.at).normalize_or(self.face);
        if self.neutral() {
            self.face = to;
        }
        let fights = phase == Phase::Fight && self.health > 0;
        let right = flat(axis).dot(to) >= 0.;
        let ahead =
            i8::from(if right { pad.right } else { pad.left }) - i8::from(if right { pad.left } else { pad.right });
        let up = i8::from(pad.up) - i8::from(pad.down);
        let (mut dir, mut held) = ((5 + ahead + 3 * up) as u8, pad.buttons & 15);
        if !fights {
            (dir, held) = (5, 0);
        }
        if fights && self.mind.is_some() {
            (dir, held) = (self.think(other), 0);
        }
        let press = held & !std::mem::replace(&mut self.held, held);
        self.dirs.push_front(dir);
        self.dirs.truncate(MEMORY);

        self.shots.iter_mut().for_each(|s| {
            s.was = s.at;
            s.at += s.way;
            s.left = s.left.saturating_sub(1);
            s.age += 1;
            s.rest = s.rest.saturating_sub(1);
        });
        self.shots.retain(|s| s.left > 0);
        self.met = self.met.map(|t| t + 1);
        self.wants = self.wants.and_then(|(t, left)| Some((t, left.checked_sub(1)?)));

        if fights && press != 0 {
            self.pressed(press, dir);
        }
        self.act(dir, other);
        self.slide();
        self.settle(Some(other.head.unwrap_or(other.position + Vec3::Y * 1.5)));
    }

    /// Buttons went down.
    fn pressed(&mut self, press: u8, dir: u8) {
        const PUNCH: u8 = 3;
        let kick = press & PUNCH == 0;
        let strong = press & 10 != 0;
        let book = &self.data.book;
        // both punches or both kicks are a medium one, and one of each takes hold
        let fresh = self.act == Strike && self.age <= TOGETHER;
        if let (true, Some((now, version))) = (fresh, self.doing) {
            let m = &book.moves[now];
            if version != 1 && m.kick == kick && (version == 2) != strong {
                let class = m.class;
                self.begin(if class == Class::Normal { now / 3 * 3 + 1 } else { now }, 1);
                return;
            }
            if m.class == Class::Normal && now < 12 && m.kick != kick {
                self.reach(usize::from(matches!(dir, 1 | 4 | 7)).min(book.usual - 1), 6);
                return;
            }
        }
        let both = [press & PUNCH, press >> 2 & PUNCH];
        if self.neutral() && both[0] != 0 && both[1] != 0 {
            self.reach(usize::from(matches!(dir, 1 | 4 | 7)).min(book.usual - 1), 6);
            return;
        }
        let version = match both[usize::from(kick)] {
            3 => 1,
            2 => 2,
            _ => 0,
        };
        // from a blow that met them into a move, and from a move into a greater one
        let class = self.doing.map_or(Class::Normal, |d| book.moves[d.0].class);
        let onward = self.act == Strike && self.met.is_some_and(|t| t < CANCEL) && class != Class::Super;
        let grounded = !self.air();
        if grounded
            && (self.neutral() || onward || matches!(self.act, Spring(_) | Land))
            && let Some(m) = book.told(&self.dirs, kick, self.power as u8)
            && (class == Class::Normal || book.moves[m].class == Class::Super)
        {
            if let Some(throw) = book.moves[m].catch {
                self.reach(throw, 10);
            } else {
                self.begin(m, version);
            }
            self.dirs.clear();
            return;
        }
        let stance = match self.act {
            Jump => 2,
            _ if self.neutral() || self.act == Land && self.age > 3 => usize::from(dir < 4),
            _ => return,
        };
        self.begin(stance * 6 + usize::from(kick) * 3 + version, version);
    }
    fn begin(&mut self, m: usize, version: usize) {
        let data = Arc::clone(&self.data);
        let what = &data.book.moves[m];
        let v = &what.versions[version];
        self.start(Strike, v.steps.clone());
        self.doing = Some((m, version));
        self.power -= f32::from(what.cost);
        if what.cost > 0 {
            self.hear("1_11", 0.5);
        }
        if what.class == Class::Super {
            self.combo = self.combo.min(2);
        }
        if !self.air() {
            self.speed = Vec2::ZERO;
        }
    }
    /// Puts out the hands for a throw.
    fn reach(&mut self, throw: usize, ticks: u32) {
        if self.act == Strike {
            self.start(Stand, still(common::STAND));
        }
        self.wants = Some((throw, ticks));
    }

    fn act(&mut self, dir: u8, other: &View) {
        self.age += 1;
        self.frame += 1;
        let ahead = i8::from(matches!(dir, 3 | 6 | 9)) - i8::from(matches!(dir, 1 | 4 | 7));
        match self.act {
            Stand | Crouch | Walk(_) => {
                let danger =
                    (other.attacking || other.windup.is_some()) && flat(other.position - self.at).length() < 2.6;
                if let Some((_, 0)) = self.wants {
                    // nobody was there
                    self.begin(2, 2);
                } else if dir > 6 && self.wants.is_none() {
                    self.start(Spring(usize::from(ahead == 1) + 2 * usize::from(ahead == -1)), still(common::SPRING));
                } else if danger && ahead == -1 {
                    let low = dir < 4;
                    self.stay(if low { Crouch } else { Stand }, common::GUARD + if low { 3 } else { 0 });
                } else if dir < 4 {
                    self.stay(Crouch, common::CROUCH);
                } else if ahead != 0 {
                    self.stay(Walk(ahead), if ahead > 0 { common::AHEAD } else { common::BACK });
                } else {
                    self.stay(Stand, common::STAND);
                }
                self.onward();
                self.speed = Vec2::X * if let Walk(w) = self.act { self.data.walk[usize::from(w < 0)] } else { 0. };
            }
            Spring(way) => {
                if self.age > 3 {
                    let [rise, fall, along] = self.data.jumps[way];
                    self.start(Jump, still(common::JUMP + way as u16));
                    (self.speed, self.slow) = (Vec2::new(along, rise), Vec2::new(0., fall));
                    self.hear("0_1", 0.3);
                }
            }
            Jump => {}
            Land => {
                if self.age > 12 || self.age > 3 && dir != 5 {
                    self.start(Stand, still(common::STAND));
                }
            }
            Strike => self.strikes(),
            Hurt | Guard => {
                self.stun = self.stun.saturating_sub(1);
                if self.stun == 0 {
                    self.start(Stand, still(common::STAND));
                }
            }
            Fly => {
                // (a trip falls by itself)
                let long = match self.steps[0].motion {
                    common::TRIP => 51,
                    common::DROP => 20,
                    _ => u32::MAX,
                };
                if self.age >= long {
                    self.lie();
                }
            }
            Lie => {
                if self.health > 0 && self.age > 16 {
                    self.start(Rise, still(common::RISE));
                }
            }
            Rise => {
                if self.age >= 30 {
                    self.start(Stand, still(common::STAND));
                }
            }
            Win => self.onward(),
        }
    }
    fn lie(&mut self) {
        self.start(Lie, still(common::LIE));
        self.sink = 0.;
    }

    /// A motion's last tick off the floor, for one that ends upright on it.
    fn aloft(&self, motion: u16) -> Option<u32> {
        let m = self.data.motions.get(&motion)?;
        let height = |k: &(u16, usize)| -self.data.poses[k.1][1];
        (300..=345).contains(&height(m.keys.last()?)).then_some(())?;
        let last = m.keys.iter().rposition(|k| height(k) >= 375)?;
        Some(m.keys[..=last].iter().map(|k| u32::from(k.0)).sum())
    }
    fn strikes(&mut self) {
        let data = Arc::clone(&self.data);
        let Some((m, version)) = self.doing else { return };
        let what = &data.book.moves[m];
        let v = &what.versions[version];
        let s = self.steps[self.step];
        // how it carries them
        if let Some([when, along, slower, rise, fall]) = v.up {
            if self.age as f32 == when {
                (self.speed, self.slow) = (Vec2::new(along, rise), Vec2::new(-slower * along.signum(), -fall));
            }
            self.speed.x = if (self.speed.x > 0.) == (along > 0.) { self.speed.x } else { 0. };
        }
        if !v.go.is_empty() && !self.air() {
            self.speed.x = v.go.iter().find(|g| (self.age as f32) <= g.0).map_or(0., |g| g.1);
        }
        self.throws_a_ball(what.fast.map(|f| f[version]), what.life, what.with, version);
        self.voices(m, version);
        // in the air a motion waits for the floor before the part that lands
        let next = self.steps.get(self.step + 1).copied();
        if self.air() && m >= 18 {
            let end = self.aloft(s.motion).unwrap_or(u32::from(s.long)).min(u32::from(s.long));
            let last = next.is_none_or(|n| n.land);
            if last && self.frame >= end {
                self.frame = end.saturating_sub(1);
            }
        }
        if self.frame < u32::from(s.long) {
            return;
        }
        let end = data.pose(s.motion, f32::from(s.from + s.long));
        if let Some(n) = next {
            if n.motion != s.motion || n.from <= s.from {
                self.struck = None;
            }
            (self.step, self.frame) = (self.step + 1, 0);
            return;
        }
        // a motion that went away from its place leaves them there
        if end.hips.z.abs() > 150. {
            self.at -= self.face * end.hips.z * UNIT;
        }
        let low = (6..12).contains(&m);
        if self.air() {
            self.start(Jump, still(common::JUMP));
            // (at the end of it)
            self.frame = 30;
        } else if low && self.dirs.front().is_some_and(|d| *d < 4) {
            self.start(Crouch, still(common::CROUCH));
        } else {
            self.start(Stand, still(common::STAND));
        }
    }
    /// The hits of a move's motion from this tick on that fly.
    fn throws_a_ball(&mut self, fast: Option<f32>, life: Option<u32>, with: Option<u16>, version: usize) {
        let data = Arc::clone(&self.data);
        let s = self.steps[self.step];
        let of = with.unwrap_or(s.motion);
        let tick = u32::from(s.from) + self.frame;
        let Some(m) = data.motions.get(&of) else { return };
        let due = |h: &Hit| {
            if with.is_some() { self.step == 0 && tick == 8 } else { u32::from(h.from + h.long.min(16)) == tick }
        };
        let Some((k, h)) = m.hits.iter().enumerate().find(|(_, h)| h.flies() && due(h)) else { return };
        if self.shots.len() > 3 {
            return;
        }
        let large = self.doing.is_some_and(|d| data.book.moves[d.0].class == Class::Super);
        let speed = fast.unwrap_or(if large { 24. } else { [14., 18., 22.][version] });
        let high = if self.air() {
            self.at.y + 0.9
        } else if h.reaction == 29 || h.guard & 15 == 2 {
            0.5
        } else {
            1.
        };
        let at = self.at + self.face * 0.75 + Vec3::Y * (self.floor + high);
        self.shots.push(Shot {
            at,
            was: at,
            way: self.face * speed * UNIT + if self.air() { Vec3::NEG_Y * 0.02 } else { Vec3::ZERO },
            left: life.unwrap_or(130),
            age: 0,
            hit: (of, k),
            // (a great one meets them again and again, unless one is enough)
            hits: if large { (64 / h.damage.max(1)).clamp(1, 4) as u8 } else { 1 },
            rest: 0,
            large,
        });
        self.say("3_0", 0.7);
    }
    /// The shout and the air of a blow, a little before it is out.
    fn voices(&mut self, m: usize, version: usize) {
        let data = Arc::clone(&self.data);
        let what = &data.book.moves[m];
        if let (Some(n), 1) = (what.say, self.age) {
            self.say(&format!("2_{n}"), 0.8);
        }
        let s = self.steps[self.step];
        let tick = u32::from(s.from) + self.frame + 3;
        let Some(motion) = data.motions.get(&s.motion) else { return };
        let first = |h: &&Hit| u32::from(h.from).max(4) == tick && self.struck.is_none();
        let Some(h) = motion.hits.iter().find(first) else { return };
        let heavy = h.weight() > 0;
        self.hear(if heavy { "0_0" } else { "0_1" }, 0.5);
        let special = m >= 18;
        if what.say.is_none() && data.shouts > 0 && (special && self.step == 0 || !special && version > 0) {
            // from light to heavy
            let from = if special { 2 } else { version };
            let span = (data.shouts / 3).max(1);
            let pick = (from * data.shouts / 3 + self.combo % span).min(data.shouts - 1);
            let name = data.sounds.iter().filter(|s| s.starts_with("0_")).nth(pick).cloned().unwrap_or_default();
            self.say(&name, 0.7);
        }
    }

    /// Goes where they were going.
    fn slide(&mut self) {
        self.push *= 0.86;
        self.at += self.push;
        self.at += self.face * self.speed.x * UNIT;
        let (motion, tick) = self.now();
        if let Some(m) = self.data.motions.get(&motion).filter(|m| !m.way.is_empty()) {
            // shortcut: up and down only in throws, until somebody's own motion lifts them
            self.at += flat(self.turn() * pose::flip(m.gone(tick) - m.gone(tick - self.pace)));
        }
        if !self.air() && !(self.act == Fly && self.steps[0].motion == common::FLY) {
            self.at.y = 0.;
            return;
        }
        self.at.y += self.speed.y * UNIT;
        self.speed += self.slow;
        if self.at.y > 0. || self.speed.y > 0. {
            return;
        }
        if self.act == Fly {
            self.sink += self.at.y.min(0.) / UNIT;
            self.at.y = 0.;
            if self.sink <= -SINK || self.steps[0].motion != common::FLY {
                (self.speed, self.slow, self.sink) = (Vec2::ZERO, Vec2::ZERO, 0.);
                self.start(Fly, still(common::DROP));
                self.hear("2_0", 0.8);
            }
            return;
        }
        self.at.y = 0.;
        (self.speed, self.slow) = (Vec2::ZERO, Vec2::ZERO);
        let s = self.steps[self.step];
        let special = self.doing.is_some_and(|d| d.0 >= 18);
        if self.act == Strike && special {
            if self.steps.get(self.step + 1).is_some_and(|n| n.land) {
                (self.step, self.frame, self.struck) = (self.step + 1, 0, None);
                return;
            }
            if let Some(end) = self.aloft(s.motion) {
                self.frame = self.frame.max(end);
                return;
            }
        }
        self.start(Land, still(common::LAND));
    }

    /// Where a ball on the disc's bones is, and how large.
    fn ball(&self, b: &[f32; 5]) -> (Vec3, f32) {
        if b[0].abs() > 400. {
            // so far off is what an effect does before them
            return (self.position() + self.face * 1.1 + Vec3::Y * 0.9, 0.4);
        }
        let on = pose::flip(Vec3::new(b[0], b[1], b[2]));
        let at = match pose::joint(b[3] as usize) {
            Some(j) => self.shown[0][j].transform_point3(on),
            None => {
                // (as on the hips when they stand: down, ahead and to the side)
                self.shown[0][0].w_axis.truncate() + self.turn() * pose::flip(Vec3::new(-b[2], b[0], -b[1]))
            }
        };
        (at, b[4] * UNIT)
    }
    fn body_balls(&self) -> impl Iterator<Item = (Vec3, f32)> + '_ {
        self.data.body.iter().map(|b| self.ball(b))
    }
    /// The bones nothing touches now, as the disc counts them.
    fn safe(&self) -> u8 {
        let (motion, tick) = self.now();
        let safe = self.data.motions.get(&motion).and_then(|m| m.safe.as_ref());
        let on = |s: &&(u16, u16, u8)| (f32::from(s.0)..f32::from(s.0 + s.1)).contains(&tick);
        safe.into_iter().flatten().filter(on).fold(0, |all, s| all | s.2)
    }
    /// What others bump into: without the arms, and without the legs that strike.
    pub fn body(&self) -> Vec<Sweep> {
        let solid = |part: f32| match part as usize {
            2 | 3 | 12 => true,
            13..=18 => self.act != Strike,
            _ => false,
        };
        // (the disc's balls are to be hit; bodies are thinner)
        let balls = self.data.body.iter().filter(|b| solid(b[3])).map(|b| self.ball(b));
        balls.map(|(at, r)| Sweep { from: at, to: at, radius: r * 0.75 }).collect()
    }
    fn hurt(&self) -> Vec<Sweep> {
        let legs = self.safe() & 0x60 != 0x60;
        let all = self.data.body.iter().zip(self.body_balls()).zip(&self.previous);
        let all = all.filter(|((b, _), _)| legs || b[3] < 13.);
        all.map(|((_, (at, r)), was)| Sweep { from: *was, to: at, radius: r }).collect()
    }

    /// The blow that is out, and where: of several the one that is nearest to the other.
    fn out(&self) -> Option<(Out, &Hit, Vec<Sweep>)> {
        let (motion, tick) = self.now();
        let strikes = self.act == Strike && self.wants.is_none();
        let hits = self.data.motions.get(&motion).filter(|_| strikes).map_or(&[][..], |m| &m.hits);
        let limbs = hits.iter().filter(|h| {
            !h.flies()
                && !h.balls.is_empty()
                && (f32::from(h.from)..f32::from(h.from + h.long)).contains(&tick)
                && self.struck != Some(h.group)
        });
        let limbs = limbs.map(|h| {
            let balls = h.balls.iter().map(|b| self.ball(b));
            (Out::Limb, h, balls.map(|(at, radius)| Sweep { from: at, to: at, radius }).collect::<Vec<_>>())
        });
        let shots = self.shots.iter().enumerate().filter(|(_, s)| s.rest == 0).filter_map(|(k, s)| {
            let h = self.data.motions.get(&s.hit.0)?.hits.get(s.hit.1)?;
            Some((Out::Shot(k), h, vec![Sweep { from: s.was, to: s.at, radius: if s.large { 0.36 } else { 0.24 } }]))
        });
        let gap = |o: &[Sweep]| o.iter().map(|s| s.to.xz().distance(self.foe.xz()) - s.radius).fold(f32::MAX, f32::min);
        limbs.chain(shots).min_by(|a, b| gap(&a.2).total_cmp(&gap(&b.2)))
    }
    /// Whether nothing of this move meets them after it.
    fn last(&self, h: &Hit) -> bool {
        let s = self.steps[self.step];
        let more = |m: u16, after: u16| {
            let m = self.data.motions.get(&m);
            m.is_some_and(|m| {
                m.hits
                    .iter()
                    .any(|x| !x.flies() && x.from >= after && (x.from > h.from && x.group != h.group || after == 0))
            })
        };
        !more(s.motion, h.from.max(1)) && !self.steps[self.step + 1..].iter().any(|n| more(n.motion, 0))
    }
    fn strike(&self, out: Out, h: &Hit, volumes: Vec<Sweep>) -> Attack {
        let hurt = |k: f32| (f32::from(h.damage.min(70)) * 10000. / LIFE as f32 * SCALE[self.combo.min(5)] * k) as i32;
        let large = h.kind[2] == 5;
        let falls = h.fells()
            && match out {
                Out::Limb => self.last(h),
                Out::Shot(k) => self.shots[k].hits <= 1 || !large,
            };
        let v = PUSH[usize::from(h.push.min(15))] * if falls || self.last(h) { 1. } else { 0.4 };
        let slide = |k: f32| Impulse { speed: v * k * UNIT, travel: v * k * v * k / 4.4 * UNIT };
        // light and medium ones do not hold long; one of many holds until the next
        let weight = h.weight();
        let stun = STUN[weight].max(if self.last(h) { 0 } else { 30 });
        let part = h.reaction % 4;
        Attack {
            name: format!("sfex3_{}", self.now().0),
            level: match (h.guard & 15, h.reaction) {
                (1, _) => Level::Mid,
                (2, _) => Level::Low,
                (_, 0..12) if part == 0 => Level::High,
                (_, 0..12) if part == 1 => Level::Mid,
                _ => Level::SpecialLow,
            },
            damage: hurt(1.).max(20),
            native_damage: i32::from(h.damage),
            impulses: Some([slide(1.), slide(1.), slide(0.9)]),
            turn: None,
            limb: h.balls.first().map_or(0, |b| b[3] as u32),
            kick: Some(h.kind[4] % 6 > 2),
            stun,
            knockdown: falls,
            counter_knockdown: falls,
            rise: falls.then_some(match h.reaction {
                12 => 0.,
                13 => 0.45,
                14 => 0.8,
                _ => 0.6,
            }),
            counter_stun: stun + 4,
            guard_stun: GUARDED[weight],
            counter_damage: hurt(COUNTER).max(20),
            unblockable: false,
            volumes,
        }
    }

    pub fn view(&self) -> View {
        let out = self.out();
        let (motion, tick) = self.now();
        let hits = self.data.motions.get(&motion).map_or(&[][..], |m| &m.hits);
        let next = hits.iter().filter(|h| self.act == Strike && f32::from(h.from) > tick);
        let next = next.min_by_key(|h| h.from).filter(|h| !h.flies());
        let back = self.dirs.front().is_some_and(|d| matches!(d, 1 | 4));
        let low = match self.act {
            Crouch => true,
            Guard => self.steps[0].motion >= common::GUARD + 3,
            Hurt => (9..12).contains(&self.steps[0].motion),
            Strike => self.doing.is_some_and(|d| (6..12).contains(&d.0)),
            _ => false,
        };
        let safe = self.safe() & 0x7f == 0x7f && matches!(self.act, Strike | Rise);
        View {
            position: self.position(),
            forward: self.face,
            health: self.health,
            crouch: low,
            guard: self.act == Guard || self.neutral() && back,
            down: self.health == 0 || self.act == Lie || self.act == Fly && self.steps[0].motion == common::DROP,
            air: self.air() || self.act == Fly,
            attacking: self.act == Strike,
            invulnerable: safe || matches!(self.act, Win | Rise),
            head: Some(self.head(0)),
            hurt: self.hurt(),
            attack: out.map(|(o, h, volumes)| self.strike(o, h, volumes)),
            windup: next.map(|h| (self.strike(Out::Limb, h, vec![]), (f32::from(h.from) - tick).ceil() as u32)),
        }
    }

    pub fn connected(&mut self, c: &Contact) {
        let Some((out, h, _)) = self.out() else { return };
        let (h, large) = (h.clone(), h.kind[2] == 5);
        match out {
            Out::Limb => {
                self.struck = Some(h.group);
                self.met = Some(0);
            }
            Out::Shot(k) => {
                let s = &mut self.shots[k];
                (s.hits, s.rest) = (s.hits.saturating_sub(1), 6);
                if s.hits == 0 {
                    self.shots.remove(k);
                }
                self.met = self.met.or(Some(0));
            }
        }
        self.spark = Some(Spark { at: c.point, age: 0, blocked: c.blocked, weight: h.weight() });
        if c.blocked {
            self.hear("1_6", 0.7);
        } else {
            self.hear(&format!("1_{}", h.kind[4].min(5)), 0.8);
            self.combo += 1;
            self.chain = c.attack.stun + 12;
        }
        if !large {
            self.power = (self.power + if c.blocked { 0.04 } else { 0.1 }).min(POWER);
        }
    }

    pub fn hit(&mut self, c: &Contact, source: &View) {
        let way = flat(self.at - source.position).normalize_or(-self.face);
        if !c.blocked {
            self.health = (self.health - c.attack.damage).max(0);
            self.power = (self.power + c.attack.damage.max(0) as f32 / 5000.).min(POWER);
        }
        if self.act == Lie && self.health > 0 {
            return;
        }
        let which = if c.blocked { 2 } else { usize::from(c.counter) };
        let travel = c.attack.impulses.map_or(0.25, |i| i[which].travel).clamp(0., 2.5);
        let stun = if c.blocked { c.attack.guard_stun } else { c.attack.stun };
        let level = [18, 24].iter().filter(|t| stun >= **t).count() as u16;
        let low = self.view().crouch;
        let aloft = self.air() || self.act == Fly;
        self.sink = 0.;
        if !c.blocked && (c.attack.knockdown || c.counter && c.attack.counter_knockdown || self.health == 0 || aloft) {
            self.face = -way;
            let rise = c.attack.rise.unwrap_or(0.35).clamp(0., 1.2);
            let trip = rise < 0.1 && !aloft;
            self.start(Fly, still(if trip { common::TRIP } else { common::FLY }));
            // over hips at 0.95 m
            let up = (2. * PULL * rise.max(0.15) * 0.95 / UNIT).sqrt();
            let long = 2. * up / PULL + 8.;
            self.speed = if trip { Vec2::ZERO } else { Vec2::new(-travel / UNIT / long, up) };
            self.slow = if trip { Vec2::ZERO } else { Vec2::new(0., -PULL) };
            self.push = if trip { way * travel * 0.14 } else { Vec3::ZERO };
            self.say(if self.health == 0 { "1_2" } else { "1_1" }, 0.8);
            return;
        }
        (self.speed, self.slow) = (Vec2::ZERO, Vec2::ZERO);
        self.stun = stun.clamp(3, 75);
        if c.blocked {
            self.start(Guard, still(common::GUARD + if low { 4 } else { 1 }));
            self.pace = 27. / self.stun as f32;
        } else {
            let part = match c.attack.level {
                _ if low => 3,
                Level::High => 0,
                Level::Mid => 1,
                _ => 2,
            };
            self.start(Hurt, still(common::STAGGER + 3 * part + level));
            let long = self.data.motions.get(&self.steps[0].motion).map_or(20., |m| f32::from(m.ticks()));
            self.pace = long / self.stun as f32;
            self.say(if level == 0 { "1_0" } else { "1_1" }, 0.7);
        }
        // (what is left of it each tick adds up to the whole way)
        self.push = way * travel * 0.14 / 0.86;
    }

    /// Goes on by themselves, after another game had them.
    pub fn release(&mut self, v: &View) {
        self.health = v.health;
        self.pose(v.position, v.forward);
        if v.health <= 0 || v.down {
            self.lie();
            self.settle(None);
        }
    }

    pub fn grab(&self, other: &View) -> Option<Grab> {
        let (throw, _) = self.wants?;
        let reach = if throw < self.data.book.usual { 1.6 } else { 1.9 };
        let at = other.hurt.first()?.to;
        let near = self.neutral() && flat(other.position - self.at).length() < reach;
        near.then(|| Grab {
            name: format!("sfex3_throw{throw}"),
            low: false,
            volumes: vec![Sweep { from: at, to: at, radius: 0.3 }],
        })
    }
    pub fn begin_grab(&mut self, other: &View) {
        let Some((throw, _)) = self.wants else { return };
        self.calls.clear();
        self.face = flat(other.position - self.at).normalize_or(self.face);
        self.start(Strike, still(common::STAND));
        (self.speed, self.push, self.at.y) = (Vec2::ZERO, Vec3::ZERO, 0.);
        let cost = self.data.book.moves.iter().find(|m| m.catch == Some(throw)).map_or(0, |m| m.cost);
        self.power -= f32::from(cost);
        self.pair = Some(Pair { throw, tick: 0, when: self.lands(throw), had: other.health, broken: false });
        self.hear("0_0", 0.6);
        self.settle(None);
    }
    /// When a throw brings the other's head or hips down to the floor.
    fn lands(&self, throw: usize) -> u32 {
        let t = &self.data.book.throws[throw];
        let low = |tick: &u32| {
            let (motion, at) = moves::at(&t.steps[1], *tick);
            let up = pose::flip(self.data.gone(&t.steps[1], *tick)).y;
            let bones = pose::bones(&self.data.pose(motion, at));
            [1, pose::HEAD].iter().any(|b| bones[*b].w_axis.y + up < 0.4)
        };
        // (some leave them in the air)
        (BREAK..t.long()).find(low).unwrap_or(t.long() * 7 / 10)
    }
    /// What the pair's throw takes.
    fn toll(&self, throw: usize) -> i32 {
        let t = &self.data.book.throws[throw];
        let hits = t.steps[0].iter().filter_map(|s| self.data.motions.get(&s.motion)).flat_map(|m| &m.hits);
        let sum: i32 = hits.map(|h| i32::from(h.damage)).sum();
        // (most throws have no blow of their own to count)
        let least = if throw < self.data.book.usual { 40 } else { 65 };
        sum.clamp(least, 110) * 10000 / LIFE
    }
    /// `escape`: the other presses what breaks a throw. True when it is over: the other lies, or got away.
    pub fn step_grab(&mut self, escape: bool) -> bool {
        self.calls.clear();
        self.spark = self.spark.map(|s| Spark { age: s.age + 1, ..s }).filter(|s| s.age < 14);
        let Some(pair) = &mut self.pair else { return true };
        pair.tick += 1;
        let (throw, tick, when) = (pair.throw, pair.tick, pair.when);
        if escape && tick < BREAK && throw < self.data.book.usual {
            pair.broken = true;
        }
        let broken = pair.broken;
        if broken {
            self.hear("1_6", 0.7);
        } else if tick == when {
            self.hear("2_0", 1.);
            let at = self.shown[1][0].w_axis.truncate();
            self.spark = Some(Spark { at, age: 0, blocked: false, weight: 2 });
        }
        let over = broken || tick >= self.data.book.throws[throw].long();
        self.settle(None);
        if over {
            if !broken {
                // they are where the motion took them
                let end = self.shown[0][0].w_axis.truncate();
                self.at = flat(end);
            }
            self.start(Stand, still(common::STAND));
        }
        over
    }
    pub fn victim(&self) -> View {
        let Some(pair) = &self.pair else { return View::default() };
        let taken = if !pair.broken && pair.tick >= pair.when { self.toll(pair.throw) } else { 0 };
        let throw = &self.data.book.throws[pair.throw];
        let mut at = flat(self.shown[1][0].w_axis.truncate()) + Vec3::Y * self.floor;
        // (nobody lies in who threw them)
        let off = flat(at - self.position());
        if off.length() < 0.3 {
            at += off.normalize_or(self.face) * 0.3 - off;
        }
        if pair.broken {
            at = self.position() + self.face * 1.1;
        }
        View {
            health: (pair.had - taken).max(0),
            position: at,
            forward: if throw.same && !pair.broken { self.face } else { -self.face },
            down: !pair.broken,
            head: Some(self.head(1)),
            ..View::default()
        }
    }

    /// Which way the stick goes. It begins its blows and moves here.
    fn think(&mut self, other: &View) -> u8 {
        let Some(mut mind) = self.mind else { return 5 };
        let far = flat(other.position - self.at).length();
        let data = Arc::clone(&self.data);
        let any = |mind: &mut Mind, ok: &dyn Fn(&moves::Move) -> bool| {
            let all: Vec<_> = (18..data.book.moves.len()).filter(|k| ok(&data.book.moves[*k])).collect();
            (!all.is_empty()).then(|| all[mind.of(all.len())])
        };
        mind.ticks = mind.ticks.saturating_sub(1);
        let power = self.power as u8;
        if self.act == Strike && self.met == Some(4) && self.doing.is_some_and(|d| d.0 < 12) && mind.chance() < 0.4 {
            // a blow that met them goes on into a move
            if let Some(m) = any(&mut mind, &|m| m.catch.is_none() && m.cost <= power) {
                let version = mind.of(3);
                self.begin(m, version);
            }
        } else if self.act == Jump && self.speed.y < 0. && far < 1.6 && mind.chance() < 0.2 {
            let blow = 12 + mind.of(6);
            self.begin(blow, blow % 3);
        } else if self.neutral() {
            let threat = other.attack.is_some() || other.windup.as_ref().is_some_and(|w| w.1 < 12);
            if threat && far < 2.4 && mind.ticks < 100 {
                // (once for each blow; 100 more says it is decided)
                let low = other.windup.as_ref().is_some_and(|w| w.0.level == Level::Low) || mind.chance() < 0.25;
                mind.dir = if mind.chance() < 0.5 { if low { 1 } else { 4 } } else { 5 };
                mind.ticks = 116;
            } else if mind.ticks == 0 || mind.ticks == 100 {
                let luck = mind.chance();
                let cost = if luck < 0.12 { power } else { 0 };
                let near = far < 1.5;
                (mind.dir, mind.ticks) = (5, 6 + mind.of(16) as u32);
                match () {
                    _ if other.down || other.invulnerable => mind.dir = if far < 1.2 { 4 } else { 5 },
                    _ if near && luck < 0.14 => {
                        let throw = mind.of(data.book.throws.len());
                        let price = data.book.moves.iter().find(|m| m.catch == Some(throw)).map_or(0, |m| m.cost);
                        self.reach(if price <= power { throw } else { 0 }, 8);
                    }
                    _ if near && luck < 0.72 || far < 1.9 && luck < 0.4 => {
                        let blow = mind.of(3) + 3 * mind.of(4);
                        self.begin(blow, blow % 3);
                    }
                    _ if luck < 0.86 && far < 3. || luck < 0.5 => {
                        // from afar, what reaches there
                        let reaches = |m: &moves::Move| {
                            let v = &m.versions[1];
                            let flies =
                                |s: &Step| data.motions.get(&s.motion).is_some_and(|m| m.hits.iter().any(Hit::flies));
                            let goes = v.go.iter().any(|g| g.1 > 8.) || v.up.is_some_and(|u| u[1] > 8.);
                            m.catch.is_none()
                                && m.cost <= cost
                                && (far < 1.6 || goes && far < 2.8 || v.steps.iter().any(flies))
                        };
                        if let Some(m) = any(&mut mind, &reaches) {
                            let version = mind.of(3);
                            self.begin(m, version);
                        } else {
                            mind.dir = 6;
                        }
                    }
                    _ if luck > 0.95 && far > 1.6 => mind.dir = 9,
                    _ => (mind.dir, mind.ticks) = (if near { 4 } else { 6 }, 14 + mind.of(20) as u32),
                }
            }
        }
        self.mind = Some(mind);
        mind.dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_pak_common::{
        rig::Joint,
        versus::{body_overlap, contacts},
    };

    fn step(g: &mut [Guest; 2], pads: [Pad; 2]) {
        let seen = [g[0].view(), g[1].view()];
        for i in 0..2 {
            g[i].step(pads[i], &seen[1 - i], Vec3::X, Phase::Fight);
        }
        let seen = [g[0].view(), g[1].view()];
        for h in contacts([&seen[0], &seen[1]]) {
            g[h.attacker].connected(&h);
            g[1 - h.attacker].hit(&h, &seen[h.attacker]);
        }
        let by = Vec3::X * body_overlap(&g[0].body(), &g[1].body(), Vec3::X) / 2.;
        g[0].shift(-by);
        g[1].shift(by);
    }
    fn place(g: &mut [Guest; 2], apart: f32) {
        let at = [Vec3::X * -apart / 2., Vec3::X * apart / 2.];
        (0..2).for_each(|i| g[i].reset(at[i], at[1 - i]));
        g[0].power = POWER;
        step(g, [pad(0); 2]);
    }
    fn pad(buttons: u8) -> Pad {
        Pad { buttons, ..Pad::default() }
    }
    /// Lets a throw go on to its end; how it left the other.
    fn throws(g: &mut [Guest; 2], escape: bool, who: &str) -> View {
        let other = g[1].view();
        g[0].begin_grab(&other);
        let long = (0..900).find(|_| {
            let over = g[0].step_grab(escape);
            assert!(g[0].partner_pose().iter().chain(&g[0].matrices()).all(|m| m.is_finite()), "{who}");
            over
        });
        assert!(long.is_some(), "{who}: a throw without an end");
        let v = g[0].victim();
        g[1].release(&v);
        v
    }

    /// `SFEX3_ASSETS`: the pack's folder `assets/sfex3`. Everybody stands, strikes, throws, falls and wins.
    #[test]
    fn everybody_fights() {
        let Some(root) = std::env::var_os("SFEX3_ASSETS") else { return };
        let root = &std::path::PathBuf::from(root).join("fighters");
        let ids: Vec<_> =
            (0..0x20).map(|n| format!("{n:02x}")).filter(|n| root.join(format!("{n}.json")).exists()).collect();
        assert_eq!(ids.len(), 25);
        let bad: Vec<String> = std::thread::scope(|scope| {
            let all: Vec<_> = ids.iter().map(|id| scope.spawn(move || fights(root, id))).collect();
            all.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
    fn fights(root: &std::path::Path, id: &str) -> Vec<String> {
        let mut bad = vec![];
        let file = |end: &str| std::fs::read(root.join(format!("{id}.{end}"))).unwrap();
        let data = Arc::new(Fighter::read(&file("json"), &file("poses")).unwrap_or_else(|e| panic!("{id}: {e:#}")));
        let me = Guest::load(Arc::clone(&data));
        let rig = me.rig();
        let bone = |j| rig.bind[rig.slot(j).unwrap()].w_axis.truncate();
        assert!(bone(Joint::HandL).x < -0.3 && bone(Joint::HandR).x > 0.3 && bone(Joint::Head).y > 1.);
        let mut g = [me.clone(), me];
        place(&mut g, 2.4);
        (0..40).for_each(|_| step(&mut g, [pad(0); 2]));
        let feet = [Joint::FootL, Joint::FootR].map(|j| g[0].matrices()[rig.slot(j).unwrap()].w_axis.y);
        if !feet.iter().all(|y| (0. ..0.35).contains(y)) {
            bad.push(format!("{id}: feet at {feet:?}"));
        }
        assert!(g[0].view().forward.x > 0.99 && g[1].view().forward.x < -0.99);
        // each blow that stands or crouches hits from near, and does not when it is guarded
        for m in 0..12 {
            for guard in [false, true] {
                place(&mut g, 0.9);
                g[0].begin(m, m % 3);
                let low = g[0].view().windup.is_some_and(|w| w.0.level == Level::Low);
                let away = Pad { right: guard, down: guard && low, ..pad(0) };
                g[1].dirs.push_front(if !guard {
                    5
                } else if low {
                    1
                } else {
                    4
                });
                (0..70).for_each(|_| step(&mut g, [pad(0), away]));
                if (g[1].health < 10000) == guard {
                    bad.push(format!("{id}: blow {m}, guarded {guard}: {}", g[1].health));
                }
            }
        }
        // from the air
        let kicks = (12..45).step_by(3).any(|when| {
            place(&mut g, 2.);
            let jump =
                |t: i32| Pad { up: t < 6, right: t < 6, ..pad(if (0..2).contains(&(t - when)) { 8 } else { 0 }) };
            (0..80).for_each(|t| step(&mut g, [jump(t), pad(0)]));
            assert!(g[0].at.y == 0.);
            g[1].health < 10000
        });
        if !kicks {
            bad.push(format!("{id}: a kick from the air misses"));
        }
        // each throw ends on the floor, or is broken
        for escape in [false, true] {
            place(&mut g, 0.9);
            // (a way that changes on the same tick loses no throw)
            step(&mut g, [Pad { right: true, ..pad(5) }, pad(0)]);
            let other = g[1].view();
            assert!(g[0].grab(&other).is_some_and(|x| x.touches(&other)), "{id} takes hold of nobody");
            let v = throws(&mut g, escape, id);
            assert!(if escape { v.health == 10000 && !v.down } else { v.health < 9900 && v.down }, "{id}: {v:?}");
        }
        for t in 0..data.book.throws.len() {
            place(&mut g, 0.9);
            g[0].reach(t, 5);
            let v = throws(&mut g, false, id);
            let far = v.position.distance(g[0].position());
            if !(0.29..6.).contains(&far) {
                bad.push(format!("{id}: throw {t} leaves them {far} m apart"));
            }
        }
        // each move hurts somebody near or a little farther off, and ends
        for m in 18..data.book.moves.len() {
            if data.book.moves[m].catch.is_some() {
                continue;
            }
            for version in 0..3 {
                let v = &data.book.moves[m].versions[version];
                let own = v.steps.iter().any(|s| data.motions[&s.motion].gone(999.).z.abs() > 100.);
                if own && !v.go.is_empty() {
                    bad.push(format!("{id}: move {m} v{version} goes twice"));
                }
                let mut most = 0;
                let mut told = String::new();
                // (some only reach who is in the air)
                for (gap, jumps) in [(0.9, false), (1.6, false), (2.4, false), (1.2, true)] {
                    place(&mut g, gap);
                    if jumps && most == 0 {
                        g[1].start(Jump, still(common::JUMP));
                        (g[1].speed, g[1].slow) = (Vec2::new(0., 36.), Vec2::new(0., -1.6));
                    }
                    g[0].begin(m, version);
                    let mut high = 0f32;
                    let long = (0..420).find(|_| {
                        step(&mut g, [pad(0); 2]);
                        high = high.max(g[0].at.y);
                        g[0].free() && g[0].shots.is_empty()
                    });
                    most = most.max(10000 - g[1].health);
                    told += &format!(" {gap}m:{}/{}t/{high:.1}h", 10000 - g[1].health, long.unwrap_or(999));
                    if long.is_none() {
                        bad.push(format!("{id}: move {m} v{version} does not end, {}", g[0].motion()));
                    }
                }
                let motion = data.book.moves[m].versions[version].steps[0].motion - common::OWN;
                println!("{id} {m} v{version} own {motion}:{told}");
                // (a roll is only to get away)
                let hits = |s: &Step| data.motions[&s.motion].hits.is_empty();
                if most == 0 && !data.book.moves[m].versions[version].steps.iter().all(hits) {
                    bad.push(format!("{id}: move {m} v{version} (own {motion}) hurts nobody"));
                }
                if most > 5500 {
                    bad.push(format!("{id}: move {m} v{version} (own {motion}) takes {most}"));
                }
            }
        }
        assert!(g[0].win(Vec3::ZERO, Vec3::Z) > 60);
        (0..200).for_each(|_| step(&mut g, [pad(0); 2]));
        assert!(g[0].matrices().iter().all(|m| m.is_finite()));
        // two who play by themselves hit each other
        place(&mut g, 2.4);
        g.iter_mut().for_each(|g| g.set_cpu(true));
        for _ in 0..3600 {
            step(&mut g, [pad(0); 2]);
            let other = g[1].view();
            if g[0].grab(&other).is_some_and(|x| x.touches(&other)) {
                throws(&mut g, false, id);
            }
        }
        println!("{id}: by themselves {} {}", g[0].health, g[1].health);
        if g.iter().all(|g| g.health == 10000) {
            bad.push(format!("{id}: nobody hits by themselves"));
        }
        bad
    }
}
