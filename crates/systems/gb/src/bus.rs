//! メモリの割り当て。

use cartbox_core_api::Buttons;

use crate::Model;
use crate::audio::Audio;
use crate::cpu::{Bus, Stop};
use crate::dma::OamDma;
use crate::joypad::Joypad;
use crate::media::Cartridge;
use crate::serial::Serial;
use crate::timer::Timer;
use crate::video::Video;
use crate::vram_dma::{BLOCK_SIZE, VramDma};

pub const INTERRUPT_VBLANK: u8 = 1 << 0;
pub const INTERRUPT_STAT: u8 = 1 << 1;
const INTERRUPT_TIMER: u8 = 1 << 2;
const INTERRUPT_SERIAL: u8 = 1 << 3;
const INTERRUPT_JOYPAD: u8 = 1 << 4;

/// 1から0になったときに、音の長さや音量の変化を進める内部カウンターのビット。
const AUDIO_CLOCK: u16 = 1 << 12;

/// 速さの切り替えで、CPU が止まる長さ。
const SPEED_SWITCH_CYCLES: u32 = 2050;

pub struct GbBus {
    model: Model,
    cartridge: Cartridge,
    video: Video,
    audio: Audio,
    wram: Box<[u8; 0x8000]>,
    hram: [u8; 0x7F],
    timer: Timer,
    serial: Serial,
    joypad: Joypad,
    dma: OamDma,
    interrupt_flag: u8,
    interrupt_enable: u8,
    cycles: u64,
    color: ColorRegisters,
}

/// GBカラーだけにあるもの。初代では、最初の状態のまま使わない。
#[derive(Default)]
struct ColorRegisters {
    vram_dma: VramDma,
    /// FF70 に書かれた、D000〜DFFF に出す作業用メモリの番号。
    wram_bank: u8,
    /// CPU とタイマーが、2倍の速さで動いている。
    is_fast: bool,
    /// 次の STOP で、速さを切り替える。
    switches_speed: bool,
    /// 2倍の速さのとき、画面と音を進めるのは2回に1回。前の回で進めなかった。
    is_halfway: bool,
    /// 赤外線の設定（FF56）。
    infrared: u8,
    /// 使い道のない FF72〜FF75。書いた値が読める。
    unused: [u8; 4],
}

impl GbBus {
    /// 不具合を調べるときのための、割り込みと画面の状態。
    pub fn status(&self) -> String {
        format!(
            "IE{:02X} IF{:02X} LCDC{:02X}",
            self.interrupt_enable,
            self.interrupt_flag,
            self.video.read(0xFF40)
        )
    }

    pub fn new(cartridge: Cartridge) -> Self {
        let model = if cartridge.supports_color() {
            Model::Color
        } else {
            Model::Original
        };
        Self {
            model,
            cartridge,
            video: Video::after_boot(model),
            audio: Audio::after_boot(model),
            wram: Box::new([0; 0x8000]),
            hram: [0; 0x7F],
            timer: Timer::after_boot(model),
            serial: Serial::new(model),
            joypad: Joypad::after_boot(model),
            dma: OamDma::after_boot(model),
            interrupt_flag: 0x01,
            interrupt_enable: 0,
            cycles: 0,
            color: ColorRegisters::default(),
        }
    }

    /// カセットを挿したまま、電源を入れ直した状態にする。
    pub fn reset(&mut self) {
        let mut cartridge = std::mem::take(&mut self.cartridge);
        cartridge.reset();
        *self = Self::new(cartridge);
    }

    pub fn model(&self) -> Model {
        self.model
    }

    pub fn cartridge(&self) -> &Cartridge {
        &self.cartridge
    }

    pub fn cartridge_mut(&mut self) -> &mut Cartridge {
        &mut self.cartridge
    }

    /// 通信ケーブルに送り始めた値。テストROMの結果を読むために使う。
    pub fn take_serial_output(&mut self) -> Option<u8> {
        self.serial.take_sent()
    }

    pub fn set_buttons(&mut self, buttons: Buttons) {
        if self.joypad.set_buttons(buttons) {
            self.interrupt_flag |= INTERRUPT_JOYPAD;
        }
    }

    pub fn video(&self) -> &Video {
        &self.video
    }

