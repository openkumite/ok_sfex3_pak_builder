//! A saved memory card of any bytes, and then any calls of the card library, with any arguments. What is saved is
//! loaded as it was. A room's setup, which is somebody else's card, may be anything as well.
#![no_main]
use libfuzzer_sys::fuzz_target;
use sfex3_fuzz::{Input, program};
use sfex3_pak::{card::Card, ee::Ee, network::understood};
use std::cell::RefCell;

const ASKED: [&str; 14] = [
    "sceMcSync",
    "sceMcGetInfo",
    "sceMcClose",
    "sceMcSeek",
    "sceMcRead",
    "sceMcWrite",
    "sceMcOpen",
    "sceMcMkdir",
    "sceMcChdir",
    "sceMcGetDir",
    "sceMcDelete",
    "sceMcFormat",
    "sceMcOpen",
    "sceMcWrite",
];
const NAME: u32 = 0x10_0000;

// (its memory is 32 MB: one for all runs. What an earlier one left there may only change what a write writes)
thread_local!(static EE: RefCell<Ee> = RefCell::new(Ee::new(&program()).expect("the program is good")));

fuzz_target!(|data: &[u8]| {
    if let Ok(setup) = std::str::from_utf8(data) {
        _ = understood(setup);
        _ = understood(&format!("sfex3 1 2 {setup}"));
    }
    let mut d = Input(data);
    let len = d.u16().into();
    let mut card = Card::load(d.bytes(len));
    EE.with_borrow_mut(|ee| {
        while !d.is_empty() {
            let how = d.u8();
            let function = ASKED[usize::from(how) % ASKED.len()];
            // short names of few letters meet again
            let len = usize::from(d.u8() % 12);
            let name: Vec<u8> = d.bytes(len).iter().map(|b| b"/ab.*?/a"[usize::from(b % 8)]).chain([0]).collect();
            ee.write(NAME, &name);
            for n in 0..6 {
                // mostly small numbers; sometimes any
                ee.r[4 + n][0] = match d.u8() {
                    v @ 0..200 => u64::from(v % 5),
                    200..230 => u64::from(d.u16()) + 0x20_0000,
                    _ => i64::from(d.u32() as i32) as u64,
                };
            }
            if matches!(function, "sceMcOpen" | "sceMcMkdir" | "sceMcChdir" | "sceMcGetDir" | "sceMcDelete") {
                ee.r[6][0] = NAME.into();
                if how & 0x40 == 0 {
                    ee.r[7][0] = if function == "sceMcOpen" { 0x203 } else { 0 };
                }
            }
            if how & 0x80 == 0
                && !matches!(function, "sceMcSync" | "sceMcClose" | "sceMcSeek" | "sceMcRead" | "sceMcWrite")
            {
                (ee.r[4][0], ee.r[5][0]) = (0, 0);
            }
            if function == "sceMcWrite" && how & 0x70 != 0 {
                // (megabytes, time and again, only take long)
                ee.r[6][0] &= 0xfff;
            }
            card.ask(ee, function);
        }
    });
    let saved = card.save();
    assert_eq!(Card::load(&saved).save(), saved);
});
