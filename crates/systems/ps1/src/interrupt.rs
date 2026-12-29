//! 割り込みの要求と許可。

pub const VBLANK: u32 = 1 << 0;
pub const GPU: u32 = 1 << 1;
pub const DISC: u32 = 1 << 2;
pub const DMA: u32 = 1 << 3;
/// タイマー0。続きのビットが、タイマー1・2。
pub const TIMER0: u32 = 1 << 4;
/// コントローラーとメモリーカード。
pub const CONTROLLER: u32 = 1 << 7;
pub const SOUND: u32 = 1 << 9;

const MASK: u32 = 0x7FF;

#[derive(Default)]
pub struct Interrupts {
    requested: u32,
    enabled: u32,
}

impl Interrupts {
    /// 要求を出す。装置の合図が、無しから有りに変わったときに呼ぶ。
    pub fn request(&mut self, bits: u32) {
        self.requested |= bits;
    }

    /// CPU への合図。
    pub fn is_signaled(&self) -> bool {
        self.requested & self.enabled != 0
    }

    pub fn read(&self, address: u32) -> u32 {
        match address & 4 {
            0 => self.requested,
            _ => self.enabled,
        }
    }

    pub fn write(&mut self, address: u32, value: u32) {
        match address & 4 {
            // 0を書いたビットの要求が消える。
            0 => self.requested &= value,
            _ => self.enabled = value & MASK,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_enabled_requests_reach_the_cpu() {
        let mut interrupts = Interrupts::default();
        interrupts.request(VBLANK | DMA);
        assert!(!interrupts.is_signaled());
        interrupts.write(4, 0xFFFF_F800 | DMA);
        assert_eq!(interrupts.read(4), DMA);
        assert!(interrupts.is_signaled());
        interrupts.write(0, !DMA);
        assert_eq!(interrupts.read(0), VBLANK);
        assert!(!interrupts.is_signaled());
    }
}
