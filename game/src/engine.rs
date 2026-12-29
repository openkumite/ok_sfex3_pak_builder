//! The engine's side: shows the pictures, plays the sound, and gives the program the players' pads and a memory card.
use crate::{
    card::Card,
    console::{Console, Disc, SEEN},
    network::{Line, Network, News, Phase, START},
    picture::{LETTER, Letters, Picture},
};
use anyhow::{Context, Result, ensure};
use kumite_sdk::{
    self as sdk, Game, Input, Key, TouchButton, TouchPlace, button,
    console::{ConsolePass, GsDraw},
};

/// The disc's files in the pak.
struct Files;
impl Disc for Files {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        sdk::file(&format!("assets/disc/{name}"))
    }
    fn part(&self, name: &str, from: u64, len: u32) -> Option<Vec<u8>> {
        sdk::file_part(&format!("assets/disc/{name}"), from, len)
    }
}
fn read(name: &str) -> Result<Vec<u8>> {
    sdk::file(&format!("assets/{name}")).with_context(|| format!("the pak has no {name}, please build it again"))
}

/// The console's buttons of the engine's pad. Its two extra keys are the heavy punch and kick.
fn buttons(p: u16) -> u16 {
    const START: u16 = 0x800;
    let [square, triangle, cross, circle] = button::ATTACKS;
    let [l1, l2, r1, r2] = button::SHOULDERS;
    let all = [
        (l2, 1),
        (r2 | button::TAG, 2),
        (l1, 4),
        (r1 | button::TARGET, 8),
        (triangle, 0x10),
        (circle, 0x20),
        (cross, 0x40),
        (square, 0x80),
        (button::START, START),
        (button::UP, 0x1000),
        (button::RIGHT, 0x2000),
        (button::DOWN, 0x4000),
        (button::LEFT, 0x8000),
    ];
    let held = all.into_iter().filter(|(b, _)| p & b != 0).fold(0, |all, (_, b)| all | b);
    // Select: the engine's pad has none, and the game uses neither L1 nor L2
    if held & 5 == 5 { held & !5 | 0x100 } else { held }
}

/// Outside of fights Circle confirms, too, on a pad that never had a Cross: its player gave that something else to do.
fn confirming(p: u16, crossed: &mut bool) -> u16 {
    *crossed |= p & 0x40 != 0;
    if p & 0x20 != 0 && !*crossed { p | 0x40 } else { p }
}

/// The on-screen pad has the heavy punch and kick as well.
fn touch_buttons() -> Vec<TouchButton> {
    [(TouchPlace::TopRight, "R1", PadButton::R1), (TouchPlace::BottomRight, "R2", PadButton::R2)]
        .map(|(place, label, b)| TouchButton { place, label: label.into(), buttons: 1 << b as u16 })
        .into()
}
/// Those of the pad's buttons that are named here, by their place in `TouchButton::buttons`.
#[derive(Clone, Copy)]
enum PadButton {
    R1 = 5,
    R2 = 7,
}

/// Where the program keeps what it is doing.
mod state {
    pub const MODE: u32 = 0xe5_9300;
    pub const PAUSED: u32 = 0x4e_5381;
    /// The first menu is open.
    pub const MENU: u32 = 0x30_8607;
    pub const FIGHTERS: u32 = 0xc1_9e90;
    pub const FIGHTER: u32 = 0x35b0;
    /// Of the chances.
    pub const SEEDS: u32 = 0x4e_5428;
}
#[derive(Clone, Copy)]
struct State<'a>(&'a Console);
impl State<'_> {
    fn at(self, offset: u32) -> u8 {
        self.0.ee.u8(state::MODE + offset)
    }
    /// Past the title.
    fn plays(self) -> bool {
        self.at(0) == 3
    }
    fn fights(self) -> bool {
        self.plays() && self.at(2) == 5 && self.0.ee.u8(state::PAUSED) == 0
    }
    fn menu(self) -> bool {
        self.plays() || self.0.ee.u8(state::MENU) != 0
    }
    /// What all computers of a room must have alike.
    fn hash(self) -> u32 {
        let ee = &self.0.ee;
        let parts = (0..4).map(|n| state::FIGHTERS + n * state::FIGHTER);
        let parts = parts.flat_map(|at| [(at, 0x60), (at + 0x3570, 0x20)]);
        let all = parts.chain([(state::MODE, 0x1c0), (state::SEEDS, 8)]);
        let mix = |h: u32, word: &[u8]| {
            (h ^ word.iter().fold(0, |w, b| w << 8 | u32::from(*b))).wrapping_mul(16_777_619).rotate_left(5)
        };
        all.fold(0, |h, (at, len)| ee.bytes(at, len).chunks(4).fold(h, mix))
    }
    /// Player 2 is someone at this computer.
    fn two(self) -> bool {
        let chosen =
            self.plays() && [self.at(2), self.at(3)] != [0, 1] && self.at(0x188) & 0x80 != 0 && self.at(0x198) == 1;
        // tag, dramatic, team battle and the modes for up to four, free for all among them; then the row of the menu
        chosen
            && match (self.at(0x199), self.at(0x19a)) {
                (0, row) => row != 1,
                (1, row) => row == 2,
                (2, row) => row == 0,
                // ("1P COM x 2 vs COM" and "1P COM vs COM x 2" are for one)
                (_, dramatic) => dramatic == 0 || ![0, 6].contains(&self.at(0x19b)),
            }
    }
}

