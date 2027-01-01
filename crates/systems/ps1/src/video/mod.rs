//! 画像の部品（GPU）。
//!
//! 図形は、命令が届いたらすぐに描き、かかるはずの時間だけ「描いている途中」と答える。

mod beam;
mod draw;
mod fine;
mod paint;
mod vram;

use beam::Beam;
pub use beam::Change;
use draw::{Area, Canvas, Vertex};
use fine::{Fine, View};
use paint::{Paint, Palette, Texture, channels, pack, split};
use vram::{MASK, Vram};

use crate::cpu::gte::exact::Place;
use crate::timer::Moment;

/// 描く設定（GP0 の E1h）のうち、絵のある図形が自分で決める部分。
const PAGE_OF_SHAPE: u32 = 0x9FF;
/// 24ビットの色を減らすときに、模様を足す。
const PAGE_DITHERS: u32 = 1 << 9;
/// 映っている行にも描く。
const PAGE_DRAWS_SHOWN_LINES: u32 = 1 << 10;
const PAGE_BANK: u32 = 1 << 11;
/// 四角形の絵を、左右か上下に返す。
const PAGE_FLIPS_X: u32 = 1 << 12;
const PAGE_FLIPS_Y: u32 = 1 << 13;

/// 命令の、図形の種類ごとの設定。
const SHAPE_RAW: u32 = 1 << 24;
const SHAPE_TRANSLUCENT: u32 = 1 << 25;
const SHAPE_TEXTURED: u32 = 1 << 26;
/// 三角形を2つつないだ四角形か、折れ線。
const SHAPE_LONG: u32 = 1 << 27;
const SHAPE_SHADED: u32 = 1 << 28;

/// 1ドットにかかる時間。CPU のクロックの1024分の1。
///
/// ps1-tests の gpu/bandwidth で、実機が出した速さに合わせた。
mod cost {
    pub const FILL: u32 = 90;
    pub const FLAT: u32 = 560;
    pub const TRANSLUCENT: u32 = 850;
    pub const TEXTURED: u32 = 1120;
    /// 実機の記録は約2.9クロックだが、絵の置き方で変わるので、少なめにしてある。
    pub const TEXTURED_POLYGON: u32 = 2048;
    pub const COPY: u32 = 1410;
}
/// 図形1つを始めるまでの、CPU のクロック数。
const SETUP_CYCLES: u64 = 16;

/// VRAM との間で移しているもの。
#[derive(Debug, Clone, Copy)]
struct Transfer {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    /// 次のドットの番号。
    next: u32,
}

impl Transfer {
    fn new(corner: u32, size: u32) -> Self {
        Self {
            x: corner & 0x3FF,
            y: corner >> 16 & 0x1FF,
            width: (size & 0xFFFF).wrapping_sub(1) % 0x400 + 1,
            height: (size >> 16).wrapping_sub(1) % 0x200 + 1,
            next: 0,
        }
    }

    fn len(&self) -> u32 {
        self.width * self.height
    }
}

impl Iterator for Transfer {
    type Item = (u32, u32);

    fn next(&mut self) -> Option<Self::Item> {
        if self.next == self.len() {
            return None;
        }
        let (row, column) = (self.next / self.width, self.next % self.width);
        self.next += 1;
        Some((self.x + column, self.y + row))
    }
}

/// 届いている途中のもの。
#[derive(Debug, Clone, Copy)]
enum Receiving {
    Command,
    /// 折れ線の続き。最後の頂点と、届いていれば次の頂点の色。
    Lines {
        command: u32,
        last: Vertex,
        color: Option<u32>,
    },
    Image(Transfer),
}

pub struct Video {
    vram: Vram,
    palette: Palette,
    beam: Beam,

    receiving: Receiving,
    packet: Vec<u32>,
    /// `packet` の値ごとの、端数まで求めた位置。細かい絵を作らないときは空。
    places: Vec<Option<Place>>,
    sending: Option<Transfer>,
    /// 最後に読めた値。
    latch: u32,
    /// 描き終わる時刻。
    ready_at: u64,

    /// 描く設定（GP0 の E1h〜E6h）。
    page: u32,
    window: u32,
    area: [u32; 2],
    offset: u32,
    mask: u32,