    pub fn audio(&self) -> &Audio {
        &self.audio
    }

    pub fn audio_mut(&mut self) -> &mut Audio {
        &mut self.audio
    }

    /// 電源を入れてから進んだサイクル数。2倍の速さのときも、画面と同じ速さで数える。
    pub fn cycles(&self) -> u64 {
        self.cycles
    }

    /// CPU 以外を1サイクル進める。
    fn tick(&mut self) {
        self.advance_dma();
        self.color.is_halfway = self.color.is_fast && !self.color.is_halfway;
        if !self.color.is_halfway {
            self.advance_output();
        }
        let counter = self.timer.counter();
        if self.timer.tick() {
            self.interrupt_flag |= INTERRUPT_TIMER;
        }
        self.advance_clocks(counter);
    }

    /// 画面と音を進める。CPU が2倍の速さでも、こちらの速さは変わらない。
    fn advance_output(&mut self) {
        self.cycles += 1;
        if self.dma.is_running() {
            self.video.hide_objects_by_dma();
        }
        let was_hblank = self.video.is_hblank();
        self.interrupt_flag |= self.video.tick();
        self.follow_hblank(was_hblank);
        self.audio.tick();
    }

    /// 画面の状態が変わったことを、画面用メモリへの転送に伝える。`was_hblank` は、変わる前の状態。
    fn follow_hblank(&mut self, was_hblank: bool) {
        match (was_hblank, self.video.is_hblank()) {
            (false, true) => self.color.vram_dma.enter_hblank(),
            (true, false) => self.color.vram_dma.leave_hblank(),
            _ => {}
        }
    }

    /// 画面用メモリへの転送が待っていれば、CPU を止めて1つ写す。
    fn run_due_vram_dma(&mut self) {
        if self.color.vram_dma.is_due() {
            self.copy_block();
        }
    }

    /// 16バイト写す。2倍の速さのときも、かかる時間は変わらない。
    fn copy_block(&mut self) {
        let (source, destination) = self.color.vram_dma.next_block();
        for offset in 0..BLOCK_SIZE {
            let value = match source.wrapping_add(offset) {
                0x8000..=0x9FFF => 0xFF,
                address => self.peek(address),
            };
            self.video
                .write_vram(destination.wrapping_add(offset), value);
            if self.color.is_fast || offset % 2 == 1 {
                self.tick();
            }
        }
    }

    fn switch_speed(&mut self) {
        self.write_timer(0xFF04, 0);
        self.color.switches_speed = false;
        self.color.is_fast = !self.color.is_fast;
        self.color.is_halfway = false;
        for _ in 0..SPEED_SWITCH_CYCLES {
            self.advance_output();
        }
    }

    /// 作業用メモリの中の位置。前半は番号0で決まっていて、後半は番号を選べる。
    fn wram_index(&self, address: u16) -> usize {
        let offset = usize::from(address & 0x0FFF);
        if address & 0x1000 == 0 {
            offset
        } else {
            usize::from(self.color.wram_bank.max(1)) * 0x1000 + offset
        }
    }

    fn advance_dma(&mut self) {
        if let Some((address, index)) = self.dma.tick() {
            let value = match address {
                0x8000..=0x9FFF => self.video.read_vram_by_dma(address),
                _ => self.peek(address),
            };
            self.video.write_oam_by_dma(index, value);
        }
    }

    /// 時間を進めずに読む。
    fn peek(&self, address: u16) -> u8 {
        let index = usize::from(address);
        match address {
            0x0000..=0x7FFF => self.cartridge.read_rom(address),
            0x8000..=0x9FFF => self.video.read_vram(address),
            0xA000..=0xBFFF => self.cartridge.read_ram(address),
            // E000〜FDFF には、C000 からの内容がそのまま見える。
            0xC000..=0xFDFF => self.wram[self.wram_index(address)],
            0xFE00..=0xFE9F if self.dma.is_running() => 0xFF,
            0xFE00..=0xFE9F => self.video.read_oam(address),
            // 使われていない範囲。初代 GB では 00 が読める。
            0xFEA0..=0xFEFF => 0x00,
            0xFF00 => self.joypad.read(),
            0xFF01..=0xFF02 => self.serial.read(address),
            0xFF04..=0xFF07 => self.timer.read(address),
            0xFF0F => self.interrupt_flag | 0xE0,
            0xFF10..=0xFF3F => self.audio.read(address),
            0xFF46 => self.dma.page(),
            0xFF40..=0xFF4B => self.video.read(address),
            0xFF4C..=0xFF7F if self.model == Model::Color => self.peek_color(address),
            0xFF80..=0xFFFE => self.hram[index - 0xFF80],
            0xFFFF => self.interrupt_enable,
            _ => 0xFF,
        }
    }

