//! 3Dの座標と色を計算する部品（GTE）。
//!
//! 値は、16ビットや32ビットの固定小数点。あふれたかどうかは [`Gte::flags`] に残る。

mod commands;
mod divide;
pub mod exact;

use exact::Exact;

/// 座標や色の、3つ組。
type Vector<T> = [T; 3];
type Matrix = [Vector<i16>; 3];

/// FLAG のうち、最上位のビットにまとめられるもの。
const ERRORS: u32 = 0x7F87_E000;
/// FLAG の書き込めるビット。
const FLAG_MASK: u32 = 0x7FFF_F000;

#[derive(Debug, Clone, Default)]
pub struct Gte {
    /// 頂点か、面の向き（V0〜V2）。
    vectors: [Vector<i16>; 3],
    /// 元の色と、描画の命令の番号。
    color: [u8; 4],
    /// 平均の奥行き（OTZ）。
    average_depth: u16,
    /// 計算の途中の値。先頭が IR0。
    ir: [i16; 4],
    /// 直前の3つの頂点の、画面での位置。
    points: [[i16; 2]; 3],
    /// 直前の4つの頂点の奥行き。
    depths: [u16; 4],
    /// 直前の3つの色。
    colors: [[u8; 4]; 3],
    /// 使われていない、値を置けるだけのレジスタ。
    spare: u32,
    /// 計算の途中の、大きい値。先頭が MAC0。
    mac: [i32; 4],
    /// 先頭に続くビットを数える値（LZCS）。
    counted: u32,
    /// 回転・光の向き・光の色。
    matrices: [Matrix; 3],
    /// 平行移動・背景の色・遠くの色。
    translations: [Vector<i32>; 3],
    /// 画面の中心。
    center: [i32; 2],
    /// 画面までの距離（H）。
    distance: u16,
    /// 奥行きから、遠くの色を混ぜる割合を決める値（DQA・DQB）。
    depth_scale: i16,
    depth_offset: i32,
    /// 3点と4点の、平均の奥行きに掛ける値。
    average_scales: [i16; 2],
    flags: u32,
    /// `points` の、端数まで求めた位置。
    exact_points: [Exact; 3],
}

/// COP2 の命令のうち、計算をするものか。
pub fn is_command(opcode: u32) -> bool {
    opcode >> 25 == 0x25
}

/// 計算にかかるクロック数。
pub fn cycles(opcode: u32) -> u64 {
    match opcode & 0x3F {
        0x01 => 15,
        0x0C | 0x2E => 6,
        0x06 | 0x10 | 0x11 | 0x12 | 0x29 => 8,
        0x13 => 19,
        0x14 => 13,
        0x16 => 44,
        0x1B | 0x2A => 17,
        0x1C => 11,
        0x1E => 14,
        0x20 => 30,
        0x28 | 0x2D | 0x3D | 0x3E => 5,
        0x30 => 23,
        0x3F => 39,
        _ => 0,
    }
}

fn pack([low, high]: [i16; 2]) -> u32 {
    u32::from(low as u16) | u32::from(high as u16) << 16
}

fn unpack(value: u32) -> [i16; 2] {
    [value as i16, (value >> 16) as i16]
}

/// 符号つきの16ビットを、32ビットに広げる。
fn extend(value: i16) -> u32 {
    value as u32
}

/// 行列の5つのレジスタのうち、`index` 番目。2つずつ、左上から順に入っている。
fn read_matrix(matrix: &Matrix, index: usize) -> u32 {
    let at = |index: usize| matrix[index / 3][index % 3];
    if index == 4 {
        extend(at(8))
    } else {
        pack([at(2 * index), at(2 * index + 1)])
    }
}

fn write_matrix(matrix: &mut Matrix, index: usize, value: u32) {
    for (offset, value) in unpack(value).into_iter().enumerate() {
        let index = 2 * index + offset;
        if index < 9 {
            matrix[index / 3][index % 3] = value;
        }
    }
}

