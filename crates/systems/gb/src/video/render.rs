//! 1行分の描画。行の途中でのレジスタの変化は反映しない。

use super::{VRAM_BANK_SIZE, Video, WIDTH, lcdc};
use crate::Model;

/// 1行に出せるスプライトの数。
const MAX_OBJECTS: usize = 10;
/// 色番号0〜3の明るさ。
const SHADES: [u8; 4] = [0xFF, 0xAA, 0x55, 0x00];

/// タイルとスプライトの、描き方の指定。
#[derive(Clone, Copy, Default)]
struct Attributes(u8);

impl Attributes {
    /// 背景では、スプライトより手前に出す。スプライトでは、背景の後ろに隠す。
    fn has_priority(self) -> bool {
        self.0 & 0x80 != 0
    }

    fn flips_vertically(self) -> bool {
        self.0 & 0x40 != 0
    }

    fn flips_horizontally(self) -> bool {
        self.0 & 0x20 != 0
    }

    /// 初代 GB の、2つのスプライト用パレットの番号。
    fn original_palette(self) -> usize {
        usize::from(self.0 >> 4 & 1)
    }

    /// タイルの絵が入っている、画面用メモリの先頭。
    fn bank(self) -> usize {
        usize::from(self.0 >> 3 & 1) * VRAM_BANK_SIZE
    }

    fn palette(self) -> u8 {
        self.0 & 7
    }
}

/// 背景の1ドット。
#[derive(Clone, Copy, Default)]
struct Dot {
    color: u8,
    /// 初代 GB では、いつも0になる。
    attributes: Attributes,
}

#[derive(Clone, Copy)]
struct Object {
    /// 画面の左上から見た位置。
    x: i16,
    y: i16,
    tile: u8,
    attributes: Attributes,
}

impl Video {
    pub(super) fn render_line(&mut self) {
        let mut dots = [Dot::default(); WIDTH];
        self.draw_background(&mut dots);
        self.draw_window(&mut dots);
        // 描かないときも、ウィンドウの行は進む。
        if self.lcdc & lcdc::BACKGROUND == 0 && self.model == Model::Original {
            dots.fill(Dot::default());
        }
        let mut pixels = dots.map(|dot| match self.model {
            Model::Original => shade(self.bgp, dot.color),
            Model::Color => self
                .background_palettes
                .color(dot.attributes.palette(), dot.color),
        });
        if self.lcdc & lcdc::OBJECTS != 0 {
            self.draw_objects(&dots, &mut pixels);
        }

        let start = usize::from(self.line) * WIDTH * 4;
        let row = &mut self.drawing[start..start + WIDTH * 4];
        for (pixel, [red, green, blue]) in row.chunks_exact_mut(4).zip(pixels) {
            pixel.copy_from_slice(&[red, green, blue, 0xFF]);
        }
    }

    fn draw_background(&self, dots: &mut [Dot; WIDTH]) {
        let y = self.line.wrapping_add(self.scy);
        for (x, dot) in dots.iter_mut().enumerate() {
            let x = (x as u8).wrapping_add(self.scx);
            *dot = self.map_dot(lcdc::BACKGROUND_MAP, x, y);
        }
    }

    fn draw_window(&mut self, dots: &mut [Dot; WIDTH]) {
        // WX は、左端が7。
        let left = i16::from(self.wx) - 7;
        if self.lcdc & lcdc::WINDOW == 0 || !self.window_reached || left >= WIDTH as i16 {
            return;
        }
        for x in left.max(0)..WIDTH as i16 {
            dots[x as usize] = self.map_dot(lcdc::WINDOW_MAP, (x - left) as u8, self.window_line);
        }
        self.window_line += 1;
    }

    fn draw_objects(&self, dots: &[Dot; WIDTH], pixels: &mut [[u8; 3]; WIDTH]) {
        // GBカラーでは、背景を描かない設定が、スプライトをいつも手前に出す設定になる。
        let can_hide = self.lcdc & lcdc::BACKGROUND != 0 || self.model == Model::Original;
        let height = self.object_height();
        let line = i16::from(self.line);
        // 手前のスプライトが、背景の後ろに隠れる場合も含めて、その点を取る。
        let mut taken = [false; WIDTH];
        let mut objects = self.objects_on_line();
        // 初代 GB では、左にあるほど手前。同じ位置なら OAM の順。GBカラーでは、いつも OAM の順。
        if self.model == Model::Original {
            objects.sort_by_key(|object| object.x);
        }
        for object in objects {
            let attributes = object.attributes;
            let row = (line - object.y) as u8;
            let row = if attributes.flips_vertically() {
                height as u8 - 1 - row
            } else {
                row
            };
            let tile = if height == 16 {
                object.tile & 0xFE
            } else {
                object.tile
            };
            let address = usize::from(tile) * 16 + usize::from(row) * 2;
            for column in 0..8 {
                let Ok(x) = usize::try_from(object.x + i16::from(column)) else {
                    continue;
                };
                if x >= WIDTH || taken[x] {
                    continue;
                }
                let color = self.tile_color(address, column, attributes);
                if color == 0 {
                    continue;
                }
                taken[x] = true;
                let is_behind = attributes.has_priority() || dots[x].attributes.has_priority();
                if !(can_hide && is_behind) || dots[x].color == 0 {
                    pixels[x] = match self.model {
                        Model::Original => shade(self.obp[attributes.original_palette()], color),
                        Model::Color => self.object_palettes.color(attributes.palette(), color),
                    };
                }
            }
        }
    }

