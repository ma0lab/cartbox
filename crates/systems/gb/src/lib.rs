//! GB のコア。

mod audio;
pub mod bus;
pub mod cpu;
mod dma;
mod joypad;
pub mod media;
mod serial;
mod timer;
mod titles;
pub mod video;
mod vram_dma;

use bus::GbBus;
use cartbox_core_api::{
    Audio, Button, CARTRIDGE_SAVE, CartridgeShape, Core, Firmware, Frame, Input, LoadError, Media,
    SaveError, SaveInfo, System, SystemInfo,
};
use cpu::Cpu;
use media::Cartridge;
use video::CYCLES_PER_FRAME;

const CYCLES_PER_SECOND: u32 = 1_048_576;

/// 本体の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// 初代。白黒専用のソフトは、こちらで動かす。
    Original,
    Color,
}

static INFO: SystemInfo = SystemInfo {
    id: "gb",
    name: "system.gb",
    extensions: &["gb", "gbc"],
    cartridge_size: (57.0, 65.0),
    cartridge_shape: CartridgeShape::Notched,
    cartridge_color: "gray",
    is_playable: true,
    buttons: &[
        (Button::East, "A"),
        (Button::South, "B"),
        (Button::Start, "START"),
        (Button::Select, "SELECT"),
    ],
    saves: &[CARTRIDGE_SAVE],
    firmware: &[],
};

pub struct Gb;

impl System for Gb {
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
        Ok(Box::new(Machine::new(rom)?))
    }
}

/// CPU とバスをつないだ本体。
pub struct Machine {
    pub cpu: Cpu,
    pub bus: GbBus,
}

impl Machine {
    pub fn new(rom: Vec<u8>) -> Result<Self, LoadError> {
        let bus = GbBus::new(Cartridge::new(rom)?);
        Ok(Self {
            cpu: boot_cpu(&bus),
            bus,
        })
    }

    /// 1命令、または割り込みの受け付け1回を進める。
    pub fn step(&mut self) {
        self.cpu.step(&mut self.bus);
    }
}

fn boot_cpu(bus: &GbBus) -> Cpu {
    match bus.model() {
        Model::Original => Cpu::after_boot(bus.cartridge().header_checksum()),
        Model::Color => Cpu::after_color_boot(),
    }
}

impl Core for Machine {
    fn reset(&mut self) {
        self.bus.reset();
        self.cpu = boot_cpu(&self.bus);
    }

    fn run_frame(&mut self, input: &Input) {
        self.bus.cartridge_mut().set_time(input.clock.unix_seconds);
        self.bus.cartridge_mut().set_tilt(input.tilt);
        self.bus.set_buttons(input.pads[0].buttons_with_stick());
        self.bus.audio_mut().clear_samples();
        // 画面が消えていても、この長さで区切る。
        // 命令の途中では止まれないので、はみ出した分は次のフレームが短くなる。
        let end = (self.bus.cycles() / CYCLES_PER_FRAME + 1) * CYCLES_PER_FRAME;
        while self.bus.cycles() < end {
            self.step();
        }
    }

    fn status(&self) -> Vec<String> {
        let regs = &self.cpu.regs;
        vec![
            format!(
                "CPU PC{:04X} SP{:04X} IME{} {}",
                regs.pc,
                regs.sp,
                u8::from(self.cpu.ime),
                self.cpu.mode_name()
            ),
            self.bus.status(),
        ]
    }

