//! What a fighter can do: the commands of `moves.txt`, and their eighteen blows.
use crate::{Fighter, common};
use anyhow::{Context, Result, bail, ensure};
use std::collections::VecDeque;

/// How long a direction must be held before a move that asks for it, and the longest way from one to the next.
const CHARGE: usize = 40;
const GAP: usize = 12;
/// How far back the directions are known.
pub const MEMORY: usize = 90;

/// A part of a motion.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub motion: u16,
    pub from: u16,
    pub long: u16,
    /// Begins when they are down again.
    pub land: bool,
}

#[derive(Clone, Default)]
pub struct Version {
    pub steps: Vec<Step>,
    /// Until when, and how fast ahead.
    pub go: Vec<(f32, f32)>,
    /// When, how fast ahead and how that slows, how fast up and how that does.
    pub up: Option<[f32; 5]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Press(u8),
    Hold(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Normal,
    Special,
    Super,
}

pub struct Move {
    ways: Vec<Way>,
    /// Quarter turns of the stick.
    turns: usize,
    pub kick: bool,
    pub class: Class,
    /// Levels of power it takes.
    pub cost: u8,
    pub versions: [Version; 3],
    /// Of [`Book::throws`], for a move that takes hold.
    pub catch: Option<usize>,
    pub fast: Option<[f32; 3]>,
    pub life: Option<u32>,
    /// Throws what this motion would.
    pub with: Option<u16>,
    pub say: Option<u8>,
}

pub struct Throw {
    /// The motions of who throws and who is thrown.
    pub steps: [Vec<Step>; 2],
    /// How far ahead the other is, at first and after so many ticks, and whether they look the same way.
    ahead: [f32; 2],
    near: f32,
    pub same: bool,
}

/// Motions, from one to another.
type Spans = Vec<(u16, u16)>;

#[derive(Default)]
pub struct Book {
    /// The first eighteen: standing, crouching and in the air, three punches and three kicks, from light to heavy.
    pub moves: Vec<Move>,
    /// The first ones are those of both buttons.
    pub throws: Vec<Throw>,
    pub usual: usize,
    pub win: Vec<Step>,
    /// Which parts of the model are in the hand in which own motions; without any: always.
    hold: Vec<(Vec<usize>, Spans)>,
}

fn list(s: &str) -> Result<Vec<f32>> {
    s.split(',').map(|n| n.parse().with_context(|| format!("{n:?} is not a number"))).collect()
}
/// One for each version, or one for all.
fn three<T: Clone>(s: &str, f: impl Fn(&str) -> Result<T>) -> Result<[T; 3]> {
    let all: Vec<T> = s.split('/').map(f).collect::<Result<_>>()?;
    match &all[..] {
        [a] => Ok([a.clone(), a.clone(), a.clone()]),
        [a, b, c] => Ok([a.clone(), b.clone(), c.clone()]),
        _ => bail!("{s:?} is neither one nor three"),
    }
}

/// Motions one after another.
fn steps(f: &Fighter, s: &str) -> Result<Vec<Step>> {
    let mut all = vec![];
    for (k, landing) in s.split('>').enumerate() {
        for (n, one) in landing.split('+').enumerate() {
            let (one, times) = one.split_once('*').map_or(Ok((one, 1)), |(a, b)| b.parse().map(|b| (a, b)))?;
            let (one, long) = one.split_once(':').map_or(Ok((one, None)), |(a, b)| b.parse().map(|b| (a, Some(b))))?;
            let (one, from) = one.split_once('@').map_or(Ok((one, 0)), |(a, b)| b.parse().map(|b| (a, b)))?;
            let motion = match one.strip_prefix('a') {
                Some(n) => n.parse()?,
                None => common::OWN + one.parse::<u16>()?,
            };
            let m =
                f.motions.get(&motion).filter(|m| !m.keys.is_empty()).with_context(|| format!("no motion {one}"))?;
            let long = long.unwrap_or_else(|| m.whole().saturating_sub(from)).max(1);
            all.extend((0..times).map(|t| Step { motion, from, long, land: k > 0 && n == 0 && t == 0 }));
        }
    }
    ensure!(!all.is_empty(), "no motions");
    Ok(all)
}

impl Throw {
    fn read(f: &Fighter, s: &str) -> Result<Self> {
        let (pair, place) = s.split_once('@').context("a throw without a place")?;
        let (a, b) = pair.split_once('<').context("a throw of one")?;
        let same = place.ends_with('+');
        let (place, near) = place.trim_end_matches('+').split_once(':').unwrap_or((place.trim_end_matches('+'), "1"));
        let (first, then) = place.split_once('>').unwrap_or((place, place));
        let ahead = [-first.parse::<f32>()?, -then.parse::<f32>()?];
        Ok(Self { steps: [steps(f, a)?, steps(f, b)?], ahead, near: near.parse()?, same })
    }
    pub fn ahead(&self, tick: u32) -> f32 {
        self.ahead[0] + (self.ahead[1] - self.ahead[0]) * (tick as f32 / self.near).min(1.)
    }
    pub fn long(&self) -> u32 {
        self.steps.iter().map(|s| s.iter().map(|s| u32::from(s.long)).sum()).max().unwrap_or(1)
    }
}
/// The motion of these steps at a tick, and where in it.
pub fn at(steps: &[Step], mut tick: u32) -> (u16, f32) {
    for (k, s) in steps.iter().enumerate() {
        if tick < u32::from(s.long) || k + 1 == steps.len() {
            return (s.motion, f32::from(s.from) + tick.min(u32::from(s.long)) as f32);
        }
        tick -= u32::from(s.long);
    }
    (common::STAND, 0.)
}

impl Book {
    pub fn read(f: &Fighter, blows: &[u16]) -> Result<Self> {
        let mut book = Self::default();
        for (n, &motion) in blows.iter().enumerate() {
            let long = f.motions.get(&motion).with_context(|| format!("no motion {motion}"))?.whole();
            let version = Version { steps: vec![Step { motion, from: 0, long, land: false }], ..Version::default() };
            book.moves.push(Move {
                ways: vec![],
                turns: 0,
                kick: n % 6 > 2,
                class: Class::Normal,
                cost: 0,
                versions: [version.clone(), version.clone(), version],
                catch: None,
                fast: None,
                life: None,
                with: None,
                say: None,
            });
        }
        let head = format!("[{}]", f.id);
        let own = include_str!("moves.txt").lines().skip_while(|l| *l != head).skip(1);
        for line in own.take_while(|l| !l.trim().is_empty()) {
            book.line(f, line).with_context(|| line.to_owned())?;
        }
        ensure!(book.usual > 0 && !book.win.is_empty(), "no throw, or no pose for a win");
        Ok(book)
    }
    fn line(&mut self, f: &Fighter, line: &str) -> Result<()> {
        let mut words = line.split(' ');
        let (what, how) = (words.next().unwrap_or_default(), words.next().context("nothing after it")?);
        match what {
            "throw" => {
                self.throws.insert(self.usual, Throw::read(f, how)?);
                self.usual += 1;
                // (those a move takes hold with come after these)
                self.moves.iter_mut().filter_map(|m| m.catch.as_mut()).for_each(|c| *c += 1);
                return Ok(());
            }
            "win" => {
                self.win = steps(f, how)?;
                return Ok(());
            }
            "hold" => {
                let parts = how.split(',').map(str::parse).collect::<Result<_, _>>()?;
                let when = words.next().context("when?")?;
                let span = |s: &str| -> Result<(u16, u16)> {
                    let (a, b) = s.split_once('-').unwrap_or((s, s));
                    Ok((common::OWN + a.parse::<u16>()?, common::OWN + b.parse::<u16>()?))
                };
                let when = if when == "*" { vec![] } else { when.split(',').map(span).collect::<Result<_>>()? };
                self.hold.push((parts, when));
                return Ok(());
            }
            _ => {}
        }
        let kick = what.ends_with('K');
        ensure!(kick || what.ends_with('P'), "a command ends with a button");
        let command = &what[..what.len() - 1];
        let turns = match command {
            "360" => 4,
            "720" => 8,
            _ => 0,
        };
        let mut ways = vec![];
        let mut held = false;
        for c in command.chars().filter(|_| turns == 0) {
            match c {
                '[' => held = true,
                ']' => held = false,
                _ => {
                    let d = c.to_digit(10).context("not a direction")? as u8;
                    ways.push(if held { Way::Hold(d) } else { Way::Press(d) });
                }
            }
        }
        let mut m = Move {
            ways,
            turns,
            kick,
            class: Class::Special,
            cost: 0,
            versions: Default::default(),
            catch: None,
            fast: None,
            life: None,
            with: None,
            say: None,
        };
        if how.contains('<') {
            self.throws.push(Throw::read(f, how)?);
            m.catch = Some(self.throws.len() - 1);
        } else {
            let all = three(how, |s| steps(f, s))?;
            m.versions = all.map(|steps| Version { steps, ..Version::default() });
        }
        for word in words {
            let (key, value) = word.split_once(':').unwrap_or((word, ""));
            match key {
                "s1" | "s3" => (m.class, m.cost) = (Class::Super, if key == "s1" { 1 } else { 3 }),
                "go" => {
                    let go = three(value, list)?;
                    for (v, go) in m.versions.iter_mut().zip(go) {
                        v.go = go.as_chunks::<2>().0.iter().map(|g| (g[0], g[1])).collect();
                    }
                }
                "up" => {
                    let up = three(value, list)?;
                    for (v, up) in m.versions.iter_mut().zip(up) {
                        v.up = Some(up.try_into().map_err(|_| anyhow::anyhow!("five numbers tell of a leap"))?);
                    }
                }
                "fast" => m.fast = Some(three(value, |s| Ok(s.parse()?))?),
                "life" => m.life = Some(value.parse()?),
                "with" => m.with = Some(common::OWN + value.parse::<u16>()?),
                "say" => m.say = Some(value.parse()?),
                _ => bail!("{key:?} means nothing"),
            }
        }
        self.moves.push(m);
        Ok(())
    }

