//! What the targets share.

/// Takes an input apart; after its end come zeros.
pub struct Input<'a>(pub &'a [u8]);
impl<'a> Input<'a> {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn u8(&mut self) -> u8 {
        self.0.split_off_first().copied().unwrap_or(0)
    }
    pub fn u16(&mut self) -> u16 {
        u16::from_le_bytes([self.u8(), self.u8()])
    }
    pub fn u32(&mut self) -> u32 {
        u32::from(self.u16()) | u32::from(self.u16()) << 16
    }
    pub fn u64(&mut self) -> u64 {
        u64::from(self.u32()) | u64::from(self.u32()) << 32
    }
    pub fn bytes(&mut self, len: usize) -> &'a [u8] {
        self.0.split_off(..len.min(self.0.len())).unwrap_or_default()
    }
}

/// A program file with one name in it and no code.
pub fn program() -> Vec<u8> {
    let mut f = vec![0; 0x200];
    let mut put = |at: usize, v: u32| f[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(0, 0x464c_457f);
    put(4, 0x101);
    // its one part: nothing, at the end of where code may be
    put(28, 0x40);
    put(0x44, 0x1f0);
    put(0x48, 0x30_6f00);
    put(0x50, 0x10);
    // its one section: the names
    put(32, 0x80);
    put(48, 1);
    put(0x84, 0x7000_0005);
    put(0x90, 0x100);
    put(0x100 + 88, 1);
    put(0x100 + 92, 0x180);
    put(0x100 + 68, 0x190);
    put(0x188, 0x30_6f00);
    put(0x18c, 6);
    put(0x190, u32::from(b'a'));
    f
}