const CARD: &str = "card";
const TOO_OLD: &str = "this OpenKumite is too old for the game, which needs 0.13.6 or newer";

struct Fighter {
    program: Vec<u8>,
    list: Vec<u8>,
    console: Console,
    pass: ConsolePass,
    stream: sdk::Stream,
    /// The textures of what is on the screen live as long as it.
    shown: Option<Picture>,
    /// Pads 3 and 4 are there from their first press on.
    joined: [bool; 2],
    /// Which pads had a Cross.
    crossed: [bool; 4],
    shakes: [[u8; 2]; 4],
    shared: bool,
    /// Beats since the last picture, and how many there were before each of the last ones.
    beats: usize,
    before: [usize; 4],
    /// Beats left of the press that pauses a fight nobody looks at.
    pause: u8,
    network: Network,
    letters: Option<Letters>,
    /// What was written over the last picture.
    lines: Vec<Line>,
    /// Buttons still held from the network's page.
    quiet: u16,
    /// Beats of a new console on its way to the first menu.
    starting: Option<u32>,
}
impl Fighter {
    fn open() -> Result<Self> {
        // the program mixes the music and the effects itself
        sdk::levels(1., 1., false, (1., 0));
        sdk::touch_pad(touch_buttons());
        let (program, list) = (read("disc/SLUS_201.30")?, read("translated.bin")?);
        let console = Self::console(&program, &list, Self::own_card())?;
        Ok(Self {
            program,
            list,
            console,
            pass: ConsolePass::new([1; 2]),
            stream: sdk::stream(&[]),
            shown: None,
            joined: [false; 2],
            crossed: [false; 4],
            shakes: [[0; 2]; 4],
            shared: false,
            beats: 0,
            before: [0; 4],
            pause: 0,
            network: Network::default(),
            letters: None,
            lines: vec![],
            quiet: 0,
            starting: None,
        })
    }
    fn console(program: &[u8], list: &[u8], card: Card) -> Result<Console> {
        let mut c = Console::new(program, Box::new(Files))?;
        c.fast(list)?;
        c.machine.card = card;
        Ok(c)
    }
    fn own_card() -> Card {
        sdk::saved(CARD).map_or_else(Card::default, |c| Card::load(&c))
    }
    /// A new console, which goes to the first menu by itself.
    fn restart(&mut self, card: Card) -> Result<()> {
        self.console = Self::console(&self.program, &self.list, card)?;
        self.starting = Some(0);
        self.pause = 0;
        Ok(())
    }
    /// Unseen beats with START pressed again and again, the same ones on every computer. Whether it is there.
    fn start(&mut self, mut beats: u32) -> Result<bool> {
        for _ in 0..8 {
            if State(&self.console).menu() || beats > 3000 {
                self.starting = None;
                return Ok(true);
            }
            let press = if beats % 24 < 4 { START } else { 0 };
            self.console.beat([Some(press), Some(0), None, None], true)?;
            beats += 1;
        }
        self.starting = Some(beats);
        Ok(false)
    }
    fn tick(&mut self, input: &Input) -> Result<()> {
        if let Some(beats) = self.starting
            && !self.start(beats)?
        {
            return Ok(());
        }
        if self.network.phase == Phase::Playing {
            return self.together(input);
        }
        let paged = self.network.phase != Phase::Closed;
        if !paged && input.keys.iter().any(|(_, k)| *k == Key::Back) {
            if !State(&self.console).plays() {
                sdk::exit("");
                return Ok(());
            }
            // the console's reset button; the memory card stays in
            let card = std::mem::take(&mut self.console.machine.card);
            self.console = Self::console(&self.program, &self.list, card)?;
        }
        if input.blurred && State(&self.console).fights() {
            self.pause = 4;
        }
        let mut pads = input.pads.map(buttons);
        if !State(&self.console).fights() {
            for (pad, crossed) in pads.iter_mut().zip(&mut self.crossed) {
                *pad = confirming(*pad, crossed);
            }
        }
        if paged {
            // the menu behind the page stays as it is
            let all = pads.iter().fold(0, |all, p| all | p);
            let card = &self.console.machine.card;
            if let News::Begin(card) = self.network.tick(input, all, || Card::load(&card.save())) {
                self.restart(card)?;
                self.share(false);
                return Ok(());
            }
            (pads, self.quiet) = ([0; 4], all);
        } else {
            // what closed the page is no press for the menu
            self.quiet &= pads.iter().fold(0, |all, p| all | p);
            pads = pads.map(|p| p & !self.quiet);
        }
        if self.pause > 0 {
            self.pause -= 1;
            pads[0] |= START;
        }
        for (joined, pad) in self.joined.iter_mut().zip(&pads[2..]) {
            *joined |= *pad != 0;
        }
        let there = [true, true, self.joined[0], self.joined[1]];
        self.beat(std::array::from_fn(|p| there[p].then_some(pads[p])))?;

        let machine = &mut self.console.machine;
        if std::mem::take(&mut machine.royal.network) {
            self.network.open("");
        }
        if std::mem::take(&mut machine.card.changed) {
            ensure!(sdk::save(CARD, &machine.card.save()), "cannot keep the memory card");
        }
        self.share(State(&self.console).two());
        Ok(())
    }
    /// A tick in a room: a beat as soon as everybody's pads are there.
    fn together(&mut self, input: &Input) -> Result<()> {
        let mut pad = input.pads.iter().fold(0, |all, p| all | buttons(*p));
        if !State(&self.console).fights() {
            pad = confirming(pad, &mut self.crossed[0]);
        }
        match self.network.advance(input, pad, State(&self.console).hash()) {
            Ok(Some(pads)) => {
                self.beat(pads)?;
                // nobody's own card is written to, and there is no room within a room
                self.console.machine.card.changed = false;
                self.console.machine.royal.network = false;
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(_) => self.restart(Self::own_card()),
        }
    }
    fn share(&mut self, two: bool) {
        if two != self.shared {
            self.shared = two;
            sdk::share_keyboard(two);
        }
    }
    /// A sixtieth of a second of the console, with its sound.
    fn beat(&mut self, pads: [Option<u16>; 4]) -> Result<()> {
        // an engine that is behind runs as many beats before each picture: all but the last ones stay unseen
        self.beats += 1;
        let dark = self.before.iter().all(|n| self.beats + SEEN <= *n);
        self.console.beat(pads, dark)?;

        let mut sound = vec![[0.; 2]; self.stream.wanted.min(9600) as usize];
        self.console.sound(self.stream.rate.max(1), &mut sound);
        self.stream = sdk::stream(sound.as_flattened());

        // in a room only one of them is here
        let own = (self.network.phase == Phase::Playing).then_some(self.network.seat);
        let machine = &self.console.machine;
        for (player, (now, was)) in machine.shakes.iter().zip(&mut self.shakes).enumerate() {
            if now != was {
                *was = *now;
                if own.is_none_or(|own| own == player) {
                    let player = if own.is_some() { 0 } else { player as u8 };
                    sdk::rumble(player, f32::from(now[1]) / 255., f32::from(now[0].min(1)));
                }
            }
        }
        Ok(())
    }
    fn draw(&mut self, size: [f32; 2]) -> Result<()> {
        let resized = self.pass.size().map(|v| v as f32) != size;
        self.pass.resize(size[0] as u32, size[1] as u32);
        self.before.rotate_left(1);
        self.before[3] = std::mem::take(&mut self.beats);
        let new = self.console.picture()?;
        let lines = self.network.lines();
        if new.is_none() && !resized && lines == self.lines {
            return Ok(());
        }
        let Some(plain) = new.or_else(|| self.shown.take()) else { return Ok(()) };
        if self.letters.is_none() && State(&self.console).menu() {
            self.letters = Letters::of(&plain);
        }
        let paged = self.letters.as_ref().filter(|_| !lines.is_empty()).map(|letters| {
            let mut picture = plain.clone();
            page(&mut picture, letters, &lines, self.network.phase);
            picture
        });
        let picture = paged.as_ref().unwrap_or(&plain);
        self.lines = lines;
        // 4:3 in the middle
        let part = [(size[1] * 4. / 3. / size[0]).min(1.), (size[0] * 0.75 / size[1]).min(1.)];
        let mut vertices = picture.vertices.clone();
        for v in &mut vertices {
            v.pos[0] *= part[0];
            v.pos[1] *= part[1];
        }
        // the engine cuts in pixels, and `size` is in points
        let screen = size.map(|v| v * sdk::scale());
        let draws = picture.draws.iter().map(|d| {
            let texture = match &d.texture {
                Some(t) => {
                    let [w, h] = t.size.map(|v| v as u32);
                    let made = t.made.get_or_init(|| {
                        let rgba: Vec<u8> = t.rgba.iter().flat_map(|p| p.to_le_bytes()).collect();
                        self.pass.gs_texture(w, h, &rgba)
                    });
                    Some(made.as_ref().context(TOO_OLD)?.id())
                }
                None => None,
            };
            Ok(GsDraw { texture, scissor: Some(cut(d.scissor.unwrap_or([0., 0., 1., 1.]), part, screen)), ..d.draw })
        });
        let draws = draws.collect::<Result<_>>()?;
        ensure!(self.pass.frame_gs(&vertices, &picture.indices, draws, [0.; 3]), TOO_OLD);
        // (its textures are those of the plain one)
        self.shown = Some(plain);
        Ok(())
    }
}

/// The network's page, in the look of the program's own menus.
fn page(picture: &mut Picture, letters: &Letters, lines: &[Line], phase: Phase) {
    const CHOSEN: [u8; 4] = [150, 76, 28, 128];
    let width = |text: &str| text.chars().count() as f32 * LETTER;
    if phase == Phase::Playing {
        for l in lines {
            let w = width(&l.left);
            picture.stone(letters, [304. - w / 2., 316., w + 32., 36.]);
            picture.write(letters, [320. - w / 2., 324.], &l.left, [128; 4], None);
        }
        return;
    }
    let [left, top, wide, high] = [60., 56., 520., 72. + lines.len() as f32 * 30.];
    picture.stone(letters, [left, top, wide, high]);
    let title = "Network mode";
    picture.write(letters, [320. - width(title) / 2., top + 16.], title, [128; 4], None);
    for (k, l) in lines.iter().enumerate() {
        let y = top + 56. + k as f32 * 30.;
        let color = if l.chosen { CHOSEN } else { [128; 4] };
        // (the end of a long address is what one is typing)
        let most = 21;
        let cut = l.right.chars().count().saturating_sub(most);
        let right: String = l.right.chars().skip(cut).collect();
        picture.write(letters, [left + 24., y], &l.left, color, None);
        picture.write(letters, [left + wide - 24. - width(&right), y], &right, color, l.digit);
    }
}

/// Where a part of the picture is on the screen, whose middle the picture fills as far as `part` says.
fn cut([l, t, r, b]: [f32; 4], part: [f32; 2], screen: [f32; 2]) -> [f32; 4] {
    let at = |v: f32, k: usize| ((v.clamp(0., 1.) - 0.5) * part[k] + 0.5) * screen[k];
    [at(l, 0), at(t, 1), at(r, 0), at(b, 1)]
}

struct App(Option<Fighter>);
impl App {
    fn run(&mut self, f: impl FnOnce(&mut Fighter) -> Result<()>) {
        if let Some(g) = &mut self.0
            && let Err(e) = f(g)
        {
            sdk::exit(&format!("Street Fighter EX3: {e:#}"));
            self.0 = None;
        }
    }
}
impl Game for App {
    fn new() -> Self {
        let mut app = Self(None);
        match Fighter::open() {
            Ok(g) => app.0 = Some(g),
            Err(e) => sdk::exit(&format!("Street Fighter EX3: {e:#}")),
        }
        app
    }
    fn tick(&mut self, input: &Input) {
        self.run(|g| g.tick(input))
    }
    fn draw(&mut self, size: [f32; 2]) {
        self.run(|g| g.draw(size))
    }
}
sdk::game!(App);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_picture_is_in_the_middle_of_the_screen() {
        // a tablet of 2560 x 1600 pixels
        let part = [5. / 6., 1.];
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.1);
        assert!(near(cut([0., 0., 1., 1.], part, [2560., 1600.]), [213.33, 0., 2346.67, 1600.]));
        assert!(near(cut([0.5, 0.25, 2., 0.75], part, [2560., 1600.]), [1280., 400., 2346.67, 1200.]));
    }

    #[test]
    fn circle_confirms_until_there_is_a_cross() {
        let mut crossed = false;
        let mut press = |p| confirming(p, &mut crossed);
        assert_eq!((press(0x20), press(0x1000), press(0x20)), (0x60, 0x1000, 0x60));
        assert_eq!((press(0x40), press(0x20)), (0x40, 0x20));
    }

    #[test]
    fn pads_have_the_consoles_buttons() {
        let [l1, l2, r1, _] = button::SHOULDERS;
        assert_eq!(buttons(button::UP | button::ATTACKS[2]), 0x1040);
        assert_eq!((buttons(r1), buttons(button::TARGET), buttons(button::TAG)), (8, 8, 2), "heavy punch, heavy kick");
        assert_eq!(buttons(l1 | l2 | button::LEFT), 0x8100, "Select");
    }
}