    fn peek_color(&self, address: u16) -> u8 {
        let color = &self.color;
        match address {
            0xFF4D => u8::from(color.is_fast) << 7 | 0x7E | u8::from(color.switches_speed),
            0xFF4F | 0xFF68..=0xFF6C => self.video.read(address),
            0xFF51..=0xFF55 => color.vram_dma.read(address),
            // ビット1は、光を受けていないことを表す。
            0xFF56 => color.infrared | 0x3E,
            0xFF70 => color.wram_bank | 0xF8,
            0xFF72..=0xFF74 => color.unused[usize::from(address - 0xFF72)],
            0xFF75 => color.unused[3] | 0x8F,
            0xFF76..=0xFF77 => self.audio.read_levels(address),
            _ => 0xFF,
        }
    }

    fn write_color(&mut self, address: u16, value: u8) {
        match address {
            0xFF4D => self.color.switches_speed = value & 1 != 0,
            0xFF4F | 0xFF68..=0xFF6B => {
                self.video.write(address, value);
            }
            0xFF51..=0xFF54 => self.color.vram_dma.write_address(address, value),
            0xFF55 => {
                self.color.vram_dma.start(value, self.video.is_hblank());
                while self.color.vram_dma.is_due() {
                    self.copy_block();
                }
            }
            0xFF56 => self.color.infrared = value & 0xC1,
            0xFF70 => self.color.wram_bank = value & 7,
            0xFF72..=0xFF75 => self.color.unused[usize::from(address - 0xFF72)] = value,
            _ => {}
        }
    }

    fn write_timer(&mut self, address: u16, value: u8) {
        // DIV への書き込みでも、元のクロックが1から0になる。
        let counter = self.timer.counter();
        self.timer.write(address, value);
        self.advance_clocks(counter);
    }

    /// タイマーの内部カウンターを元に動くものを進める。`before` は、タイマーを動かす前の値。
    fn advance_clocks(&mut self, before: u16) {
        let fallen = before & !self.timer.counter();
        if self.serial.tick(fallen) {
            self.interrupt_flag |= INTERRUPT_SERIAL;
        }
        // 2倍の速さのときは、1つ上のビットを使い、音の速さを保つ。
        if fallen & AUDIO_CLOCK << u32::from(self.color.is_fast) != 0 {
            self.audio.tick_step();
        }
    }
}

impl Bus for GbBus {
    fn read(&mut self, address: u16) -> u8 {
        // HALT の間はここを通らないので、実機と同じように、転送も止まる。
        self.run_due_vram_dma();
        let value = self.peek(address);
        self.tick();
        value
    }

    fn write(&mut self, address: u16, value: u8) {
        self.run_due_vram_dma();
        let index = usize::from(address);
        match address {
            0x0000..=0x7FFF => self.cartridge.write_rom(address, value),
            0x8000..=0x9FFF => self.video.write_vram(address, value),
            0xA000..=0xBFFF => self.cartridge.write_ram(address, value),
            0xC000..=0xFDFF => self.wram[self.wram_index(address)] = value,
            0xFE00..=0xFE9F if self.dma.is_running() => {}
            0xFE00..=0xFE9F => self.video.write_oam(address, value),
            0xFF00 => {
                if self.joypad.write(value) {
                    self.interrupt_flag |= INTERRUPT_JOYPAD;
                }
            }
            0xFF01..=0xFF02 => self.serial.write(address, value),
            0xFF04..=0xFF07 => self.write_timer(address, value),
            0xFF0F => self.interrupt_flag = value & 0x1F,
            0xFF10..=0xFF3F => self.audio.write(address, value),
            0xFF46 => self.dma.start(value),
            0xFF40..=0xFF4B => {
                let was_hblank = self.video.is_hblank();
                self.interrupt_flag |= self.video.write(address, value);
                self.follow_hblank(was_hblank);
            }
            0xFF4C..=0xFF7F if self.model == Model::Color => self.write_color(address, value),
            0xFF80..=0xFFFE => self.hram[index - 0xFF80] = value,
            0xFFFF => self.interrupt_enable = value,
            _ => {}
        }
        self.tick();
    }

