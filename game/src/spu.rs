//! The sound: what the program asks of the sound's processor, played as the disc's driver for it does.
//! Effects are banks of 4-bit samples; the music comes from the disc in blocks, up to two versions of a piece at once.
use crate::console::Disc;
use anyhow::{Context, Result};
use std::rc::Rc;

/// The loudest that the driver sets, and the chip's full volume.
const LOUD: i32 = 0x3fff;
const FULL: f32 = 16384.;
/// Frames a second at a pitch of 4096.
const RATE: u32 = 48_000;
/// One side of the music's block, and the music's pitch.
const BLOCK: usize = 0x8000;
const PITCH: u32 = 3764;

/// 28 samples at a time, after the last three of the ones before.
#[derive(Clone, Default)]
struct Sound([i16; 31]);
impl Sound {
    fn next(&mut self, b: &[u8; 16]) {
        let s = &mut self.0;
        s.copy_within(28.., 0);
        let (shift, filter) = (u32::from(b[0] & 15), usize::from(b[0] >> 4).min(4));
        let shift = if shift > 12 { 9 } else { shift };
        let (f0, f1) = [(0, 0), (60, 0), (115, -52), (98, -55), (122, -60)][filter];
        for i in 0..28 {
            let nibble = b[2 + i / 2] >> (4 * (i % 2)) & 15;
            let v = i32::from((u16::from(nibble) << 12) as i16) >> shift;
            let (a, b) = (i32::from(s[i + 2]), i32::from(s[i + 1]));
            s[i + 3] = (v + ((a * f0 + b * f1 + 32) >> 6)).clamp(-0x8000, 0x7fff) as i16;
        }
    }
    /// Between the samples, `at` in 4096ths.
    /// shortcut: a cubic curve in place of the chip's own table, should anyone hear the difference.
    fn at(&self, at: u32) -> f32 {
        let (k, t) = ((at >> 12) as usize, (at & 0xfff) as f32 / 4096.);
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| f32::from(self.0[k + i]) / 32768.);
        b + t * (c - a + t * (2. * a - 5. * b + 4. * c - d + t * (3. * (b - c) + d - a))) / 2.
    }
}

#[derive(Clone)]
struct Tone {
    data: Rc<Vec<u8>>,
    from: usize,
    /// The note it was recorded at, in 128ths.
    center: i32,
}
type Bank = Rc<Vec<Option<Tone>>>;

/// A bank of the disc: its tones, 16 to a program.
fn bank(head: &[u8], data: Vec<u8>) -> Bank {
    let u16 = |at: usize| head.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let (programs, sounds) = (usize::from(u16(18)), usize::from(u16(22)));
    let mut starts = vec![0];
    for i in 1..=sounds {
        starts.push(starts[i - 1] + usize::from(u16(2080 + programs * 512 + i * 2)) * 8);
    }
    let data = Rc::new(data);
    let tone = |k: usize| {
        let at = 2080 + k * 32;
        let from = *starts.get(usize::from(u16(at + 22)).checked_sub(1)?)?;
        Some(Tone {
            data: data.clone(),
            from,
            center: i32::from(*head.get(at + 4)?) * 128 - i32::from(*head.get(at + 5)?),
        })
    };
    Rc::new((0..64).map(tone).collect())
}

#[derive(Clone)]
struct Voice {
    data: Rc<Vec<u8>>,
    sound: Sound,
    next: usize,
    back: usize,
    /// The last block's end: the voice stops after it.
    ends: bool,
    at: u32,
    pitch: u32,
    gain: [f32; 2],
}
impl Voice {
    /// None: it is over.
    fn block(&mut self) -> Option<()> {
        let b = self.data.get(self.next..)?.first_chunk().filter(|_| !self.ends)?;
        self.sound.next(b);
        if b[1] & 4 != 0 {
            self.back = self.next;
        }
        self.next += 16;
        if b[1] & 1 != 0 {
            self.next = self.back;
            self.ends = b[1] & 2 == 0;
        }
        Some(())
    }
}

