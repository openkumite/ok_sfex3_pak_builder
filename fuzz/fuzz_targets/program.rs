//! A program file of any bytes: refused or read, never a panic.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = sfex3_pak::ee::Ee::new(data);
});
