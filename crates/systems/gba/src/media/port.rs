//! カセットの端子（GPIO）と、そこにつないだ時計とのやり取り。

use super::clock::{Clock, Registers};

/// 端子の番地。ROM の中の位置で表す。
const DATA: usize = 0xC4;
const DIRECTION: usize = 0xC6;
const CONTROL: usize = 0xC8;

/// 時計をつないだ端子。
const SCK: u8 = 1 << 0;
const SIO: u8 = 1 << 1;
const CS: u8 = 1 << 2;

/// 命令の上の4ビット。これ以外は命令ではない。
const COMMAND_MARK: u8 = 0b0110;

/// 時計の値の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Register {
    Status,
    DateTime,
    Time,
}

impl Register {
    /// 日付と時刻の7バイトのうち、使う部分の始まり。
    fn start(self) -> usize {
        if self == Self::Time { 4 } else { 0 }
    }

    /// 送るビットの数。
    fn length(self) -> usize {
        match self {
            Self::Status => 8,
            Self::DateTime => 56,
            Self::Time => 24,
        }
    }
}

/// 時計とのやり取りの、いまの段階。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Step {
    #[default]
    Command,
    /// 時計から読む。
    Read(Register),
    /// 時計に書く。
    Write(Register),
    Done,
}

#[derive(Default)]
pub struct Port {
    pub clock: Clock,
    /// ゲームが書いた端子の値。
    data: u8,
    /// 1のビットの端子が、カセットへの出力になる。
    direction: u8,
    /// 端子の番地を読めるか。読めないときは、ROM の中身が見える。
    is_readable: bool,
    step: Step,
    /// やり取りの途中の値と、済んだビットの数。
    buffer: Registers,
    count: usize,
    /// 時計が SIO に出している値。
    output: bool,
}

impl Port {
    /// 電源を入れ直す。時計は、電池で動き続ける。
    pub fn reset(&mut self) {
        *self = Self {
            clock: std::mem::take(&mut self.clock),
            ..Self::default()
        };
    }

    /// 端子の番地でないときと、読めない設定のときは `None`。
    pub fn read(&self, offset: usize) -> Option<u16> {
        let value = match offset {
            DATA => self.pins() | u8::from(self.output) << 1 & SIO & !self.direction,
            DIRECTION => self.direction,
            CONTROL => self.is_readable.into(),
            _ => return None,
        };
        self.is_readable.then_some(value.into())
    }

    /// 書き込む。時計の値や設定が変わったときに `true` を返す。
    pub fn write(&mut self, offset: usize, value: u16) -> bool {
        let value = value as u8 & 0x0F;
        let before = self.pins();
        match offset {
            DATA => self.data = value,
            DIRECTION => self.direction = value,
            CONTROL => self.is_readable = value & 1 != 0,
            _ => return false,
        }
        self.update(before)
    }

    /// カセットへ出ている値。
    fn pins(&self) -> u8 {
        self.data & self.direction
    }

    fn update(&mut self, before: u8) -> bool {
        let pins = self.pins();
        // CS を上げると、新しい命令が始まる。
        if before & pins & CS == 0 {
            self.start(Step::Command);
            return false;
        }
        match (before & SCK != 0, pins & SCK != 0) {
            (true, false) => {
                self.send();
                false
            }
            (false, true) => self.receive(pins & SIO != 0),
            _ => false,
        }
    }

    fn start(&mut self, step: Step) {
        self.step = step;
        self.count = 0;
        self.buffer = Registers::default();
    }

    /// 時計から1ビット出す。下のビットから順に出る。
    fn send(&mut self) {
        if let Step::Read(register) = self.step {
            let byte = self.buffer.get(self.count / 8);
            let is_left = self.count < register.length();
            self.output = is_left && byte.is_some_and(|byte| byte >> (self.count % 8) & 1 != 0);
            self.count += 1;
        }
    }

    /// 時計が1ビット受け取る。命令だけは、上のビットから順に来る。
    fn receive(&mut self, bit: bool) -> bool {
        match self.step {
            Step::Command => {
                self.buffer[0] = self.buffer[0] << 1 | u8::from(bit);
                self.count += 1;
                self.count == 8 && self.run(self.buffer[0])
            }
            Step::Write(register) => {
                self.buffer[self.count / 8] |= u8::from(bit) << (self.count % 8);
                self.count += 1;
                let is_done = self.count == register.length();
                if is_done {
                    self.store(register);
                    self.start(Step::Done);
                }
                is_done
            }
            Step::Read(_) | Step::Done => false,
        }
    }

    fn run(&mut self, command: u8) -> bool {
        self.start(Step::Done);
        if command >> 4 != COMMAND_MARK {
            return false;
        }
        let register = match command >> 1 & 7 {
            0 => {
                self.clock.reset();
                return true;
            }
            1 => Register::Status,
            2 => Register::DateTime,
            3 => Register::Time,
            // 割り込みを出す命令などには、対応していない。
            _ => return false,
        };
        if command & 1 == 0 {
            self.step = Step::Write(register);
            return false;
        }
        self.step = Step::Read(register);
        // 送っている間に時刻が進んでも、値が混ざらないよう、先に写しておく。
        if register == Register::Status {
            self.buffer[0] = self.clock.status();
        } else {
            self.buffer = self.clock.registers();
            self.buffer.rotate_left(register.start());
        }
        false
    }