    fn object_height(&self) -> i16 {
        if self.lcdc & lcdc::TALL_OBJECTS != 0 {
            16
        } else {
            8
        }
    }

    /// この行に出るスプライトを、OAM の順に返す。
    fn objects_on_line(&self) -> Vec<Object> {
        let height = self.object_height();
        let line = i16::from(self.line);
        self.oam
            .chunks_exact(4)
            .enumerate()
            .filter(|(index, _)| self.hidden_objects >> index & 1 == 0)
            .map(|(_, entry)| Object {
                y: i16::from(entry[0]) - 16,
                x: i16::from(entry[1]) - 8,
                tile: entry[2],
                attributes: self.object_attributes(entry[3]),
            })
            .filter(|object| (object.y..object.y + height).contains(&line))
            .take(MAX_OBJECTS)
            .collect()
    }

    /// 初代 GB では、GBカラー用の指定は無視される。
    fn object_attributes(&self, value: u8) -> Attributes {
        match self.model {
            Model::Original => Attributes(value & 0xF0),
            Model::Color => Attributes(value),
        }
    }

    /// モード3が延びる長さ。ウィンドウで延びる分は省いている。
    pub(super) fn extra_drawing_dots(&self) -> u16 {
        let scroll = u16::from(self.scx % 8);
        let mut objects = 0;
        if self.lcdc & lcdc::OBJECTS != 0 {
            let mut previous_tile = None;
            let mut on_line = self.objects_on_line();
            on_line.sort_by_key(|object| object.x);
            for object in on_line {
                if object.x >= WIDTH as i16 {
                    continue;
                }
                // 背景のタイルごとに、最初の1つだけは読み込みを待つ。
                let position = (object.x + 8) as u16 + scroll;
                if previous_tile.replace(position / 8) != Some(position / 8) {
                    objects += 5 - (position % 8).min(5);
                }
                objects += 6;
            }
        }
        scroll.next_multiple_of(4) + objects / 4 * 4
    }

    /// 256×256 のタイルの地図から、1ドットを取る。
    fn map_dot(&self, map_bit: u8, x: u8, y: u8) -> Dot {
        let map = if self.lcdc & map_bit != 0 {
            0x1C00
        } else {
            0x1800
        };
        let position = map + usize::from(y / 8) * 32 + usize::from(x / 8);
        let tile = self.vram[position];
        // GBカラーでは、2つ目のメモリの同じ位置に、描き方の指定がある。
        let attributes = Attributes(self.vram[VRAM_BANK_SIZE + position]);
        let base = if self.lcdc & lcdc::TILE_DATA != 0 {
            usize::from(tile) * 16
        } else {
            // 9000 を中心に、符号つきの番号で選ぶ。
            0x1000_usize.wrapping_add_signed(isize::from(tile as i8) * 16)
        };
        let mut row = y % 8;
        if attributes.flips_vertically() {
            row = 7 - row;
        }
        let address = base + usize::from(row) * 2;
        Dot {
            color: self.tile_color(address, x % 8, attributes),
            attributes,
        }
    }

    /// タイルの1行（2バイト）から、左から `column` 番目の色番号を取る。
    /// `address` は、メモリの番号を除いた位置。
    fn tile_color(&self, address: usize, column: u8, attributes: Attributes) -> u8 {
        let address = attributes.bank() + address;
        let bit = if attributes.flips_horizontally() {
            column
        } else {
            7 - column
        };
        let low = self.vram[address] >> bit & 1;
        let high = self.vram[address + 1] >> bit & 1;
        high << 1 | low
    }
}

/// 初代 GB のパレットを通した明るさ。
fn shade(palette: u8, color: u8) -> [u8; 3] {
    [SHADES[usize::from(palette >> (color * 2) & 3)]; 3]
}

#[cfg(test)]
mod tests {
    use super::super::tests::start;
    use super::*;

    const TILE_1: usize = 0x0010;

    /// 0行目を描いて、色番号（E4 のパレットなので明るさと1対1）で返す。
    fn draw(video: &mut Video) -> Vec<u8> {
        draw_at(video, 0)
    }

    fn draw_at(video: &mut Video, line: u8) -> Vec<u8> {
        video.line = line;
        video.render_line();
        video.drawing[usize::from(line) * WIDTH * 4..][..WIDTH * 4]
            .chunks_exact(4)
            .map(|pixel| SHADES.iter().position(|shade| *shade == pixel[0]).unwrap() as u8)
            .collect()
    }

