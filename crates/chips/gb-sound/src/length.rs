use crate::Model;

/// 決まった時間で音を止めるカウンター。
#[derive(Clone, Copy)]
pub struct Length {
    counter: u16,
    max: u16,
    enabled: bool,
}

impl Length {
    pub fn new(max: u16) -> Self {
        Self {
            counter: 0,
            max,
            enabled: false,
        }
    }

    pub fn set(&mut self, value: u8) {
        self.counter = self.max - (u16::from(value) & (self.max - 1));
    }

    /// 音の回路の電源を切ったあとの状態。初代 GB では、残りの長さは消えない。
    pub fn powered_off(self, model: Model) -> Self {
        match model {
            Model::Original => Self {
                enabled: false,
                ..self
            },
            Model::Color | Model::Advance => Self::new(self.max),
        }
    }

    /// 1秒に256回進める。音を止めるときに `true` を返す。
    pub fn tick(&mut self) -> bool {
        self.enabled && self.count_down()
    }

    /// NRx4 への書き込み。`extra` は、次の段でカウンターが進まない時期かどうか。
    /// この時期に有効にすると、その場で1つ進む。音を止めるときに `true` を返す。
    pub fn control(&mut self, value: u8, extra: bool) -> bool {
        let was_enabled = std::mem::replace(&mut self.enabled, value & 0x40 != 0);
        let extra = extra && self.enabled;
        let ended = extra && !was_enabled && self.count_down();
        let trigger = value & 0x80 != 0;
        if trigger && self.counter == 0 {
            self.counter = self.max - u16::from(extra);
        }
        ended && !trigger
    }

    fn count_down(&mut self) -> bool {
        if self.counter == 0 {
            return false;
        }
        self.counter -= 1;
        self.counter == 0
    }
}
