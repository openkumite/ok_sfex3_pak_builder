//! Exercise the shared CLI and the PakBuilder used by the WASI module.
use anyhow::Result;
use kumite_pak::Pak;
use ok_pak_common::builder::{Files, InputKind, PakBuilder, Source, Sources};
use ok_pak_common::cli::build_file;
use ok_sfex3_pak_builder::{GAME, Sfex3};
use std::{
    fs::{self, File},
    io::BufReader,
    path::Path,
    sync::atomic::AtomicU64,
};

fn build(game: &str, disc: Option<&Path>, out: &Path, stop: bool) -> Result<()> {
    let mut from = Sources::new();
    if let Some(image) = disc {
        from.insert(GAME.id.into(), Source { files: Files::at(image, InputKind::Image)?, skip: vec![] });
    }
    build_file(&Sfex3, game, &from, out, &|_| {}, &|| stop, &AtomicU64::default())
}

#[test]
fn advertises_one_disc_and_embeds_the_sdk_game() {
    let [game] = Sfex3.games() else { panic!("one game") };
    let [disc] = game.inputs else { panic!("one disc") };
    assert_eq!((game.id, disc.id, disc.required, disc.kind), ("sfex3", "sfex3", true, InputKind::Image));
    assert_eq!(game.version, env!("CARGO_PKG_VERSION"));
    // a pak's logic is its disc's: OpenKumite may never replace it by a newer builder's alone
    let [major, minor, patch] = game.version.split('.').map(|n| n.parse::<u32>().unwrap()).collect::<Vec<_>>()[..]
    else {
        panic!("three numbers")
    };
    assert_eq!(game.data, major * 1_000_000 + minor * 1000 + patch);
    let wasm = Sfex3.logic();
    assert!(wasm.starts_with(b"\0asm"));
    // the engine's and the translator's
    for name in ["kumite_api", "kumite_start", "kumite_tick", "kumite_draw", "fast_kick", "fast_control"] {
        assert!(wasm.windows(name.len()).any(|w| w == name.as_bytes()), "{name}");
    }
}

#[test]
fn errors_preserve_a_finished_pak_and_clean_work_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("game.pak");
    let image = dir.path().join("bad.iso");
    fs::write(&out, b"previous pak")?;
    fs::write(&image, [0; 40960])?;
    for (id, disc, stop, why) in [
        ("other", None, false, "no game"),
        (GAME.id, None, false, "disc is missing"),
        (GAME.id, Some(image.as_path()), true, "cancelled"),
        (GAME.id, Some(image.as_path()), false, ""),
    ] {
        let e = build(id, disc, &out, stop).unwrap_err();
        assert!(format!("{e:#}").contains(why), "{e:#}");
        assert_eq!(fs::read(&out)?, b"previous pak");
        assert!(!out.with_extension("part").exists() && !out.with_extension("work").exists());
    }
    Ok(())
}

#[test]
fn whole_disc() -> Result<()> {
    let Some(disc) = std::env::var_os("SFEX3_DISC") else { return Ok(()) };
    let temp = tempfile::tempdir()?;
    let out = temp.path().join("game.pak");
    build(GAME.id, Some(Path::new(&disc)), &out, false)?;
    let mut pak = Pak::open(BufReader::new(File::open(out)?))?;
    pak.verify()?;
    assert_eq!((pak.manifest().id.as_str(), pak.manifest().data), (GAME.id, GAME.data));
    // the program is translated in it
    let logic = pak.logic()?;
    assert!(logic.starts_with(b"\0asm") && logic.len() > 10 * Sfex3.logic().len());
    let names = pak.names()?;
    assert_eq!(names.iter().filter(|n| n.starts_with("assets/disc/")).count(), 583);
    assert!(names.iter().any(|n| n == "assets/disc/SLUS_201.30") && names.iter().any(|n| n == "assets/translated.bin"));
    Ok(())
}

#[test]
fn module_matches_builder() -> Result<()> {
    let Some(path) = std::env::var_os("OK_SFEX3_BUILDER") else { return Ok(()) };
    let mut file = File::open(path)?;
    let info: serde_json::Value = serde_json::from_slice(&kumite_pak::builder::manifest(&mut file)?)?;
    assert_eq!(info["id"], GAME.id);
    assert_eq!(info["version"], GAME.version);
    assert_eq!(info["games"], serde_json::to_value(Sfex3.games())?);
    let module = kumite_pak::builder::code(file)?;
    for name in ["kumite_builder_api", "kumite_alloc", "kumite_build", "kumite_update", "kumite_old_saves"] {
        assert!(module.windows(name.len()).any(|w| w == name.as_bytes()));
    }
    Ok(())
}

#[test]
fn render_with_openkumite() -> Result<()> {
    let (Some(engine), Some(pak)) = (std::env::var_os("OPENKUMITE"), std::env::var_os("OK_SFEX3_PAK")) else {
        return Ok(());
    };
    let temp = tempfile::tempdir()?;
    // Start twice to the menu, then Cross into Original Mode and through its selection
    let pads = "0,0,0,0,0,256,0,256,0,4,0,0,4,0,4,0,4,0,4,0,4,0,4,1,0,8,2";
    let render = &|ticks: &str| -> Result<Vec<u8>> {
        let path = temp.path().join(format!("{ticks}.png"));
        let result = std::process::Command::new(&engine)
            .arg(&pak)
            .args(["--size", "800x600", "--frames", ticks, "--pads", pads, "--shot"])
            .arg(&path)
            .env("OPENKUMITE_SAVE_DIR", temp.path())
            .output()?;
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let bytes = fs::read(path)?;
        assert!(bytes.starts_with(b"\x89PNG") && bytes.len() > 10000);
        Ok(bytes)
    };
    let all = std::thread::scope(|s| {
        let runs = ["290", "560", "1500", "1620"].map(|ticks| s.spawn(move || render(ticks)));
        runs.into_iter().map(|r| r.join().unwrap()).collect::<Result<Vec<_>>>()
    })?;
    assert!((1..all.len()).all(|i| !all[..i].contains(&all[i])));
    Ok(())
}
