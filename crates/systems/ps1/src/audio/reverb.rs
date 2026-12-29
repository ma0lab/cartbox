//! 残響。音をメモリにためて、遅らせながら混ぜる。
//!
//! 半分の細かさ（22050Hz）で動き、左と右を1サンプルごとに交代で計算する。

use super::memory::{self, Memory, UNIT};
use super::{saturate, weigh};

/// 設定のレジスタの数。
pub const REGISTERS: usize = 32;
/// 設定の並び。左右があるものは、左・右の順に並ぶ。
const DELAY: [usize; 2] = [0, 1];
const WALL_FILTER: usize = 2;
const ECHO_VOLUMES: usize = 3;
const WALL_VOLUME: usize = 7;
const DELAY_VOLUMES: [usize; 2] = [8, 9];
const SAME_SIDE: usize = 10;
const ECHOES: [usize; 4] = [12, 14, 20, 22];
const SAME_SIDE_SOURCE: usize = 16;
const OTHER_SIDE: usize = 18;
const OTHER_SIDE_SOURCE: usize = 24;
const DELAYED: [usize; 2] = [26, 28];
const INPUT_VOLUME: usize = 30;

/// 細かさを変えるときに、なめらかにつなぐ重み。1の大きさは、8000h。
#[rustfmt::skip]
const FILTER: [i16; 39] = [
    -0x0001, 0, 0x0002, 0, -0x000A, 0, 0x0023, 0, -0x0067, 0, 0x010A, 0, -0x0268, 0, 0x0534, 0,
    -0x0B90, 0, 0x2806, 0x4000, 0x2806, 0, -0x0B90, 0,
    0x0534, 0, -0x0268, 0, 0x010A, 0, -0x0067, 0, 0x0023, 0, -0x000A, 0, 0x0002, 0, -0x0001,
];

/// 直前の値。古い順。
#[derive(Debug, Clone, Copy)]
struct Recent([i16; FILTER.len()]);

impl Recent {
    fn push(&mut self, sample: i16) {
        self.0.copy_within(1.., 0);
        self.0[FILTER.len() - 1] = sample;
    }

    fn filter(&self) -> i32 {
        weigh(&self.0, &FILTER)
    }
}

pub struct Reverb {
    /// ためる場所の先頭からの、いまの位置。
    position: usize,
    is_right: bool,
    inputs: [Recent; 2],
    outputs: [Recent; 2],
}

impl Default for Reverb {
    fn default() -> Self {
        let empty = [Recent([0; FILTER.len()]); 2];
        Self {
            position: 0,
            is_right: false,
            inputs: empty,
            outputs: empty,
        }
    }
}

impl Reverb {
    /// ためる場所の先頭に戻る。
    pub fn rewind(&mut self) {
        self.position = 0;
    }

    /// 1サンプル分進めて、左右の残響を返す。
    ///
    /// `start` は、ためる場所の先頭。終わりは、いつもメモリの終わり。
    pub fn advance(
        &mut self,
        input: [i16; 2],
        settings: &[u16; REGISTERS],
        start: u16,
        is_recording: bool,
        memory: &mut Memory,
    ) -> [i16; 2] {
        for (recent, sample) in self.inputs.iter_mut().zip(input) {
            recent.push(sample);
        }
        let start = usize::from(start) * UNIT;
        let side = usize::from(self.is_right);
        let mut room = Room {
            settings,
            start,
            size: memory::SIZE - start,
            position: self.position,
            is_recording,
            memory,
        };
        let output = room.advance(side, saturate(self.inputs[side].filter() >> 15));
        // 計算しなかった側は0にして、つなぐときに2倍にする。
        self.outputs[side].push(output);
        self.outputs[1 - side].push(0);
        if self.is_right {
            self.position = (self.position + 1) % room.size;
        }
        self.is_right = !self.is_right;
        self.outputs.map(|recent| saturate(recent.filter() >> 14))
    }
}

/// 残響をためる場所と、その使い方。
struct Room<'a> {
    settings: &'a [u16; REGISTERS],
    start: usize,
    size: usize,
    position: usize,
    is_recording: bool,
    memory: &'a mut Memory,
}