    fn frame_rate(&self) -> f64 {
        f64::from(CYCLES_PER_SECOND) / CYCLES_PER_FRAME as f64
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

    fn has_tilt_sensor(&self) -> bool {
        self.bus.cartridge().has_tilt_sensor()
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
    use cartbox_core_api::{Buttons, Tilt};
    use cpu::Bus;

    #[test]
    fn the_status_tells_where_the_processor_is() {
        let mut rom = vec![0; 0x8000];
        rom[0x0100] = 0x76; // HALT
        let mut machine = Machine::new(rom).unwrap();
        machine.bus.write(0xFFFF, 0);
        machine.run_frame(&Input::default());
        let status = machine.status();
        assert!(
            status[0].starts_with("CPU PC0101 ") && status[0].ends_with("waiting for an interrupt")
        );
        assert!(status[1].starts_with("IE00 "), "{status:?}");
    }

    #[test]
    fn flags_after_boot_depend_on_the_header_checksum() {
        for (checksum, flags) in [(0x00, 0x80), (0x01, 0xB0), (0xFF, 0xB0)] {
            let mut rom = vec![0; 0x8000];
            rom[0x014D] = checksum;
            let machine = Machine::new(rom).unwrap();
            assert_eq!(machine.cpu.regs.f, flags, "{checksum:02X}");
        }
    }

    /// 同じ場所で止まり続けるだけのROM。
    fn blank_rom() -> Vec<u8> {
        let mut rom = vec![0; 0x8000];
        rom[0x0100..0x0102].copy_from_slice(&[0x18, 0xFE]); // JR -2
        rom
    }

    #[test]
    fn runs_through_the_common_interface() {
        let mut core = Gb.load(Media::Cartridge(blank_rom()), &[]).unwrap();
        for _ in 0..60 {
            core.run_frame(&Input::default());
        }
        let frame = core.frame();
        assert_eq!((frame.width, frame.height), (160, 144));
        assert_eq!(frame.pixels.len(), 160 * 144 * 4);
        assert!((core.frame_rate() - 59.73).abs() < 0.01);
        assert!(matches!(
            Gb.load(Media::Discs(Vec::new()), &[]),
            Err(LoadError::WrongMedia)
        ));
    }

    #[test]
    fn games_can_read_the_buttons() {
        // 十字キーを C000、ほかのボタンを C001 に写し続けるROM。
        let mut rom = vec![0; 0x8000];
        let program = [
            0x3E, 0x20, 0xE0, 0x00, 0xF0, 0x00, 0xEA, 0x00, 0xC0, // 十字キー
            0x3E, 0x10, 0xE0, 0x00, 0xF0, 0x00, 0xEA, 0x01, 0xC0, // ほかのボタン
            0x18, 0xEC, // 先頭へ戻る
        ];
        rom[0x0100..][..program.len()].copy_from_slice(&program);
        let mut machine = Machine::new(rom).unwrap();

        let mut input = Input::default();
        input.pads[0].buttons = Buttons::from_iter([Button::Left, Button::East]);
        // 2人目以降は使わない。
        input.pads[1].buttons.set(Button::Start, true);
        let mut tilted = input;
        tilted.pads[0].buttons.set(Button::Left, false);
        tilted.pads[0].left.x = i16::MIN;
        for input in [input, tilted] {
            machine.run_frame(&input);
            assert_eq!(
                [0xC000, 0xC001].map(|address| machine.bus.read(address)),
                [0xED, 0xDE]
            );
        }
        machine.run_frame(&Input::default());
        assert_eq!(
            [0xC000, 0xC001].map(|address| machine.bus.read(address)),
            [0xEF, 0xDF]
        );
    }

    #[test]
    fn games_can_read_the_tilt() {
        let mut rom = blank_rom();
        rom[0x0147] = 0x22;
        let mut machine = Machine::new(rom).unwrap();
        assert!(machine.has_tilt_sensor());
        machine.run_frame(&Input {
            tilt: Tilt {
                x: Tilt::ONE_G,
                y: 0,
            },
            ..Input::default()
        });
        for (address, value) in [
            (0x0000, 0x0A),
            (0x4000, 0x40),
            (0xA000, 0x55),
            (0xA010, 0xAA),
        ] {
            machine.bus.write(address, value);
        }
        let values = [0xA020, 0xA030, 0xA040, 0xA050].map(|address| machine.bus.read(address));
        assert_eq!(values, [0x60, 0x81, 0xD0, 0x81]);
        assert!(!Machine::new(blank_rom()).unwrap().has_tilt_sensor());
    }

    #[test]
    fn frames_have_the_same_length() {
        let mut machine = Machine::new(blank_rom()).unwrap();
        for frame in 1..=100 {
            machine.run_frame(&Input::default());
            let extra = machine.bus.cycles() - frame * CYCLES_PER_FRAME;
            assert!(extra < 6, "{extra}");
        }
    }

    #[test]
    fn every_frame_has_its_own_audio() {
        // STOP で止まっている間も、無音が同じ長さで続く。
        let mut stopped = blank_rom();
        stopped[0x0100] = 0x10;
        for rom in [blank_rom(), stopped] {
            let mut machine = Machine::new(rom).unwrap();
            let mut total = 0;
            for _ in 0..100 {
                machine.run_frame(&Input::default());
                let audio = Core::audio(&machine);
                assert_eq!(audio.sample_rate, 48_000);
                total += audio.samples.len() / 2;
            }
            let expected = 100.0 * 48_000.0 / machine.frame_rate();
            assert!((total as f64 - expected).abs() < 2.0, "{total}");
        }
    }

    #[test]
    fn fast_games_have_the_same_frames_and_sound() {
        // 2倍の速さに切り替えて、止まり続けるROM。
        let mut rom = vec![0; 0x8000];
        rom[0x0143] = 0xC0;
        let program = [
            0x3E, 0x30, 0xE0, 0x00, // ボタンを選ばない
            0x3E, 0x01, 0xE0, 0x4D, 0x10, 0x00, // 速さを切り替える
            0x18, 0xFE,
        ];
        rom[0x0100..][..program.len()].copy_from_slice(&program);
        let mut machine = Machine::new(rom).unwrap();
        assert_eq!(
            (machine.bus.model(), machine.cpu.regs.a),
            (Model::Color, 0x11)
        );
        for frame in 1..=100 {
            machine.run_frame(&Input::default());
            assert!(machine.bus.cycles() - frame * CYCLES_PER_FRAME < 6);
            let count = Core::audio(&machine).samples.len() / 2;
            assert!((803..=805).contains(&count) || frame <= 2, "{count}");
        }
        assert_eq!(machine.bus.read(0xFF4D), 0xFE);
        machine.reset();
        assert_eq!(machine.bus.read(0xFF4D), 0x7E);
    }

    #[test]
    fn reset_returns_to_the_first_state() {
        // 各バンクの先頭に、バンク番号を書いた MBC1 のROM。
        let mut rom = blank_rom();
        rom.resize(4 * 0x4000, 0);
        rom[0x0147] = 0x01;
        for bank in 0..4 {
            rom[bank * 0x4000] = bank as u8;
        }
        let mut machine = Machine::new(rom).unwrap();
        machine.run_frame(&Input::default());
        machine.bus.write(0xC000, 0x12);
        machine.bus.write(0x2000, 3);
        assert_eq!(machine.bus.read(0x4000), 3);
        machine.reset();
        assert_eq!((machine.cpu.regs.pc, machine.bus.cycles()), (0x0100, 0));
        assert_eq!(machine.bus.read(0xC000), 0);
        assert_eq!(machine.bus.read(0x0100), 0x18);
        assert_eq!(machine.bus.read(0x4000), 1);
    }
}
