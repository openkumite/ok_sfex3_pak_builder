//! Up to four computers in a room: all run the same console from everybody's pads. Here is how they find each other, and
//! how a pad fits through a room.
use crate::card::Card;
use kumite_sdk::{self as sdk, Input, Key, Room};

pub const START: u16 = 0x800;
const SELECT: u16 = 0x100;
const CROSS: u16 = 0x40;
const TRIANGLE: u16 = 0x10;
const UP: u16 = 0x1000;
const RIGHT: u16 = 0x2000;
const DOWN: u16 = 0x4000;
const LEFT: u16 = 0x8000;
/// The six attacks.
const ATTACKS: [u16; 6] = [0x80, 0x10, 8, 0x40, 0x20, 2];

/// What of the buttons a room carries: 9 bits of a pad are 9 directions times these 56, which are all that the game has
/// a use for.
const HELD: [u16; 56] = held();
const fn held() -> [u16; 56] {
    let mut all = [0; 56];
    (all[1], all[2], all[3]) = (START, SELECT, 0xfa);
    let mut n = 4;
    let mut many = 1;
    while many <= 4 {
        let mut set = 1u32;
        while set < 63 && n < all.len() {
            if set.count_ones() == many {
                let mut k = 0;
                while k < ATTACKS.len() {
                    if set >> k & 1 == 1 {
                        all[n] |= ATTACKS[k];
                    }
                    k += 1;
                }
                n += 1;
            }
            set += 1;
        }
        many += 1;
    }
    all
}
/// A pad for a room, and the pad all get from it.
pub fn pack(pad: u16) -> u16 {
    let axis = |less, more| 1 + u16::from(pad & more != 0) - u16::from(pad & less != 0);
    // START goes before all, and of too many attacks as many as there is a number for
    let pad_ = [START, SELECT].into_iter().find(|b| pad & b != 0).unwrap_or(pad & 0xfa);
    let fits = (0..HELD.len()).filter(|k| HELD[*k] & !pad_ == 0);
    let best = fits.max_by_key(|k| HELD[*k].count_ones()).unwrap_or(0);
    best as u16 * 9 + axis(UP, DOWN) * 3 + axis(LEFT, RIGHT)
}
pub fn unpack(number: u16) -> u16 {
    let ways = number % 9;
    let held = HELD.get(usize::from(number / 9)).copied().unwrap_or(0);
    held | [UP, 0, DOWN][usize::from(ways / 3)] | [LEFT, 0, RIGHT][usize::from(ways % 3)]
}

/// The host's setup: how many play, and the memory card all of them use, if it is small enough.
fn setup(players: u8, card: &Card) -> String {
    let data = squeeze(&card.save());
    let data = if data.len() > 15_900 { vec![] } else { data };
    let card: String = data.iter().map(|b| format!("{b:02x}")).collect();
    format!("sfex3 1 {players} {card}")
}
pub fn understood(setup: &str) -> Option<(u8, Card)> {
    let mut parts = setup.strip_prefix("sfex3 1 ")?.split(' ');
    let players = parts.next()?.parse().ok().filter(|n| (2..=4).contains(n))?;
    let digits = parts.next()?.as_bytes();
    let byte = |d: &[u8]| u8::from_str_radix(std::str::from_utf8(d).ok()?, 16).ok();
    let data: Vec<u8> = digits.chunks(2).map(byte).collect::<Option<_>>()?;
    Some((players, Card::load(&spread(&data)?)))
}
/// Runs of zeros, which a card is full of, as a zero and how many.
fn squeeze(data: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let mut rest = data;
    while let Some(first) = rest.first() {
        let zeros = rest.iter().take(255).take_while(|b| **b == 0).count();
        out.push(*first);
        if zeros > 0 {
            out.push(zeros as u8);
        }
        rest = &rest[zeros.max(1)..];
    }
    out
}
fn spread(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut rest = data.iter();
    while let Some(b) = rest.next() {
        let many = if *b == 0 { usize::from(*rest.next()?) } else { 1 };
        out.resize(out.len() + many, *b);
    }
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The page is not there.
    Closed,
    Setup,
    Waiting,
    Playing,
}
const ROWS: usize = 5;
const LINK: usize = 0;
const PLAYERS: usize = 1;
const CODE: usize = 2;
const SERVER: usize = 3;
const GO: usize = 4;
/// Ticks in which a second press leaves a room.
const LEAVE: u8 = 150;
const SAVE: &str = "multiplayer";