    /// 番号1のタイルの全行を、左から 3,2,1,0,0,0,0,0 にする。
    fn with_tile(lcdc: u8) -> Video {
        let mut video = start(lcdc);
        for row in 0..8 {
            video.vram[TILE_1 + row * 2] = 0b1010_0000;
            video.vram[TILE_1 + row * 2 + 1] = 0b1100_0000;
        }
        video.obp = [0xE4; 2];
        video
    }

    fn put_object(video: &mut Video, index: usize, x: u8, tile: u8, attributes: u8) {
        video.oam[index * 4..][..4].copy_from_slice(&[16, x + 8, tile, attributes]);
    }

    #[test]
    fn background_scrolls_and_wraps() {
        let mut video = with_tile(lcdc::BACKGROUND | lcdc::TILE_DATA);
        video.vram[0x1800] = 1;
        assert_eq!(draw(&mut video)[..5], [3, 2, 1, 0, 0]);
        video.scx = 255;
        assert_eq!(draw(&mut video)[..5], [0, 3, 2, 1, 0]);
        video.scy = 8;
        assert_eq!(draw(&mut video)[..5], [0; 5]);
    }

    #[test]
    fn signed_tile_numbers_start_from_9000() {
        let mut video = start(lcdc::BACKGROUND);
        video.vram[0x1000] = 0x80; // 番号0
        video.vram[0x0FF0] = 0x40; // 番号-1
        video.vram[0x1801] = 0xFF;
        assert_eq!(draw(&mut video)[..10], [1, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn window_keeps_its_own_line() {
        let mut video = with_tile(lcdc::BACKGROUND | lcdc::TILE_DATA | lcdc::WINDOW);
        video.lcdc |= lcdc::WINDOW_MAP;
        video.vram[0x1C00] = 1;
        video.wx = 7 + 4;
        assert_eq!(draw(&mut video)[..8], [0; 8]);
        video.window_reached = true;
        assert_eq!(draw_at(&mut video, 1)[..8], [0, 0, 0, 0, 3, 2, 1, 0]);
        // 隠した行では、ウィンドウの行は進まない。
        video.wx = 167;
        draw_at(&mut video, 2);
        assert_eq!(video.window_line, 1);
        video.wx = 6;
        assert_eq!(draw_at(&mut video, 3)[..4], [2, 1, 0, 0]);
        assert_eq!(video.window_line, 2);
        // 描かない行では、ウィンドウの行は進む。
        video.lcdc &= !lcdc::BACKGROUND;
        assert_eq!(draw_at(&mut video, 4), [0; WIDTH]);
        assert_eq!(video.window_line, 3);
    }

    #[test]
    fn left_object_wins_and_then_oam_order() {
        let mut video = with_tile(lcdc::OBJECTS);
        video.obp[1] = 0b0101_0100; // 1〜3 をすべて1にする
        put_object(&mut video, 0, 11, 1, 0x10);
        put_object(&mut video, 1, 10, 1, 0);
        assert_eq!(draw(&mut video)[10..14], [3, 2, 1, 1]);
        put_object(&mut video, 1, 11, 1, 0);
        assert_eq!(draw(&mut video)[10..14], [0, 1, 1, 1]);
    }

    #[test]
    fn object_behind_background_still_hides_other_objects() {
        let mut video = with_tile(lcdc::OBJECTS | lcdc::BACKGROUND | lcdc::TILE_DATA);
        // 背景は 3,2,1,0。手前のスプライトは背景の後ろ、奥のスプライトは前。
        video.vram[0x1800] = 1;
        put_object(&mut video, 0, 1, 1, 0x80);
        put_object(&mut video, 1, 2, 1, 0);
        assert_eq!(draw(&mut video)[..6], [3, 2, 1, 1, 1, 0]);
    }

    #[test]
    fn objects_flip_and_use_two_tiles_when_tall() {
        let mut video = with_tile(lcdc::OBJECTS | lcdc::TALL_OBJECTS);
        // 番号1を指定しても、上は番号0、下は番号1になる。
        put_object(&mut video, 0, 0, 1, 0);
        assert_eq!(draw(&mut video)[..3], [0, 0, 0]);
        assert_eq!(draw_at(&mut video, 8)[..3], [3, 2, 1]);
        put_object(&mut video, 0, 0, 1, 0x60);
        assert_eq!(draw(&mut video)[..8], [0, 0, 0, 0, 0, 1, 2, 3]);
    }

    #[test]
    fn only_ten_objects_fit_on_a_line() {
        let mut video = with_tile(lcdc::OBJECTS);
        for index in 0..11 {
            put_object(&mut video, index, index as u8 * 8, 1, 0);
        }
        let line = draw(&mut video);
        assert_eq!((line[72], line[80]), (3, 0));
        // DMA で見つからなかったスプライトは、10個の数えにも入らない。
        video.hidden_objects = 1;
        let line = draw(&mut video);
        assert_eq!((line[0], line[80]), (0, 3));
    }
}