    /// 絵のページの、2つ目のメモリを選べるか。
    allows_bank: bool,
    has_interrupt: bool,
    is_off: bool,
    dma_direction: u32,
    /// 映す範囲の、VRAM での左上。
    origin: u32,

    pixels: Vec<u8>,
    size: (usize, usize),
    fine: Option<Fine>,
}

impl Default for Video {
    fn default() -> Self {
        let mut video = Self {
            vram: Vram::default(),
            palette: Palette::default(),
            beam: Beam::default(),
            receiving: Receiving::Command,
            packet: Vec::with_capacity(12),
            places: Vec::with_capacity(12),
            sending: None,
            latch: 0,
            ready_at: 0,
            page: 0,
            window: 0,
            area: [0; 2],
            offset: 0,
            mask: 0,
            allows_bank: false,
            has_interrupt: false,
            is_off: true,
            dma_direction: 0,
            origin: 0,
            pixels: Vec::new(),
            size: (0, 0),
            fine: None,
        };
        video.capture();
        video
    }
}

/// `value` の下の11ビットを、符号のある数として読む。
fn signed(value: u32) -> i32 {
    (value as i32) << 21 >> 21
}

/// 命令が、全部で何語あるか。
fn packet_length(command: u32) -> usize {
    let has = |bit: u32| usize::from(command & bit != 0);
    match command >> 29 {
        0 if command >> 24 == 2 => 3,
        1 => {
            let vertices = 3 + has(SHAPE_LONG);
            1 + vertices * (1 + has(SHAPE_TEXTURED)) + (vertices - 1) * has(SHAPE_SHADED)
        }
        2 => 3 + has(SHAPE_SHADED),
        3 => 2 + has(SHAPE_TEXTURED) + usize::from(command >> 27 & 3 == 0),
        4 => 4,
        5 | 6 => 3,
        _ => 1,
    }
}

impl Video {
    /// 画像のメモリの1ドット。
    pub fn pixel(&self, x: u32, y: u32) -> u16 {
        self.vram.get(x, y)
    }

    /// 最後に映し終えた映像。幅・高さと、RGBA各8ビットの並び。
    pub fn frame(&self) -> (usize, usize, &[u8]) {
        (self.size.0, self.size.1, &self.pixels)
    }

    /// 3D を細かく描いた映像。作っていないときと、動画を流しているときは、[`Video::frame`] と同じ。
    pub fn fine_frame(&self) -> (usize, usize, &[u8]) {
        let fine = self.fine.as_ref().and_then(Fine::frame);
        fine.unwrap_or_else(|| self.frame())
    }

    /// 3D を、縦横に `scale` 倍の細かさでも描く。1なら、描かない。
    pub fn set_scale(&mut self, scale: usize) {
        if self.fine.as_ref().map_or(1, Fine::scale) != scale {
            self.fine = (scale > 1).then(|| Fine::new(&self.vram, &self.palette, scale));
            // 命令の途中でも、番号をそろえておく。
            self.places = vec![None; self.packet.len()];
        }
    }

    /// 1秒に映す画面の数。
    pub fn frame_rate(&self) -> f64 {
        self.beam.frame_rate()
    }

    pub fn next_time(&self) -> u64 {
        self.beam.next_time()
    }

    /// 画面の次の区切りまで進む。
    pub fn advance(&mut self) -> Change {
        let change = self.beam.advance();
        if change.is_frame_end {
            self.capture();
        }
        change
    }

    pub fn moment(&self, clock: u64) -> Moment {
        self.beam.moment(clock)
    }

    /// 描き終わる時刻。
    pub fn ready_at(&self) -> u64 {
        self.ready_at
    }

    /// DMA に、続きを頼んでいるか。
    pub fn requests_dma(&self, now: u64) -> bool {
        match self.dma_direction {
            0 => false,
            3 => self.sending.is_some(),
            _ => now >= self.ready_at,
        }
    }

    pub fn has_interrupt(&self) -> bool {
        self.has_interrupt
    }

