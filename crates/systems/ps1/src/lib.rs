//! PS1 のコア。

mod audio;
mod bios;
mod bus;
mod card;
mod controller;
pub mod cpu;
mod dma;
mod interrupt;
mod media;
mod movie;
mod scheduler;
mod serial;
mod timer;
mod titles;
mod video;
mod wait;

pub use bus::Ps1Bus;
use card::Card;
use cartbox_core_api::{
    Audio, Button, CartridgeShape, Core, Detail, Disc, Firmware, Frame, Input, LoadError, Media,
    SECTOR_SIZE, SaveError, SaveInfo, System, SystemInfo, TrackKind,
};
use cartbox_text::text;
use cpu::Cpu;
use media::Drive;

/// CPU の速さ。
const CLOCKS_PER_SECOND: u64 = 33_868_800;

const SAMPLE_RATE: u32 = 44_100;
/// 音の1回分の長さ。CPU のクロック数。
const SAMPLE_CYCLES: u64 = 768;

/// 画面に出すときの幅と高さ。横のドット数が変わっても、テレビでの形は変わらない。
const SHOWN_SIZE: (f32, f32) = (320.0, 240.0);

/// ディスクの中のファイルの情報が書かれているセクターと、その印の場所。
const VOLUME_LBA: u32 = 16;
const VOLUME_MARK: &[u8] = b"CD001";

static INFO: SystemInfo = SystemInfo {
    id: "ps1",
    name: "system.ps1",
    extensions: &["cue"],
    // カセットと並べたときに、大きくなりすぎないようにする。
    cartridge_size: (57.0, 57.0),
    cartridge_shape: CartridgeShape::Disc,
    cartridge_color: "silver",
    is_playable: true,
    buttons: &[
        (Button::East, "○"),
        (Button::South, "×"),
        (Button::West, "□"),
        (Button::North, "△"),
        (Button::Start, "START"),
        (Button::Select, "SELECT"),
        (Button::L1, "L1"),
        (Button::R1, "R1"),
        (Button::L2, "L2"),
        (Button::R2, "R2"),
    ],
    saves: &[card::SAVE_ID],
    firmware: &[],
};

pub struct Ps1;

impl System for Ps1 {
    fn info(&self) -> &'static SystemInfo {
        &INFO
    }

    fn title(&self, name: &str, _: &[u8]) -> Option<&'static str> {
        titles::find(name)
    }

    fn load(&self, media: Media, _: &[Firmware]) -> Result<Box<dyn Core>, LoadError> {
        let Media::Discs(mut discs) = media else {
            return Err(LoadError::WrongMedia);
        };
        let first = discs
            .first_mut()
            .ok_or_else(|| LoadError::Invalid(text!("disc.none").to_owned()))?;
        check_disc(first.as_mut())?;
        Ok(Box::new(Machine::new(discs)))
    }
}

/// 起動できる種類のディスクかを確かめる。
fn check_disc(disc: &mut dyn Disc) -> Result<(), LoadError> {
    let is_data = disc
        .tracks()
        .first()
        .is_some_and(|track| track.kind == TrackKind::Data);
    if !is_data {
        let reason = text!("disc.music_only");
        return Err(LoadError::Unsupported(reason.to_owned()));
    }
    let mut sector = [0; SECTOR_SIZE];
    disc.read_sector(VOLUME_LBA, &mut sector)
        .map_err(|error| LoadError::Invalid(error.to_string()))?;
    let has_files = sector
        .windows(VOLUME_MARK.len())
        .any(|part| part == VOLUME_MARK);
    if !has_files {
        let reason = text!("disc.no_game");
        return Err(LoadError::Invalid(reason.to_owned()));
    }
    Ok(())
}

/// CPU とバスをつないだ本体。
pub struct Machine {
    pub cpu: Cpu,
    pub bus: Ps1Bus,
    detail: Detail,
}

