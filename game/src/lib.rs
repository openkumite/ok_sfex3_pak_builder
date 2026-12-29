//! Runs the disc's own program: its menus, fights, opponents, camera and drawing lists are the original's.
//! Only what it asked the console for is done here ([`console`]).
pub mod card;
pub mod console;
pub mod ee;
#[cfg(not(any(feature = "translate", fuzzing)))]
mod engine;
pub mod fast;
mod four;
pub mod gif;
pub mod gs;
pub mod network;
pub mod picture;
pub mod royal;
pub mod spu;
#[cfg(feature = "translate")]
pub mod translate;
pub mod vif;
pub mod vu;
