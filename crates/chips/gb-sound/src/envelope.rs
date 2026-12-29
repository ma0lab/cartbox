/// 時間とともに変わる音量。
#[derive(Default)]
pub struct Envelope {
    register: u8,
    volume: u8,
    timer: u8,
}

impl Envelope {
    pub fn write(&mut self, value: u8) {
        // 実機では、上がる向き・間隔0の設定を続けて書くと、音量が1つ上がる。
        if self.register & 0x0F == 8 && value & 0x0F == 8 {
            self.volume = (self.volume + 1) & 0x0F;
        }
        self.register = value;
    }

    /// 音量0から下がる設定のときは、音の出口ごと切れる。
    pub fn is_dac_on(&self) -> bool {
        self.register & 0xF8 != 0
    }

    pub fn volume(&self) -> u8 {
        self.volume
    }

    /// 波のまん中を0にした高さ（-15〜15）。鳴っていなければ0。
    pub fn swing(&self, is_active: bool, is_high: bool) -> i32 {
        let volume = i32::from(self.volume);
        match (is_active, is_high) {
            (false, _) => 0,
            (true, true) => volume,
            (true, false) => -volume,
        }
    }

    pub fn trigger(&mut self) {
        self.volume = self.register >> 4;
        self.timer = self.register & 7;
    }

    /// 1秒に64回進める。
    pub fn tick(&mut self) {
        let period = self.register & 7;
        if period == 0 {
            return;
        }
        self.timer = self.timer.wrapping_sub(1) & 7;
        if self.timer == 0 {
            self.timer = period;
            if self.register & 8 == 0 {
                self.volume = self.volume.saturating_sub(1);
            } else {
                self.volume = (self.volume + 1).min(15);
            }
        }
    }
}