    /// The move these directions (the last first, as on a number pad for who looks to the right) end with now.
    pub fn told(&self, dirs: &VecDeque<u8>, kick: bool, power: u8) -> Option<usize> {
        let able = |m: &&Move| m.kick == kick && m.class != Class::Normal && m.cost <= power && m.told(dirs);
        // the longest command wins, and of two the one that began with a step ahead
        let rank = |m: &Move| (m.turns, m.ways.len(), m.ways.first() == Some(&Way::Press(6)));
        (0..self.moves.len()).filter(|k| able(&&self.moves[*k])).max_by_key(|k| rank(&self.moves[*k]))
    }
    /// The parts of the model that are in no motion but some.
    pub fn things(&self) -> impl Iterator<Item = usize> + '_ {
        self.hold.iter().flat_map(|h| h.0.iter().copied())
    }
    pub fn holds(&self, part: usize, motion: u16) -> bool {
        let now = |when: &[(u16, u16)]| when.is_empty() || when.iter().any(|w| (w.0..=w.1).contains(&motion));
        self.hold.iter().any(|(parts, when)| parts.contains(&part) && now(when))
    }
}

/// Whether a direction is one of those a held one stands for.
fn holds(held: u8, d: u8) -> bool {
    match held {
        4 => matches!(d, 1 | 4 | 7),
        2 => matches!(d, 1..=3),
        1 => d == 1,
        _ => d == held,
    }
}