impl Room<'_> {
    /// `index` 番の設定の音量を掛ける。足し合わせた値は、32ビットに入らないことがある。
    fn scale(&self, value: i64, index: usize) -> i64 {
        (value * i64::from(self.settings[index] as i16)) >> 15
    }

    fn address(&self, index: usize) -> usize {
        usize::from(self.settings[index]) * UNIT
    }

    /// `offset` は、いまの位置からのずれ。
    fn place(&self, offset: usize) -> usize {
        self.start + (self.position + offset) % self.size
    }

    fn read(&mut self, offset: usize) -> i64 {
        let place = self.place(offset);
        i64::from(if self.is_recording {
            self.memory.read(place)
        } else {
            self.memory.peek(place)
        })
    }

    fn write(&mut self, offset: usize, value: i64) {
        if self.is_recording {
            self.memory.write(self.place(offset), clamp(value) as i16);
        }
    }

    /// `side` 側の壁ではね返った音を、だんだん弱めながらためる。
    fn reflect(&mut self, input: i64, index: usize, source: usize) {
        let (target, source) = (self.address(index), self.address(source));
        let echo = self.read(source);
        let echo = self.scale(echo, WALL_VOLUME);
        // 1つ前にためた値。
        let last = self.read(target + self.size - 1);
        let value = self.scale(input + echo - last, WALL_FILTER) + last;
        self.write(target, value);
    }

    /// 片側の1回分を計算する。
    fn advance(&mut self, side: usize, input: i16) -> i16 {
        let input = self.scale(input.into(), INPUT_VOLUME + side);
        self.reflect(input, SAME_SIDE + side, SAME_SIDE_SOURCE + side);
        self.reflect(input, OTHER_SIDE + side, OTHER_SIDE_SOURCE + 1 - side);

        let mut output = 0;
        for (index, echo) in ECHOES.into_iter().enumerate() {
            let sample = self.read(self.address(echo + side));
            output += self.scale(sample, ECHO_VOLUMES + index);
        }
        output = clamp(output);
        for index in 0..2 {
            let target = self.address(DELAYED[index] + side);
            let volume = DELAY_VOLUMES[index];
            let delay = self.address(DELAY[index]) % self.size;
            let delayed = self.read(target + self.size - delay);
            output = clamp(output - self.scale(delayed, volume));
            self.write(target, output);
            output = clamp(self.scale(output, volume) + delayed);
        }
        output as i16
    }
}

