use super::*;
use cartbox_test_support::TestDisc;
use command::PAUSE_CYCLES;

const FAST: u8 = MODE_IS_FAST;
const READ: u8 = 0x06;
const PAUSE: u8 = 0x09;
const LOCATE: u8 = 0x02;
const PLAY: u8 = 0x03;
const SEEK_DATA: u8 = 0x15;
const SEEK: u8 = 0x16;

/// 時計を持ち、CPU の代わりにドライブを使う。
struct Host {
    drive: Drive,
    clock: u64,
}

impl Host {
    fn new(disc: impl Disc + 'static) -> Self {
        let mut host = Self {
            drive: Drive::new(vec![Box::new(disc)]),
            clock: 0,
        };
        host.write(0, 1);
        host.write(2, 0x1F);
        host.write(0, 0);
        host
    }

    fn write(&mut self, register: u32, value: u8) {
        self.drive.write(register, value, self.clock);
    }

    fn send(&mut self, command: u8, parameters: &[u8]) {
        self.write(0, 0);
        parameters.iter().for_each(|value| self.write(2, *value));
        self.write(1, command);
    }

    fn wait(&mut self, cycles: u64) {
        self.clock += cycles;
        self.drive.advance(self.clock);
    }

    /// 次の割り込みの種類と答え。
    fn peek(&mut self) -> (u8, Vec<u8>) {
        while !self.drive.port.has_interrupt() {
            let time = self.drive.next_time().expect("割り込みが来ない");
            self.wait(time.saturating_sub(self.clock));
        }
        self.write(0, 1);
        let kind = self.drive.read(3) & 7;
        let mut answer = Vec::new();
        while self.drive.read(0) & 1 << 5 != 0 {
            answer.push(self.drive.read(1));
        }
        (kind, answer)
    }

    fn acknowledge(&mut self) {
        self.write(0, 1);
        self.write(3, 0x1F);
        self.write(0, 0);
    }

    fn receive(&mut self) -> (u8, Vec<u8>) {
        let answer = self.peek();
        self.acknowledge();
        answer
    }

    fn command(&mut self, command: u8, parameters: &[u8]) -> (u8, Vec<u8>) {
        self.send(command, parameters);
        self.receive()
    }

    /// 答えを受け取りながら、行き先に着くまで進める。
    fn arrive(&mut self) {
        while matches!(self.drive.motion, Motion::Seeking { .. }) {
            if self.drive.port.has_interrupt() {
                self.acknowledge();
            }
            let time = self.drive.next_time().unwrap();
            self.wait(time.saturating_sub(self.clock));
        }
    }

    /// 次に届くセクターの、中身の先頭にある番号。
    fn next_sector(&mut self) -> u32 {
        while self.receive().0 != DATA_READY {}
        u32::from_le_bytes(self.sector(4).try_into().unwrap())
    }

    /// 知らされたセクターの、先頭から `count` バイト。
    fn sector(&mut self, count: usize) -> Vec<u8> {
        self.write(0, 0);
        self.write(3, 0);
        self.write(3, 0x80);
        (0..count).map(|_| self.drive.read(2)).collect()
    }
}

/// 番号を中身の先頭に書いたセクターが並ぶディスク。
fn numbered(sectors: u32) -> TestDisc {
    let mut disc = TestDisc::new(sectors);
    (0..sectors).for_each(|lba| disc.write(lba, &lba.to_le_bytes()));
    disc
}

fn with_audio() -> TestDisc {
    let mut disc = numbered(20);
    disc.add_track(TrackKind::Audio, 150, 40);
    disc.add_track(TrackKind::Audio, 0, 30);
    disc
}

#[test]
fn sectors_arrive_in_order_until_paused() {
    let mut host = Host::new(numbered(20));
    host.command(0x0E, &[FAST]);
    assert_eq!(host.command(0x02, &[0, 2, 5]), (ACKNOWLEDGE, vec![2]));
    assert_eq!(host.command(READ, &[]), (ACKNOWLEDGE, vec![2]));
    assert_eq!(host.command(0x01, &[]).1, [0x42]);
    let mut last = 0;
    for lba in 5..10 {
        assert_eq!(host.receive(), (DATA_READY, vec![0x22]));
        assert_eq!(host.sector(4), u32::to_le_bytes(lba));
        if lba > 5 {
            assert_eq!(host.clock - last, CLOCKS_PER_SECOND / 150);
        }
        last = host.clock;
    }
    assert_eq!(host.command(PAUSE, &[]), (ACKNOWLEDGE, vec![0x22]));
    assert_eq!(host.receive(), (COMPLETE, vec![2]));
    assert_eq!(host.drive.next_time(), None);
    // 行き先を決めずに読むと、最後のセクターから続ける。
    host.command(READ, &[]);
    host.receive();
    assert_eq!(host.sector(4), 9_u32.to_le_bytes());
}