    pub fn status(&self, now: u64) -> u32 {
        let mode = self.beam.mode;
        let is_idle = now >= self.ready_at;
        let is_between_commands =
            matches!(self.receiving, Receiving::Command) && self.packet.is_empty();
        let is_sending = self.sending.is_some();
        // 図形の途中では、次のまとまりを頼まない。
        let is_ready_for_block =
            is_idle && (is_between_commands || matches!(self.receiving, Receiving::Image(_)));
        let requests = match self.dma_direction {
            0 => false,
            1 => true,
            2 => is_ready_for_block,
            _ => is_sending,
        };
        let bit = |value: bool, shift: u32| u32::from(value) << shift;
        self.page & 0x7FF
            | self.mask << 11
            | bit(self.beam.shows_odd_field(), 13)
            | (mode >> 7 & 1) << 14
            | (self.page >> 11 & 1) << 15
            | (mode >> 6 & 1) << 16
            | (mode & 0x3F) << 17
            | bit(self.is_off, 23)
            | bit(self.has_interrupt, 24)
            | bit(requests, 25)
            | bit(is_idle && is_between_commands && !is_sending, 26)
            | bit(is_sending, 27)
            | bit(is_ready_for_block, 28)
            | self.dma_direction << 29
            | bit(self.beam.is_odd(), 31)
    }

    /// VRAM の続きか、最後に頼まれた設定の値を読む。
    pub fn read(&mut self) -> u32 {
        if let Some(transfer) = &mut self.sending {
            let mut half = || {
                let place = transfer.next();
                place.map_or(0, |(x, y)| u32::from(self.vram.get(x, y)))
            };
            self.latch = half() | half() << 16;
            if transfer.next == transfer.len() {
                self.sending = None;
            }
        }
        self.latch
    }

    /// 表示の命令（GP1）。
    pub fn control(&mut self, value: u32, now: u64) {
        match value >> 24 & 0x3F {
            0x00 => {
                self.clear_commands(now);
                self.has_interrupt = false;
                self.is_off = true;
                self.dma_direction = 0;
                self.origin = 0;
                self.beam.set_mode(0, now);
                self.beam.reset();
                self.page = 0;
                self.window = 0;
                self.area = [0; 2];
                self.offset = 0;
                self.mask = 0;
            }
            0x01 => self.clear_commands(now),
            0x02 => self.has_interrupt = false,
            0x03 => self.is_off = value & 1 != 0,
            0x04 => self.dma_direction = value & 3,
            0x05 => self.origin = value & 0x7_FFFF,
            0x06 => self.beam.columns = (value & 0xFFF, value >> 12 & 0xFFF),
            0x07 => self.beam.rows = (value & 0x3FF, value >> 10 & 0x3FF),
            0x08 => self.beam.set_mode(value & 0xFF, now),
            0x09 => self.allows_bank = value & 1 != 0,
            0x10..=0x1F => match value & 0xF {
                2 => self.latch = self.window,
                3 => self.latch = self.area[0],
                4 => self.latch = self.area[1],
                5 => self.latch = self.offset,
                // 部品の世代。
                7 => self.latch = 2,
                8 => self.latch = 0,
                _ => {}
            },
            _ => {}
        }
    }

    fn clear_commands(&mut self, now: u64) {
        self.receiving = Receiving::Command;
        self.packet.clear();
        self.places.clear();
        self.sending = None;
        self.palette.clear();
        self.ready_at = self.ready_at.min(now);
    }

    /// 描く命令（GP0）と、その続き。`place` は、`value` が頂点のときの、端数まで求めた位置。
    pub fn write(&mut self, value: u32, place: Option<Place>, now: u64) {
        match self.receiving {
            Receiving::Command => {
                self.packet.push(value);
                if self.fine.is_some() {
                    self.places.push(place);
                }
                if self.packet.len() == packet_length(self.packet[0]) {
                    let packet = std::mem::take(&mut self.packet);
                    self.execute(&packet, now);
                    self.packet = packet;
                    self.packet.clear();
                    self.places.clear();
                }
            }
            Receiving::Lines {
                command,
                last,
                color,
            } => {
                let is_shaded = command & SHAPE_SHADED != 0;
                if color.is_none() && value & 0xF000_F000 == 0x5000_5000 {
                    self.receiving = Receiving::Command;
                } else if is_shaded && color.is_none() {
                    self.receiving = Receiving::Lines {
                        command,
                        last,
                        color: Some(value),
                    };
                } else {
                    let next = self.vertex(value, color.unwrap_or(command));
                    self.draw_line(command, last, next, now);
                    self.receiving = Receiving::Lines {
                        command,
                        last: next,
                        color: None,
                    };
                }
            }
            Receiving::Image(mut transfer) => {
                for half in [value as u16, (value >> 16) as u16] {
                    if let Some(place) = transfer.next() {
                        let is_stored = self.store(place, half);
                        if let Some(fine) = self.fine.as_mut().filter(|_| is_stored) {
                            fine.store(place, self.vram.get(place.0, place.1));
                        }
                    }
                }
                self.receiving = if transfer.next == transfer.len() {
                    Receiving::Command
                } else {
                    Receiving::Image(transfer)
                };
            }
        }
    }

