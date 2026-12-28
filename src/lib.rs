//! The CLI and the installable module share this way from the disc to the pak.
use anyhow::{Context, Result, ensure};
use ok_converter_common::disc::Iso;
use ok_pak_common::builder::{Game, Input, InputKind, Job, Out, Pak, PakBuilder, Sources, Vfs};
use ok_sfex3_converter::Files;

const LOGIC: &[u8] = include_bytes!("../logic/sfex3.wasm");
const TITLE: &str = "Street Fighter EX3";
const PROGRAM: &str = "SLUS_201.30";

const fn number(text: &str) -> u32 {
    match u32::from_str_radix(text, 10) {
        Ok(n) => n,
        Err(_) => 0,
    }
}
/// Every version its own: a pak's logic has the disc's program translated in it, so OpenKumite must make the pak again
/// from the disc and not put a newer [`LOGIC`] in its place.
const DATA: u32 = number(env!("CARGO_PKG_VERSION_MAJOR")) * 1_000_000
    + number(env!("CARGO_PKG_VERSION_MINOR")) * 1000
    + number(env!("CARGO_PKG_VERSION_PATCH"));

pub const GAME: Game = Game {
    id: "sfex3",
    name: TITLE,
    version: env!("CARGO_PKG_VERSION"),
    data: DATA,
    stage: Some("ALPHA"),
    inputs: &[Input {
        id: "sfex3",
        name: TITLE,
        about: "PlayStation 2, USA (SLUS-20130). The original game: its own program, menus, modes and fights.",
        choose: "Choose the .cue with its .bin beside it, an .iso, a .chd, or a .zip or .7z of the disc.",
        required: true,
        kind: InputKind::Image,
        types: &[],
        bytes: 580_000_000,
        optional: &[],
    }],
};

pub struct Sfex3;

impl PakBuilder for Sfex3 {
    fn games(&self) -> &'static [Game] {
        &[GAME]
    }
    fn logic(&self) -> &'static [u8] {
        LOGIC
    }
    fn build(&self, game: &str, from: &Sources, job: &Job, out: &mut dyn Out) -> Result<()> {
        ensure!(game == GAME.id, "no game {game}");
        job.go()?;
        let disc = job.disc(from, game)?;
        let mut iso = Iso::open(disc.data()?)?;
        let files = Files::open(&mut iso)?;
        let (sector, size) = iso.find(PROGRAM).with_context(|| format!("the disc has no {PROGRAM}"))?;
        let program = iso.read_file(sector, size)?;
        (job.log)("[sfex3] Translating the program");
        let ee = sfex3_pak::console::load(&program)?;
        let (logic, list) = sfex3_pak::translate::translate(LOGIC, &ee)?;
        (job.log)("[sfex3] Writing the OpenKumite pak");
        let pak = Pak::new(&GAME, &logic, job, out)?;
        pak.write("translated.bin", &list)?;
        pak.write(&format!("disc/{PROGRAM}"), &program)?;
        for e in &files.entries {
            pak.write(&format!("disc/{}", e.name), &files.read(&mut iso, e)?)?;
        }
        pak.finish()
    }
}