#[test]
fn commands_during_a_seek_keep_the_destination() {
    let start = |commands: &[u8]| {
        let mut host = Host::new(numbered(100));
        host.command(0x0E, &[FAST]);
        host.command(LOCATE, &[0, 2, 0x50]);
        for command in commands {
            host.command(*command, &[]);
        }
        host
    };
    for commands in [
        &[SEEK_DATA, READ][..],
        &[SEEK, READ],
        &[READ, SEEK_DATA, READ],
        &[READ, PAUSE, READ],
        &[SEEK_DATA, PAUSE, READ],
        &[PLAY, READ],
    ] {
        assert_eq!(start(commands).next_sector(), 50, "{commands:x?}");
    }
}

#[test]
fn playing_starts_even_if_it_is_requested_again_and_again() {
    let mut host = Host::new(with_audio());
    host.command(LOCATE, &[0, 4, 0x25]);
    let mut count = 0;
    while host.command(PLAY, &[]).1 != [0x82] {
        count += 1;
        assert!(count < 100);
    }
    assert!(count > 1);
    assert!(host.drive.position >= Position::from_time([0, 4, 0x25]).unwrap());
}

#[test]
fn pausing_is_answered_before_the_next_command() {
    let start = || {
        let mut host = Host::new(numbered(100));
        host.command(READ, &[]);
        host.receive();
        assert_eq!(host.command(PAUSE, &[]).0, ACKNOWLEDGE);
        host
    };
    for command in [SEEK_DATA, SEEK, READ, PAUSE, 0x1A] {
        for wait in [0, PAUSE_CYCLES / 2, PAUSE_CYCLES] {
            let mut host = start();
            host.wait(wait);
            host.send(command, &[]);
            let kinds = [host.receive().0, host.receive().0];
            assert_eq!(kinds, [COMPLETE, ACKNOWLEDGE], "{command:x} {wait}");
        }
    }
    for (command, parameters) in [(0x0E, &[FAST][..]), (0x01, &[]), (command::INIT, &[])] {
        let mut host = start();
        let begin = host.clock;
        assert_eq!(host.command(command, parameters).0, ACKNOWLEDGE);
        assert!(host.clock - begin < PAUSE_CYCLES / 2, "{command:x}");
        assert_eq!(host.receive().0, COMPLETE, "{command:x}");
    }
}

/// 動き始めたときに行き先を知らせ、着くまでに読んでおけるようにする。取り出したことも知らせる。
#[test]
fn the_disc_is_told_where_it_will_be_read() {
    struct Told(TestDisc, std::sync::mpsc::Sender<Option<u32>>);
    impl Disc for Told {
        fn tracks(&self) -> &[cartbox_core_api::Track] {
            self.0.tracks()
        }

        fn read_sector(&mut self, lba: u32, buffer: &mut [u8; SECTOR_SIZE]) -> std::io::Result<()> {
            self.0.read_sector(lba, buffer)
        }

        fn prepare(&mut self, lba: u32) {
            self.1.send(Some(lba)).unwrap();
        }

        fn rest(&mut self) {
            self.1.send(None).unwrap();
        }
    }
    let (sender, told) = std::sync::mpsc::channel();
    let mut host = Host::new(Told(numbered(1000), sender));
    assert!(told.try_recv().is_err());
    host.command(LOCATE, &[0, 0x04, 0]);
    host.command(READ, &[]);
    assert!(matches!(host.drive.motion, Motion::Seeking { .. }));
    assert_eq!(told.try_iter().collect::<Vec<_>>(), [Some(150)]);
    host.arrive();
    assert!(told.try_recv().is_err());
    // 取り出すと、先に読むのをやめられる。
    host.drive.insert(None, host.clock);
    assert_eq!(told.try_iter().collect::<Vec<_>>(), [None]);
}