    fn execute(&mut self, packet: &[u32], now: u64) {
        let command = packet[0];
        match command >> 29 {
            0 => match command >> 24 {
                0x01 => self.palette.clear(),
                0x02 => self.fill(packet, now),
                0x1F => self.has_interrupt = true,
                _ => {}
            },
            1 => self.draw_polygon(packet, now),
            2 => {
                let is_shaded = command & SHAPE_SHADED != 0;
                let from = self.vertex(packet[1], command);
                let to = if is_shaded {
                    self.vertex(packet[3], packet[2])
                } else {
                    self.vertex(packet[2], command)
                };
                self.draw_line(command, from, to, now);
                if command & SHAPE_LONG != 0 {
                    self.receiving = Receiving::Lines {
                        command,
                        last: to,
                        color: None,
                    };
                }
            }
            3 => self.draw_rectangle(packet, now),
            4 => self.copy(packet, now),
            5 => self.receiving = Receiving::Image(Transfer::new(packet[1], packet[2])),
            6 => self.sending = Some(Transfer::new(packet[1], packet[2])),
            _ => self.configure(command),
        }
    }

    fn configure(&mut self, command: u32) {
        match command >> 24 {
            0xE1 => self.set_page(command & 0x3FFF),
            0xE2 => self.window = command & 0xF_FFFF,
            0xE3 => self.area[0] = command & 0xF_FFFF,
            0xE4 => self.area[1] = command & 0xF_FFFF,
            0xE5 => self.offset = command & 0x3F_FFFF,
            0xE6 => self.mask = command & 3,
            _ => {}
        }
    }

    fn set_page(&mut self, page: u32) {
        self.page = page;
        if !self.allows_bank {
            self.page &= !PAGE_BANK;
        }
    }

    /// `pixels` ドットの分だけ、描いている時間を延ばす。
    fn spend(&mut self, now: u64, pixels: u32, cost: u32) {
        let cycles = u64::from(pixels) * u64::from(cost) / 1024;
        self.ready_at = self.ready_at.max(now) + SETUP_CYCLES + cycles;
    }

    fn vertex(&self, position: u32, color: u32) -> Vertex {
        Vertex {
            x: signed(position) + signed(self.offset),
            y: signed(position >> 16) + signed(self.offset >> 11),
            color: split(color),
            uv: (0, 0),
            exact: None,
        }
    }

    /// 命令の `index` 番目の値が頂点のときの、端数まで求めた位置。
    fn exact(&self, index: usize) -> Option<Place> {
        let place = (*self.places.get(index)?)?;
        Some(Place {
            x: place.x + signed(self.offset) as f32,
            y: place.y + signed(self.offset >> 11) as f32,
            ..place
        })
    }

    fn paint(&self, command: u32, texture: Option<Texture>) -> Paint {
        Paint {
            texture,
            is_raw: command & SHAPE_RAW != 0,
            blending: (command & SHAPE_TRANSLUCENT != 0).then_some(self.page >> 5 & 3),
            dithers: false,
            sets_mask: self.mask & 1 != 0,
            checks_mask: self.mask & 2 != 0,
        }
    }

    fn texture(&self, palette: u32) -> Texture {
        Texture {
            page: self.page,
            palette: palette >> 16 & 0x7FFF,
            window: self.window,
        }
    }

    fn dithers(&self) -> bool {
        self.page & PAGE_DITHERS != 0
    }

