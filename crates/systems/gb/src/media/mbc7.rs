//! 傾きセンサーのあるカセットの部品（MBC7）。センサーと、セーブを残す部品（EEPROM）が入っている。
//!
//! A000〜AFFF に、番地の4〜7ビット目で選ぶ16個のレジスタが見える。

use cartbox_core_api::Tilt;

pub const EEPROM_SIZE: usize = 256;

/// 平らに置いたときの値。
const LEVEL: i32 = 0x81D0;
/// 重力の分だけ加速度がかかったときの、[`LEVEL`] との差。
const ONE_G: i32 = 0x70;
/// 写した値を消したあとの値。
const ERASED: u16 = 0x8000;

#[derive(Default)]
pub struct Mbc7 {
    sensor: Sensor,
    eeprom: Eeprom,
}

impl Mbc7 {
    pub fn set_tilt(&mut self, tilt: Tilt) {
        self.sensor.tilt = tilt;
    }

    pub fn read(&self, register: u8) -> u8 {
        let [x, y] = self.sensor.latched.map(u16::to_le_bytes);
        match register {
            2 | 3 => x[usize::from(register - 2)],
            4 | 5 => y[usize::from(register - 4)],
            6 => 0x00,
            8 => self.eeprom.pins(),
            _ => 0xFF,
        }
    }

    /// `memory` は、[`EEPROM_SIZE`] バイトのセーブ。中身が変わったら `true` を返す。
    pub fn write(&mut self, register: u8, value: u8, memory: &mut [u8]) -> bool {
        match (register, value) {
            (0, 0x55) => self.sensor.erase(),
            (1, 0xAA) => self.sensor.latch(),
            (8, _) => return self.eeprom.write(value, memory),
            _ => {}
        }
        false
    }
}

struct Sensor {
    tilt: Tilt,
    /// 写した、左右と上下の値。
    latched: [u16; 2],
    /// 写した値を消してある。消すまで、次の値は写せない。
    is_erased: bool,
}

impl Default for Sensor {
    fn default() -> Self {
        Self {
            tilt: Tilt::default(),
            latched: [ERASED; 2],
            is_erased: true,
        }
    }
}

impl Sensor {
    fn erase(&mut self) {
        self.latched = [ERASED; 2];
        self.is_erased = true;
    }

    fn latch(&mut self) {
        if std::mem::take(&mut self.is_erased) {
            // センサーの値は、左と上に傾けるほど大きい。
            self.latched = [self.tilt.x, self.tilt.y].map(|tilt| {
                let difference = i32::from(tilt) * ONE_G / i32::from(Tilt::ONE_G);
                (LEVEL - difference) as u16
            });
        }
    }
}

/// 93LC56。16ビットずつ128個を、1ビットずつ読み書きする。
struct Eeprom {
    is_selected: bool,
    clock: bool,
    input: bool,
    output: bool,
    /// 書き込みを許す命令を受け取った。
    is_writable: bool,
    step: Step,
}

/// 命令の、どこまで進んだか。
#[derive(Clone, Copy)]
enum Step {
    /// 命令の始まりを表す1を待っている。
    Waiting,
    /// 10ビットの命令を受け取っている。届いた分を、先頭に付けた1の後ろに詰めておく。
    Command(u16),
    /// 値を送っている。次に送るビットの、先頭からの番号を持つ。
    Reading(usize),
    /// 書く値を受け取っている。届いた分を、先頭に付けた1の後ろに詰めておく。
    Writing { target: Target, value: u32 },
    /// 終わった。選ばれなくなるまで、何も受け付けない。
    Finished,
}

/// 書き込む場所。
#[derive(Clone, Copy)]
enum Target {
    Word(usize),
    All,
}

impl Default for Eeprom {
    fn default() -> Self {
        Self {
            is_selected: false,
            clock: false,
            input: false,
            output: true,
            is_writable: false,
            step: Step::Waiting,
        }
    }
}

impl Eeprom {
    /// 4本の線の、いまの値。
    fn pins(&self) -> u8 {
        u8::from(self.is_selected) << 7
            | u8::from(self.clock) << 6
            | u8::from(self.input) << 1
            | u8::from(self.output)
    }

