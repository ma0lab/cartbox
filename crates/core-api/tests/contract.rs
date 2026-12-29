//! 複数のセーブ・複数枚組・時計を持つ仮の機種で、窓口が足りているかを確かめる。

use std::io;

use cartbox_core_api::*;

static INFO: SystemInfo = SystemInfo {
    id: "dummy",
    name: "Dummy",
    extensions: &["dmy"],
    cartridge_size: (40.0, 40.0),
    cartridge_shape: CartridgeShape::Plain,
    cartridge_color: "gray",
    is_playable: true,
    buttons: &[(Button::Start, "START")],
    saves: &CARDS,
    firmware: &[],
};

struct DummySystem;

impl System for DummySystem {
    fn info(&self) -> &'static SystemInfo {
        &INFO
    }

    fn load(&self, media: Media, _: &[Firmware]) -> Result<Box<dyn Core>, LoadError> {
        let Media::Discs(discs) = media else {
            return Err(LoadError::WrongMedia);
        };
        Ok(Box::new(DummyCore {
            discs,
            current: Some(0),
            screen: [0; 4],
            cards: [[0; 2]; 2],
            revisions: [0; 2],
            started_at: None,
        }))
    }
}

struct DummyDisc(u8);

impl Disc for DummyDisc {
    fn tracks(&self) -> &[Track] {
        &[]
    }

    fn read_sector(&mut self, _: u32, buffer: &mut [u8; SECTOR_SIZE]) -> io::Result<()> {
        buffer.fill(self.0);
        Ok(())
    }
}

const CARDS: [&str; 2] = ["memcard1", "memcard2"];

struct DummyCore {
    discs: Vec<Box<dyn Disc>>,
    current: Option<usize>,
    screen: [u8; 4],
    cards: [[u8; 2]; 2],
    revisions: [u64; 2],
    started_at: Option<i64>,
}

impl Core for DummyCore {
    fn reset(&mut self) {
        self.screen = [0; 4];
    }

    /// 画面にディスクの中身を出す。Startで2枚目のカードに書く。
    /// 1枚目のカードには、最初のフレームからの経過秒を残す。
    fn run_frame(&mut self, input: &Input) {
        self.reset();
        let now = input.clock.unix_seconds;
        let elapsed = now - *self.started_at.get_or_insert(now);
        self.cards[0][0] = elapsed as u8;
        if let Some(index) = self.current {
            let mut sector = [0; SECTOR_SIZE];
            self.discs[index].read_sector(0, &mut sector).unwrap();
            self.screen = [sector[0]; 4];
        }
        if input.pads[0].buttons.is_pressed(Button::Start) {
            self.cards[1] = [7; 2];
            self.revisions[1] += 1;
        }
    }

    fn frame_rate(&self) -> f64 {
        60.0
    }

    fn frame(&self) -> Frame<'_> {
        Frame::square(1, 1, &self.screen)
    }

    fn audio(&self) -> Audio<'_> {
        Audio {
            sample_rate: 44_100,
            samples: &[],
        }
    }

    fn saves(&self) -> Vec<SaveInfo> {
        (0..CARDS.len())
            .map(|i| SaveInfo {
                id: CARDS[i],
                size: self.cards[i].len(),
                revision: self.revisions[i],
            })
            .collect()
    }

    fn save(&self, id: &str) -> Option<&[u8]> {
        let index = CARDS.iter().position(|card| *card == id)?;
        Some(&self.cards[index])
    }

    fn load_save(&mut self, id: &str, data: &[u8]) -> Result<(), SaveError> {
        let index = CARDS
            .iter()
            .position(|card| *card == id)
            .ok_or(SaveError::UnknownId)?;
        self.cards[index] = data.try_into().map_err(|_| SaveError::WrongSize {
            expected: 2,
            actual: data.len(),
        })?;
        Ok(())
    }

    fn save_state(&self) -> Option<Vec<u8>> {
        Some(self.cards.concat())
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        let [a, b, c, d] = *data else {
            return Err(StateError::Invalid);
        };
        self.cards = [[a, b], [c, d]];
        Ok(())
    }

    fn insert_disc(&mut self, index: Option<usize>) -> bool {
        if index.is_some_and(|i| i >= self.discs.len()) {
            return false;
        }
        self.current = index;
        true
    }
}

fn start() -> Box<dyn Core> {
    let discs: Vec<Box<dyn Disc>> = vec![Box::new(DummyDisc(1)), Box::new(DummyDisc(2))];
    DummySystem.load(Media::Discs(discs), &[]).unwrap()
}

#[test]
fn rejects_wrong_media() {
    let result = DummySystem.load(Media::Cartridge(vec![]), &[]);
    assert_eq!(result.err(), Some(LoadError::WrongMedia));
}

#[test]
fn discs_can_be_swapped() {
    let mut core = start();
    core.run_frame(&Input::default());
    assert_eq!(core.frame().pixels, [1; 4]);
    assert!(core.insert_disc(None));
    assert!(core.insert_disc(Some(1)));
    assert!(!core.insert_disc(Some(2)));
    core.run_frame(&Input::default());
    assert_eq!(core.frame().pixels, [2; 4]);
}

#[test]
fn only_the_written_save_changes_revision() {
    let mut core = start();
    let mut input = Input::default();
    input.pads[0].buttons.set(Button::Start, true);
    core.run_frame(&input);

    let revisions: Vec<_> = core.saves().iter().map(|save| save.revision).collect();
    assert_eq!(revisions, [0, 1]);
    assert_eq!(core.save("memcard2"), Some(&[7, 7][..]));
}

#[test]
fn clock_advances_without_changing_revision() {
    let mut core = start();
    for unix_seconds in [1_000, 1_060] {
        core.run_frame(&Input {
            clock: Clock {
                unix_seconds,
                ..Clock::default()
            },
            ..Input::default()
        });
    }
    assert_eq!(core.save("memcard1"), Some(&[60, 0][..]));
    assert!(core.saves().iter().all(|save| save.revision == 0));
}

#[test]
fn saves_and_states_are_restored() {
    let mut core = start();
    core.load_save("memcard1", &[3, 4]).unwrap();
    let state = core.save_state().unwrap();

    let mut other = start();
    other.load_state(&state).unwrap();
    assert_eq!(other.save("memcard1"), Some(&[3, 4][..]));
    assert_eq!(
        other.load_save("memcard1", &[0]),
        Err(SaveError::WrongSize {
            expected: 2,
            actual: 1
        })
    );
    assert_eq!(other.load_save("memcard9", &[]), Err(SaveError::UnknownId));
}
