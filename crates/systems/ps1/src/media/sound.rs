//! ディスクの音。曲のトラックと、データに混ぜて入れた圧縮された音を、音の部品へ送る。

use std::collections::VecDeque;

use cartbox_core_api::SECTOR_SIZE;

use crate::audio::adpcm::{BLOCK_SAMPLES, History, Method};
use crate::audio::{saturate, weigh};

/// 1セクターから作られる、一番多いサンプル数。半分の細かさの、4ビットの音のとき。
const LONGEST_SECTOR: usize =
    PORTION_COUNT * 8 * BLOCK_SAMPLES * 2 / RESAMPLED_FROM * RESAMPLER.len();

/// 圧縮された音の、作り方が書かれている場所。
const CODING: usize = 19;
const CODING_STEREO: u8 = 1 << 0;
const CODING_HALF_RATE: u8 = 1 << 2;
const CODING_8_BIT: u8 = 1 << 4;
/// 圧縮された音の中身。[`PORTION_SIZE`] ずつの、同じ形が続く。
const PORTIONS: usize = 24;
const PORTION_COUNT: usize = 18;
const PORTION_SIZE: usize = 128;
const HEADERS: usize = 4;
const WORDS: usize = 16;

/// 左から左、左から右、右から右、右から左の音量。1の大きさは80h。
const DEFAULT_VOLUMES: [u8; 4] = [0x80, 0, 0x80, 0];

/// 1つの値を作るのに使う、直前の値の数。
const TAPS: usize = 29;
/// 37800Hz の6つを、44100Hz の7つにする重み。新しい順に掛ける。1の大きさは、8000h。
#[rustfmt::skip]
const RESAMPLER: [[i16; TAPS]; 7] = [
    [
        0x0000, 0x0000, 0x0000, 0x0000, 0x0000, -0x0002, 0x000A, -0x0022, 0x0041, -0x0054,
        0x0034, 0x0009, -0x010A, 0x0400, -0x0A78, 0x234C, 0x6794, -0x1780, 0x0BCD, -0x0623,
        0x0350, -0x016D, 0x006B, 0x000A, -0x0010, 0x0011, -0x0008, 0x0003, -0x0001,
    ],
    [
        0x0000, 0x0000, 0x0000, -0x0002, 0x0000, 0x0003, -0x0013, 0x003C, -0x004B, 0x00A2,
        -0x00E3, 0x0132, -0x0043, -0x0267, 0x0C9D, 0x74BB, -0x11B4, 0x09B8, -0x05BF, 0x0372,
        -0x01A8, 0x00A6, -0x001B, 0x0005, 0x0006, -0x0008, 0x0003, -0x0001, 0x0000,
    ],
    [
        0x0000, 0x0000, -0x0001, 0x0003, -0x0002, -0x0005, 0x001F, -0x004A, 0x00B3, -0x0192,
        0x02B1, -0x039E, 0x04F8, -0x05A6, 0x7939, -0x05A6, 0x04F8, -0x039E, 0x02B1, -0x0192,
        0x00B3, -0x004A, 0x001F, -0x0005, -0x0002, 0x0003, -0x0001, 0x0000, 0x0000,
    ],
    [
        0x0000, -0x0001, 0x0003, -0x0008, 0x0006, 0x0005, -0x001B, 0x00A6, -0x01A8, 0x0372,
        -0x05BF, 0x09B8, -0x11B4, 0x74BB, 0x0C9D, -0x0267, -0x0043, 0x0132, -0x00E3, 0x00A2,
        -0x004B, 0x003C, -0x0013, 0x0003, 0x0000, -0x0002, 0x0000, 0x0000, 0x0000,
    ],
    [
        -0x0001, 0x0003, -0x0008, 0x0011, -0x0010, 0x000A, 0x006B, -0x016D, 0x0350, -0x0623,
        0x0BCD, -0x1780, 0x6794, 0x234C, -0x0A78, 0x0400, -0x010A, 0x0009, 0x0034, -0x0054,
        0x0041, -0x0022, 0x000A, -0x0001, 0x0000, 0x0001, 0x0000, 0x0000, 0x0000,
    ],
    [
        0x0002, -0x0008, 0x0010, -0x0023, 0x002B, 0x001A, -0x00EB, 0x027B, -0x0548, 0x0AFA,
        -0x16FA, 0x53E0, 0x3C07, -0x1249, 0x080E, -0x0347, 0x015B, -0x0044, -0x0017, 0x0046,
        -0x0023, 0x0011, -0x0005, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
    ],
    [
        -0x0005, 0x0011, -0x0023, 0x0046, -0x0017, -0x0044, 0x015B, -0x0347, 0x080E, -0x1249,
        0x3C07, 0x53E0, -0x16FA, 0x0AFA, -0x0548, 0x027B, -0x00EB, 0x001A, 0x002B, -0x0023,
        0x0010, -0x0008, 0x0002, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000,
    ],
];
const RESAMPLED_FROM: usize = 6;