    fn canvas(&mut self) -> Canvas<'_> {
        let corner = |area: u32| ((area & 0x3FF) as i32, (area >> 10 & 0x3FF) as i32);
        let ((left, top), (right, bottom)) = (corner(self.area[0]), corner(self.area[1]));
        let hides = self.beam.has_double_lines() && self.page & PAGE_DRAWS_SHOWN_LINES == 0;
        let shown = (self.origin >> 10) + u32::from(self.beam.hides_odd_field());
        Canvas {
            vram: &mut self.vram,
            palette: &mut self.palette,
            area: Area {
                left,
                top,
                right,
                bottom,
            },
            hidden: hides.then_some((shown & 1) as i32),
            fine: self.fine.as_mut(),
            keeps_dots: true,
        }
    }

    fn draw_polygon(&mut self, packet: &[u32], now: u64) {
        let command = packet[0];
        let is_textured = command & SHAPE_TEXTURED != 0;
        let is_shaded = command & SHAPE_SHADED != 0;
        let count = if command & SHAPE_LONG != 0 { 4 } else { 3 };
        let mut words = packet[1..].iter().copied();
        let mut next = || words.next().unwrap_or(0);
        let mut vertices = [Vertex::default(); 4];
        let mut palette = 0;
        for (index, vertex) in vertices[..count].iter_mut().enumerate() {
            let color = if is_shaded && index > 0 {
                next()
            } else {
                command
            };
            *vertex = self.vertex(next(), color);
            let step = 1 + usize::from(is_shaded) + usize::from(is_textured);
            vertex.exact = self.exact(1 + index * step);
            if is_textured {
                let word = next();
                vertex.uv = (word as u8, (word >> 8) as u8);
                match index {
                    0 => palette = word,
                    1 => self.set_page(self.page & !PAGE_OF_SHAPE | word >> 16 & PAGE_OF_SHAPE),
                    _ => {}
                }
            }
        }
        let texture = is_textured.then(|| self.texture(palette));
        let paint = Paint {
            dithers: self.dithers()
                && (is_shaded || is_textured)
                && !(is_textured && command & SHAPE_RAW != 0),
            ..self.paint(command, texture)
        };
        let vertices = &vertices[..count];
        let keeps_dots = is_picture(vertices);
        for triangle in vertices.windows(3) {
            let triangle = [triangle[0], triangle[1], triangle[2]];
            let mut canvas = self.canvas();
            canvas.keeps_dots = keeps_dots;
            let pixels = canvas.triangle(paint, triangle);
            let cost = if is_textured {
                cost::TEXTURED_POLYGON
            } else {
                shape_cost(&paint)
            };
            self.spend(now, pixels, cost);
        }
        // 色の表が読まれるので、元の絵のあとに描く。
        if !keeps_dots {
            let Canvas { area, hidden, .. } = self.canvas();
            if let Some(fine) = &mut self.fine {
                fine.polygon(&self.vram, &paint, area, hidden, vertices);
            }
        }
    }

    fn draw_line(&mut self, command: u32, from: Vertex, to: Vertex, now: u64) {
        let paint = Paint {
            dithers: self.dithers(),
            ..self.paint(command, None)
        };
        let pixels = self.canvas().line(paint, from, to);
        self.spend(now, pixels, shape_cost(&paint));
    }

    fn draw_rectangle(&mut self, packet: &[u32], now: u64) {
        let command = packet[0];
        let is_textured = command & SHAPE_TEXTURED != 0;
        let mut corner = self.vertex(packet[1], command);
        // 描く位置は、足したあとも11ビットに収まる。
        corner.x = signed(corner.x as u32);
        corner.y = signed(corner.y as u32);
        let texture = is_textured.then(|| {
            corner.uv = (packet[2] as u8, (packet[2] >> 8) as u8);
            if self.page & PAGE_FLIPS_X != 0 {
                // 左右を返すときは、偶数の位置が、1つ右から始まる。
                corner.uv.0 |= 1;
            }
            self.texture(packet[2])
        });
        let size = match command >> 27 & 3 {
            0 => {
                let size = packet[packet.len() - 1];
                ((size & 0x3FF) as i32, (size >> 16 & 0x1FF) as i32)
            }
            1 => (1, 1),
            2 => (8, 8),
            _ => (16, 16),
        };
        let direction = |bit: u32| if self.page & bit != 0 { -1 } else { 1 };
        let directions = (direction(PAGE_FLIPS_X), direction(PAGE_FLIPS_Y));
        let paint = self.paint(command, texture);
        let pixels = self.canvas().rectangle(paint, corner, size, directions);
        self.spend(now, pixels, shape_cost(&paint));
    }

    /// 四角い範囲を、1色で塗る。描く設定は、使われない。
    fn fill(&mut self, packet: &[u32], now: u64) {
        let (x, y) = (packet[1] & 0x3F0, packet[1] >> 16 & 0x1FF);
        let width = (packet[2] & 0x3FF).next_multiple_of(16);
        let height = packet[2] >> 16 & 0x1FF;
        let color = pack(split(packet[0]));
        let hidden = self.canvas().hidden;
        for y in (y..y + height).filter(|y| hidden != Some((y & 1) as i32)) {
            for x in x..x + width {
                *self.vram.get_mut(x, y) = color;
                if let Some(fine) = &mut self.fine {
                    fine.store((x, y), color);
                }
            }
        }
        self.spend(now, width * height, cost::FILL);
    }

    /// VRAM の中で写す。
    fn copy(&mut self, packet: &[u32], now: u64) {
        /// 一度に読んでおくドットの数。
        const BUFFER: usize = 128;

        let mut source = Transfer::new(packet[1], packet[3]);
        let mut target = Transfer::new(packet[2], packet[3]);
        let mut dots = Vec::new();
        let mut buffer = [0; BUFFER];
        for _ in 0..source.height {
            let mut left = source.width as usize;
            while left > 0 {
                let count = left.min(BUFFER);
                left -= count;
                dots.clear();
                for (pixel, (x, y)) in buffer[..count].iter_mut().zip(&mut source) {
                    *pixel = self.vram.get(x, y);
                    if let Some(fine) = &self.fine {
                        fine.read((x, y), &mut dots);
                    }
                }
                for (index, place) in (0..count).zip(&mut target) {
                    let is_stored = self.store(place, buffer[index]);
                    if let Some(fine) = self.fine.as_mut().filter(|_| is_stored) {
                        let size = fine.scale() * fine.scale();
                        fine.write(place, &dots[index * size..][..size], self.mask & 1 != 0);
                    }
                }
            }
        }
        self.spend(now, source.len(), cost::COPY);
    }

    /// 移してきた1ドットを、書き込みを防ぐ設定に従って書く。書いたら `true` を返す。
    fn store(&mut self, (x, y): (u32, u32), color: u16) -> bool {
        let pixel = self.vram.get_mut(x, y);
        let can_write = self.mask & 2 == 0 || *pixel & MASK == 0;
        if can_write {
            *pixel = color | if self.mask & 1 != 0 { MASK } else { 0 };
        }
        can_write
    }

    /// いま VRAM にあるものを、映像にする。
    fn capture(&mut self) {
        let standard = self.beam.standard();
        let scale = if self.beam.has_double_lines() { 2 } else { 1 };
        let (width, height) = (self.beam.width(), standard.shown_lines * scale);
        self.size = (width as usize, height as usize);
        self.pixels.clear();
        self.pixels.resize((width * height * 4) as usize, 0);
        let (offset, count) = self.beam.shown_columns();
        let (first, last) = self.beam.rows;
        let top = (first as i32 - standard.first_line as i32) * scale as i32;
        let rows = last.saturating_sub(first) * scale;
        let (left, start) = (self.origin & 0x3FF, self.origin >> 10);
        let is_deep = self.beam.mode & 1 << 4 != 0;
        for (y, line) in self.pixels.chunks_exact_mut(self.size.0 * 4).enumerate() {
            let row = y as i32 - top;
            for (x, pixel) in line.chunks_exact_mut(4).enumerate() {
                pixel[3] = 0xFF;
                let column = x as i32 - offset;
                if self.is_off
                    || !(0..rows as i32).contains(&row)
                    || !(0..count as i32).contains(&column)
                {
                    continue;
                }
                let (column, y) = (column as u32, start + row as u32);
                let color = if is_deep {
                    // 3バイトずつ並んでいる。
                    let byte = |index: u32| {
                        let position = column * 3 + index;
                        (self.vram.get(left + position / 2, y) >> (8 * (position % 2))) as u8
                    };
                    [byte(0), byte(1), byte(2)]
                } else {
                    channels(self.vram.get(left + column, y))
                        .map(|channel| (channel << 3 | channel >> 2) as u8)
                };
                pixel[..3].copy_from_slice(&color);
            }
        }
        if let Some(fine) = &mut self.fine {
            // 24ビットの色は、動画だけに使われる。
            if is_deep || self.is_off {
                fine.clear_frame();
            } else {
                fine.show(&View {
                    size: self.size,
                    columns: offset..offset + count as i32,
                    rows: top..top + rows as i32,
                    origin: (left, start),
                });
            }
        }
    }
}

