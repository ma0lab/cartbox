//! 音。4つの音を混ぜて、左右のサンプルにする。

pub use cartbox_gb_sound::SAMPLE_RATE;
use cartbox_gb_sound::{Output, Sound};

use crate::Model;

/// 波の高さの上限（4つの音 × 高さ15 × 音量8）。
const MAX_LEVEL: i32 = 4 * 15 * 8;

pub struct Audio {
    sound: Sound,
    output: Output,
}

impl Audio {
    /// 起動音を鳴らし終えた状態。
    pub fn after_boot(model: Model) -> Self {
        Self {
            sound: Sound::after_boot(match model {
                Model::Original => cartbox_gb_sound::Model::Original,
                Model::Color => cartbox_gb_sound::Model::Color,
            }),
            output: Output::new(MAX_LEVEL),
        }
    }

    /// 前に [`Audio::clear_samples`] を呼んでから出た音。左右交互。
    pub fn samples(&self) -> &[i16] {
        self.output.samples()
    }

    pub fn clear_samples(&mut self) {
        self.output.clear();
    }

    pub fn tick(&mut self) {
        self.sound.tick();
        self.hold();
    }

    /// 音の回路を止めたまま、時間だけを進める。
    pub fn hold(&mut self) {
        self.output.push(self.mix());
    }

    /// 1秒に512回進める。
    pub fn tick_step(&mut self) {
        self.sound.tick_step();
    }

    pub fn read(&self, address: u16) -> u8 {
        self.sound.read(address)
    }

    /// GBカラーで、鳴っている音の今の高さを、2つずつ読む（FF76・FF77）。
    pub fn read_levels(&self, address: u16) -> u8 {
        let [square1, square2, wave, noise] = self.sound.levels();
        let [low, high] = match address {
            0xFF76 => [square1, square2],
            _ => [wave, noise],
        };
        high.unwrap_or(0) << 4 | low.unwrap_or(0)
    }

    pub fn write(&mut self, address: u16, value: u8) {
        self.sound.write(address, value);
    }