#[test]
fn the_last_location_is_forgotten_after_a_seek() {
    let mut host = Host::new(numbered(100));
    host.command(READ, &[]);
    host.receive();
    assert_eq!(host.command(0x10, &[]).0, ACKNOWLEDGE);
    host.command(LOCATE, &[0, 2, 0x50]);
    host.command(READ, &[]);
    host.arrive();
    assert_eq!(host.command(0x10, &[]), (ERROR, vec![0x23, 0x80]));
    host.next_sector();
    assert_eq!(host.command(0x10, &[]).1[..3], [0, 2, 0x50]);
}

#[test]
fn slow_programs_skip_to_the_newest_sector() {
    let mut host = Host::new(numbered(40));
    host.command(0x0E, &[0]);
    host.command(0x02, &[0, 2, 0]);
    host.command(READ, &[]);
    let period = host.drive.sector_cycles();
    host.receive();
    host.peek();
    host.wait(5 * period + 1000);
    host.acknowledge();
    assert_eq!(host.sector(4), 1_u32.to_le_bytes());
    for lba in [6_u32, 7, 8] {
        host.receive();
        assert_eq!(host.sector(4), lba.to_le_bytes());
    }
    // 番地を答える命令は、最後に届いたセクターのもの。
    assert_eq!(host.command(0x10, &[]).1[..4], [0, 2, 8, 2]);
}

#[test]
fn sector_size_follows_the_mode() {
    let mut host = Host::new(numbered(4));
    for (mode, expected) in [
        (0x00, vec![1, 0, 0, 0]),
        (0x20, vec![0, 2, 1, 2]),
        // 前の大きさのままにする設定。
        (0x10, vec![0, 2, 1, 2]),
    ] {
        host.command(0x0E, &[mode]);
        host.command(0x02, &[0, 2, 1]);
        host.command(READ, &[]);
        host.receive();
        assert_eq!(host.sector(4), expected, "{mode:x}");
        let size = 4
            + (0..)
                .take_while(|_| {
                    let has_data = host.drive.has_data();
                    host.drive.read(2);
                    has_data
                })
                .count();
        assert_eq!(size, if mode == 0 { 0x800 } else { 0x924 });
        host.command(PAUSE, &[]);
        host.receive();
    }
}

#[test]
fn commands_wait_until_the_interrupt_is_acknowledged() {
    let mut host = Host::new(numbered(4));
    host.send(0x01, &[]);
    assert_ne!(host.drive.read(0) & 0x80, 0);
    host.peek();
    assert_eq!(host.drive.read(0) & 0x80, 0);
    host.send(0x13, &[]);
    host.wait(10 * COMMAND_CYCLES);
    assert_ne!(host.drive.read(0) & 0x80, 0);
    host.acknowledge();
    assert_eq!(host.receive(), (ACKNOWLEDGE, vec![2, 1, 1]));
}

#[test]
fn wrong_commands_are_refused() {
    let mut host = Host::new(numbered(4));
    for (command, parameters, reason) in [
        (0x00, &[][..], 0x40),
        (0x17, &[], 0x40),
        (0x50, &[], 0x40),
        (0x02, &[0, 2], 0x20),
        (0x01, &[1], 0x20),
        (0x02, &[0, 0x60, 0], 0x10),
        (0x02, &[0, 0, 0x7A], 0x10),
        (0x14, &[2], 0x10),
        (0x07, &[], 0x20),
        (0x04, &[], 0x80),
        (0x10, &[], 0x80),
        (0x12, &[0], 0x10),
    ] {
        let answer = host.command(command, parameters);
        assert_eq!(answer, (ERROR, vec![3, reason]), "{command:x}");
    }
}

#[test]
fn contents_are_answered_in_decimal_digits() {
    let mut disc = with_audio();
    (0..8).for_each(|_| disc.add_track(TrackKind::Audio, 0, 75));
    let mut host = Host::new(disc);
    assert_eq!(host.command(0x13, &[]).1, [2, 0x01, 0x11]);
    // 2つ目は 20+150 番から。分と秒だけを答える。
    assert_eq!(host.command(0x14, &[2]).1, [2, 0, 4]);
    assert_eq!(host.command(0x14, &[0x11]).1, [2, 0, 0x12]);
    assert_eq!(host.command(0x14, &[0]).1, [2, 0, 0x13]);
}

