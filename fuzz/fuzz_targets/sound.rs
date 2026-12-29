//! Any commands for the sound, with banks and music of any bytes. What is heard are numbers.
#![no_main]
use libfuzzer_sys::fuzz_target;
use sfex3_fuzz::Input;
use sfex3_pak::{console::Disc, spu::Spu};

struct Files(Vec<u8>);
impl Disc for Files {
    fn part(&self, _: &str, from: u64, len: u32) -> Option<Vec<u8>> {
        let from = from as usize % self.0.len().max(1);
        Some(self.0.iter().cycle().skip(from).take(if self.0.is_empty() { 0 } else { len as usize }).copied().collect())
    }
    /// Its head has the first tones, whatever the rest is.
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        let mut all = self.0.clone();
        if name.ends_with(".vh") {
            all.splice(0..0, [0; 2080]);
        }
        Some(all)
    }
}

const ASKED: [(u32, u32); 14] = [
    (0, 3),
    (0, 4),
    (0, 5),
    (0, 6),
    (0, 7),
    (0, 8),
    (0, 262),
    (0, 263),
    (1, 6),
    (1, 7),
    (1, 258),
    (1, 259),
    (1, 260),
    (1, 261),
];

fuzz_target!(|data: &[u8]| {
    let mut d = Input(data);
    let len = usize::from(d.u16() & 0xfff);
    let (disc, mut spu) = (Files(d.bytes(len).to_vec()), Spu::default());
    // (as many as a picture may have, and not for minutes)
    for _ in 0..64 {
        if d.is_empty() {
            break;
        }
        let (part, cmd) = ASKED[usize::from(d.u8()) % ASKED.len()];
        let small = d.u8();
        let mut words = d.bytes(24).to_vec();
        for (k, w) in words.chunks_mut(2).enumerate().take(8) {
            if small >> k & 1 == 0 {
                w[0] &= 3;
                w[1..].fill(0);
            }
        }
        let _ = spu.ask(part, cmd, &words, &disc);
        spu.beat(&disc);
        let mut out = [[0.; 2]; 800];
        spu.mix(48_000, &disc, &mut out);
        assert!(out.iter().flatten().all(|v| v.is_finite()));
    }
});
