use std::f64::consts::{PI, TAU};

use crate::TICKS_PER_SECOND;

pub const SAMPLE_RATE: u32 = 48_000;

/// 実機の出口にある部品が、1回分の1/4ごとに残す電気の割合。
const CHARGE: f64 = 0.999_958;

/// 波の高さの変化を、何個のサンプルに広げるか。
const WIDTH: usize = 32;
/// サンプルとサンプルの間を、いくつに分けて変化の時刻を表すか。
const PHASES: usize = 64;
/// 残す音の高さの上限。[`SAMPLE_RATE`] に対する割合で、約20kHz。
const CUTOFF: f64 = 0.42;

/// 1回分ごとの波を、スピーカー用の細かさに直してためる。
///
/// そのまま間引くと、サンプルで表せない高い音が、にごりになって混ざる。
/// 波の高さが変わるたびに、高い音を除いた、なめらかな変化を足していく。
pub struct Output {
    /// 波の高さの上限。
    max_level: f32,
    levels: [i32; 2],
    /// 時刻ごとの、なめらかな変化の形。それぞれ、合計が1になる。
    curves: Vec<[f32; WIDTH]>,
    /// これから出すサンプルに足す変化。`next` から順に使い、端まで行ったら先頭に戻る。
    changes: [[f32; 2]; WIDTH],
    next: usize,
    /// 次のサンプルまでの進み具合。
    phase: u32,
    /// 変化を足し合わせた、今の波の高さ。
    heights: [f32; 2],
    /// 波の中心のずれ。実機と同じように、少しずつ取り除く。
    offsets: [f32; 2],
    decay: f32,
    samples: Vec<i16>,
}

impl Output {
    /// `max_level` は、スピーカーで出せる一番大きな音にする、波の高さ。
    pub fn new(max_level: i32) -> Self {
        let quarters = f64::from(TICKS_PER_SECOND) * 4.0 / f64::from(SAMPLE_RATE);
        Self {
            max_level: max_level as f32,
            levels: [0; 2],
            curves: (0..PHASES).map(curve).collect(),
            changes: [[0.0; 2]; WIDTH],
            next: 0,
            phase: 0,
            heights: [0.0; 2],
            offsets: [0.0; 2],
            decay: CHARGE.powf(quarters) as f32,
            samples: Vec::new(),
        }
    }

    /// 左右交互。
    pub fn samples(&self) -> &[i16] {
        &self.samples
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// 1回分進める。`levels` は、左と右の波の高さ。
    pub fn push(&mut self, levels: [i32; 2]) {
        if levels != self.levels {
            self.add_change(levels);
        }
        self.phase += SAMPLE_RATE;
        if self.phase >= TICKS_PER_SECOND {
            self.phase -= TICKS_PER_SECOND;
            self.add_sample();
        }
    }

    fn add_change(&mut self, levels: [i32; 2]) {
        let before = std::mem::replace(&mut self.levels, levels);
        let change = [0, 1].map(|side| (levels[side] - before[side]) as f32 / self.max_level);
        let curve = &self.curves[self.phase as usize * PHASES / TICKS_PER_SECOND as usize];
        let (last, first) = self.changes.split_at_mut(self.next);
        for (sum, part) in first.iter_mut().chain(last).zip(curve) {
            sum[0] += change[0] * part;
            sum[1] += change[1] * part;
        }
    }

    fn add_sample(&mut self) {
        let change = std::mem::take(&mut self.changes[self.next]);
        self.next = (self.next + 1) % WIDTH;
        for (side, change) in change.into_iter().enumerate() {
            self.heights[side] += change;
            let centered = self.heights[side] - self.offsets[side];
            self.offsets[side] = self.heights[side] - centered * self.decay;
            // 範囲を超えた分は、`as` が上限にそろえる。
            self.samples.push((centered * f32::from(i16::MAX)) as i16);
        }
    }
}

/// サンプルの間の `phase` 番目の時刻に起きた変化の形。高い音を除くフィルター（窓をかけた sinc）。
fn curve(phase: usize) -> [f32; WIDTH] {
    let half = (WIDTH / 2) as f64;
    let center = half - 1.0 + phase as f64 / PHASES as f64;
    let values: [f64; WIDTH] = std::array::from_fn(|index| {
        let x = index as f64 - center;
        let angle = TAU * CUTOFF * x;
        let sinc = if x == 0.0 { 1.0 } else { angle.sin() / angle };
        let window = 0.42 + 0.5 * (PI * x / half).cos() + 0.08 * (TAU * x / half).cos();
        sinc * window
    });
    let sum: f64 = values.iter().sum();
    values.map(|value| (value / sum) as f32)
}