#[test]
fn location_is_known_after_seeking() {
    let mut host = Host::new(with_audio());
    host.command(0x02, &[0, 2, 0x12]);
    assert_eq!(host.command(0x15, &[]), (ACKNOWLEDGE, vec![2]));
    assert_eq!(host.command(0x10, &[]), (ERROR, vec![0x43, 0x80]));
    assert_eq!(host.receive(), (COMPLETE, vec![2]));
    assert_eq!(host.command(0x10, &[]).1, [0, 2, 0x12, 2, 0, 0, 8, 0]);
    assert_eq!(host.command(0x11, &[]).1, [1, 1, 0, 0, 0x12, 0, 2, 0x12]);

    // 音のトラックの場所は、データの番地を見る動き方では見つからない。
    let audio = [0, 4, 0x25];
    host.command(0x02, &audio);
    host.command(0x16, &[]);
    assert_eq!(host.receive().0, COMPLETE);
    assert_eq!(host.command(0x11, &[]).1, [2, 1, 0, 0, 5, 0, 4, 0x25]);
    assert_eq!(host.command(0x10, &[]).0, ERROR);
    host.command(0x02, &audio);
    host.command(0x15, &[]);
    assert_eq!(host.receive(), (ERROR, vec![4, SEEK_FAILED]));
}

#[test]
fn sound_sectors_do_not_reach_the_program() {
    let mut disc = numbered(12);
    for lba in 0..8 {
        disc.mark(lba, [1, (lba % 2) as u8, 0x64, 0]);
    }
    let first = |host: &mut Host, mode: u8| {
        host.command(0x0D, &[1, 1]);
        host.command(0x0E, &[mode]);
        host.command(0x02, &[0, 2, 0]);
        host.command(READ, &[]);
        host.receive();
        let lba = host.sector(1)[0];
        host.command(PAUSE, &[]);
        host.receive();
        lba
    };
    let mut host = Host::new(disc);
    assert_eq!(first(&mut host, 0), 0);
    assert_eq!(first(&mut host, MODE_SENDS_SOUND), 8);
    assert_eq!(first(&mut host, MODE_FILTERS), 8);
    assert_eq!(first(&mut host, MODE_SENDS_SOUND | MODE_FILTERS), 8);
}

#[test]
fn sound_sectors_do_not_replace_waiting_data() {
    let mut disc = numbered(12);
    disc.mark(2, [1, 1, 0x64, 0]);
    let mut host = Host::new(disc);
    host.command(0x0E, &[MODE_SENDS_SOUND]);
    host.command(LOCATE, &[0, 2, 0]);
    host.command(READ, &[]);
    host.peek();
    host.wait(2 * host.drive.sector_cycles() + 1000);
    assert!(host.drive.sound.is_streaming());
    host.acknowledge();
    assert_eq!(host.next_sector(), 1);
}

#[test]
fn audio_is_not_mistaken_for_compressed_sound() {
    /// 種類と印の場所に、圧縮された音と同じ値が並ぶディスク。
    struct Loud(TestDisc);

    impl Disc for Loud {
        fn tracks(&self) -> &[cartbox_core_api::Track] {
            self.0.tracks()
        }

        fn read_sector(&mut self, _: u32, buffer: &mut [u8; SECTOR_SIZE]) -> std::io::Result<()> {
            buffer.fill(0x66);
            buffer[KIND] = 2;
            Ok(())
        }
    }

    let mut host = Host::new(Loud(with_audio()));
    host.command(0x0E, &[MODE_READS_AUDIO | MODE_SENDS_SOUND | MODE_FILTERS]);
    host.command(LOCATE, &[0, 4, 0x25]);
    host.command(READ, &[]);
    assert_eq!(host.receive().0, DATA_READY);
}

#[test]
fn sessions_cannot_be_chosen_while_playing() {
    let mut host = Host::new(with_audio());
    host.command(PLAY, &[2]);
    host.arrive();
    assert_eq!(host.command(0x12, &[1]), (ERROR, vec![0x83, 0x80]));
}