/// 圧縮された音をほどいて、出す細かさに直す。
#[derive(Default)]
struct Decoder {
    histories: [History; 2],
    /// 直前の値。新しい順。
    recent: [[i16; TAPS]; 2],
    /// 重みの表を次に使うまでに、届いた数。
    count: usize,
}

impl Decoder {
    /// 1セクターをほどいて、`output` に足す。
    fn decode(&mut self, sector: &[u8; SECTOR_SIZE], output: &mut VecDeque<[i16; 2]>) {
        let has = |bit: u8| sector[CODING] & bit != 0;
        let (is_stereo, is_wide) = (has(CODING_STEREO), has(CODING_8_BIT));
        let repeat = if has(CODING_HALF_RATE) { 2 } else { 1 };
        let blocks = if is_wide { 4 } else { 8 };
        let channels = if is_stereo { 2 } else { 1 };
        let portions = sector[PORTIONS..].chunks_exact(PORTION_SIZE);
        for portion in portions.take(PORTION_COUNT) {
            for first in (0..blocks).step_by(channels) {
                let mut samples = [[0; 2]; BLOCK_SAMPLES];
                for channel in 0..channels {
                    let block = first + channel;
                    // 上の2ビットは、使われない。
                    let method = Method::new(portion[HEADERS + block] & 0x3F);
                    for (index, sample) in samples.iter_mut().enumerate() {
                        let word = &portion[WORDS + 4 * index..];
                        let code = if is_wide {
                            u16::from(word[block]) << 8
                        } else {
                            u16::from(word[block / 2] >> (4 * (block % 2)) & 0xF) << 12
                        };
                        sample[channel] = self.histories[channel].decode(code as i16, method);
                    }
                }
                for [left, right] in samples {
                    let sample = [left, if is_stereo { right } else { left }];
                    (0..repeat).for_each(|_| self.push(sample, output));
                }
            }
        }
    }

    fn push(&mut self, sample: [i16; 2], output: &mut VecDeque<[i16; 2]>) {
        for (recent, sample) in self.recent.iter_mut().zip(sample) {
            recent.copy_within(..TAPS - 1, 1);
            recent[0] = sample;
        }
        self.count += 1;
        if self.count < RESAMPLED_FROM {
            return;
        }
        self.count = 0;
        for weights in &RESAMPLER {
            let recent = self.recent;
            output.push_back(recent.map(|recent| saturate(weigh(&recent, weights) >> 15)));
        }
    }
}

pub struct Sound {
    /// まだ出していない、左右のサンプル。
    ready: VecDeque<[i16; 2]>,
    decoder: Decoder,
    /// ためてあるのが、圧縮されていた音か。
    is_compressed: bool,
    /// 書いただけの音量と、効いている音量。
    written_volumes: [u8; 4],
    volumes: [u8; 4],
    pub is_muted: bool,
    /// 圧縮された音だけを消す。
    is_compressed_muted: bool,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            ready: VecDeque::new(),
            decoder: Decoder::default(),
            is_compressed: false,
            written_volumes: DEFAULT_VOLUMES,
            volumes: DEFAULT_VOLUMES,
            is_muted: false,
            is_compressed_muted: false,
        }
    }
}

