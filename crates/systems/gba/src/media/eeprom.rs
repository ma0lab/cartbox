//! EEPROM。1ビットずつ読み書きする。
//!
//! 命令の長さは、部品の大きさで決まる。長さを見れば、大きさも分かる。
//! 実物では、書き込みに時間がかかる。ここでは、すぐに終わる。

pub const SMALL_SIZE: usize = 0x200;
pub const LARGE_SIZE: usize = 0x2000;

/// 一度に読み書きするバイト数。
const BLOCK_SIZE: usize = 8;
/// データの前に読める、意味の無いビットの数。
const DUMMY_BITS: u32 = 4;

/// 受け取り終えた命令。
pub struct Command {
    /// この命令を使う部品の大きさ。
    pub size: usize,
    block: usize,
    /// 書き込むデータ。読む命令では `None`。
    data: Option<u64>,
}

#[derive(Default)]
pub struct Eeprom {
    /// 受け取ったビット。最後のものが、ビット0。
    received: u128,
    received_count: u32,
    /// これから返すデータと、残りのビットの数。
    data: u64,
    left: u32,
}

impl Eeprom {
    pub fn write(&mut self, bit: bool) {
        self.received = self.received << 1 | u128::from(bit);
        self.received_count = self.received_count.saturating_add(1);
    }

    /// 受け取ったビットを、命令として取り出す。命令の終わりは、次に読まれるまで分からない。
    pub fn take_command(&mut self) -> Option<Command> {
        let count = std::mem::take(&mut self.received_count);
        // 最後の1ビットは、終わりの印。
        let bits = std::mem::take(&mut self.received) >> 1;
        let (size, address_bits, has_data) = match count {
            9 => (SMALL_SIZE, 6, false),
            17 => (LARGE_SIZE, 14, false),
            73 => (SMALL_SIZE, 6, true),
            81 => (LARGE_SIZE, 14, true),
            _ => return None,
        };
        let data = has_data.then_some(bits as u64);
        let bits = if has_data { bits >> 64 } else { bits };
        let kind = bits >> address_bits;
        if kind != if has_data { 0b10 } else { 0b11 } {
            return None;
        }
        // 大きい部品でも、番地は下の10ビットだけが使われる。
        let block = bits as usize % (size / BLOCK_SIZE);
        Some(Command { size, block, data })
    }

    /// 命令を行う。メモリの中身が変わったときに `true` を返す。
    pub fn run(&mut self, command: &Command, memory: &mut [u8]) -> bool {
        let block = &mut memory[BLOCK_SIZE * command.block..][..BLOCK_SIZE];
        let current = u64::from_be_bytes(block.try_into().unwrap());
        let Some(data) = command.data else {
            self.data = current;
            self.left = DUMMY_BITS + u64::BITS;
            return false;
        };
        self.left = 0;
        block.copy_from_slice(&data.to_be_bytes());
        data != current
    }

    /// 1ビット読む。返すデータが無いときは、書き込みが終わった印の1になる。
    pub fn read(&mut self) -> bool {
        if self.left == 0 {
            return true;
        }
        self.left -= 1;
        self.left < u64::BITS && self.data >> self.left & 1 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(eeprom: &mut Eeprom, bits: &str) {
        for bit in bits.chars().filter(|bit| *bit != ' ') {
            eeprom.write(bit == '1');
        }
    }

    /// 受け取った命令を行い、部品の大きさと、中身が変わったかを返す。
    fn run(eeprom: &mut Eeprom, memory: &mut [u8]) -> Option<(usize, bool)> {
        let command = eeprom.take_command()?;
        Some((command.size, eeprom.run(&command, memory)))
    }

    fn receive(eeprom: &mut Eeprom) -> u64 {
        for _ in 0..DUMMY_BITS {
            assert!(!eeprom.read());
        }
        (0..64).fold(0, |data, _| data << 1 | u64::from(eeprom.read()))
    }

    #[test]
    fn blocks_are_written_and_read_back() {
        const DATA: u64 = 0x8123_4567_89AB_CDEE;
        for (size, address) in [(SMALL_SIZE, "000010"), (LARGE_SIZE, "11110000000010")] {
            let (mut eeprom, mut memory) = (Eeprom::default(), vec![0xFF; size]);
            send(&mut eeprom, &format!("10 {address} {DATA:064b} 0"));
            assert_eq!(run(&mut eeprom, &mut memory), Some((size, true)));
            assert!(eeprom.read(), "書き込みが終わった印");
            assert_eq!(memory[0x10..0x18], DATA.to_be_bytes());
            assert_eq!([memory[0x0F], memory[0x18]], [0xFF; 2]);

            send(&mut eeprom, &format!("11 {address} 0"));
            assert_eq!(run(&mut eeprom, &mut memory), Some((size, false)));
            assert_eq!(receive(&mut eeprom), DATA);
            assert!(eeprom.read());

            // 同じ中身を書いても、変わったことにはしない。
            send(&mut eeprom, &format!("10 {address} {DATA:064b} 0"));
            assert_eq!(run(&mut eeprom, &mut memory), Some((size, false)));
        }
    }

    #[test]
    fn broken_commands_are_ignored() {
        let (mut eeprom, mut memory) = (Eeprom::default(), vec![0xFF; SMALL_SIZE]);
        for bits in ["", "11 000000", "01 000000 0", "10 000000 0"] {
            send(&mut eeprom, bits);
            assert_eq!(run(&mut eeprom, &mut memory), None, "{bits}");
        }
        for _ in 0..1000 {
            eeprom.write(true);
        }
        assert_eq!(run(&mut eeprom, &mut memory), None);
        // 次の命令は、正しく受け取れる。
        send(&mut eeprom, "11 000000 0");
        assert_eq!(run(&mut eeprom, &mut memory), Some((SMALL_SIZE, false)));
    }
}
