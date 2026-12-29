//! Calls code that was translated while the pak was built ([`crate::translate`]), and what that code calls.
#![allow(unsafe_code)] // this code is not Rust's

use crate::{ee::Ee, vu::Vu};

#[cfg(target_arch = "wasm32")]
type Code = unsafe extern "C" fn(*mut Ee, *mut u8, *mut u8, *mut Vu, u32) -> u32;

/// `table`: its place in the module's table of functions. The memories are the main and the small one, or a vector unit's.
#[cfg(target_arch = "wasm32")]
pub fn call(table: u32, ee: *mut Ee, mem: *mut u8, scratch: *mut u8, vu: *mut Vu, part: u32) -> u32 {
    // SAFETY: the translator put a function of this type there, and it stays within these
    unsafe { std::mem::transmute::<usize, Code>(table as usize)(ee, mem, scratch, vu, part) }
}
/// Only a pak has translated code.
#[cfg(not(target_arch = "wasm32"))]
pub fn call(_: u32, _: *mut Ee, _: *mut u8, _: *mut u8, _: *mut Vu, _: u32) -> u32 {
    unreachable!("no translated code here")
}

#[unsafe(no_mangle)]
extern "C" fn fast_kick(vu: *mut Vu, at: u32) {
    // SAFETY: the unit whose program runs
    unsafe { &mut *vu }.kick(at);
}
#[unsafe(no_mangle)]
extern "C" fn fast_control(vu: *mut Vu, n: u32) -> u32 {
    // SAFETY: as above
    unsafe { &*vu }.control(n as usize)
}
#[unsafe(no_mangle)]
extern "C" fn fast_set_control(vu: *mut Vu, n: u32, v: u32) {
    // SAFETY: as above
    unsafe { &mut *vu }.set_control(n as usize, v);
}
#[unsafe(no_mangle)]
extern "C" fn fast_micro(vu: *mut Vu, at: u32) {
    // SAFETY: as above
    let vu = unsafe { &mut *vu };
    if let Err(e) = vu.start(at) {
        vu.failed = Some(e);
    }
}
