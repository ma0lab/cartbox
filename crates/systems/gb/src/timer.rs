use crate::Model;

/// DIV・TIMA のタイマー。
///
/// TIMA は、内部カウンターの決まったビットが1から0になったときに進む。
pub struct Timer {
    /// 上位8ビットが DIV。クロックごとに進む。
    counter: u16,
    tima: u8,
    tma: u8,
    tac: u8,
    /// TIMA があふれた。次のサイクルで TMA を入れて割り込む。
    overflowed: bool,
    /// このサイクルで TMA を入れた。
    reloading: bool,
}

impl Timer {
    pub fn after_boot(model: Model) -> Self {
        Self {
            counter: match model {
                Model::Original => 0xABCC,
                Model::Color => 0x2678,
            },
            tima: 0,
            tma: 0,
            tac: 0,
            overflowed: false,
            reloading: false,
        }
    }

    /// 1サイクル進める。割り込みを出すときに `true` を返す。
    pub fn tick(&mut self) -> bool {
        self.reloading = std::mem::take(&mut self.overflowed);
        if self.reloading {
            self.tima = self.tma;
        }
        self.update(self.counter.wrapping_add(4), self.tac);
        self.reloading
    }

    /// 内部カウンター。通信ケーブルと音も、これを元に動く。
    pub fn counter(&self) -> u16 {
        self.counter
    }

    pub fn read(&self, address: u16) -> u8 {
        match address {
            0xFF04 => (self.counter >> 8) as u8,
            0xFF05 => self.tima,
            0xFF06 => self.tma,
            _ => self.tac | 0xF8,
        }
    }

    pub fn write(&mut self, address: u16, value: u8) {
        match address {
            0xFF04 => self.update(0, self.tac),
            0xFF05 if self.reloading => {}
            0xFF05 => {
                self.tima = value;
                self.overflowed = false;
            }
            0xFF06 => {
                self.tma = value;
                if self.reloading {
                    self.tima = value;
                }
            }
            _ => self.update(self.counter, value),
        }
    }

    fn update(&mut self, counter: u16, tac: u8) {
        let before = self.signal();
        self.counter = counter;
        self.tac = tac;
        if before && !self.signal() {
            (self.tima, self.overflowed) = self.tima.overflowing_add(1);
        }
    }

    fn signal(&self) -> bool {
        let bit = [9, 3, 5, 7][usize::from(self.tac & 3)];
        self.tac & 4 != 0 && self.counter >> bit & 1 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_reloads_one_cycle_later() {
        let mut timer = Timer::after_boot(Model::Original);
        timer.write(0xFF04, 0);
        timer.write(0xFF05, 0xFF);
        timer.write(0xFF06, 0x42);
        timer.write(0xFF07, 5); // 4サイクルごと

        let fired: Vec<_> = (0..5).map(|_| timer.tick()).collect();
        assert_eq!(fired, [false, false, false, false, true]);
        assert_eq!(timer.read(0xFF05), 0x42);
    }

    #[test]
    fn writing_tima_cancels_the_reload() {
        let mut timer = Timer::after_boot(Model::Original);
        timer.write(0xFF04, 0);
        timer.write(0xFF05, 0xFF);
        timer.write(0xFF07, 5);
        for _ in 0..4 {
            timer.tick();
        }
        timer.write(0xFF05, 0x10);
        assert!(!timer.tick());
        assert_eq!(timer.read(0xFF05), 0x10);
    }

    #[test]
    fn tac_selects_the_speed() {
        for (tac, cycles) in [(4, 256), (5, 4), (6, 16), (7, 64)] {
            let mut timer = Timer::after_boot(Model::Original);
            timer.write(0xFF04, 0);
            timer.write(0xFF07, tac);
            for _ in 0..cycles - 1 {
                timer.tick();
            }
            assert_eq!(timer.read(0xFF05), 0, "TAC={tac}");
            timer.tick();
            assert_eq!(timer.read(0xFF05), 1, "TAC={tac}");
        }
    }

    #[test]
    fn writes_in_the_reload_cycle() {
        let mut timer = Timer::after_boot(Model::Original);
        timer.write(0xFF04, 0);
        timer.write(0xFF05, 0xFF);
        timer.write(0xFF06, 0x42);
        timer.write(0xFF07, 5);
        for _ in 0..5 {
            timer.tick();
        }
        timer.write(0xFF05, 0x10);
        assert_eq!(timer.read(0xFF05), 0x42);
        timer.write(0xFF06, 0x24);
        assert_eq!(timer.read(0xFF05), 0x24);
    }

    #[test]
    fn writing_div_or_tac_can_advance_tima() {
        for address in [0xFF04, 0xFF07] {
            let mut timer = Timer::after_boot(Model::Original);
            timer.write(0xFF04, 0);
            timer.write(0xFF07, 5);
            // 内部カウンターを8にして、TIMA を進めるビット3を1にする。
            timer.tick();
            timer.tick();
            assert_eq!(timer.read(0xFF05), 0);
            timer.write(address, 0);
            assert_eq!(timer.read(0xFF05), 1, "{address:04X}");
        }
    }
}