impl Machine {
    /// 1枚目のディスクと、新しいメモリーカードを入れて電源を入れ、互換BIOSの先頭から始めるところ。
    pub fn new(discs: Vec<Box<dyn Disc>>) -> Self {
        Self::start(Drive::new(discs), Some(Card::default()))
    }

    fn start(drive: Drive, card: Option<Card>) -> Self {
        let mut bus = Ps1Bus::new(&bios::image(), drive);
        *bus.card_mut() = card;
        Self {
            cpu: Cpu::default(),
            bus,
            detail: Detail::default(),
        }
    }

    /// 1命令か、割り込みの受け付け1回を進める。
    pub fn step(&mut self) {
        self.cpu.step(&mut self.bus);
    }
}

fn shown((width, height, pixels): (usize, usize, &[u8])) -> Frame<'_> {
    Frame {
        width,
        height,
        pixels,
        shown_size: SHOWN_SIZE,
    }
}

impl Core for Machine {
    fn reset(&mut self) {
        let (card, detail) = (self.bus.card_mut().take(), self.detail);
        *self = Self::start(self.bus.take_drive().restarted(), card.map(Card::restarted));
        self.set_detail(detail);
    }

    /// 1画面を映し終えるところまで進める。
    fn run_frame(&mut self, input: &Input) {
        self.bus.set_pads(&input.pads);
        self.bus.audio_mut().clear_samples();
        let frame = self.bus.frames();
        while self.bus.frames() == frame {
            self.step();
        }
    }

    fn status(&self) -> Vec<String> {
        let cpu = &self.cpu;
        vec![
            format!(
                "CPU PC{:08X} RA{:08X} SR{:08X}",
                cpu.pc, cpu.r[31], cpu.cop0.status
            ),
            self.bus.status(),
        ]
    }

    fn frame_rate(&self) -> f64 {
        self.bus.video().frame_rate()
    }

