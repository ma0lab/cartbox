//! GBA のコア。

mod audio;
mod bios;
pub mod bus;
pub mod cpu;
mod dma;
mod interrupt;
mod keypad;
pub mod media;
mod memory;
mod prefetch;
mod scheduler;
mod timer;
mod titles;
pub mod video;
mod wait;

use bios::BIOS;
use bus::GbaBus;
use cartbox_core_api::{
    Audio, Button, CARTRIDGE_SAVE, CartridgeShape, Core, Firmware, Frame, Input, LoadError, Media,
    SaveError, SaveInfo, System, SystemInfo,
};
use cartbox_text::text;
use cpu::Cpu;
use media::Cartridge;
use video::CYCLES_PER_FRAME;

const CYCLES_PER_SECOND: u64 = 1 << 24;

static INFO: SystemInfo = SystemInfo {
    id: "gba",
    name: "system.gba",
    extensions: &["gba"],
    cartridge_size: (57.0, 34.5),
    cartridge_shape: CartridgeShape::Shouldered,
    cartridge_color: "black",
    is_playable: true,
    buttons: &[
        (Button::East, "A"),
        (Button::South, "B"),
        (Button::Start, "START"),
        (Button::Select, "SELECT"),
        (Button::L1, "L"),
        (Button::R1, "R"),
    ],
    saves: &[CARTRIDGE_SAVE],
    firmware: &[],
};

pub struct Gba;

impl System for Gba {
    fn info(&self) -> &'static SystemInfo {
        &INFO
    }

    fn title(&self, _: &str, header: &[u8]) -> Option<&'static str> {
        titles::find(header)
    }

    fn load(&self, media: Media, _: &[Firmware]) -> Result<Box<dyn Core>, LoadError> {
        let Media::Cartridge(rom) = media else {
            return Err(LoadError::WrongMedia);
        };
        if !(media::HEADER_SIZE..=media::MAX_SIZE).contains(&rom.len()) {
            return Err(LoadError::Invalid(text!(
                "rom.wrong_size",
                size = rom.len()
            )));
        }
        Ok(Box::new(Machine::new(rom)))
    }
}

/// CPU とバスをつないだ本体。
pub struct Machine {
    pub cpu: Cpu,
    pub bus: GbaBus,
}

impl Machine {
    /// 起動プログラムが終わり、ソフトが動き始めるところから始める。
    pub fn new(rom: Vec<u8>) -> Self {
        Self::start(Cartridge::new(rom))
    }

    fn start(cartridge: Cartridge) -> Self {
        let mut bus = GbaBus::new(cartridge, Box::new(*BIOS));
        let mut cpu = Cpu::after_boot();
        cpu.start(&mut bus, 0x0800_0000);
        Self { cpu, bus }
    }

    /// 1命令、割り込みの受け付け1回、または CPU が止まっている間の一区切りを進める。
    pub fn step(&mut self) {
        if self.bus.is_halted() {
            self.bus.advance_halted();
        } else {
            self.cpu.step(&mut self.bus);
        }
    }
}

impl Core for Machine {
    fn reset(&mut self) {
        let mut cartridge = self.bus.take_cartridge();
        cartridge.reset();
        *self = Self::start(cartridge);
    }

    /// 画面を描き終えて、V-Blank が始まるところまで進める。
    fn run_frame(&mut self, input: &Input) {
        self.bus.cartridge_mut().set_time(input.clock);
        self.bus.set_buttons(input.pads[0].buttons_with_stick());
        self.bus.clear_audio();
        let end = self.bus.next_vblank();
        while self.bus.clock() < end {
            self.step();
        }
        self.bus.finish_audio();
    }

    fn status(&self) -> Vec<String> {
        let regs = &self.cpu.regs;
        let mode = if self.bus.is_halted() {
            text!("cpu.halted")
        } else {
            text!("cpu.running")
        };
        vec![
            format!(
                "CPU PC{:08X} LR{:08X} CPSR{:08X} {mode}",
                regs.r[15],
                regs.r[14],
                regs.cpsr()
            ),
            self.bus.status(),
        ]
    }

    fn frame_rate(&self) -> f64 {
        CYCLES_PER_SECOND as f64 / CYCLES_PER_FRAME as f64
    }

    fn frame(&self) -> Frame<'_> {
        Frame::square(video::WIDTH, video::HEIGHT, self.bus.video().frame())
    }

    fn audio(&self) -> Audio<'_> {
        Audio {
            sample_rate: audio::SAMPLE_RATE,
            samples: self.bus.audio().samples(),
        }
    }

    fn saves(&self) -> Vec<SaveInfo> {
        self.bus.cartridge().save_info().into_iter().collect()
    }

    fn save(&self, id: &str) -> Option<&[u8]> {
        self.bus.cartridge().save(id)
    }

    fn load_save(&mut self, id: &str, data: &[u8]) -> Result<(), SaveError> {
        self.bus.cartridge_mut().load_save(id, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::CARTRIDGE_SAVE;

    /// 同じ場所で止まり続けるだけのROM。
    fn blank_rom() -> Vec<u8> {
        let mut rom = vec![0; media::HEADER_SIZE];
        rom[..4].copy_from_slice(&0xEAFF_FFFE_u32.to_le_bytes());
        rom
    }

    #[test]
    fn the_status_tells_where_the_processor_is() {
        let mut core = Gba.load(Media::Cartridge(blank_rom()), &[]).unwrap();
        core.run_frame(&Input::default());
        let status = core.status();
        assert!(status[0].starts_with("CPU PC0800000") && status[0].ends_with("running"));
        assert!(status[1].starts_with("IME0 IE0000 "), "{status:?}");
    }

    #[test]
    fn runs_through_the_common_interface() {
        let mut core = Gba.load(Media::Cartridge(blank_rom()), &[]).unwrap();
        // 最初のフレームは、起動した行からなので短い。
        core.run_frame(&Input::default());
        let mut total = 0;
        for _ in 0..100 {
            core.run_frame(&Input::default());
            assert_eq!(core.audio().sample_rate, 48_000);
            total += core.audio().samples.len() / 2;
        }
        assert!((core.frame_rate() - 59.73).abs() < 0.01);
        let expected = 100.0 * 48_000.0 / core.frame_rate();
        assert!((total as f64 - expected).abs() < 2.0, "{total}");
        let frame = core.frame();
        assert_eq!((frame.width, frame.height), (240, 160));
        assert_eq!(frame.pixels.len(), 240 * 160 * 4);
    }

    #[test]
    fn wrong_media_is_rejected() {
        assert!(matches!(
            Gba.load(Media::Discs(Vec::new()), &[]),
            Err(LoadError::WrongMedia)
        ));
        for size in [0, media::HEADER_SIZE - 1, media::MAX_SIZE + 1] {
            assert!(matches!(
                Gba.load(Media::Cartridge(vec![0; size]), &[]),
                Err(LoadError::Invalid(_))
            ));
        }
    }

    #[test]
    fn reset_keeps_the_cartridge() {
        let mut rom = blank_rom();
        rom.extend(b"SRAM_V113   ");
        let mut machine = Machine::new(rom);
        let save = vec![0x12; 0x8000];
        machine.load_save(CARTRIDGE_SAVE, &save).unwrap();
        let start = machine.bus.clock();
        machine.run_frame(&Input::default());
        machine.reset();
        assert_eq!(machine.bus.clock(), start);
        assert_eq!(machine.cpu.pipeline[0], 0xEAFF_FFFE);
        assert_eq!(machine.save(CARTRIDGE_SAVE), Some(&save[..]));
        assert_eq!(machine.saves()[0].size, 0x8000);
    }
}
