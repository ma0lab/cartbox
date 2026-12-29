use crate::Model;

/// 8ビットを送り終えるまでに、元のクロックが1から0になる回数。1ビットにつき2回。
const TRANSFER_EDGES: u8 = 16;

/// GBカラーで、速い通信を選ぶ SC のビット。
const FAST: u8 = 1 << 1;
/// 元のクロックにする、内部カウンターのビット。
const CLOCK: u16 = 1 << 7;
const FAST_CLOCK: u16 = 1 << 2;

/// 通信ケーブル。相手はいない扱いで、受け取る値は常に FF。
pub struct Serial {
    model: Model,
    data: u8,
    control: u8,
    /// 送り終えるまでの残りの回数。0なら送っていない。
    remaining: u8,
    sent: Option<u8>,
}

impl Serial {
    pub fn new(model: Model) -> Self {
        Self {
            model,
            data: 0,
            control: match model {
                Model::Original => 0,
                Model::Color => 0x03,
            },
            remaining: 0,
            sent: None,
        }
    }

    /// 1サイクル進める。`fallen` は、内部カウンターのうち、1から0になったビット。
    /// 割り込みを出すときに `true` を返す。
    pub fn tick(&mut self, fallen: u16) -> bool {
        let clock = if self.is_fast() { FAST_CLOCK } else { CLOCK };
        if fallen & clock == 0 || self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        if self.remaining > 0 {
            return false;
        }
        self.data = 0xFF;
        self.control &= 0x7F;
        true
    }

    pub fn read(&self, address: u16) -> u8 {
        match address {
            0xFF01 => self.data,
            _ if self.model == Model::Color => self.control | 0x7C,
            _ => self.control | 0x7E,
        }
    }

    pub fn write(&mut self, address: u16, value: u8) {
        if address == 0xFF01 {
            self.data = value;
            return;
        }
        self.control = value;
        // 相手のクロックを待つ設定では、相手がいないので始まらない。
        if value & 0x81 == 0x81 {
            self.remaining = TRANSFER_EDGES;
            self.sent = Some(self.data);
        } else {
            self.remaining = 0;
        }
    }

    fn is_fast(&self) -> bool {
        self.model == Model::Color && self.control & FAST != 0
    }

    pub fn take_sent(&mut self) -> Option<u8> {
        self.sent.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_ends_after_sixteen_clock_edges() {
        let mut serial = Serial::new(Model::Original);
        serial.write(0xFF01, 0x12);
        serial.write(0xFF02, 0x81);
        for _ in 0..15 {
            assert!(!serial.tick(CLOCK));
            assert!(!serial.tick(!CLOCK));
        }
        assert_eq!((serial.read(0xFF01), serial.read(0xFF02)), (0x12, 0xFF));
        assert!(serial.tick(CLOCK));
        assert_eq!((serial.read(0xFF01), serial.read(0xFF02)), (0xFF, 0x7F));
        assert!(!serial.tick(CLOCK));
    }

    #[test]
    fn only_the_color_model_has_the_fast_clock() {
        for (model, clock, control) in [
            (Model::Original, CLOCK, 0x7F),
            (Model::Color, FAST_CLOCK, 0x7F),
        ] {
            let mut serial = Serial::new(model);
            serial.write(0xFF02, 0x83);
            assert!((0..16).all(|_| !serial.tick(!clock)));
            assert_eq!((0..16).filter(|_| serial.tick(clock)).count(), 1);
            assert_eq!(serial.read(0xFF02), control);
        }
        let mut serial = Serial::new(Model::Color);
        serial.write(0xFF02, 0x01);
        assert_eq!(serial.read(0xFF02), 0x7D);
    }
}
