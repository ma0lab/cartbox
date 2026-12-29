use crate::Model;

/// カセットやメモリから OAM への転送。1サイクルに1バイト、全部で160バイト。
/// 転送中に CPU がほかのメモリへ触れる制限は、再現していない。
pub struct OamDma {
    /// FF46 に最後に書かれた値。
    page: u8,
    /// 書かれてから始まるまでの残りのサイクル数。0なら待っていない。
    wait: u8,
    source: u16,
    next: Option<u8>,
}

impl OamDma {
    pub fn after_boot(model: Model) -> Self {
        Self {
            page: match model {
                Model::Original => 0xFF,
                Model::Color => 0x00,
            },
            wait: 0,
            source: 0,
            next: None,
        }
    }

    /// 前の転送が動いていれば、次が始まるまで続く。
    pub fn start(&mut self, page: u8) {
        self.page = page;
        // 書いたサイクルと、その次のサイクルの後に始まる。
        self.wait = 2;
    }

    pub fn page(&self) -> u8 {
        self.page
    }

    pub fn is_running(&self) -> bool {
        self.next.is_some()
    }

    /// 1サイクル進め、写す番地と OAM の位置を返す。
    pub fn tick(&mut self) -> Option<(u16, u8)> {
        let copy = self
            .next
            .map(|index| (self.source + u16::from(index), index));
        self.next = self.next.map(|index| index + 1).filter(|next| *next < 0xA0);
        if self.wait > 0 {
            self.wait -= 1;
            if self.wait == 0 {
                // E000 以降は、C000 からの内容になる。
                let page = match self.page {
                    0xE0.. => self.page - 0x20,
                    page => page,
                };
                self.source = u16::from(page) << 8;
                self.next = Some(0);
            }
        }
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restarting_keeps_the_previous_transfer_until_the_next_begins() {
        let mut dma = OamDma::after_boot(Model::Original);
        dma.start(0xC1);
        assert_eq!([dma.tick(), dma.tick()], [None, None]);
        assert_eq!(dma.tick(), Some((0xC100, 0)));
        dma.start(0xF0);
        assert_eq!(
            [dma.tick(), dma.tick()],
            [Some((0xC101, 1)), Some((0xC102, 2))]
        );
        assert_eq!(dma.tick(), Some((0xD000, 0)));
        assert_eq!((1..200).filter_map(|_| dma.tick()).count(), 159);
        assert!(!dma.is_running());
    }
}
