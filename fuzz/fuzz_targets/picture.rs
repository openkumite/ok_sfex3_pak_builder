//! Any lists for the picture's processor. What it remembers to save time (textures that are there already, palettes
//! that did not change, or that nobody looked at yet) changes nothing: one that forgets it all the time has the same memory and the same textures.
#![no_main]
use libfuzzer_sys::fuzz_target;
use sfex3_fuzz::Input;
use sfex3_pak::{gif::Gif, gs::Gs};
use std::cell::RefCell;

/// The registers of textures, transfers and what else decides how to draw.
const REGS: [u8; 24] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 0x14, 0x16, 0x18, 0x1a, 0x1b, 0x3b, 0x40, 0x42, 0x47, 0x4c, 0x4e, 0x50, 0x51, 0x52, 0x53,
];

// Two processors, used again: their tables take long to make.
thread_local!(static GS: RefCell<Vec<Gs>> = RefCell::new(vec![Gs::new(), Gs::new()]));
thread_local!(static LAST: RefCell<Vec<Vec<u8>>> = const { RefCell::new(vec![]) });

fn quads(v: &[u64]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}
/// A small picture as a whole, to one of a few places: they meet, in several formats, and some hold the same.
fn upload(format: u8, place: u8, held: u8) -> Vec<u8> {
    const FORMATS: [u64; 13] = [0, 1, 2, 0xa, 0x13, 0x14, 0x1b, 0x24, 0x2c, 0x30, 0x31, 0x32, 0x3a];
    let format = FORMATS[usize::from(format) % 13];
    let place = u64::from(place);
    let (base, x, y) = ((place & 3) * 16, (place >> 2 & 3) * 8, (place >> 4 & 3) * 8);
    let (w, h, bits) = (
        32,
        8,
        [32, 24, 16, 8, 4][match format & 0xf {
            _ if format == 0x24 || format == 0x2c || format == 0x14 => 4,
            _ if format == 0x13 || format == 0x1b => 3,
            0 => 0,
            1 => 1,
            _ => 2,
        }],
    );
    let count = w * h * bits / 128;
    let mut list = quads(&[4 | 1 << 60, 0xe]);
    for (reg, v) in
        [(0x50, base << 32 | 1 << 48 | format << 56), (0x51, x << 32 | y << 48), (0x52, w | h << 32), (0x53, 0)]
    {
        list.extend(quads(&[v, reg]));
    }
    list.extend(quads(&[count | 1 << 15 | 2 << 58, 0]));
    list.extend((0..count * 16).map(|k| (held & 3).wrapping_mul(k as u8 | 1)));
    list
}

fuzz_target!(|data: &[u8]| {
    let mut d = Input(data);
    let gs = || GS.with_borrow_mut(Vec::pop).map_or_else(Gs::new, Gs::again);
    let (mut one, mut other) = ((Gif::default(), gs()), (Gif::default(), gs()));
    LAST.with_borrow_mut(|lists| {
        lists.clear();
        for _ in 0..256 {
            if d.is_empty() {
                break;
            }
            let list = match d.u8() {
                // one of those before, again
                n @ 0..64 if !lists.is_empty() => lists[usize::from(n) % lists.len()].clone(),
                0..160 => {
                    let (reg, mut v) = (REGS[usize::from(d.u8()) % REGS.len()], d.u64());
                    if reg == 0x52 {
                        // (small pictures: large ones only take long)
                        v &= 0x3f_0000_003f;
                    }
                    let tag = 1 | 1 << 60 | 1 << 15;
                    quads(&[tag, 0xe, v, u64::from(reg)])
                }
                160..180 => {
                    let count = u64::from(d.u8() % 32);
                    let mut list = quads(&[count | 2 << 58, 0]);
                    list.extend(d.bytes(count as usize * 16));
                    list
                }
                n @ 180..240 => upload(n, d.u8(), d.u8()),
                n => d.bytes(usize::from(n - 239) * 16).to_vec(),
            };
            // (and nobody looks at some)
            one.1.blind = d.u8() % 2 == 1;
            one.0.feed(&mut one.1, &list);
            other.1.forget();
            other.0.feed(&mut other.1, &list);
            lists.push(list);
        }
    });
    let (mut one, mut other) = (one.1, other.1);
    assert!(one.same(&mut other), "the memory");
    other.forget();
    for c in 0..2 {
        let (a, b) = (one.texture(c), other.texture(c));
        assert!(a.size == b.size && a.rgba == b.rgba, "texture {c}");
    }
    GS.with_borrow_mut(|all| all.extend([one, other]));
});