impl Sound {
    /// まだ出していない音を捨てる。
    pub fn clear(&mut self) {
        self.ready.clear();
        self.decoder = Decoder::default();
    }

    /// 圧縮された音を鳴らしている途中か。
    pub fn is_streaming(&self) -> bool {
        self.is_compressed && !self.ready.is_empty()
    }

    /// `index` は、[`DEFAULT_VOLUMES`] と同じ並び。[`Sound::apply`] を呼ぶまでは効かない。
    pub fn set_volume(&mut self, index: usize, value: u8) {
        self.written_volumes[index] = value;
    }

    /// 音量の設定のしあげ。`value` は、レジスタの値。
    pub fn apply(&mut self, value: u8) {
        self.is_compressed_muted = value & 1 != 0;
        if value & 1 << 5 != 0 {
            self.volumes = self.written_volumes;
        }
    }

    /// 曲のセクターが届いた。左右それぞれの、一番大きい値を返す。
    pub fn play(&mut self, sector: &[u8; SECTOR_SIZE], is_fast: bool) -> [u16; 2] {
        self.is_compressed = false;
        let samples = sector.as_chunks::<4>().0.iter();
        let samples = samples.map(|&[a, b, c, d]| [[a, b], [c, d]].map(i16::from_le_bytes));
        let mut peaks = [0; 2];
        for sample in samples.clone() {
            for (peak, value) in peaks.iter_mut().zip(sample) {
                *peak = value.unsigned_abs().min(0x7FFF).max(*peak);
            }
        }
        // 2倍の速さで回っているときは、1つおきに鳴らして、出る数を合わせる。
        let step = if is_fast { 2 } else { 1 };
        if self.has_room() {
            self.ready.extend(samples.step_by(step));
        }
        peaks
    }

    /// 圧縮された音のセクターが届いた。
    pub fn stream(&mut self, sector: &[u8; SECTOR_SIZE]) {
        self.is_compressed = true;
        if self.has_room() {
            self.decoder.decode(sector, &mut self.ready);
        }
    }

    /// 鳴らすより速く届き続けるときは、入りきらない分を捨てる。
    fn has_room(&self) -> bool {
        self.ready.len() <= LONGEST_SECTOR
    }