#[test]
fn rewinding_to_the_start_plays_again() {
    let mut host = Host::new(with_audio());
    host.command(LOCATE, &[0, 2, 0x25]);
    host.command(PLAY, &[]);
    host.arrive();
    host.command(0x05, &[]);
    let mut positions = Vec::new();
    for _ in 0..6 {
        host.wait(host.drive.sector_cycles());
        positions.push(host.drive.position.0 - LEAD_IN);
    }
    let start = positions.iter().position(|position| *position == 0);
    let start = start.unwrap_or_else(|| panic!("{positions:?}"));
    assert_eq!(positions[start..start + 3], [0, 1, 2], "{positions:?}");
}

#[test]
fn playing_reports_the_position_and_stops_at_the_end() {
    let mut host = Host::new(with_audio());
    host.command(0x0E, &[MODE_REPORTS | MODE_PAUSES_AT_END]);
    assert_eq!(host.command(0x03, &[2]), (ACKNOWLEDGE, vec![2]));
    let report = |host: &mut Host| {
        let (kind, answer) = host.receive();
        assert_eq!((kind, answer.len()), (DATA_READY, 8));
        answer
    };
    // 2つ目のトラックは 00:04:20 から。
    assert_eq!(report(&mut host), [0x82, 2, 1, 0, 4, 0x20, 0, 0]);
    assert_eq!(report(&mut host), [0x82, 2, 1, 0, 0x80, 0x10, 0, 0]);
    assert_eq!(report(&mut host), [0x82, 2, 1, 0, 4, 0x40, 0, 0]);
    assert_eq!(report(&mut host)[5], 0x30);
    assert_eq!(host.receive(), (DATA_END, vec![2]));

    host.command(0x0E, &[0]);
    host.command(0x03, &[3]);
    assert_eq!(host.receive(), (DATA_END, vec![0]));
}

/// 左が 1000h、右が -2000h の、曲のセクター。
fn loud_sector() -> Vec<u8> {
    [0x00, 0x10, 0x00, 0xE0].repeat(DATA_SIZE / 4)
}

#[test]
fn songs_are_sent_to_the_sound_mixer() {
    let mut disc = with_audio();
    disc.write(170, &loud_sector());
    let mut host = Host::new(disc);
    // データのトラックは、鳴らしても音が出ない。
    host.command(PLAY, &[1]);
    host.arrive();
    host.wait(2 * host.drive.sector_cycles());
    assert_eq!(host.drive.next_sound(), [0; 2]);
    let play = |host: &mut Host| {
        host.command(PLAY, &[2]);
        host.arrive();
        assert_eq!(host.drive.next_sound(), [0; 2]);
        host.wait(host.drive.sector_cycles());
        host.drive.next_sound()
    };
    assert_eq!(play(&mut host), [0x1000, -0x2000]);
    host.command(0x0B, &[]);
    assert_eq!(play(&mut host), [0; 2]);
    host.command(0x0C, &[]);
    assert_eq!(host.drive.next_sound(), [0x1000, -0x2000]);
    // 別の場所へ動くと、残りは鳴らない。
    host.command(PLAY, &[3]);
    assert_eq!(host.drive.next_sound(), [0; 2]);
}

#[test]
fn reports_tell_how_loud_one_side_is() {
    // 番号が偶数のセクターでは左、奇数では右を知らせる。始まりは、2秒60と3秒0。
    for (gap, expected) in [(40, [0x00, 0x10]), (55, [0x00, 0xA0])] {
        let mut disc = numbered(20);
        disc.add_track(TrackKind::Audio, gap, 40);
        (0..40).for_each(|index| disc.write(20 + gap + index, &loud_sector()));
        let mut host = Host::new(disc);
        host.command(0x0E, &[MODE_REPORTS]);
        host.command(PLAY, &[2]);
        assert_eq!(host.receive().1[6..], expected);
    }
}

#[test]
fn volumes_are_written_through_the_port() {
    let mut disc = with_audio();
    disc.write(170, &loud_sector());
    let mut host = Host::new(disc);
    // 左右を入れかえる。
    for (bank, register, value) in [
        (2, 2, 0),
        (2, 3, 0x80),
        (3, 1, 0),
        (3, 2, 0x80),
        (3, 3, 0x20),
    ] {
        host.write(0, bank);
        host.write(register, value);
    }
    host.command(PLAY, &[2]);
    host.arrive();
    host.wait(host.drive.sector_cycles());
    assert_eq!(host.drive.next_sound(), [-0x2000, 0x1000]);
}