/// One version of the piece that plays.
#[derive(Clone, Default)]
struct Track {
    on: bool,
    number: u32,
    volume: i32,
    /// Louder, quieter or neither with every beat.
    turns: i32,
    /// The block: the right side, then the left one.
    data: Vec<u8>,
    sound: [Sound; 2],
}
#[derive(Clone, Default)]
struct Tune {
    name: String,
    /// The version that plays, or will.
    number: u32,
    /// How many versions the file holds, a block of each in turn, and how many blocks each has.
    tracks: u32,
    blocks: u32,
    /// The block from which on it fades out, to begin again.
    fades: Option<u32>,
    looped: bool,
    block: u32,
    line: usize,
    at: u32,
    versions: [Track; 2],
    /// Changes to another version: in how many beats, and after how many blocks.
    change: Option<(i32, u32)>,
    /// How many beats turning takes, now and from the beginning.
    time: i32,
    first_time: i32,
    stops: bool,
}
impl Tune {
    fn turn(&mut self, by: i32) {
        self.versions.iter_mut().for_each(|t| t.turns = by);
    }
    fn begin(&mut self, volume: i32, disc: &dyn Disc) {
        (self.block, self.line, self.at, self.time, self.change) = (0, 0, 28 << 12, self.first_time, None);
        self.versions = [Track { on: true, number: self.number, volume, ..Default::default() }, Track::default()];
        self.load(disc);
    }
    fn load(&mut self, disc: &dyn Disc) {
        for t in self.versions.iter_mut().filter(|t| t.on) {
            let from = u64::from(self.block * self.tracks + t.number) * 2 * BLOCK as u64;
            t.data = disc.part(&self.name, from, 2 * BLOCK as u32).unwrap_or_default();
        }
    }
    /// The next 28 samples. False: the piece is over.
    fn line(&mut self, volume: i32, disc: &dyn Disc) -> bool {
        if self.line == BLOCK / 16 {
            (self.line, self.block) = (0, self.block + 1);
            if self.fades == Some(self.block) {
                self.turn(-1);
            }
            if self.block >= self.blocks {
                if !self.looped {
                    return false;
                }
                self.begin(volume, disc);
            }
            if let Some((time, wait)) = &mut self.change {
                *wait -= 1;
                if *wait == 0 {
                    self.time = *time;
                    self.change = None;
                    self.turn(-1);
                    if let Some(t) = self.versions.iter_mut().find(|t| !t.on) {
                        *t = Track { on: true, number: self.number, turns: 1, ..Default::default() };
                    }
                }
            }
            self.load(disc);
        }
        for t in self.versions.iter_mut().filter(|t| t.on) {
            for (side, sound) in t.sound.iter_mut().enumerate() {
                sound.next(
                    t.data.get(side * BLOCK + self.line * 16..).and_then(|b| b.first_chunk()).unwrap_or(&[0; 16]),
                );
            }
        }
        self.line += 1;
        true
    }
}