    fn frame(&self) -> Frame<'_> {
        shown(self.bus.video().frame())
    }

    fn set_detail(&mut self, detail: Detail) {
        self.detail = detail;
        self.bus.set_scale(detail.scale());
    }

    fn fine_frame(&self) -> Frame<'_> {
        shown(self.bus.video().fine_frame())
    }

    fn audio(&self) -> Audio<'_> {
        Audio {
            sample_rate: SAMPLE_RATE,
            samples: self.bus.audio().samples(),
        }
    }

    fn saves(&self) -> Vec<SaveInfo> {
        self.bus.card().map(Card::save_info).into_iter().collect()
    }

    fn save(&self, id: &str) -> Option<&[u8]> {
        self.bus.card()?.save(id)
    }

    fn load_save(&mut self, id: &str, data: &[u8]) -> Result<(), SaveError> {
        let card = self.bus.card_mut().as_mut();
        card.ok_or(SaveError::UnknownId)?.load_save(id, data)
    }

    fn insert_disc(&mut self, index: Option<usize>) -> bool {
        self.bus.insert_disc(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::Bus as _;
    use cartbox_test_support::TestDisc;

    /// 起動するものが入っていないディスク。
    fn disc() -> TestDisc {
        let mut disc = TestDisc::new(100);
        disc.write(VOLUME_LBA, b"\x01CD001");
        disc
    }

    fn load(disc: TestDisc) -> Result<Box<dyn Core>, LoadError> {
        Ps1.load(Media::Discs(vec![Box::new(disc)]), &[])
    }

    #[test]
    fn the_status_tells_where_the_processor_is() {
        let mut core = load(disc()).unwrap();
        core.run_frame(&Input::default());
        let status = core.status();
        assert!(status[0].starts_with("CPU PC"), "{status:?}");
        assert!(status[1].starts_with("I_STAT"), "{status:?}");
    }

    #[test]
    fn runs_through_the_common_interface() {
        let mut core = load(disc()).unwrap();
        core.run_frame(&Input::default());
        let mut total = 0;
        for _ in 0..60 {
            core.run_frame(&Input::default());
            total += core.audio().samples.len() / 2;
        }
        assert!((core.frame_rate() - 59.826).abs() < 0.01);
        let expected = 60.0 * f64::from(SAMPLE_RATE) / core.frame_rate();
        assert!((total as f64 - expected).abs() < 2.0, "{total}");
        let frame = core.frame();
        assert_eq!(frame.pixels.len(), frame.width * frame.height * 4);
        assert!(core.insert_disc(None));
        assert!(!core.insert_disc(Some(1)));
        core.reset();
        assert!(core.insert_disc(Some(0)));
    }

    #[test]
    fn fine_frames_are_kept_after_a_reset() {
        let mut core = Machine::new(vec![Box::new(disc())]);
        core.run_frame(&Input::default());
        assert_eq!(core.fine_frame(), core.frame());
        core.set_detail(Detail::Double);
        for _ in 0..2 {
            // 画面を映す設定にする。
            let is_written = core.bus.write(0x1F80_1814, cpu::Size::Word, 0x0300_0000);
            assert_eq!(is_written, Ok(()));
            core.run_frame(&Input::default());
            assert_eq!(core.fine_frame().width, 2 * core.frame().width);
            assert_eq!(core.fine_frame().shown_size, core.frame().shown_size);
            core.reset();
        }
        core.set_detail(Detail::Original);
        assert_eq!(core.fine_frame(), core.frame());
    }

    /// 頂点の端数を、メモリの中を写されても見失わない。
    #[test]
    fn exact_places_follow_the_value() {
        const PROGRAM: [u32; 18] = [
            0x4A18_0001, // 頂点を画面の位置に直す
            0xE82E_0000, // 結果を 0(r1) へ
            0x8C22_0000, // 1語で写す
            0,
            0xAC22_0004,
            0x8823_0003, // 2回に分けて写す
            0x9823_0000,
            0,
            0xA823_000B,
            0xB823_0008,
            0x4804_7000, // 結果を、レジスタを通して書く
            0,
            0xAC24_000C,
            0x2484_0001, // 1だけ変えた値には、もう付かない
            0xAC24_0010,
            0x8C20_0000, // 0番のレジスタには、何も入らない
            0xAC20_0014,
            0,
        ];
        for detail in [Detail::Double, Detail::Original] {
            let mut machine = Machine::new(vec![Box::new(disc())]);
            machine.set_detail(detail);
            machine.bus.ram_mut()[0x400..][..PROGRAM.len()].copy_from_slice(&PROGRAM);
            machine.cpu.pc = 0x8000_1000;
            machine.cpu.r[1] = 0x8000_2000;
            machine.cpu.cop0.status |= 1 << 30;
            // 倍率1の回転と、画面までの距離100、奥行き80。
            for (register, value) in [
                (0, 0x001E_000A),
                (1, 80),
                (32, 0x1000),
                (34, 0x1000),
                (36, 0x1000),
                (58, 100),
            ] {
                machine.cpu.gte.write(register, value);
            }
            for _ in 0..PROGRAM.len() {
                machine.step();
            }
            let places = [0, 4, 8, 12].map(|offset| {
                let place = machine.bus.exact(0x8000_2000 + offset).place();
                place.map(|place| (place.x, place.y, place.depth))
            });
            let expected = (detail != Detail::Original).then_some((12.5, 37.5, 80.0));
            assert_eq!(places, [expected; 4]);
            for changed in [0x8000_2010, 0x8000_2014] {
                assert_eq!(machine.bus.exact(changed).place(), None);
            }
        }
    }

    #[test]
    fn wrong_media_is_rejected() {
        assert!(matches!(
            Ps1.load(Media::Cartridge(vec![0; 0x1000]), &[]),
            Err(LoadError::WrongMedia)
        ));
        assert!(matches!(
            Ps1.load(Media::Discs(Vec::new()), &[]),
            Err(LoadError::Invalid(_))
        ));
        assert!(matches!(
            load(TestDisc::new(100)),
            Err(LoadError::Invalid(_))
        ));
    }
}