#[test]
fn compressed_sound_is_streamed_while_reading() {
    let mut disc = numbered(12);
    for lba in 0..12 {
        disc.mark(lba, [1, (lba % 2) as u8, 0x64, 1]);
        // 種類1は左だけ、種類0は右だけが鳴る。
        let nibbles = if lba % 2 == 1 { 0x04 } else { 0x40 };
        disc.write(
            lba,
            &[[0; 16].as_slice(), &[nibbles; 112]].concat().repeat(16),
        );
    }
    let mut host = Host::new(disc);
    host.command(0x0D, &[1, 1]);
    host.command(0x0E, &[MODE_SENDS_SOUND | MODE_FILTERS | FAST]);
    host.command(LOCATE, &[0, 2, 0]);
    host.command(READ, &[]);
    host.arrive();
    host.wait(host.drive.sector_cycles());
    assert!(!host.drive.sound.is_streaming());
    host.wait(host.drive.sector_cycles());
    assert_ne!(host.drive.read(0) & port::IS_STREAMING, 0);
    let samples: Vec<_> = (0..1000).map(|_| host.drive.next_sound()).collect();
    assert!(
        samples[500..]
            .iter()
            .all(|[left, right]| *left > 0x3000 && *right == 0)
    );
}

#[test]
fn discs_are_identified_by_the_license() {
    for (name, expected) in [
        ("Sony Computer Entertainment Inc.", b"SCEI"),
        ("Sony Computer Entertainment Amer  ica ", b"SCEA"),
        ("Sony Computer Entertainment Euro pe   ", b"SCEE"),
        ("", b"SCEI"),
    ] {
        let mut disc = TestDisc::new(20);
        disc.write(LICENSE_LBA, name.as_bytes());
        let mut host = Host::new(disc);
        host.command(0x1A, &[]);
        let (kind, answer) = host.receive();
        assert_eq!((kind, &answer[..4]), (COMPLETE, &[2, 0, 0x20, 0][..]));
        assert_eq!(&answer[4..], expected);
    }
}

#[test]
fn opening_the_lid_is_noticed() {
    let mut host = Host::new(numbered(8));
    host.command(READ, &[]);
    assert!(host.drive.insert(None, host.clock));
    assert_eq!(host.receive(), (ERROR, vec![0x11, DOOR_OPENED]));
    assert_eq!(host.command(0x01, &[]).1, [0x10]);
    assert_eq!(host.command(READ, &[]), (ERROR, vec![0x11, 0x80]));
    assert!(!host.drive.insert(Some(1), host.clock));
    assert!(host.drive.insert(Some(0), host.clock));
    // 閉じたあとの最初の1回だけ、開いた印が残っている。
    assert_eq!(host.command(0x01, &[]).1, [0x10]);
    assert_eq!(host.command(0x01, &[]).1, [0]);
    assert_eq!(host.command(0x1A, &[]), (ERROR, vec![1, 0x80]));
    host.wait(SPIN_UP_CYCLES);
    assert_eq!(host.command(0x01, &[]).1, [2]);
}

#[test]
fn another_disc_is_noticed_and_stays_after_a_restart() {
    // 曲の数で、どちらのディスクかを見分ける。
    let mut second = numbered(8);
    second.add_track(TrackKind::Audio, 0, 10);
    let mut host = Host::new(numbered(8));
    host.drive.discs.push(Box::new(second));
    let last_track = |host: &mut Host| host.command(0x13, &[]).1[2];
    assert_eq!(last_track(&mut host), 1);

    // ふたを開けたままにしなくても、開いた印が残る。
    assert!(host.drive.insert(Some(1), host.clock));
    let (kind, _) = host.receive();
    assert_eq!(kind, ERROR);
    assert_eq!(host.command(0x01, &[]).1, [0x10]);
    host.wait(SPIN_UP_CYCLES);
    assert_eq!(host.command(0x01, &[]).1, [2]);
    assert_eq!(last_track(&mut host), 2);

    let drive = std::mem::replace(&mut host.drive, Drive::new(Vec::new()));
    let mut host = Host::new(numbered(8));
    host.drive = drive.restarted();
    host.write(0, 1);
    host.write(2, 0x1F);
    assert_eq!(last_track(&mut host), 2);
}
