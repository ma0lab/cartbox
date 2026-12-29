use super::length::Length;
use crate::Model;

/// 波の形をゲームが決める音（3番目）。
///
/// ほかの音の2倍の細かさで動くので、1サイクルに2回進める。
pub struct Wave {
    model: Model,
    active: bool,
    is_dac_on: bool,
    pub length: Length,
    volume: u8,
    /// `volume` に関係なく、4分の3の大きさにする。GBA だけで使える。
    is_three_quarters: bool,
    frequency: u16,
    timer: u16,
    /// 鳴らしている位置。メモリ1つで32個分になる。
    position: u8,
    /// 鳴らし始めるメモリ。GB には1つしか無いので、いつも0になる。
    bank: usize,
    /// 2つのメモリを続けて鳴らす。GBA だけで使える。
    is_double: bool,
    /// 最後にメモリから読んだ2個分。
    buffer: u8,
    /// 直前に、メモリから読んだ。初代 GB では、鳴っている間、このときだけ CPU からも同じ場所に触れる。
    has_just_read: bool,
    ram: [[u8; 16]; 2],
}

impl Wave {
    pub fn new(model: Model, length: Length, ram: [[u8; 16]; 2]) -> Self {
        Self {
            model,
            active: false,
            is_dac_on: false,
            length,
            volume: 0,
            is_three_quarters: false,
            frequency: 0,
            timer: 0,
            position: 0,
            bank: 0,
            is_double: false,
            buffer: 0,
            has_just_read: false,
            ram,
        }
    }

    pub fn ram(&self) -> [[u8; 16]; 2] {
        self.ram
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// 波の高さ（0〜15）。音の出口が切れているときは `None`。
    pub fn level(&self) -> Option<u8> {
        let level = if self.active && self.volume != 0 {
            self.sample() >> (self.volume - 1)
        } else {
            0
        };
        self.is_dac_on.then_some(level)
    }

    /// 波のまん中を0にした高さ（-15〜15）。鳴っていなければ0。
    pub fn swing(&self) -> i32 {
        if !self.active {
            return 0;
        }
        let quarters = if self.is_three_quarters {
            3
        } else {
            [0, 4, 2, 1][usize::from(self.volume)]
        };
        (2 * i32::from(self.sample()) - 15) * quarters / 4
    }

    /// メモリから読んだ高さ（0〜15）。
    fn sample(&self) -> u8 {
        let shift = if self.position & 1 == 0 { 4 } else { 0 };
        self.buffer >> shift & 0x0F
    }

    pub fn tick(&mut self) {
        for _ in 0..2 {
            self.has_just_read = false;
            if !self.active {
                continue;
            }
            if self.timer > 0 {
                self.timer -= 1;
                continue;
            }
            self.timer = 0x7FF - self.frequency;
            self.position = (self.position + 1) & if self.is_double { 63 } else { 31 };
            let bank = self.bank ^ usize::from(self.position / 32);
            self.buffer = self.ram[bank][usize::from(self.position % 32 / 2)];
            self.has_just_read = true;
        }
    }

    /// NR30〜NR34 への書き込み。
    pub fn write(&mut self, register: u16, value: u8, extra_length: bool) {
        match register {
            0 => {
                self.is_dac_on = value & 0x80 != 0;
                self.active &= self.is_dac_on;
                if self.model == Model::Advance {
                    self.bank = usize::from(value >> 6 & 1);
                    self.is_double = value & 0x20 != 0;
                }
            }
            1 => self.length.set(value),
            2 => {
                self.volume = value >> 5 & 3;
                self.is_three_quarters = self.model == Model::Advance && value & 0x80 != 0;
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

    pub fn read_ram(&self, index: usize) -> u8 {
        self.accessible(index)
            .map_or(0xFF, |(bank, index)| self.ram[bank][index])
    }

    pub fn write_ram(&mut self, index: usize, value: u8) {
        if let Some((bank, index)) = self.accessible(index) {
            self.ram[bank][index] = value;
        }
    }

    /// CPU が実際に触る、メモリの番号と場所。
    fn accessible(&self, index: usize) -> Option<(usize, usize)> {
        if self.model == Model::Advance {
            // 鳴らしていないほうのメモリに触る。
            Some((self.bank ^ 1, index))
        } else if !self.active {
            Some((0, index))
        } else if self.has_just_read || self.model == Model::Color {
            Some((0, usize::from(self.position / 2)))
        } else {
            None
        }
    }

    fn trigger(&mut self) {
        // 初代 GB では、メモリを読む瞬間に鳴らし直すと、先頭の中身が壊れる。
        if self.model == Model::Original && self.active && self.timer == 0 {
            let index = usize::from((self.position + 1) & 31) / 2;
            let ram = &mut self.ram[0];
            if index < 4 {
                ram[0] = ram[index];
            } else {
                let start = index & !3;
                ram.copy_within(start..start + 4, 0);
            }
        }
        self.active = self.is_dac_on;
        self.position = 0;
        // 鳴らし始めだけ、少し遅れる。
        self.timer = 0x7FF - self.frequency + 3;
    }
}