/// A line of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub left: String,
    pub right: String,
    pub chosen: bool,
    /// Which character of the right part is being changed.
    pub digit: Option<usize>,
}

pub struct Network {
    pub phase: Phase,
    row: usize,
    join: bool,
    pub players: u8,
    code: [u8; 5],
    /// The server's address and its port, a digit each, unless a name was typed.
    server: [u8; 17],
    typed: String,
    digit: Option<usize>,
    connected: u8,
    pub seat: usize,
    note: String,
    last: u16,
    /// Ticks without the others' pads, and those left for a second press.
    stalled: u16,
    leaving: u8,
}

/// What a tick brings.
pub enum News {
    None,
    /// Everybody is there: a new console with this card.
    Begin(Card),
    /// The room is gone: one's own console again.
    Left,
}

impl Default for Network {
    fn default() -> Self {
        let mut n = Self {
            phase: Phase::Closed,
            row: 0,
            join: false,
            players: 2,
            code: [0; 5],
            server: [1, 2, 7, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 3, 5, 3, 6],
            typed: String::new(),
            digit: None,
            connected: 0,
            seat: 0,
            note: String::new(),
            last: !0,
            stalled: 0,
            leaving: 0,
        };
        if let Some(saved) = sdk::saved(SAVE) {
            n.load(&saved);
        }
        n
    }
}
impl Network {
    /// 5 digits, 17 digits and what was typed.
    fn load(&mut self, saved: &[u8]) {
        if let Some((digits, typed)) = saved.split_at_checked(22)
            && digits.iter().all(|d| *d < 10)
        {
            self.code.copy_from_slice(&digits[..5]);
            self.server.copy_from_slice(&digits[5..]);
            self.typed = String::from_utf8_lossy(typed).into_owned();
        }
    }
    pub fn open(&mut self, note: &str) {
        self.phase = Phase::Setup;
        self.note = note.into();
        (self.last, self.stalled, self.leaving) = (!0, 0, 0);
        if !self.join && note.is_empty() {
            self.new_code();
        }
    }
    fn new_code(&mut self) {
        let mut n = sdk::random();
        for d in &mut self.code {
            (*d, n) = ((n % 10) as u8, n / 10);
        }
    }
    fn edit(&mut self, digit: Option<usize>) {
        self.digit = digit;
        sdk::typing(digit.is_some() && self.row == SERVER);
    }
    fn server(&self) -> String {
        if !self.typed.is_empty() {
            return self.typed.clone();
        }
        let all: String = self.server.iter().map(|d| char::from(b'0' + d)).collect();
        format!("{}.{}.{}.{}:{}", &all[..3], &all[3..6], &all[6..9], &all[9..12], &all[12..])
    }
    fn address(&self) -> Option<String> {
        if !self.typed.is_empty() {
            let whole = self.typed.contains("://");
            return Some(if whole { self.typed.clone() } else { format!("ws://{}", self.typed) });
        }
        let number = |d: &[u8]| d.iter().fold(0u32, |n, d| n * 10 + u32::from(*d));
        let host: Vec<_> = self.server[..12].chunks(3).map(number).collect();
        let port = number(&self.server[12..]);
        let good = host.iter().all(|n| *n < 256) && (1..65536).contains(&port);
        good.then(|| format!("ws://{}.{}.{}.{}:{port}", host[0], host[1], host[2], host[3]))
    }
    fn code(&self) -> String {
        self.code.iter().map(|d| char::from(b'0' + d)).collect()
    }

