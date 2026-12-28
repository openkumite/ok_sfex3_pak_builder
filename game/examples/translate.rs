//! `translate LOGIC PROGRAM OUT LIST`: puts the translated program into a module, as the builder does.
use sfex3_pak::{console::load, translate::translate};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (logic, list) = translate(&std::fs::read(&args[1])?, &load(&std::fs::read(&args[2])?)?)?;
    std::fs::write(&args[3], logic)?;
    std::fs::write(&args[4], list)?;
    Ok(())
}