    /// 左と右の波の高さ。
    fn mix(&self) -> [i32; 2] {
        // 実機の出口は、0を一番高い電圧で出す。
        let height = |level: Option<u8>| level.map_or(0, |level| 15 - 2 * i32::from(level));
        self.sound.mix(self.sound.levels().map(height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CYCLES_PER_SECOND;

    const NR50: u16 = 0xFF24;
    const NR51: u16 = 0xFF25;
    const NR52: u16 = 0xFF26;

    /// 1秒分の左右のサンプル。段は、バスと同じ間隔で進める。
    fn play(audio: &mut Audio) -> [Vec<i16>; 2] {
        audio.clear_samples();
        for cycle in 1..=CYCLES_PER_SECOND {
            audio.tick();
            if cycle.is_multiple_of(2048) {
                audio.tick_step();
            }
        }
        [0, 1].map(|side| {
            audio
                .samples()
                .iter()
                .skip(side)
                .step_by(2)
                .copied()
                .collect()
        })
    }

    /// すべて消した状態から、書き込みを順に行う。
    fn audio(writes: &[(u16, u8)]) -> Audio {
        let mut audio = Audio::after_boot(Model::Original);
        for (address, value) in [(NR52, 0), (NR52, 0x80), (NR50, 0x77), (NR51, 0xFF)] {
            audio.write(address, value);
        }
        for (address, value) in writes {
            audio.write(*address, *value);
        }
        audio
    }

    /// 波が下から上へ、中心を横切った回数。
    fn crossings(samples: &[i16]) -> usize {
        samples
            .windows(2)
            .filter(|pair| pair[0] < 0 && pair[1] >= 0)
            .count()
    }

    fn loudness(samples: &[i16]) -> i32 {
        // 出口が切り替わったときのずれが、収まったあとで測る。
        let samples = &samples[SAMPLE_RATE as usize / 10..];
        samples
            .iter()
            .map(|sample| i32::from(*sample).abs())
            .max()
            .unwrap()
    }

    #[test]
    fn makes_the_right_number_of_samples() {
        let [left, right] = play(&mut audio(&[]));
        assert_eq!((left.len(), right.len()), (48_000, 48_000));
    }

    #[test]
    fn is_silent_after_boot_and_when_off() {
        for writes in [&[][..], &[(NR52, 0)]] {
            let mut audio = Audio::after_boot(Model::Original);
            for (address, value) in writes {
                audio.write(*address, *value);
            }
            for side in play(&mut audio) {
                assert_eq!(loudness(&side), 0);
            }
        }
    }

    #[test]
    fn channels_play_the_requested_pitch() {
        // 2048 - 1750 = 298。四角い波は 131072 / 298、波の形を決める音はその半分の高さ。
        for (writes, pitch) in [
            (
                &[
                    (0xFF11, 0x80),
                    (0xFF12, 0xF0),
                    (0xFF13, 0xD6),
                    (0xFF14, 0x86),
                ][..],
                440,
            ),
            (
                &[
                    (0xFF16, 0x80),
                    (0xFF17, 0xF0),
                    (0xFF18, 0xD6),
                    (0xFF19, 0x86),
                ],
                440,
            ),
            (
                &[
                    (0xFF30, 0xFF),
                    (0xFF31, 0xFF),
                    (0xFF32, 0xFF),
                    (0xFF33, 0xFF),
                    (0xFF34, 0xFF),
                    (0xFF35, 0xFF),
                    (0xFF36, 0xFF),
                    (0xFF37, 0xFF),
                    (0xFF1A, 0x80),
                    (0xFF1C, 0x20),
                    (0xFF1D, 0xD6),
                    (0xFF1E, 0x86),
                ],
                220,
            ),
        ] {
            for side in play(&mut audio(writes)) {
                // 鳴り始めは、波の中心がずれている。落ち着いてからの0.5秒を数える。
                let crossings = crossings(&side[24_000..]);
                assert!(crossings.abs_diff(pitch / 2) <= 1, "{pitch}: {crossings}");
            }
        }
    }

    /// 決まった高さの成分の強さ。
    fn strength(samples: &[i16], pitch: f64) -> f64 {
        let count = samples.len() as f64;
        let (mut sine, mut cosine) = (0.0, 0.0);
        for (index, sample) in samples.iter().enumerate() {
            let time = index as f64;
            let angle = time * pitch / f64::from(SAMPLE_RATE) * std::f64::consts::TAU;
            // 端の影響を、窓をかけて除く。
            let window = 1.0 - (time / count * std::f64::consts::TAU).cos();
            sine += angle.sin() * window * f64::from(*sample);
            cosine += angle.cos() * window * f64::from(*sample);
        }
        sine.hypot(cosine) / count
    }

    #[test]
    fn high_notes_are_clean() {
        // 131072 / (2048 - 2016) = 4096Hz。
        let tone = [
            (0xFF16, 0x80),
            (0xFF17, 0xF0),
            (0xFF18, 0xE0),
            (0xFF19, 0x87),
        ];
        let [samples, _] = play(&mut audio(&tone));
        let samples = &samples[4_800..];
        let note = strength(samples, 4096.0);
        assert!(note > 1000.0, "{note}");
        // サンプルで表せない倍音（7倍・9倍・11倍・13倍）が、折り返して混ざる高さ。
        for overtone in [7.0, 9.0, 11.0, 13.0] {
            let pitch: f64 = 4096.0 * overtone;
            let folded = (pitch - (pitch / 48_000.0).round() * 48_000.0).abs();
            let noise = strength(samples, folded);
            assert!(noise < note / 1000.0, "{folded}Hz: {noise} {note}");
        }
    }

    #[test]
    fn volume_and_panning_are_separate_for_each_side() {
        let tone = [
            (0xFF11, 0x80),
            (0xFF12, 0xF0),
            (0xFF13, 0xD6),
            (0xFF14, 0x86),
        ];
        let play = |volume, panning| {
            let mut audio = audio(&tone);
            audio.write(NR50, volume);
            audio.write(NR51, panning);
            play(&mut audio).map(|side| loudness(&side))
        };
        let [left, right] = play(0x77, 0x11);
        assert_eq!(left, right);
        assert_eq!(play(0x77, 0x10), [left, 0]);
        assert_eq!(play(0x77, 0x01), [0, right]);
        // 左を8分の1、右を半分にする。
        let [quiet, half] = play(0x03, 0x11);
        assert!((quiet * 8).abs_diff(left) < 16, "{quiet} {left}");
        assert!((half * 2).abs_diff(right) < 16, "{half} {right}");
    }

    #[test]
    fn holding_fades_to_silence() {
        let mut audio = audio(&[(0xFF12, 0xF0), (0xFF14, 0x87)]);
        play(&mut audio);
        audio.clear_samples();
        for _ in 0..CYCLES_PER_SECOND {
            audio.hold();
        }
        assert_eq!(audio.samples().len(), 96_000);
        assert_eq!(audio.samples().last(), Some(&0));
    }
}