    /// A tick of the page and of the way into the room. `pad`: what is held here.
    pub fn tick(&mut self, input: &Input, pad: u16, card: impl FnOnce() -> Card) -> News {
        let pressed = pad & !self.last;
        self.last = pad;
        let back = input.keys.iter().any(|k| k.1 == Key::Back) || pressed & TRIANGLE != 0;
        match self.phase {
            Phase::Setup => {
                self.setting(pressed, back, input, card);
                News::None
            }
            Phase::Waiting if back => {
                sdk::room_leave();
                self.open(" ");
                News::None
            }
            Phase::Waiting => match sdk::room() {
                Room::Waiting { connected } => {
                    self.connected = connected;
                    News::None
                }
                Room::Playing { seat, setup } => match understood(&setup) {
                    Some((players, card)) if seat < players => {
                        (self.players, self.seat) = (players, seat.into());
                        self.phase = Phase::Playing;
                        (self.stalled, self.leaving) = (0, 0);
                        News::Begin(card)
                    }
                    _ => {
                        sdk::room_leave();
                        self.open("The room is for another version");
                        News::None
                    }
                },
                Room::Failed(why) => {
                    sdk::room_leave();
                    self.open(&why);
                    News::None
                }
            },
            Phase::Closed | Phase::Playing => News::None,
        }
    }
    fn setting(&mut self, pressed: u16, back: bool, input: &Input, card: impl FnOnce() -> Card) {
        let axis = |less, more| i32::from(pressed & more != 0) - i32::from(pressed & less != 0);
        let (across, down) = (axis(LEFT, RIGHT), axis(UP, DOWN));
        let turn = |v: usize, by: i32, of: usize| (v as i32 + by).rem_euclid(of as i32) as usize;
        let chosen = pressed & (CROSS | START) != 0;
        if let Some(n) = self.digit {
            for c in input.text.chars().filter(|_| self.row == SERVER) {
                if c == '\u{8}' {
                    self.typed.pop();
                } else if c.is_ascii_graphic() && self.typed.len() < 100 {
                    self.typed.push(c);
                }
            }
            let digits = if self.row == CODE { &mut self.code[..] } else { &mut self.server[..] };
            if down != 0 {
                // up counts up, and a digit takes the place of a typed name
                digits[n] = turn(digits[n].into(), -down, 10) as u8;
                if self.row == SERVER {
                    self.typed.clear();
                }
            }
            let next = turn(n, across, digits.len());
            self.edit((!back && !chosen).then_some(next));
        } else if back {
            self.phase = Phase::Closed;
        } else if down != 0 {
            self.row = turn(self.row, down, ROWS);
        } else if chosen && self.row == GO {
            self.enter(card);
        } else if chosen && self.row >= CODE {
            self.edit(Some(0));
        } else if across != 0 || chosen {
            if self.row == LINK {
                self.join = !self.join;
                if !self.join {
                    self.new_code();
                }
            } else if self.row == PLAYERS {
                let by = if across == 0 { 1 } else { across };
                self.players = 2 + turn(usize::from(self.players) - 2, by, 3) as u8;
            }
        }
    }
    fn enter(&mut self, card: impl FnOnce() -> Card) {
        self.note.clear();
        let Some(address) = self.address() else {
            self.note = "This is no server address".into();
            return;
        };
        sdk::save(SAVE, &[&self.code[..], &self.server, self.typed.as_bytes()].concat());
        if sdk::room_open(!self.join, &self.code(), Some(&address), self.players, &setup(self.players, &card())) {
            (self.phase, self.connected) = (Phase::Waiting, 0);
        } else {
            self.note = "The room cannot be opened".into();
        }
    }

