//! 命令のキャッシュ。4KBで、16バイトずつの256行に分かれている。
//!
//! メモリに書いても、キャッシュの中身は変わらない。古い命令が動き続けるのを、
//! 当てにしているゲームがある。

use super::{Bus, BusError};

const LINES: usize = 256;
const LINE_WORDS: usize = 4;

/// 設定のビット。
const TAG_TEST: u32 = 1 << 2;
const FULL_REFILL: u32 = 1 << 8;
const ENABLED: u32 = 1 << 11;

#[derive(Debug, Clone)]
pub struct Cache {
    /// 上の20ビットが番地で、下の4ビットが、命令ごとの「読んである」の印。
    tags: [u32; LINES],
    codes: [[u32; LINE_WORDS]; LINES],
    pub control: u32,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            tags: [0; LINES],
            codes: [[0; LINE_WORDS]; LINES],
            control: 0,
        }
    }
}

fn place(address: u32) -> (usize, usize) {
    (address as usize >> 4 & 0xFF, address as usize >> 2 & 3)
}

/// 番地のうち、行の印に残す部分。同じメモリを指す番地は、同じ値になる。
fn tag(address: u32) -> u32 {
    address & 0x1FFF_F000
}

impl Cache {
    pub fn fetch<B: Bus>(&mut self, bus: &mut B, address: u32) -> Result<u32, BusError> {
        let is_cached = address & 0x7FFF_FFFF < 0x2000_0000;
        if !is_cached || self.control & ENABLED == 0 {
            let mut words = [0];
            bus.fetch(address, &mut words)?;
            return Ok(words[0]);
        }
        let (line, word) = place(address);
        let is_same_place = self.tags[line] & !0xF == tag(address);
        if !is_same_place || self.tags[line] & 1 << word == 0 {
            // 別の番地の行なら、読む命令から終わりまでを読む。同じ番地の行で、その命令だけが
            // まだなら、行の先頭から読み直す。
            let start = if is_same_place { 0 } else { word };
            let end = if word == 0 && self.control & FULL_REFILL == 0 {
                2
            } else {
                LINE_WORDS
            };
            let first = address & !0xF | (start as u32) << 2;
            bus.fetch(first, &mut self.codes[line][start..end])?;
            if !is_same_place {
                self.tags[line] = tag(address);
            }
            self.tags[line] |= (1 << end) - (1 << start);
        }
        Ok(self.codes[line][word])
    }

    /// メモリから切り離している間の、`address` を含む4バイトの読み込み。
    pub fn read(&self, address: u32) -> u32 {
        let (line, word) = place(address);
        if self.control & TAG_TEST == 0 {
            return self.codes[line][word];
        }
        let is_same_place = self.tags[line] & !0xF == tag(address);
        self.tags[line] & 0xF | u32::from(is_same_place) << 4
    }

    /// メモリから切り離している間の書き込み。中身を捨てるのに使われる。
    pub fn write(&mut self, address: u32, value: u32) {
        let (line, word) = place(address);
        if self.control & TAG_TEST != 0 {
            self.tags[line] = tag(address) | value & 0xF;
        } else if self.control & ENABLED != 0 {
            self.codes[line][word] = value;
        }
    }
}