impl Move {
    fn told(&self, dirs: &VecDeque<u8>) -> bool {
        if self.turns > 0 {
            // the four sides, as often as it goes round
            let mut seen = [0; 4];
            let mut last = 5;
            for &d in dirs.iter().take(18 * self.turns) {
                if let Some(k) = [2, 4, 6, 8].iter().position(|s| *s == d && last != d) {
                    seen[k] += 1;
                }
                last = d;
            }
            // (a jump may be the last quarter)
            return seen.iter().filter(|n| **n >= self.turns / 4).count() >= 3
                && seen.iter().sum::<usize>() >= self.turns - 1;
        }
        let mut at = 0;
        for (n, way) in self.ways.iter().rev().enumerate() {
            let near = dirs.iter().skip(at).take(GAP + usize::from(n == 0));
            match *way {
                Way::Press(d) => {
                    let Some(k) = near.into_iter().position(|x| *x == d) else { return false };
                    at += k + 1;
                    // (all of the ticks it was held)
                    at += dirs.iter().skip(at).take_while(|x| **x == d).count();
                }
                Way::Hold(d) => {
                    let Some(k) = near.into_iter().position(|x| holds(d, *x)) else { return false };
                    if dirs.iter().skip(at + k).take_while(|x| holds(d, **x)).count() < CHARGE {
                        return false;
                    }
                }
            }
        }
        !self.ways.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(command: &str, dirs: &[(u8, usize)]) -> bool {
        let mut ways = vec![];
        let mut held = false;
        for c in command.chars() {
            match c {
                '[' => held = true,
                ']' => held = false,
                _ => ways.push(if held { Way::Hold(c as u8 - b'0') } else { Way::Press(c as u8 - b'0') }),
            }
        }
        let turns = if command == "360" { 4 } else { 0 };
        let m = Move {
            ways,
            turns,
            kick: false,
            class: Class::Special,
            cost: 0,
            versions: Default::default(),
            catch: None,
            fast: None,
            life: None,
            with: None,
            say: None,
        };
        let mut all = VecDeque::new();
        dirs.iter().for_each(|(d, n)| (0..*n).for_each(|_| all.push_front(*d)));
        m.told(&all)
    }

    #[test]
    fn a_command_is_told_from_the_stick() {
        assert!(told("236", &[(5, 9), (2, 3), (3, 3), (6, 2)]));
        assert!(told("236", &[(2, 3), (3, 3), (6, 2), (5, 5)]));
        assert!(!told("236", &[(2, 3), (3, 3), (6, 2), (5, 20)]) && !told("236", &[(2, 3), (6, 2)]));
        assert!(told("623", &[(6, 3), (2, 3), (3, 2)]) && !told("623", &[(2, 3), (3, 3), (6, 2)]));
        assert!(told("236236", &[(2, 2), (3, 2), (6, 2), (2, 2), (3, 2), (6, 2)]));
        assert!(told("[4]6", &[(1, 30), (4, 15), (6, 2)]) && !told("[4]6", &[(4, 20), (6, 2)]));
        assert!(told("[4]646", &[(4, 45), (6, 3), (4, 3), (6, 3)]));
        assert!(told("360", &[(6, 3), (3, 2), (2, 3), (1, 2), (4, 3)]) && !told("360", &[(6, 5), (2, 5)]));
    }
}