    /// Everybody's pads for a beat; none while they are on their way. `hash`: of what all must have alike.
    pub fn advance(&mut self, input: &Input, pad: u16, hash: u32) -> Result<Option<[Option<u16>; 4]>, News> {
        self.leaving = self.leaving.saturating_sub(1);
        if input.keys.iter().any(|k| k.1 == Key::Back) {
            if self.leaving > 0 {
                sdk::room_leave();
                self.open(" ");
                return Err(News::Left);
            }
            self.leaving = LEAVE;
        }
        if let Room::Failed(why) = sdk::room() {
            sdk::room_leave();
            self.open(&why);
            return Err(News::Left);
        }
        let pads = sdk::room_advance(pack(pad), hash);
        self.stalled = if pads.is_some() { 0 } else { self.stalled.saturating_add(1) };
        let there = |k: usize| k < usize::from(self.players);
        Ok(pads.map(|all| std::array::from_fn(|k| there(k).then(|| unpack(all[k])))))
    }
    /// What is to be read over the picture: a page of rows, or a line.
    pub fn lines(&self) -> Vec<Line> {
        let line =
            |left: &str, right: &str| Line { left: left.into(), right: right.into(), chosen: false, digit: None };
        match self.phase {
            Phase::Closed => vec![],
            Phase::Setup => {
                let digit = self.digit.filter(|_| self.row == CODE || self.typed.is_empty());
                let mut all = vec![
                    line("Link", if self.join { "Join a room" } else { "Open a new room" }),
                    line("Players", &self.players.to_string()),
                    line("Room code", &self.code()),
                    line("Server", &self.server()),
                    line(if self.join { "Join" } else { "Open" }, ""),
                    line(self.note.trim(), ""),
                ];
                all[self.row].chosen = true;
                all[self.row].digit = digit.map(|n| if self.row == SERVER { n + (n / 3).min(4) } else { n });
                all
            }
            Phase::Waiting => {
                let there = format!("{} of {}", self.connected.max(1), self.players);
                let mut all =
                    vec![line("Waiting for the others", ""), line("Room code", &self.code()), line("There", &there)];
                all[0].chosen = true;
                all
            }
            Phase::Playing if self.leaving > 0 => vec![line("Once more to leave the room", "")],
            Phase::Playing if self.stalled > 45 => vec![line("Waiting for the others", "")],
            Phase::Playing => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pad_goes_through_a_room() {
        for ways in [0, UP, DOWN, LEFT, RIGHT, UP | LEFT, UP | RIGHT, DOWN | LEFT, DOWN | RIGHT] {
            for set in 0..64u32 {
                let held = (0..6).filter(|k| set >> k & 1 == 1).fold(0, |all, k| all | ATTACKS[k]);
                let got = pack(held | ways);
                assert!(got < 512);
                let got = unpack(got);
                assert_eq!(got & 0xf000, ways);
                assert_eq!(got & !(held | ways), 0, "nothing that is not held");
                assert!(
                    got == held | ways || set.count_ones() > 3 && (got & 0xfff).count_ones() > 2,
                    "{set:b} {got:x}"
                );
            }
            for one in [START, SELECT] {
                assert_eq!(unpack(pack(one | ways)), one | ways);
            }
        }
        assert_eq!(unpack(pack(LEFT | RIGHT | UP | CROSS)), UP | CROSS, "both ways are none");
        assert!((0..=u16::MAX).all(|n| pack(n) < 512));
    }

    #[test]
    fn the_hosts_card_reaches_the_others() {
        let file = [[1; 40], [0; 40]].concat().repeat(20);
        let one = [&(5u64 | (file.len() as u64) << 16).to_le_bytes()[..], b"/save", &file].concat();
        let (players, card) = understood(&setup(3, &Card::load(&one))).unwrap();
        assert_eq!((players, card.save()), (3, one));
        let large: Vec<u8> = (0..40_000u32).map(|n| (n % 251) as u8).collect();
        let large = [&(5u64 | (large.len() as u64) << 16).to_le_bytes()[..], b"/save", &large].concat();
        let sent = setup(2, &Card::load(&large));
        assert!(sent.len() < 32_000 && understood(&sent).unwrap().1.save().is_empty(), "too large: none");
        for bad in ["", "sfex3 1 ", "sfex3 1 5 ", "sfex3 1 2 0", "sfex3 1 2 zz", "sfex3 1 2 00", "sfex3 2 2 "] {
            assert!(understood(bad).is_none(), "{bad}");
        }
    }
}