    fn store(&mut self, register: Register) {
        if register == Register::Status {
            self.clock.set_status(self.buffer[0]);
            return;
        }
        let mut registers = self.clock.registers();
        let start = register.start();
        registers[start..].copy_from_slice(&self.buffer[..self.buffer.len() - start]);
        self.clock.set_registers(registers);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::Clock as Time;

    const STATUS: u8 = 0b0110_0010;
    const DATE_TIME: u8 = 0b0110_0100;
    const TIME: u8 = 0b0110_0110;
    const RESET: u8 = 0b0110_0000;
    const READ: u8 = 1;

    /// 2026年12月27日16時11分20秒の時計をつないだ端子。
    fn port() -> Port {
        let mut port = Port::default();
        port.write(CONTROL, 1);
        set_time(&mut port, 0);
        port
    }

    fn set_time(port: &mut Port, seconds: i64) {
        port.clock.set_time(Time {
            unix_seconds: 1_798_355_480 + seconds,
            utc_offset_seconds: 32_400,
        });
    }

    fn write_bit(port: &mut Port, bit: u8) -> bool {
        let value = u16::from(CS | bit << 1);
        port.write(DATA, value);
        port.write(DATA, value | u16::from(SCK))
    }

    fn command(port: &mut Port, command: u8) -> bool {
        port.write(DATA, SCK.into());
        port.write(DIRECTION, (SCK | SIO | CS).into());
        port.write(DATA, (SCK | CS).into());
        (0..8)
            .rev()
            .fold(false, |_, bit| write_bit(port, command >> bit & 1))
    }

    fn read<const N: usize>(port: &mut Port, register: u8) -> [u8; N] {
        command(port, register | READ);
        port.write(DIRECTION, (SCK | CS).into());
        [(); N].map(|()| {
            (0..8).fold(0, |value, bit| {
                port.write(DATA, CS.into());
                port.write(DATA, (CS | SCK).into());
                let is_set = port.read(DATA).unwrap() & u16::from(SIO) != 0;
                value | u8::from(is_set) << bit
            })
        })
    }

    /// 最後のビットで、時計が変わったかを返す。
    fn write(port: &mut Port, register: u8, values: &[u8]) -> bool {
        command(port, register);
        let mut has_changed = false;
        for value in values {
            for bit in 0..8 {
                assert!(!has_changed);
                has_changed = write_bit(port, value >> bit & 1);
            }
        }
        has_changed
    }

    #[test]
    fn games_read_the_date_and_time() {
        let mut port = port();
        assert_eq!(read(&mut port, STATUS), [0x40]);
        let expected = [0x26, 0x12, 0x27, 0, 0x96, 0x11, 0x20];
        assert_eq!(read(&mut port, DATE_TIME), expected);
        assert_eq!(read(&mut port, TIME), [0x96, 0x11, 0x20]);
        assert_eq!(read(&mut port, TIME), [0x96, 0x11, 0x20, 0], "余分に読む");
    }

    #[test]
    fn games_can_set_the_clock() {
        let mut port = port();
        assert!(write(&mut port, STATUS, &[0xFF]));
        assert_eq!(read(&mut port, STATUS), [0x6A]);
        let written = [0x05, 0x02, 0x03, 4, 0x05, 0x06, 0x07];
        assert!(write(&mut port, DATE_TIME, &written));
        assert_eq!(read(&mut port, DATE_TIME), written);
        assert!(write(&mut port, TIME, &[0x09, 0x08, 0x07]));
        set_time(&mut port, 1);
        assert_eq!(
            read(&mut port, DATE_TIME),
            [0x05, 0x02, 0x03, 4, 0x09, 0x08, 0x08]
        );
        assert!(command(&mut port, RESET));
        assert_eq!(read(&mut port, DATE_TIME), [0, 1, 1, 0, 0, 0, 0]);
    }

    #[test]
    fn unknown_commands_do_nothing() {
        let mut port = port();
        for unknown in [0b0110_1000, 0b0110_1100, 0b1001_0000] {
            assert!(!command(&mut port, unknown), "{unknown:08b}");
            assert!(!write_bit(&mut port, 1));
        }
        assert_eq!(read(&mut port, TIME), [0x96, 0x11, 0x20]);
    }

    #[test]
    fn the_time_does_not_change_while_it_is_sent() {
        let mut port = port();
        command(&mut port, TIME | READ);
        set_time(&mut port, 40);
        port.write(DIRECTION, (SCK | CS).into());
        let bits: u32 = (0..24)
            .map(|bit| {
                port.write(DATA, CS.into());
                port.write(DATA, (CS | SCK).into());
                u32::from(port.read(DATA).unwrap() >> 1 & 1) << bit
            })
            .sum();
        assert_eq!(bits, 0x20_1196);
    }

    #[test]
    fn a_new_command_replaces_an_unfinished_one() {
        let mut port = port();
        command(&mut port, DATE_TIME);
        write_bit(&mut port, 1);
        port.write(DATA, SCK.into());
        assert_eq!(read(&mut port, TIME), [0x96, 0x11, 0x20]);
        port.reset();
        assert_eq!(port.read(CONTROL), None);
        port.write(CONTROL, 1);
        assert_eq!(read(&mut port, TIME), [0x96, 0x11, 0x20]);
    }

    #[test]
    fn registers_are_visible_only_when_enabled() {
        let mut port = port();
        port.write(DIRECTION, 0x0F);
        port.write(DATA, 0x05);
        let read = |port: &Port| [DATA, DIRECTION, CONTROL].map(|offset| port.read(offset));
        assert_eq!(read(&port), [Some(5), Some(15), Some(1)]);
        port.write(CONTROL, 0);
        assert_eq!(read(&port), [None; 3]);
        assert_eq!(port.read(0xCA), None);
    }
}
