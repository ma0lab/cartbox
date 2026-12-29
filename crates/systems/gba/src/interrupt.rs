//! 割り込みの要求と許可。

pub const VBLANK: u16 = 1 << 0;
pub const HBLANK: u16 = 1 << 1;
pub const VCOUNT: u16 = 1 << 2;
/// タイマー0。続きのビットが、タイマー1〜3。
pub const TIMER0: u16 = 1 << 3;
/// DMA0。続きのビットが、DMA1〜3。
pub const DMA0: u16 = 1 << 8;
pub const KEYPAD: u16 = 1 << 12;

/// IF に要求が立ってから、CPU が気づくまでのクロック数。
const DELAY: u32 = 2;

#[derive(Default)]
pub struct Interrupts {
    enable: u16,
    request: u16,
    is_enabled: bool,
    /// 次のクロックで効くもの。
    pending: Option<Pending>,
    /// 直前のクロックごとの、CPU への合図。ビット0が、いちばん新しい。
    history: u32,
    /// 要求は立ったが、CPU への合図が1クロック遅れているもの。
    late: u16,
}

/// 出たばかりの要求と、レジスタへの書き込み。
#[derive(Clone, Copy)]
struct Pending {
    enable: u16,
    is_enabled: bool,
    requested: u16,
    acknowledged: u16,
    late: u16,
}

impl Interrupts {
    pub fn request(&mut self, bits: u16) {
        if bits != 0 {
            self.pending().requested |= bits;
        }
    }

    /// V-Blank の要求。IF と HALT には、ほかの画面の割り込みより1クロック早く効く。
    ///
    /// CPU への合図は早くならない。どちらも、実機で確かめたテストROMの答えから決めた。
    pub fn request_vblank(&mut self) {
        let pending = self.pending();
        pending.requested |= VBLANK;
        pending.late |= VBLANK;
    }

    pub fn read(&self, address: u32) -> Option<u16> {
        match address {
            0x200 => Some(self.enable),
            0x202 => Some(self.request),
            0x208 => Some(self.is_enabled.into()),
            0x20A => Some(0),
            _ => None,
        }
    }

    pub fn write(&mut self, address: u32, value: u16, mask: u16) {
        let pending = self.pending();
        match address {
            0x200 => pending.enable = (pending.enable & !mask | value & mask) & 0x3FFF,
            // 1を書いたビットの要求が消える。
            0x202 => pending.acknowledged |= value & mask,
            0x208 if mask & 1 != 0 => pending.is_enabled = value & 1 != 0,
            _ => {}
        }
    }

    fn pending(&mut self) -> &mut Pending {
        self.pending.get_or_insert(Pending {
            enable: self.enable,
            is_enabled: self.is_enabled,
            requested: 0,
            acknowledged: 0,
            late: 0,
        })
    }

    /// 次のクロックで効くものがあるか。
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// 時間を進める。`is_stalled` の間は、CPU への合図が伝わらない。
    pub fn advance(&mut self, mut cycles: u32, is_stalled: bool) {
        while cycles != 0 && (self.pending.is_some() || self.late != 0) {
            self.signal(1, is_stalled);
            cycles -= 1;
            self.late = 0;
            if let Some(pending) = self.pending.take() {
                self.enable = pending.enable;
                self.is_enabled = pending.is_enabled;
                self.request = (self.request | pending.requested) & !pending.acknowledged;
                self.late = pending.late;
            }
        }
        self.signal(cycles, is_stalled);
    }

    fn signal(&mut self, cycles: u32, is_stalled: bool) {
        if is_stalled {
            return;
        }
        let line = if self.is_enabled && self.enable & self.request & !self.late != 0 {
            u32::MAX
        } else {
            0
        };
        // 新しい `cycles` ビットに、いまの合図を入れる。
        self.history = self.history.checked_shl(cycles).unwrap_or(0)
            | line & !u32::MAX.checked_shl(cycles).unwrap_or(0);
    }

    /// CPU から見て、割り込みの合図が出ているか。
    pub fn is_signaled(&self) -> bool {
        self.history >> (DELAY - 1) & 1 != 0
    }

    /// IE で許可された要求があるか。HALT は、IME に関係なく、これで終わる。
    pub fn has_request(&self) -> bool {
        self.enable & self.request != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled() -> Interrupts {
        let mut interrupts = Interrupts::default();
        interrupts.write(0x200, 0xFFFF, 0xFFFF);
        interrupts.write(0x208, 1, 0xFFFF);
        interrupts.advance(10, false);
        interrupts
    }

    #[test]
    fn request_reaches_the_cpu_after_the_delay() {
        let mut interrupts = enabled();
        interrupts.request(TIMER0);
        assert_eq!(interrupts.read(0x202), Some(0));
        interrupts.advance(1, false);
        assert_eq!(interrupts.read(0x202), Some(TIMER0));
        interrupts.advance(1, false);
        assert!(!interrupts.is_signaled());
        interrupts.advance(1, false);
        assert!(interrupts.is_signaled());
    }

    #[test]
    fn signal_does_not_move_while_stalled() {
        let mut interrupts = enabled();
        interrupts.request(TIMER0);
        interrupts.advance(100, true);
        assert_eq!(interrupts.read(0x202), Some(TIMER0));
        interrupts.advance(1, false);
        assert!(!interrupts.is_signaled());
        interrupts.advance(1, false);
        assert!(interrupts.is_signaled());
    }

    #[test]
    fn writing_one_acknowledges_a_request() {
        let mut interrupts = enabled();
        interrupts.request(TIMER0 | VBLANK);
        interrupts.advance(10, false);
        interrupts.write(0x202, TIMER0, 0xFFFF);
        interrupts.advance(10, false);
        assert_eq!(interrupts.read(0x202), Some(VBLANK));
    }

    #[test]
    fn master_switch_does_not_hide_requests_from_halt() {
        let mut interrupts = enabled();
        interrupts.write(0x208, 0, 0xFFFF);
        interrupts.request(VBLANK);
        interrupts.advance(40, false);
        assert!(interrupts.has_request());
        assert!(!interrupts.is_signaled());
    }
}