    /// 線の値を変える。クロックが0から1になったときに、1ビット進む。
    fn write(&mut self, pins: u8, memory: &mut [u8]) -> bool {
        let clock = pins & 0x40 != 0;
        let is_rising = clock && !self.clock;
        self.clock = clock;
        self.is_selected = pins & 0x80 != 0;
        self.input = pins & 0x02 != 0;
        if !self.is_selected {
            self.step = Step::Waiting;
            self.output = true;
            return false;
        }
        is_rising && self.advance(memory)
    }

    fn advance(&mut self, memory: &mut [u8]) -> bool {
        match self.step {
            Step::Waiting if self.input => self.step = Step::Command(1),
            Step::Waiting | Step::Finished => {}
            Step::Command(bits) => {
                let bits = bits << 1 | u16::from(self.input);
                if bits >> 10 == 0 {
                    self.step = Step::Command(bits);
                } else {
                    return self.start(bits & 0x3FF, memory);
                }
            }
            Step::Reading(bit) => {
                self.output = memory[bit / 8] << (bit % 8) & 0x80 != 0;
                // 続けて読むと、次の番地に進む。
                self.step = Step::Reading((bit + 1) % (8 * EEPROM_SIZE));
            }
            Step::Writing { target, value } => {
                let value = value << 1 | u32::from(self.input);
                if value >> 16 == 0 {
                    self.step = Step::Writing { target, value };
                } else {
                    return self.store(target, value as u16, memory);
                }
            }
        }
        false
    }

    /// 受け取り終わった、10ビットの命令を始める。
    fn start(&mut self, command: u16, memory: &mut [u8]) -> bool {
        let word = Target::Word(usize::from(command & 0x7F));
        let writing = |target| Step::Writing { target, value: 1 };
        self.step = Step::Finished;
        match (command >> 8, command >> 6 & 3) {
            (0b10, _) => {
                // 値の前に、0が1つ出る。
                self.output = false;
                self.step = Step::Reading(16 * usize::from(command & 0x7F));
            }
            (0b01, _) => self.step = writing(word),
            (0b11, _) => return self.store(word, 0xFFFF, memory),
            (_, 0b11) => self.is_writable = true,
            (_, 0b00) => self.is_writable = false,
            (_, 0b01) => self.step = writing(Target::All),
            _ => return self.store(Target::All, 0xFFFF, memory),
        }
        false
    }

