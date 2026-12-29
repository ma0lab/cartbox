use super::envelope::Envelope;
use super::length::Length;

/// 波の形。上位のビットから順に出す。
const DUTIES: [u8; 4] = [0b0000_0001, 0b1000_0001, 0b1000_0111, 0b0111_1110];

/// 音の高さの上限。
const MAX_FREQUENCY: u16 = 0x7FF;

/// 四角い波の音（1番目と2番目）。
///
/// 高さを自動で変える機能は1番目だけにある。2番目では、その設定が0のままになる。
pub struct Square {
    active: bool,
    pub length: Length,
    pub envelope: Envelope,
    sweep: Sweep,
    duty: u8,
    position: u8,
    frequency: u16,
    timer: u16,
}

/// 音の高さを自動で変える機能。
#[derive(Default)]
struct Sweep {
    register: u8,
    enabled: bool,
    frequency: u16,
    timer: u8,
    /// 前に鳴らし始めてから、下げる計算をした。
    has_lowered: bool,
}

impl Square {
    pub fn new(length: Length) -> Self {
        Self {
            active: false,
            length,
            envelope: Envelope::default(),
            sweep: Sweep::default(),
            duty: 0,
            position: 0,
            frequency: 0,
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
        DUTIES[usize::from(self.duty)] << self.position & 0x80 != 0
    }

    pub fn tick(&mut self) {
        if !self.active {
            return;
        }
        self.timer -= 1;
        if self.timer == 0 {
            self.reload();
            self.position = (self.position + 1) & 7;
        }
    }

    /// NRx0〜NRx4 への書き込み。
    pub fn write(&mut self, register: u16, value: u8, extra_length: bool) {
        match register {
            0 => {
                // 下げる計算をしたあとで、上げる向きに変えると止まる。
                if self.sweep.has_lowered && value & 8 == 0 {
                    self.active = false;
                }
                self.sweep.register = value;
            }
            1 => {
                self.duty = value >> 6;
                self.length.set(value);
            }
            2 => {
                self.envelope.write(value);
                self.active &= self.envelope.is_dac_on();
            }
            3 => self.frequency = self.frequency & 0x700 | u16::from(value),
            _ => {
                self.frequency = self.frequency & 0xFF | u16::from(value & 7) << 8;
                if self.length.control(value, extra_length) {
                    self.active = false;
                }
                if value & 0x80 != 0 {
                    self.trigger();
                }
            }
        }
    }

    pub fn tick_length(&mut self) {
        if self.length.tick() {
            self.active = false;
        }
    }

    /// 1秒に128回進める。
    pub fn tick_sweep(&mut self) {
        let period = self.sweep.period();
        self.sweep.timer = self.sweep.timer.wrapping_sub(1) & 7;
        if self.sweep.timer != 0 {
            return;
        }
        self.sweep.timer = period;
        if !self.sweep.enabled || period == 0 {
            return;
        }
        match self.sweep.next() {
            Some(frequency) if self.sweep.shift() != 0 => {
                self.sweep.frequency = frequency;
                self.frequency = frequency;
                // 次の高さが範囲を超えるかも、ここで確かめる。
                self.active &= self.sweep.next().is_some();
            }
            Some(_) => {}
            None => self.active = false,
        }
    }

    fn trigger(&mut self) {
        self.active = self.envelope.is_dac_on();
        self.envelope.trigger();
        self.reload();
        self.sweep.trigger(self.frequency);
        if self.sweep.shift() != 0 && self.sweep.next().is_none() {
            self.active = false;
        }
    }

    fn reload(&mut self) {
        self.timer = MAX_FREQUENCY + 1 - self.frequency;
    }
}

impl Sweep {
    /// 0は8と同じ長さだが、音の高さは変えない。
    fn period(&self) -> u8 {
        self.register >> 4 & 7
    }

    fn shift(&self) -> u8 {
        self.register & 7
    }

    fn trigger(&mut self, frequency: u16) {
        self.frequency = frequency;
        self.timer = self.period();
        self.enabled = self.period() != 0 || self.shift() != 0;
        self.has_lowered = false;
    }

    /// 次の高さ。範囲を超えるときは `None`。
    fn next(&mut self) -> Option<u16> {
        let change = self.frequency >> self.shift();
        if self.register & 8 != 0 {
            self.has_lowered = true;
            return Some(self.frequency - change);
        }
        Some(self.frequency + change).filter(|frequency| *frequency <= MAX_FREQUENCY)
    }
}
