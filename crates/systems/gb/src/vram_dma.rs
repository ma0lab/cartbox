/// まとめて写す単位。
pub const BLOCK_SIZE: u16 = 16;

/// GBカラーの、画面用メモリへの高速な転送（FF51〜FF55）。写している間、CPU は止まる。
#[derive(Default)]
pub struct VramDma {
    source: u16,
    destination: u16,
    /// まだ写していないまとまりの数。
    remaining: u8,
    /// 行を描き終えるたびに、1つずつ写す。
    waits_for_hblank: bool,
    /// 次に CPU が動くときに、1つ写す。
    is_due: bool,
}

impl VramDma {
    pub fn read(&self, address: u16) -> u8 {
        match address {
            // 途中で止めたときも、残りの数が読める。写し終えたときは FF になる。
            0xFF55 => u8::from(!self.waits_for_hblank) << 7 | self.remaining.wrapping_sub(1) & 0x7F,
            _ => 0xFF,
        }
    }

    /// 転送元と転送先（FF51〜FF54）。
    pub fn write_address(&mut self, address: u16, value: u8) {
        let value = u16::from(value);
        match address {
            0xFF51 => self.source = value << 8 | self.source & 0xFF,
            0xFF52 => self.source = self.source & 0xFF00 | value & 0xF0,
            0xFF53 => self.destination = value << 8 | self.destination & 0xFF,
            _ => self.destination = self.destination & 0xFF00 | value & 0xF0,
        }
    }

    /// FF55 への書き込み。すぐに写すものがあれば、[`VramDma::is_due`] が `true` になる。
    /// `is_hblank` は、行を描き終えたあとか、画面が消えているか。
    pub fn start(&mut self, value: u8, is_hblank: bool) {
        let waits_for_hblank = value & 0x80 != 0;
        if self.waits_for_hblank && !waits_for_hblank {
            self.waits_for_hblank = false;
            self.is_due = false;
            return;
        }
        self.remaining = (value & 0x7F) + 1;
        self.waits_for_hblank = waits_for_hblank;
        self.is_due = !waits_for_hblank || is_hblank;
    }

    // まとめて写す途中で呼ばれても途切れないよう、次の2つは、行ごとの転送のときだけ `is_due` を変える。

    /// 行を描き終えたときに呼ぶ。
    pub fn enter_hblank(&mut self) {
        self.is_due |= self.waits_for_hblank;
    }

    /// 次の行へ移るときに呼ぶ。HALT などで写せなかった分は、次に行を描き終えるまで待つ。
    pub fn leave_hblank(&mut self) {
        self.is_due &= !self.waits_for_hblank;
    }

    pub fn is_due(&self) -> bool {
        self.is_due
    }

    /// 1つのまとまりの、転送元と転送先の先頭を返し、次へ進む。
    pub fn next_block(&mut self) -> (u16, u16) {
        let block = (self.source, self.destination);
        self.source = self.source.wrapping_add(BLOCK_SIZE);
        self.destination = self.destination.wrapping_add(BLOCK_SIZE);
        self.remaining -= 1;
        // 転送先が FFFF を超えると、残りがあっても終わる。
        if self.destination == 0 {
            self.remaining = 0;
        }
        self.is_due = !self.waits_for_hblank && self.remaining > 0;
        self.waits_for_hblank &= self.remaining > 0;
        block
    }
}
