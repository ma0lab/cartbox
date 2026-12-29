use super::envelope::Envelope;
use super::length::Length;

/// ざらざらした音（4番目）。でたらめに近いビットの並びを鳴らす。
pub struct Noise {
    active: bool,
    pub length: Length,
    pub envelope: Envelope,
    register: u8,
    bits: u16,
    timer: u32,
}

impl Noise {
    pub fn new(length: Length) -> Self {
        Self {
            active: false,
            length,
            envelope: Envelope::default(),
            register: 0,
            bits: 0,
            timer: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// 波の高さ（0〜15）。音の出口が切れているときは `None`。
    pub fn level(&self) -> Option<u8> {
        let level = if self.active && self.is_high() {
            self.envelope.volume()
        } else {
            0
        };
        self.envelope.is_dac_on().then_some(level)
    }

    /// 波のまん中を0にした高さ（-15〜15）。鳴っていなければ0。
    pub fn swing(&self) -> i32 {
        self.envelope.swing(self.active, self.is_high())
    }

    fn is_high(&self) -> bool {
        self.bits & 1 == 0
    }

    pub fn tick(&mut self) {
        // 一番遅い2つの設定では、並びが進まない。
        if !self.active || self.register >> 4 >= 14 {
            return;
        }
        self.timer = self.timer.saturating_sub(1);
        if self.timer > 0 {
            return;
        }
        self.timer = self.period();
        let new = (self.bits ^ self.bits >> 1) & 1;
        self.bits = self.bits >> 1 | new << 14;
        if self.register & 8 != 0 {
            self.bits = self.bits & !0x40 | new << 6;
        }
    }

    /// NR41〜NR44 への書き込み。`register` は1から始まる。
    pub fn write(&mut self, register: u16, value: u8, extra_length: bool) {
        match register {
            1 => self.length.set(value),
            2 => {
                self.envelope.write(value);
                self.active &= self.envelope.is_dac_on();
            }
            3 => {
                self.register = value;
                // 速い設定に変えたら、前の間隔が終わるのを待たない。
                self.timer = self.timer.min(self.period());
            }
            _ => {
                if self.length.control(value, extra_length) {
                    self.active = false;
                }
                if value & 0x80 != 0 {
                    self.active = self.envelope.is_dac_on();
                    self.envelope.trigger();
                    self.bits = 0x7FFF;
                    self.timer = self.period();
                }
            }
        }
    }

    pub fn tick_length(&mut self) {
        if self.length.tick() {
            self.active = false;
        }
    }

    /// 並びを1つ進める間隔。
    fn period(&self) -> u32 {
        let base = match u32::from(self.register & 7) {
            0 => 2,
            divisor => divisor * 4,
        };
        base << (self.register >> 4)
    }
}