/// 辺が縦と横にそろった四角で、3D の頂点を使っていないか。2D の絵なので、元のドットのまま描く。
fn is_picture(vertices: &[Vertex]) -> bool {
    let [a, b, c, d] = vertices else {
        return false;
    };
    let is_upright = a.y == b.y && c.y == d.y && a.x == c.x && b.x == d.x;
    let is_sideways = a.x == b.x && c.x == d.x && a.y == c.y && b.y == d.y;
    (is_upright || is_sideways) && vertices.iter().all(|vertex| vertex.exact.is_none())
}

fn shape_cost(paint: &Paint) -> u32 {
    if paint.texture.is_some() {
        cost::TEXTURED
    } else if paint.blending.is_some() {
        cost::TRANSLUCENT
    } else {
        cost::FLAT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 画面いっぱいに描ける設定で始める。
    fn video() -> Video {
        let mut video = Video::default();
        send(&mut video, &[0xE300_0000, 0xE400_0000 | 1023 | 511 << 10]);
        video
    }

    fn send(video: &mut Video, words: &[u32]) {
        for word in words {
            video.write(*word, None, u64::MAX / 2);
        }
    }

    #[test]
    fn reset_gives_the_documented_status() {
        let mut video = Video::default();
        video.control(0, 0);
        assert_eq!(video.status(0) & 0x7FFF_FFFF, 0x1480_2000);
    }

    #[test]
    fn status_shows_what_is_awaited() {
        const COMMAND: u32 = 1 << 26;
        const BLOCK: u32 = 1 << 28;
        let mut video = video();
        let status = |video: &Video| video.status(u64::MAX) & (COMMAND | BLOCK);
        assert_eq!(status(&video), COMMAND | BLOCK);
        send(&mut video, &[0x2000_0000]);
        assert_eq!(status(&video), 0);
        send(&mut video, &[0, 0x0000_0040, 0x0040_0000]);
        assert_eq!(status(&video), COMMAND | BLOCK);
        // 描き終わるまでは、次を待っていない。
        assert_eq!(video.status(u64::MAX / 2) & (COMMAND | BLOCK), 0);
        send(&mut video, &[0xA000_0000, 0, 0x0001_0003]);
        assert_eq!(status(&video), BLOCK);
        send(&mut video, &[0, 0]);
        assert_eq!(status(&video), COMMAND | BLOCK);
    }

    #[test]
    fn settings_can_be_read_back() {
        let mut video = Video::default();
        let settings = [0xE201_2345, 0xE302_3456, 0xE403_4567, 0xE504_5678];
        send(&mut video, &settings);
        for (index, setting) in (2..).zip(settings) {
            video.control(0x1000_0000 | index, 0);
            assert_eq!(video.read(), setting & 0xFF_FFFF);
        }
        // 何も無い番号では、前の値のまま。
        video.control(0x1000_0000, 0);
        assert_eq!(video.read(), 0x04_5678);
        video.control(0x1000_0007, 0);
        assert_eq!(video.read(), 2);
    }

    #[test]
    fn line_continues_until_the_end_mark() {
        let mut video = video();
        // 色の違う折れ線。色の値が終わりの印に似ていても、頂点の途中では終わらない。
        send(
            &mut video,
            &[
                0x5800_00FF,
                0x0000_0000,
                0x0000_FF00,
                0x0000_0004,
                0x00FF_0000,
                0x5004_5004,
                0x5555_5555,
            ],
        );
        assert_eq!(video.pixel(0, 0), 0x1F);
        assert_eq!(video.pixel(4, 0), 0x1F << 5);
        assert_eq!(video.pixel(4, 4), 0x1F << 10);
        assert!(matches!(video.receiving, Receiving::Command));
    }

    #[test]
    fn fill_ignores_the_drawing_settings() {
        let mut video = Video::default();
        send(
            &mut video,
            &[0xE600_0003, 0x02FF_FFFF, 0x01FF_03F5, 0x0002_0011],
        );
        for (x, y, expected) in [
            (0x3EF, 511, 0),
            (0x3F0, 511, 0x7FFF),
            (15, 0, 0x7FFF),
            (16, 0, 0),
            (0, 1, 0),
        ] {
            assert_eq!(video.pixel(x, y), expected, "{x} {y}");
        }
    }

    #[test]
    fn frame_shows_the_selected_part_of_vram() {
        let mut video = video();
        // (10, 20) から映す。左上の点だけが赤い。
        send(&mut video, &[0x6800_00FF, 0x0014_000A]);
        for command in [
            0x0300_0000,
            0x0500_0000 | 10 | 20 << 10,
            0x0600_0000 | 600 | 3160 << 12,
            0x0700_0000 | 18 | 256 << 10,
            0x0800_0001,
        ] {
            video.control(command, 0);
        }
        video.capture();
        let (width, height, pixels) = video.frame();
        assert_eq!((width, height, pixels.len()), (320, 240, 320 * 240 * 4));
        // 2行下げて映す設定なので、上の2行は黒い。
        assert_eq!(pixels[..4], [0, 0, 0, 0xFF]);
        assert_eq!(
            pixels[2 * 320 * 4..][..8],
            [0xFF, 0, 0, 0xFF, 0, 0, 0, 0xFF]
        );
        assert_eq!(pixels.chunks(4).filter(|pixel| pixel[0] != 0).count(), 1);
        video.control(0x0300_0001, 0);
        video.capture();
        assert!(video.frame().2.chunks(4).all(|pixel| pixel[0] == 0));
    }

    #[test]
    fn deep_colors_take_three_bytes() {
        let mut video = video();
        send(
            &mut video,
            &[0xA000_0000, 0, 0x0001_0004, 0x4433_2211, 0x0000_6655],
        );
        for command in [
            0x0300_0000,
            0x0600_0000 | 600 | 3160 << 12,
            0x0700_0000 | 16 | 256 << 10,
            0x0800_0011,
        ] {
            video.control(command, 0);
        }
        video.capture();
        let pixels = video.frame().2;
        assert_eq!(
            pixels[..8],
            [0x11, 0x22, 0x33, 0xFF, 0x44, 0x55, 0x66, 0xFF]
        );
    }

    #[test]
    fn double_lines_are_drawn_one_field_at_a_time() {
        let mut video = video();
        video.control(0x0800_0024, 0);
        let fill = [0x60FF_FFFF, 0, 0x0004_0001];
        send(&mut video, &fill);
        // 映っている、偶数の行には描かない。
        let drawn = |video: &Video| [0, 1, 2, 3].map(|y| video.pixel(0, y) != 0);
        assert_eq!(drawn(&video), [false, true, false, true]);
        send(&mut video, &[0xE100_0400]);
        send(&mut video, &fill);
        assert_eq!(drawn(&video), [true; 4]);
        video.capture();
        assert_eq!((video.frame().0, video.frame().1), (256, 480));
    }

    #[test]
    fn hidden_lines_change_when_vblank_starts() {
        let mut video = video();
        video.control(0x0800_0024, 0);
        while video.advance().vblank != Some(true) {}
        let mut hidden = video.canvas().hidden;
        let mut frames = 0;
        while frames < 4 {
            let is_new_frame = video.advance().vblank == Some(true);
            let next = video.canvas().hidden;
            assert_eq!(next != hidden, is_new_frame);
            assert!(next.is_some());
            hidden = next;
            frames += u32::from(is_new_frame);
        }
    }
}