    /// 次のサンプルを取り出す。
    pub fn next(&mut self) -> [i16; 2] {
        let Some(sample) = self.ready.pop_front() else {
            return [0; 2];
        };
        if self.is_muted || self.is_compressed && self.is_compressed_muted {
            return [0; 2];
        }
        let [left, right] = sample.map(i32::from);
        let [left_to_left, left_to_right, right_to_right, right_to_left] =
            self.volumes.map(i32::from);
        [
            left * left_to_left + right * right_to_left,
            left * left_to_right + right * right_to_right,
        ]
        .map(|sum| saturate(sum >> 7))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// どのまとまりも、同じ値が続く音のセクター。`codes` は、まとまりごとの4ビットの値。
    fn sector(coding: u8, codes: [u8; 8]) -> [u8; SECTOR_SIZE] {
        let mut sector = [0; SECTOR_SIZE];
        sector[CODING] = coding;
        let bytes: [u8; 4] =
            std::array::from_fn(|index| codes[2 * index] | codes[2 * index + 1] << 4);
        for portion in sector[PORTIONS..].chunks_exact_mut(PORTION_SIZE) {
            for word in portion[WORDS..].chunks_exact_mut(4) {
                word.copy_from_slice(&bytes);
            }
        }
        sector
    }

    fn drain(sound: &mut Sound) -> Vec<[i16; 2]> {
        std::iter::from_fn(|| (!sound.ready.is_empty()).then(|| sound.next())).collect()
    }

    #[test]
    fn sectors_become_the_right_number_of_samples() {
        for (coding, expected) in [
            (CODING_STEREO, 2352),
            (0, 4704),
            (CODING_STEREO | CODING_HALF_RATE, 4704),
            (CODING_HALF_RATE, LONGEST_SECTOR),
            (CODING_STEREO | CODING_8_BIT, 1176),
        ] {
            let mut sound = Sound::default();
            sound.stream(&sector(coding, [0; 8]));
            assert!(sound.is_streaming());
            assert_eq!(drain(&mut sound).len(), expected, "{coding:x}");
            assert!(!sound.is_streaming());
        }
    }

    #[test]
    fn compressed_sound_is_split_into_both_sides() {
        let mut sound = Sound::default();
        // 左は 4000h、右は -4000h。
        sound.stream(&sector(CODING_STEREO, [4, 12, 4, 12, 4, 12, 4, 12]));
        let samples = drain(&mut sound);
        // 重みを全部足しても、1より少し小さい。
        for [left, right] in &samples[100..] {
            assert!((0x3900..0x3C00).contains(left), "{left:x}");
            assert!((left + right).abs() <= 1);
        }
        // 片側だけの音は、両側から出る。
        sound.stream(&sector(0, [4; 8]));
        let samples = drain(&mut sound);
        assert_eq!(samples[1000][0], samples[1000][1]);
        assert!(samples[1000][0] > 0x3900);
    }

    #[test]
    fn values_keep_their_places_at_the_new_rate() {
        for index in 0..24 {
            let mut decoder = Decoder::default();
            let mut output = VecDeque::new();
            for time in 0..60 {
                let value = if time == index { 0x4000 } else { 0 };
                decoder.push([value, 0], &mut output);
            }
            assert_eq!(output.len(), 70);
            assert!(output.iter().all(|[_, right]| *right == 0));
            let loudest = (0..output.len()).max_by_key(|place| output[*place][0]);
            // 7/6 倍の場所から、12.5 だけあとに出る。一番近いところが、一番大きい。
            let distance = (6 * loudest.unwrap()).abs_diff(7 * index + 75);
            assert!(distance <= 3, "{index} {loudest:?}");
        }
    }

    #[test]
    fn compressed_sound_can_be_silenced() {
        let mut sound = Sound::default();
        sound.stream(&sector(CODING_STEREO, [4; 8]));
        (0..100).for_each(|_| _ = sound.next());
        assert_ne!(sound.next(), [0; 2]);
        sound.apply(1);
        assert_eq!(sound.next(), [0; 2]);
        assert!(sound.is_streaming());
    }

    #[test]
    fn volumes_work_after_they_are_applied() {
        let mut sector = [0; SECTOR_SIZE];
        for sample in sector.chunks_exact_mut(4) {
            sample.copy_from_slice(&[0x00, 0x10, 0x00, 0xE0]);
        }
        let mut sound = Sound::default();
        assert_eq!(sound.play(&sector, false), [0x1000, 0x2000]);
        assert!(!sound.is_streaming());
        assert_eq!(sound.next(), [0x1000, -0x2000]);
        for (index, volume) in [0, 0xFF, 0, 0x80].into_iter().enumerate() {
            sound.set_volume(index, volume);
        }
        assert_eq!(sound.next(), [0x1000, -0x2000]);
        sound.apply(0x20);
        assert_eq!(sound.next(), [-0x2000, 0x1FE0]);
        // 曲は、圧縮された音を消す設定では消えない。
        sound.apply(1);
        assert_eq!(sound.next(), [-0x2000, 0x1FE0]);
        sound.is_muted = true;
        assert_eq!(sound.next(), [0; 2]);
        assert_eq!(drain(&mut sound).len(), 588 - 5);
        sound.play(&sector, true);
        assert_eq!(drain(&mut sound).len(), 294);
    }

    #[test]
    fn sound_does_not_pile_up() {
        let mut sound = Sound::default();
        (0..100).for_each(|_| sound.stream(&[0; SECTOR_SIZE]));
        assert!(sound.ready.len() <= 2 * LONGEST_SECTOR);
    }
}