    fn idle(&mut self) {
        self.tick();
    }

    fn pending_interrupts(&self) -> u8 {
        self.interrupt_flag & self.interrupt_enable & 0x1F
    }

    fn stop(&mut self) -> Stop {
        if self.joypad.is_pressed() {
            Stop::Halted
        } else if self.color.switches_speed {
            self.switch_speed();
            Stop::SpeedSwitched
        } else {
            Stop::Stopped
        }
    }

    // 画面を消す動きは省いている。
    fn stopped_cycle(&mut self) -> bool {
        self.cycles += 1;
        self.write_timer(0xFF04, 0);
        self.audio.hold();
        self.joypad.is_pressed()
    }

    fn acknowledge_interrupt(&mut self, bit: u32) {
        self.interrupt_flag &= !(1 << bit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::Button;

    fn bus() -> GbBus {
        GbBus::new(Cartridge::new(vec![0; 0x8000]).unwrap())
    }

    #[test]
    fn echo_ram_mirrors_work_ram() {
        let mut bus = bus();
        for offset in 0..0x1E00 {
            let value = (offset % 251) as u8;
            bus.write(0xC000 + offset, value);
            assert_eq!(bus.read(0xE000 + offset), value);
            bus.write(0xE000 + offset, !value);
            assert_eq!(bus.read(0xC000 + offset), !value);
        }
    }

    #[test]
    fn dma_copies_to_oam_in_160_cycles() {
        for page in [0xC1, 0xE1] {
            let mut bus = bus();
            bus.write(0xFF40, 0);
            for offset in 0..0xA0 {
                bus.write(0xC100 + offset, offset as u8 + 1);
            }
            bus.write(0xFF46, page);
            for _ in 0..160 {
                bus.idle();
            }
            assert_eq!(bus.read(0xFE00), 0xFF, "転送中は読めない");
            for offset in 0..0xA0 {
                assert_eq!(bus.read(0xFE00 + offset), offset as u8 + 1);
            }
            assert_eq!(bus.read(0xFF46), page);
        }
    }

    fn color_bus() -> GbBus {
        let mut rom = vec![0; 0x8000];
        rom[0x0143] = 0x80;
        GbBus::new(Cartridge::new(rom).unwrap())
    }

    #[test]
    fn color_registers_have_the_known_values_after_boot() {
        let bus = color_bus();
        for (address, value) in [
            (0xFF00, 0xFF),
            (0xFF02, 0x7F),
            (0xFF46, 0x00),
            (0xFF4D, 0x7E),
            (0xFF4F, 0xFE),
            (0xFF55, 0xFF),
            (0xFF56, 0x3E),
            (0xFF6C, 0xFE),
            (0xFF70, 0xF8),
            (0xFF72, 0x00),
            (0xFF75, 0x8F),
            (0xFF76, 0x00),
        ] {
            assert_eq!(bus.peek(address), value, "{address:04X}");
        }
    }

    #[test]
    fn original_model_has_no_color_registers() {
        let mut bus = bus();
        for address in 0xFF4C..=0xFF7F {
            bus.write(address, 0x01);
            assert_eq!(bus.read(address), 0xFF, "{address:04X}");
        }
        bus.write(0xD000, 0x12);
        bus.write(0xFF70, 3);
        assert_eq!(bus.read(0xD000), 0x12);
    }

    #[test]
    fn work_ram_has_eight_banks() {
        let mut bus = color_bus();
        bus.write(0xC000, 0xC0);
        for bank in 1..8 {
            bus.write(0xFF70, bank);
            bus.write(0xD000, bank);
        }
        for bank in 0..8 {
            bus.write(0xFF70, bank);
            // 0を選ぶと、1と同じになる。
            assert_eq!(bus.read(0xD000), bank.max(1));
            assert_eq!(bus.read(0xF000), bank.max(1));
            assert_eq!((bus.read(0xC000), bus.read(0xE000)), (0xC0, 0xC0));
            assert_eq!(bus.read(0xFF70), 0xF8 | bank);
        }
    }

    #[test]
    fn video_ram_has_two_banks() {
        let mut bus = color_bus();
        bus.write(0xFF40, 0);
        for bank in 0..2 {
            bus.write(0xFF4F, bank);
            bus.write(0x8000, 0x10 + bank);
        }
        for bank in 0..2 {
            bus.write(0xFF4F, bank);
            assert_eq!(bus.read(0x8000), 0x10 + bank);
        }
    }

    /// C100 からの内容を、2つ目の画面用メモリの 8800 へ写す設定にする。
    fn prepare_vram_dma(bus: &mut GbBus) {
        for offset in 0..0x40 {
            bus.write(0xC100 + offset, offset as u8 + 1);
        }
        bus.write(0xFF4F, 1);
        for (address, value) in [
            (0xFF51, 0xC1),
            (0xFF52, 0x0F),
            (0xFF53, 0xE8),
            (0xFF54, 0x0F),
        ] {
            bus.write(address, value);
        }
    }

    /// 写し終えたバイト数。
    fn copied(bus: &GbBus) -> usize {
        (0..0x40)
            .take_while(|offset| bus.video.read_vram_by_dma(0x8800 + offset) == *offset as u8 + 1)
            .count()
    }

    #[test]
    fn general_vram_dma_stops_the_cpu_until_it_ends() {
        for is_fast in [false, true] {
            let mut bus = color_bus();
            bus.write(0xFF40, 0);
            if is_fast {
                bus.write(0xFF4D, 1);
                assert_eq!(bus.stop(), Stop::SpeedSwitched);
            }
            prepare_vram_dma(&mut bus);
            let before = bus.cycles();
            bus.write(0xFF55, 0x02);
            assert_eq!(copied(&bus), 0x30);
            assert_eq!(bus.peek(0xFF55), 0xFF);
            // 1まとまりに8サイクル。書き込みそのものの1サイクルは、速さで変わる。
            let elapsed = bus.cycles() - before;
            assert!((24..=25).contains(&elapsed), "{is_fast} {elapsed}");
        }
    }

    #[test]
    fn hblank_vram_dma_copies_one_block_per_line() {
        let mut bus = color_bus();
        prepare_vram_dma(&mut bus);
        skip_to_drawing(&mut bus);
        bus.write(0xFF55, 0x83);
        assert_eq!((copied(&bus), bus.peek(0xFF55)), (0, 0x03));
        let run_line = |bus: &mut GbBus, is_halted: bool| {
            let line = bus.peek(0xFF44);
            while bus.peek(0xFF44) == line {
                if is_halted {
                    bus.idle();
                } else {
                    bus.read(0xC000);
                }
            }
        };
        run_line(&mut bus, false);
        assert_eq!((copied(&bus), bus.peek(0xFF55)), (0x10, 0x02));
        // HALT の間は写さない。動き出したら続ける。
        run_line(&mut bus, true);
        assert_eq!(copied(&bus), 0x10);
        bus.read(0xC000);
        assert_eq!((copied(&bus), bus.peek(0xFF55)), (0x20, 0x01));
        // 途中で止めると、残りの数が読める。
        bus.write(0xFF55, 0x00);
        assert_eq!(bus.peek(0xFF55), 0x81);
        run_line(&mut bus, false);
        assert_eq!(copied(&bus), 0x20);
    }

    #[test]
    fn hblank_vram_dma_ends_after_the_last_block() {
        let mut bus = color_bus();
        prepare_vram_dma(&mut bus);
        skip_to_drawing(&mut bus);
        bus.write(0xFF55, 0x81);
        for _ in 0..4 * 114 {
            bus.read(0xC000);
        }
        assert_eq!((copied(&bus), bus.peek(0xFF55)), (0x20, 0xFF));
    }

    #[test]
    fn hblank_vram_dma_loses_nothing_when_halt_ends_while_drawing() {
        let mut bus = color_bus();
        prepare_vram_dma(&mut bus);
        skip_to_drawing(&mut bus);
        bus.write(0xFF55, 0x83);
        // HALT のまま、次の行のモード3まで進める。
        let line = bus.peek(0xFF44);
        while bus.peek(0xFF44) == line || bus.peek(0xFF41) & 3 != 3 {
            bus.idle();
        }
        bus.read(0xC000);
        assert_eq!((copied(&bus), bus.peek(0xFF55)), (0, 0x03));
        for _ in 0..5 * 114 {
            bus.read(0xC000);
        }
        assert_eq!((copied(&bus), bus.peek(0xFF55)), (0x40, 0xFF));
    }

    #[test]
    fn hblank_vram_dma_copies_a_block_when_started_at_any_point_of_hblank() {
        for delay in 0.. {
            let mut bus = color_bus();
            prepare_vram_dma(&mut bus);
            skip_to_drawing(&mut bus);
            while bus.peek(0xFF41) & 3 == 3 {
                bus.idle();
            }
            for _ in 0..delay {
                bus.idle();
            }
            if bus.peek(0xFF41) & 3 != 0 {
                assert!(delay > 40, "{delay}");
                break;
            }
            bus.write(0xFF55, 0x83);
            assert_eq!((copied(&bus), bus.peek(0xFF55)), (0x10, 0x02), "{delay}");
        }
    }

    #[test]
    fn hblank_vram_dma_loses_nothing_across_a_speed_switch() {
        for delay in 0..114 {
            let mut bus = color_bus();
            prepare_vram_dma(&mut bus);
            skip_to_drawing(&mut bus);
            bus.write(0xFF55, 0x83);
            bus.write(0xFF4D, 1);
            for _ in 0..delay {
                bus.idle();
            }
            assert_eq!(bus.stop(), Stop::SpeedSwitched);
            for _ in 0..5 * 228 {
                bus.read(0xC000);
            }
            assert_eq!((copied(&bus), bus.peek(0xFF55)), (0x40, 0xFF), "{delay}");
        }
    }

    #[test]
    fn turning_the_screen_off_copies_one_block_of_hblank_vram_dma() {
        let mut bus = color_bus();
        prepare_vram_dma(&mut bus);
        skip_to_drawing(&mut bus);
        bus.write(0xFF55, 0x83);
        bus.write(0xFF40, 0);
        for _ in 0..200 {
            bus.read(0xC000);
        }
        assert_eq!((copied(&bus), bus.peek(0xFF55)), (0x10, 0x02));
    }

    #[test]
    fn general_vram_dma_is_not_cut_off_by_hblank() {
        let mut bus = color_bus();
        prepare_vram_dma(&mut bus);
        skip_to_drawing(&mut bus);
        let before = bus.cycles();
        bus.write(0xFF55, 0x7F);
        // 128まとまりを写す間に、何行も進む。
        assert_eq!(bus.cycles() - before, 128 * 8 + 1);
        assert_eq!(bus.peek(0xFF55), 0xFF);
    }

    #[test]
    fn vram_dma_ends_when_the_destination_overflows() {
        let mut bus = color_bus();
        bus.write(0xFF40, 0);
        prepare_vram_dma(&mut bus);
        // 画面用メモリの最後の32バイトになる。
        bus.write(0xFF53, 0xFF);
        bus.write(0xFF54, 0xE0);
        bus.write(0xFF55, 0x03);
        for offset in 0..0x20 {
            assert_eq!(bus.read(0x9FE0 + offset), offset as u8 + 1);
            assert_eq!(bus.read(0x8000 + offset), 0);
        }
        assert_eq!(bus.peek(0xFF55), 0xFF);
    }

    #[test]
    fn switching_the_speed_doubles_only_the_cpu_side() {
        let mut bus = color_bus();
        assert_eq!(bus.stop(), Stop::Stopped);
        bus.write(0xFF4D, 1);
        assert_eq!(bus.peek(0xFF4D), 0x7F);
        assert_eq!(bus.stop(), Stop::SpeedSwitched);
        assert_eq!((bus.peek(0xFF4D), bus.peek(0xFF04)), (0xFE, 0));

        // CPU の1000サイクルで、画面は500サイクル進み、タイマーは1000サイクル進む。
        let before = bus.cycles();
        for _ in 0..1000 {
            bus.idle();
        }
        assert_eq!(bus.cycles() - before, 500);
        assert_eq!(bus.peek(0xFF04), (1000 / 64) as u8);

        bus.write(0xFF4D, 1);
        assert_eq!(bus.stop(), Stop::SpeedSwitched);
        let before = bus.cycles();
        bus.idle();
        assert_eq!((bus.cycles() - before, bus.peek(0xFF4D)), (1, 0x7E));
    }

    #[test]
    fn a_held_button_prevents_switching_the_speed() {
        let mut bus = color_bus();
        bus.write(0xFF00, 0x10);
        bus.set_buttons(Buttons::from_iter([Button::Start]));
        bus.write(0xFF4D, 1);
        assert_eq!(bus.stop(), Stop::Halted);
        assert_eq!(bus.peek(0xFF4D), 0x7F);
    }

    #[test]
    fn sound_keeps_its_speed_when_the_cpu_is_fast() {
        // 長さが1の音は、次に長さを進める段で止まる。
        let length = |is_fast: bool| {
            let mut bus = color_bus();
            if is_fast {
                bus.write(0xFF4D, 1);
                bus.stop();
            }
            bus.write(0xFF26, 0);
            bus.write(0xFF04, 0);
            bus.write(0xFF26, 0x80);
            for (address, value) in [(0xFF17, 0xF0), (0xFF16, 0x3D), (0xFF19, 0xC0)] {
                bus.write(address, value);
            }
            let before = bus.cycles();
            while bus.peek(0xFF26) & 2 != 0 {
                bus.idle();
            }
            bus.cycles() - before
        };
        let (slow, fast) = (length(false), length(true));
        assert!(slow > 8000, "{slow}");
        assert!(slow.abs_diff(fast) <= 4, "{slow} {fast}");
    }

    /// 画面をつけ直し、1行目のモード3に入るまで進める。
    fn skip_to_drawing(bus: &mut GbBus) {
        bus.write(0xFF40, 0);
        bus.write(0xFF40, 0x80);
        while bus.peek(0xFF44) == 0 || bus.peek(0xFF41) & 3 != 3 {
            bus.idle();
        }
    }

    #[test]
    fn dma_reads_vram_while_drawing() {
        let mut bus = bus();
        bus.write(0xFF40, 0);
        for offset in 0..0xA0 {
            bus.write(0x8000 + offset, offset as u8 + 1);
        }
        skip_to_drawing(&mut bus);
        bus.write(0xFF46, 0x80);
        for _ in 0..161 {
            bus.idle();
        }
        bus.write(0xFF40, 0);
        for offset in 0..0xA0 {
            assert_eq!(bus.read(0xFE00 + offset), offset as u8 + 1);
        }
    }

    #[test]
    fn objects_disappear_during_dma() {
        // 0行目の左端に、黒いスプライトを1つ置く。
        let is_drawn = |with_dma: bool| {
            let mut bus = bus();
            bus.write(0xFF40, 0);
            for (offset, value) in [16, 8, 0, 0].into_iter().enumerate() {
                bus.write(0xC100 + offset as u16, value);
                bus.write(0xFE00 + offset as u16, value);
            }
            for offset in 0..16 {
                bus.write(0x8000 + offset, 0xFF);
            }
            bus.write(0xFF48, 0xFF);
            bus.write(0xFF40, 0x82);
            // 2回目のフレームの0行目が、転送中に始まるようにする。
            while bus.peek(0xFF44) != 144 {
                bus.idle();
            }
            for _ in 0..10 * 114 - 10 {
                bus.idle();
            }
            if with_dma {
                bus.write(0xFF46, 0xC1);
            }
            for _ in 0..154 * 114 {
                bus.idle();
            }
            bus.video().frame()[0] == 0
        };
        assert!(is_drawn(false));
        assert!(!is_drawn(true));
    }

    #[test]
    fn writing_stat_can_request_an_interrupt() {
        let mut bus = bus();
        skip_to_drawing(&mut bus);
        while bus.peek(0xFF41) & 3 != 0 {
            bus.idle();
        }
        bus.write(0xFF0F, 0);
        bus.write(0xFF41, 0);
        assert_eq!(bus.interrupt_flag, INTERRUPT_STAT);
    }

    #[test]
    fn stopping_freezes_everything_but_the_buttons() {
        let mut bus = bus();
        let line = bus.peek(0xFF44);
        for _ in 0..1000 {
            assert!(!bus.stopped_cycle());
        }
        assert_eq!((bus.peek(0xFF44), bus.peek(0xFF04)), (line, 0));
        assert_eq!(bus.cycles(), 1000);

        bus.write(0xFF0F, 0);
        bus.set_buttons(Buttons::from_iter([Button::Start]));
        assert!(bus.stopped_cycle());
        assert_eq!(bus.interrupt_flag, INTERRUPT_JOYPAD);
    }

    #[test]
    fn selecting_a_held_button_requests_an_interrupt() {
        let mut bus = bus();
        bus.set_buttons(Buttons::from_iter([Button::Start]));
        bus.write(0xFF00, 0x30);
        bus.write(0xFF0F, 0);
        bus.write(0xFF00, 0x20);
        assert_eq!(bus.interrupt_flag, 0, "十字キーの組");
        bus.write(0xFF00, 0x10);
        assert_eq!(bus.interrupt_flag, INTERRUPT_JOYPAD);
    }

    #[test]
    fn unused_area_reads_zero() {
        let mut bus = bus();
        for address in 0xFEA0..=0xFEFF {
            bus.write(address, 0x55);
            assert_eq!(bus.read(address), 0x00, "{address:04X}");
        }
    }

    #[test]
    fn serial_transfer_ends_on_the_internal_counter() {
        // 始めるのが遅れても、終わるのは DIV を0にしてから1024サイクル後。
        for delay in [0, 10, 50] {
            let mut bus = bus();
            bus.write(0xFF0F, 0);
            bus.write(0xFF04, 0);
            for _ in 0..delay {
                bus.idle();
            }
            bus.write(0xFF01, 0x12);
            bus.write(0xFF02, 0x81);
            // DIV・SB・SC の書き込みで3サイクル進んでいる。
            for _ in 0..1024 - 3 - delay - 1 {
                bus.idle();
            }
            assert_eq!(bus.interrupt_flag, 0, "{delay}");
            // 最後のサイクルの読み出しでは、まだ送っている。
            assert_eq!(bus.read(0xFF02) & 0x80, 0x80, "{delay}");
            assert_eq!(bus.interrupt_flag, INTERRUPT_SERIAL, "{delay}");
            assert_eq!(bus.read(0xFF01), 0xFF);
            assert_eq!(bus.read(0xFF02) & 0x80, 0);
        }
    }

    #[test]
    fn writing_div_can_advance_the_serial_transfer() {
        // 内部カウンターのビット7は、DIV を0にしてから32サイクル後に1になる。
        for (cycles, edges_left) in [(31, 16), (32, 15)] {
            let mut bus = bus();
            bus.write(0xFF0F, 0);
            bus.write(0xFF04, 0);
            bus.write(0xFF01, 0x12);
            bus.write(0xFF02, 0x81);
            // DIV・SB・SC の書き込みで3サイクル進んでいる。
            for _ in 0..cycles - 3 {
                bus.idle();
            }
            bus.write(0xFF04, 0);
            // DIV の書き込みで1サイクル進んでいる。
            for _ in 0..edges_left * 64 - 1 - 1 {
                bus.idle();
            }
            assert_eq!(bus.interrupt_flag, 0, "{cycles}");
            bus.idle();
            assert_eq!(bus.interrupt_flag, INTERRUPT_SERIAL, "{cycles}");
        }
    }

    #[test]
    fn stopping_can_advance_the_serial_transfer() {
        let mut bus = bus();
        bus.write(0xFF0F, 0);
        bus.write(0xFF04, 0);
        bus.write(0xFF01, 0x12);
        bus.write(0xFF02, 0x81);
        // DIV・SB・SC の書き込みで3サイクル進んでいる。最後の1ビットを残し、クロックが1の所で止める。
        for _ in 0..1024 - 3 - 16 {
            bus.idle();
        }
        assert_eq!(bus.interrupt_flag, 0);
        bus.stopped_cycle();
        assert_eq!(bus.interrupt_flag, INTERRUPT_SERIAL);
    }
}