impl Gte {
    /// 0〜31がデータ、32〜63が設定のレジスタ。
    pub fn read(&self, register: usize) -> u32 {
        match register {
            0 | 2 | 4 => {
                let [x, y, _] = self.vectors[register / 2];
                pack([x, y])
            }
            1 | 3 | 5 => extend(self.vectors[register / 2][2]),
            6 => u32::from_le_bytes(self.color),
            7 => self.average_depth.into(),
            8..=11 => extend(self.ir[register - 8]),
            12..=14 => pack(self.points[register - 12]),
            15 => pack(self.points[2]),
            16..=19 => self.depths[register - 16].into(),
            20..=22 => u32::from_le_bytes(self.colors[register - 20]),
            23 => self.spare,
            24..=27 => self.mac[register - 24] as u32,
            28 | 29 => self.short_color(),
            30 => self.counted,
            31 => (self.counted ^ (self.counted as i32 >> 31) as u32).leading_zeros(),
            32..=36 | 40..=44 | 48..=52 => {
                read_matrix(&self.matrices[register / 8 - 4], register % 8)
            }
            37..=39 | 45..=47 | 53..=55 => {
                self.translations[register / 8 - 4][register % 8 - 5] as u32
            }
            56 | 57 => self.center[register - 56] as u32,
            // 符号の無い値なのに、符号つきとして広げて読まれる。
            58 => extend(self.distance as i16),
            59 => extend(self.depth_scale),
            60 => self.depth_offset as u32,
            61 | 62 => extend(self.average_scales[register - 61]),
            _ => self.flags,
        }
    }

    pub fn write(&mut self, register: usize, value: u32) {
        match register {
            0 | 2 | 4 => self.vectors[register / 2][..2].copy_from_slice(&unpack(value)),
            1 | 3 | 5 => self.vectors[register / 2][2] = value as i16,
            6 => self.color = value.to_le_bytes(),
            7 => self.average_depth = value as u16,
            8..=11 => self.ir[register - 8] = value as i16,
            12..=14 => self.points[register - 12] = unpack(value),
            15 => self.push_point(unpack(value)),
            16..=19 => self.depths[register - 16] = value as u16,
            20..=22 => self.colors[register - 20] = value.to_le_bytes(),
            23 => self.spare = value,
            24..=27 => self.mac[register - 24] = value as i32,
            28 => {
                for (index, ir) in self.ir[1..].iter_mut().enumerate() {
                    *ir = (value >> (5 * index) & 0x1F) as i16 * 0x80;
                }
            }
            30 => self.counted = value,
            // 計算で決まるレジスタ。
            29 | 31 => {}
            32..=36 | 40..=44 | 48..=52 => {
                write_matrix(&mut self.matrices[register / 8 - 4], register % 8, value);
            }
            37..=39 | 45..=47 | 53..=55 => {
                self.translations[register / 8 - 4][register % 8 - 5] = value as i32;
            }
            56 | 57 => self.center[register - 56] = value as i32,
            58 => self.distance = value as u16,
            59 => self.depth_scale = value as i16,
            60 => self.depth_offset = value as i32,
            61 | 62 => self.average_scales[register - 61] = value as i16,
            _ => {
                self.flags = value & FLAG_MASK;
                self.summarize_flags();
            }
        }
    }

    /// `register` の値の、端数まで求めた位置。
    pub fn exact(&self, register: usize) -> Exact {
        match register {
            12..=14 => self.exact_points[register - 12],
            15 => self.exact_points[2],
            _ => Exact::default(),
        }
    }

    /// [`Gte::write`] で書いた値に、端数まで求めた位置を添える。
    pub fn set_exact(&mut self, register: usize, exact: Exact) {
        match register {
            12..=14 => self.exact_points[register - 12] = exact,
            15 => self.exact_points[2] = exact,
            _ => {}
        }
    }

    /// IR1〜IR3 を、5ビットずつの色に縮めたもの。
    fn short_color(&self) -> u32 {
        let channels = self.ir[1..].iter().enumerate();
        channels.fold(0, |color, (index, ir)| {
            color | ((ir >> 7).clamp(0, 0x1F) as u32) << (5 * index)
        })
    }

    fn push_point(&mut self, point: [i16; 2]) {
        self.points = [self.points[1], self.points[2], point];
        let [_, second, third] = self.exact_points;
        self.exact_points = [second, third, Exact::default()];
    }

    fn summarize_flags(&mut self) {
        if self.flags & ERRORS != 0 {
            self.flags |= 1 << 31;
        }
    }
}