    /// 書き込む。実物は少し時間がかかるが、すぐに終わったことにする。
    fn store(&mut self, target: Target, value: u16, memory: &mut [u8]) -> bool {
        self.step = Step::Finished;
        self.output = true;
        if !self.is_writable {
            return false;
        }
        let cells = match target {
            Target::Word(word) => &mut memory[2 * word..][..2],
            Target::All => memory,
        };
        let mut has_changed = false;
        // 広く使われているセーブの形に合わせて、上位のバイトを先に置く。
        for cell in cells.chunks_exact_mut(2) {
            has_changed |= cell != value.to_be_bytes();
            cell.copy_from_slice(&value.to_be_bytes());
        }
        has_changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 線を動かして、命令を送る側。
    struct Writer {
        chip: Mbc7,
        memory: [u8; EEPROM_SIZE],
    }

    impl Writer {
        fn new() -> Self {
            Self {
                chip: Mbc7::default(),
                memory: std::array::from_fn(|index| index as u8),
            }
        }

        fn pins(&mut self, pins: u8) -> bool {
            self.chip.write(8, pins, &mut self.memory)
        }

        fn shift(&mut self, bit: bool) -> bool {
            let input = u8::from(bit) << 1;
            self.pins(0x80 | input) | self.pins(0xC0 | input)
        }

        /// 始まりの1と、`count` ビットの `bits` を送る。中身が変わったら `true` を返す。
        fn send(&mut self, bits: u32, count: u32) -> bool {
            self.pins(0x00);
            self.shift(false);
            self.shift(true);
            let bits = (0..count).rev().map(|bit| bits >> bit & 1 != 0);
            bits.fold(false, |changed, bit| changed | self.shift(bit))
        }

        fn output(&self) -> u16 {
            u16::from(self.chip.read(8) & 1)
        }

        fn receive(&mut self) -> u16 {
            (0..16).fold(0, |value, _| {
                self.shift(false);
                value << 1 | self.output()
            })
        }

        fn read(&mut self, word: u32) -> u16 {
            self.send(0b10 << 8 | word, 10);
            assert_eq!(self.output(), 0);
            self.receive()
        }
    }

    const ALLOW: u32 = 0b0011 << 6;
    const FORBID: u32 = 0b0000 << 6;

    fn latched(chip: &Mbc7) -> [u16; 2] {
        [2, 4].map(|low| u16::from_le_bytes([low, low + 1].map(|register| chip.read(register))))
    }

    #[test]
    fn the_tilt_is_read_after_latching() {
        let mut chip = Mbc7::default();
        let half = Tilt::ONE_G / 2;
        assert_eq!(latched(&chip), [0x8000; 2]);
        chip.set_tilt(Tilt { x: half, y: -half });
        assert_eq!(latched(&chip), [0x8000; 2]);
        chip.write(1, 0xAA, &mut []);
        // 右に傾けると小さく、上に傾けると大きくなる。
        assert_eq!(latched(&chip), [0x81D0 - 0x38, 0x81D0 + 0x38]);
        // 消すまで、次の値は写らない。
        chip.set_tilt(Tilt::default());
        chip.write(1, 0xAA, &mut []);
        assert_eq!(latched(&chip), [0x81D0 - 0x38, 0x81D0 + 0x38]);
        chip.write(0, 0x55, &mut []);
        assert_eq!(latched(&chip), [0x8000; 2]);
        chip.write(1, 0xAA, &mut []);
        assert_eq!(latched(&chip), [0x81D0; 2]);
    }

    #[test]
    fn other_registers_have_fixed_values() {
        let chip = Mbc7::default();
        assert_eq!(
            [0, 1, 6, 7, 9, 15].map(|register| chip.read(register)),
            [0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0xFF]
        );
    }

    #[test]
    fn words_are_read_from_the_high_bit() {
        let mut writer = Writer::new();
        assert_eq!(writer.read(0), 0x0001);
        assert_eq!(writer.read(0x7F), 0xFEFF);
        // 続けて読むと次に進み、最後の次は先頭に戻る。
        assert_eq!(writer.receive(), 0x0001);
        // 番地の上の1ビットは見ない。
        assert_eq!(writer.read(0x81), 0x0203);
    }

    #[test]
    fn words_are_written_only_when_allowed() {
        let mut writer = Writer::new();
        let write = (0b01 << 8 | 5) << 16 | 0xABCD;
        assert!(!writer.send(write, 26));
        assert_eq!(writer.read(5), 0x0A0B);
        writer.send(ALLOW, 10);
        assert!(writer.send(write, 26));
        // 終わったことがわかる。
        assert_eq!(writer.output(), 1);
        assert_eq!(writer.memory[10..12], [0xAB, 0xCD]);
        assert_eq!(writer.read(5), 0xABCD);
        // 同じ値を書いても、変わったことにはならない。
        assert!(!writer.send(write, 26));
        writer.send(FORBID, 10);
        assert!(!writer.send(0b11 << 8 | 5, 10));
        assert_eq!(writer.read(5), 0xABCD);
    }

    #[test]
    fn words_can_be_erased_and_filled() {
        let mut writer = Writer::new();
        writer.send(ALLOW, 10);
        assert!(writer.send(0b11 << 8 | 5, 10));
        assert_eq!(
            [4, 5, 6].map(|word| writer.read(word)),
            [0x0809, 0xFFFF, 0x0C0D]
        );
        assert!(writer.send(0b0001 << 22 | 0x1234, 26));
        assert_eq!(writer.memory, [[0x12, 0x34]; 128].as_flattened());
        assert!(writer.send(0b0010 << 6, 10));
        assert_eq!(writer.memory, [0xFF; EEPROM_SIZE]);
    }

    #[test]
    fn commands_are_cut_off_by_releasing_the_chip() {
        let mut writer = Writer::new();
        writer.send(ALLOW, 10);
        // 値を1ビット残して、選ぶのをやめる。
        writer.send((0b01 << 8 | 5) << 15, 25);
        writer.pins(0x00);
        assert!(!writer.shift(true));
        assert_eq!(writer.read(5), 0x0A0B);
    }
}