fn clamp(value: i64) -> i64 {
    value.clamp(i16::MIN.into(), i16::MAX.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一度だけ遅れて返ってくる設定。資料の「Delay」。
    #[rustfmt::skip]
    const ONE_ECHO: [u16; REGISTERS] = [
        0x0001, 0x0001, 0x7FFF, 0x7FFF, 0, 0, 0, 0,
        0, 0, 0x1FFF, 0x0FFF, 0x1005, 0x0005, 0, 0,
        0x1005, 0x0005, 0, 0, 0, 0, 0, 0,
        0, 0, 0x1004, 0x1002, 0x0004, 0x0002, 0x8000, 0x8000,
    ];
    const START: u16 = ((0x8_0000 - 0x1_8040) / 8) as u16;

    /// 左だけに短い音を入れて、それぞれの側で一番大きくなる時刻と、その値を返す。
    fn echo(is_recording: bool) -> [(usize, i16); 2] {
        let mut reverb = Reverb::default();
        let mut memory = Memory::default();
        let mut peaks = [(0, 0_i16); 2];
        for time in 0..40_000 {
            let input = if time < 40 { [0x4000, 0] } else { [0; 2] };
            let output = reverb.advance(input, &ONE_ECHO, START, is_recording, &mut memory);
            for (peak, sample) in peaks.iter_mut().zip(output) {
                if sample.abs() > peak.1.abs() {
                    *peak = (time, sample);
                }
            }
        }
        peaks
    }

    #[test]
    fn sound_comes_back_later_on_the_same_side() {
        let [(time, sample), right] = echo(true);
        // 書いた場所から、読む場所までの距離。
        let distance = 2 * UNIT * (0x1FFF - 0x1005);
        assert!(time.abs_diff(distance) < 100, "{time} {distance}");
        assert!((0x3800..0x4800).contains(&sample.abs()), "{sample:x}");
        assert_eq!(right, (0, 0));
    }

    /// 何も書かれない番地。
    const EMPTY: u16 = 0x80;

    /// 左右に入れた音から出るものを、順に集める。`changes` に無い設定は0。
    fn respond(changes: &[(usize, u16)], input: [i16; 2], count: usize) -> [Vec<i16>; 2] {
        let mut settings = [0; REGISTERS];
        for index in [SAME_SIDE_SOURCE, OTHER_SIDE_SOURCE] {
            settings[index..index + 2].fill(EMPTY);
        }
        let changes = changes.iter().copied();
        changes.for_each(|(index, value)| settings[index] = value);
        let mut memory = Memory::default();
        let mut outputs = [Vec::new(), Vec::new()];
        for position in 0..count {
            let mut room = Room {
                settings: &settings,
                start: 0,
                size: memory::SIZE,
                position,
                is_recording: true,
                memory: &mut memory,
            };
            for (side, output) in outputs.iter_mut().enumerate() {
                let input = if position == 0 { input[side] } else { 0 };
                output.push(room.advance(side, input));
            }
        }
        outputs
    }

    #[test]
    fn sound_bounces_to_the_other_side() {
        let settings = [
            (DELAY[0], 1),
            (DELAY[1], 1),
            (WALL_FILTER, 0x7FFF),
            (WALL_VOLUME, 0x7FFF),
            (ECHO_VOLUMES, 0x7FFF),
            (SAME_SIDE, 0x60),
            (SAME_SIDE + 1, 0x50),
            (OTHER_SIDE, 0x40),
            (OTHER_SIDE + 1, 0x30),
            // 左にためたものを、8つ分あとに右が読む。
            (OTHER_SIDE_SOURCE, 0x38),
            (ECHOES[0], EMPTY),
            // 右にためたものを、4つ分あとに出す。
            (ECHOES[0] + 1, 0x2C),
            (DELAYED[0], 0x10),
            (DELAYED[0] + 1, 0x0C),
            (DELAYED[1], 0x08),
            (DELAYED[1] + 1, 0x04),
            (INPUT_VOLUME, 0x7FFF),
            (INPUT_VOLUME + 1, 0x7FFF),
        ];
        let [left, right] = respond(&settings, [0x4000, 0], 100);
        assert_eq!(left, [0; 100]);
        // 最後の2つの遅れは、1つ分ずつ。
        let time = UNIT * (8 + 4 + 1 + 1);
        assert!((0x3FF0..0x4000).contains(&right[time]), "{:x}", right[time]);
        assert_eq!(right.iter().filter(|sample| **sample != 0).count(), 1);
    }

    #[test]
    fn delayed_sound_is_added_twice() {
        let settings = [
            (DELAY[0], 1),
            (DELAY[1], 2),
            (WALL_FILTER, 0x7FFF),
            // 同じ音を半分ずつ足して、元の大きさにする。
            (ECHO_VOLUMES, 0x4000),
            (ECHO_VOLUMES + 1, 0x4000),
            (DELAY_VOLUMES[0], 0x4000),
            (DELAY_VOLUMES[1], 0x2000),
            (SAME_SIDE, 0x60),
            (SAME_SIDE + 1, 0x50),
            (OTHER_SIDE, 0x40),
            (OTHER_SIDE + 1, 0x30),
            (ECHOES[0], 0x60),
            (ECHOES[0] + 1, 0x50),
            (ECHOES[1], 0x60),
            (ECHOES[1] + 1, 0x50),
            (DELAYED[0], 0x10),
            (DELAYED[0] + 1, 0x0C),
            (DELAYED[1], 0x08),
            (DELAYED[1] + 1, 0x04),
            (INPUT_VOLUME, 0x7FFF),
            (INPUT_VOLUME + 1, 0x7FFF),
        ];
        // 入れるときの丸めで2減って、4096になる。
        let outputs = respond(&settings, [4098; 2], 4 * UNIT);
        // 1つ目からは 2048, 3072, -1536, 768 が、1つ分ごとに出る。
        let mut expected = [0; 4 * UNIT];
        for (index, value) in [512, 768, 1536, 3072].into_iter().enumerate() {
            expected[index * UNIT] = value;
        }
        assert_eq!(outputs, [expected; 2]);
    }

    #[test]
    fn nothing_is_kept_while_recording_is_off() {
        assert_eq!(echo(false), [(0, 0); 2]);
    }

    #[test]
    fn changing_the_rate_keeps_the_loudness() {
        let mut recent = Recent([0; FILTER.len()]);
        (0..FILTER.len()).for_each(|_| recent.push(0x4000));
        assert!((recent.filter() >> 15).abs_diff(0x4000) < 0x40);
        // 1つおきでも、2倍にすれば同じ大きさになる。
        for offset in 0..2 {
            (0..FILTER.len()).for_each(|index| {
                recent.push(if index % 2 == offset { 0x4000 } else { 0 });
            });
            assert!((recent.filter() >> 14).abs_diff(0x4000) < 0x40);
        }
    }
}
