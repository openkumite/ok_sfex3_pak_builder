//! The lists that the program sends to the picture's processor, taken apart into its registers' values.
use crate::gs::Gs;

/// How many bytes follow a list's head.
pub fn length(tag: u64) -> usize {
    let (loops, regs) = ((tag & 0x7fff) as usize, registers(tag));
    match tag >> 58 & 3 {
        0 => loops * regs * 16,
        1 => (loops * regs).div_ceil(2) * 16,
        _ => loops * 16,
    }
}
fn registers(tag: u64) -> usize {
    match (tag >> 60) as usize {
        0 => 16,
        n => n,
    }
}

/// One way into the picture's processor: a list may come in parts.
#[derive(Default)]
pub struct Gif {
    tag: u64,
    regs: u64,
    /// Values, or sixteen bytes of a picture, that are still to come.
    left: usize,
    at: usize,
    count: usize,
}
impl Gif {
    /// Takes whole quarters of the bus: sixteen bytes each.
    pub fn feed(&mut self, gs: &mut Gs, data: &[u8]) {
        let quads = data.as_chunks::<16>().0;
        let mut k = 0;
        while let Some(quad) = quads.get(k) {
            let v = u128::from_le_bytes(*quad);
            let (low, high) = (v as u64, (v >> 64) as u64);
            if self.left == 0 {
                (self.tag, self.regs, self.at, self.count) = (low, high, 0, registers(low));
                let count = (low & 0x7fff) as usize;
                self.left = if low >> 58 & 3 < 2 { count * registers(low) } else { count };
                if count > 0 && low >> 58 & 3 == 0 && low >> 46 & 1 == 1 {
                    gs.set(0, low >> 47 & 0x7ff);
                }
                gs.start_list();
                k += 1;
                continue;
            }
            match self.tag >> 58 & 3 {
                0 => {
                    let n = self.left.min(quads.len() - k);
                    for quad in &quads[k..k + n] {
                        let v = u128::from_le_bytes(*quad);
                        let reg = self.next_reg();
                        packed(gs, reg, v as u64, (v >> 64) as u64);
                    }
                    self.left -= n;
                    k += n;
                }
                1 => {
                    for v in [low, high] {
                        if self.left > 0 {
                            let reg = self.next_reg();
                            gs.set(reg, v);
                            self.left -= 1;
                        }
                    }
                    k += 1;
                }
                _ => {
                    let n = self.left.min(quads.len() - k);
                    gs.image(quads.get(k..k + n).unwrap_or_default().as_flattened());
                    self.left -= n;
                    k += n;
                }
            }
        }
    }
    fn next_reg(&mut self) -> u8 {
        let reg = (self.regs >> (self.at * 4) & 15) as u8;
        self.at = if self.at + 1 >= self.count { 0 } else { self.at + 1 };
        reg
    }
}

fn packed(gs: &mut Gs, reg: u8, low: u64, high: u64) {
    match reg {
        1 => gs.color(
            low as u32 & 0xff
                | (low >> 24) as u32 & 0xff00
                | (high as u32 & 0xff) << 16
                | ((high >> 32) as u32 & 0xff) << 24,
        ),
        2 => {
            gs.now.s = f32::from_bits(low as u32);
            gs.now.t = f32::from_bits((low >> 32) as u32);
            gs.q(f32::from_bits(high as u32));
        }
        3 => (gs.now.u, gs.now.v) = (low as u16 & 0x3fff, (low >> 32) as u16 & 0x3fff),
        4 => {
            gs.now.z = (high >> 4) as u32 & 0xff_ffff;
            gs.now.fog = (high >> 36) as u8;
            // bit 111: the point is only noted
            gs.vertex(low & 0xffff | (low >> 32 & 0xffff) << 16, high >> 47 & 1 == 0);
        }
        5 => {
            gs.now.z = high as u32;
            gs.vertex(low & 0xffff | (low >> 32 & 0xffff) << 16, high >> 47 & 1 == 0);
        }
        0xa => gs.set(0xa, (high >> 36 & 0xff) << 56),
        0xe => gs.set(high as u8, low),
        0xf => {}
        r => gs.set(r, low),
    }
}