#[derive(Default)]
pub struct Spu {
    voices: [Option<Voice>; 24],
    loaded: Option<Bank>,
    banks: [Option<Bank>; 16],
    /// Loaded early, for later.
    kept: [Option<Bank>; 4],
    tune: Option<Tune>,
    /// Plays once the piece before it is out.
    next: Option<Tune>,
    volume: Option<i32>,
    mono: bool,
    paused: bool,
}
impl Spu {
    /// `part` 0: the effects, 1: the music. `data` is what the program sends along.
    pub fn ask(&mut self, part: u32, cmd: u32, data: &[u8], disc: &dyn Disc) -> Result<()> {
        let word = |k: usize| data.get(k * 2..k * 2 + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        let index = |k: usize| usize::from(word(k));
        let text = |at: usize| -> String {
            data.iter().skip(at).take_while(|b| **b != 0).map(|b| char::from(*b).to_ascii_lowercase()).collect()
        };
        match (part, cmd) {
            (0, 3 | 5) => {
                let name = text(0);
                let read = |kind| {
                    disc.read(&format!("{name}.{kind}")).with_context(|| format!("the disc has no {name}.{kind}"))
                };
                let new = Some(bank(&read("vh")?, read("vb")?));
                if cmd == 3 {
                    self.loaded = new;
                } else if let Some(to) = self.kept.get_mut(index(10)) {
                    *to = new;
                }
            }
            (0, 4) => self.set(index(0), self.loaded.clone()),
            (0, 6) => self.set(index(0) + 3, self.kept.get(index(0)).cloned().flatten()),
            (0, 7) => self.set(index(0), self.banks.get(index(1)).cloned().flatten()),
            (0, 8) => self.voices = Default::default(),
            // (every number here is the voice's, of the chip's first half)
            (0, 262) => {
                if let Some(v) = self.voices.get_mut(index(2)) {
                    *v = None;
                }
            }
            (0, 263) => {
                let tone = self.banks.get(index(2)).and_then(|b| b.as_ref()?.get(index(3) * 16 + index(4))?.clone());
                if let (Some(v), Some(Tone { data, from, center })) = (self.voices.get_mut(index(1)), tone) {
                    let pitch = 4096. * 2_f32.powf(((i32::from(word(5)) - 2) * 128 - center) as f32 / 1536.);
                    *v = Some(Voice {
                        data,
                        sound: Sound::default(),
                        next: from,
                        back: from,
                        ends: false,
                        at: 28 << 12,
                        pitch: pitch.min(16383.) as u32,
                        gain: [6, 7].map(|k| f32::from((word(k) << 1) as i16) / 2. / FULL),
                    });
                }
            }
            (1, 6) => {
                let new = i32::from(word(0));
                self.volume = Some(new);
                for t in self.tune.iter_mut().flat_map(|t| &mut t.versions).filter(|t| t.volume != 0) {
                    t.volume = new;
                }
            }
            (1, 7) => self.mono = word(0) == 1,
            (1, 258) => {
                let (how, time) = (word(0), i32::from(word(2)).max(1));
                let time = if how & 2 != 0 { time } else { 30 };
                self.next = Some(Tune {
                    name: text(12),
                    number: word(1).into(),
                    tracks: word(3).into(),
                    blocks: word(4).into(),
                    fades: (how & 0x20 != 0).then_some(word(5).into()),
                    looped: how & 4 != 0,
                    first_time: time,
                    ..Default::default()
                });
                self.stop(20);
            }
            (1, 259) => {
                self.next = None;
                self.stop(if word(0) & 8 != 0 { word(1).into() } else { 30 });
            }
            (1, 260) => self.paused = word(0) != 0,
            (1, 261) => {
                if let Some(t) = &mut self.tune {
                    // (the piece begins again with it, if that comes first)
                    t.number = word(0).into();
                    t.change = Some((i32::from(word(1)).max(1), 3));
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn set(&mut self, at: usize, bank: Option<Bank>) {
        if let Some(to) = self.banks.get_mut(at) {
            *to = bank;
        }
    }
    fn stop(&mut self, time: i32) {
        if let Some(t) = &mut self.tune
            && !t.stops
        {
            (t.stops, t.time) = (true, time.max(1));
            t.turn(-1);
        }
    }

    /// Once a picture: the music's volumes.
    pub fn beat(&mut self, disc: &dyn Disc) {
        let loud = self.volume.unwrap_or(LOUD);
        if let Some(t) = &mut self.tune
            && !self.paused
        {
            for v in t.versions.iter_mut().filter(|v| v.on) {
                v.volume = (v.volume + v.turns * (loud / t.time).max(1)).clamp(0, loud);
                v.on = v.turns >= 0 || v.volume > 0;
            }
            if t.versions.iter().all(|v| !v.on) {
                if t.looped && !t.stops {
                    t.begin(loud, disc);
                } else {
                    self.tune = None;
                }
            }
        }
        if self.tune.is_none()
            && let Some(mut t) = self.next.take()
        {
            t.begin(loud, disc);
            self.tune = Some(t);
        }
    }

    /// Adds the next frames, `rate` of them a second.
    pub fn mix(&mut self, rate: u32, disc: &dyn Disc, out: &mut [[f32; 2]]) {
        let turned = |pitch: u32| pitch * RATE / rate.max(1);
        for voice in &mut self.voices {
            let Some(v) = voice else { continue };
            let step = turned(v.pitch);
            let over = out.iter_mut().any(|frame| {
                while v.at >= 28 << 12 {
                    v.at -= 28 << 12;
                    if v.block().is_none() {
                        return true;
                    }
                }
                let s = v.sound.at(v.at);
                (0..2).for_each(|side| frame[side] += s * v.gain[side]);
                v.at += step;
                false
            });
            if over {
                *voice = None;
            }
        }
        let Some(t) = &mut self.tune else { return };
        if self.paused {
            return;
        }
        for frame in out {
            while t.at >= 28 << 12 {
                t.at -= 28 << 12;
                if !t.line(self.volume.unwrap_or(LOUD), disc) {
                    self.tune = None;
                    return;
                }
            }
            for v in t.versions.iter().filter(|v| v.on) {
                let [right, left] = [0, 1].map(|k| v.sound[k].at(t.at) * v.volume as f32 / FULL);
                let both = if self.mono { [left + right; 2] } else { [left, right] };
                (0..2).for_each(|side| frame[side] += both[side]);
            }
            t.at += turned(PITCH);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two versions, a block of each in turn: every sample of a block is its number.
    struct Files;
    impl Disc for Files {
        fn part(&self, _: &str, from: u64, len: u32) -> Option<Vec<u8>> {
            let n = (from / 0x10000) as u8 + 1;
            Some((0..len).map(|i| if i % 16 < 2 { 0 } else { (n & 7) * 0x11 }).collect())
        }
        fn read(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
    }
    fn heard(s: &mut Spu, frames: usize) -> f32 {
        let mut out = vec![[0.; 2]; frames];
        s.mix(44_109, &Files, &mut out);
        out[frames - 1][0] * 8.
    }

    #[test]
    fn music_loops_and_changes_its_version() {
        let mut s = Spu::default();
        let block = BLOCK / 16 * 28;
        s.ask(1, 258, &[4, 0, 0, 0, 0, 0, 2, 0, 3, 0, 0, 0, b'a', 0], &Files).unwrap();
        s.beat(&Files);
        assert_eq!(heard(&mut s, 1000).round(), 1.);
        assert_eq!(heard(&mut s, block).round(), 3.);
        assert_eq!(heard(&mut s, 2 * block).round(), 1.);
        s.ask(1, 261, &[1, 0, 1, 0], &Files).unwrap();
        // it begins again with the other one before the change is due
        assert_eq!(heard(&mut s, 3 * block).round(), 2.);
        s.ask(1, 261, &[0, 0, 1, 0], &Files).unwrap();
        s.tune.as_mut().unwrap().blocks = 9;
        heard(&mut s, 3 * block);
        (0..2).for_each(|_| s.beat(&Files));
        assert_eq!(heard(&mut s, 1000).round(), 7.);
        s.ask(1, 259, &[12, 0, 1, 0], &Files).unwrap();
        s.beat(&Files);
        assert_eq!(heard(&mut s, 1000), 0.);
    }
}
