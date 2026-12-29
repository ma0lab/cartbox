//! 音をスピーカーへ送る。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cartbox_core_api::Audio;
use cartbox_text::text;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, OutputCallbackInfo, Stream};

/// ためておく音の長さ（秒）。短いと途切れやすく、長いと音が遅れる。
const TARGET_SECONDS: f64 = 0.04;

/// 音の速さを変えてよい割合。音の高さの違いに気づかない範囲にする。
const MAX_ADJUSTMENT: f64 = 0.005;

type Sample = [f32; 2];

pub struct Speaker {
    /// 捨てると、音が止まる。
    _stream: Stream,
    sample_rate: u32,
    buffer: Arc<Mutex<Buffer>>,
    is_broken: Arc<AtomicBool>,
    resampler: Resampler,
}

impl Speaker {
    /// OSで選ばれているスピーカーを開く。
    pub fn open() -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(text!("sound.no_speaker"))?;
        let config = device
            .default_output_config()
            .map_err(|error| error.to_string())?
            .config();
        let channels = usize::from(config.channels);
        let sample_rate = config.sample_rate;

        let buffer = Arc::new(Mutex::new(Buffer::new(sample_rate)));
        let is_broken = Arc::new(AtomicBool::new(false));
        let stream = device
            .build_output_stream(
                config,
                {
                    let buffer = Arc::clone(&buffer);
                    move |output: &mut [f32], _: &OutputCallbackInfo| {
                        lock(&buffer).fill(output, channels);
                    }
                },
                {
                    let is_broken = Arc::clone(&is_broken);
                    move |error: cpal::Error| {
                        let keeps_playing = matches!(
                            error.kind(),
                            ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
                        );
                        if !keeps_playing {
                            is_broken.store(true, Ordering::Relaxed);
                        }
                    }
                },
                None,
            )
            .map_err(|error| error.to_string())?;
        stream.play().map_err(|error| error.to_string())?;
        Ok(Self {
            _stream: stream,
            sample_rate,
            buffer,
            is_broken,
            resampler: Resampler::default(),
        })
    }

    /// スピーカーが外れるなどして、鳴らせなくなった。
    pub fn is_broken(&self) -> bool {
        self.is_broken.load(Ordering::Relaxed)
    }

    /// 1フレーム分の音を足す。`gain` は音量（0〜1）。
    pub fn play(&mut self, audio: Audio, gain: f32) {
        let mut buffer = lock(&self.buffer);
        let step = f64::from(audio.sample_rate) / f64::from(self.sample_rate) * buffer.adjustment();
        self.resampler.convert(audio.samples, step, |sample| {
            buffer.push(sample.map(|level| level * gain));
        });
    }
}

fn lock(buffer: &Mutex<Buffer>) -> std::sync::MutexGuard<'_, Buffer> {
    buffer.lock().unwrap_or_else(PoisonError::into_inner)
}

/// ゲームが出した音を、スピーカーが受け取るまでためておく所。
struct Buffer {
    samples: VecDeque<Sample>,
    /// ためておきたい数。
    target: usize,
    /// 足りなくなったら、また十分にたまるまで待つ。
    is_playing: bool,
}

impl Buffer {
    fn new(sample_rate: u32) -> Self {
        Self {
            samples: VecDeque::new(),
            target: (f64::from(sample_rate) * TARGET_SECONDS) as usize,
            is_playing: false,
        }
    }

    /// ゲームとスピーカーの時計のずれを埋めるため、たまりすぎたら速く、減ったら遅く鳴らす。
    fn adjustment(&self) -> f64 {
        let excess = self.samples.len() as f64 / self.target as f64 - 1.0;
        1.0 + excess.clamp(-1.0, 1.0) * MAX_ADJUSTMENT
    }

    /// スピーカーが止まっている間に、たまり続けないようにする。
    fn push(&mut self, sample: Sample) {
        if self.samples.len() < self.target * 4 {
            self.samples.push_back(sample);
        }
    }

    fn pop(&mut self) -> Sample {
        self.is_playing |= self.samples.len() >= self.target;
        if !self.is_playing {
            return Sample::default();
        }
        self.samples.pop_front().unwrap_or_else(|| {
            self.is_playing = false;
            Sample::default()
        })
    }

    fn fill(&mut self, output: &mut [f32], channels: usize) {
        // スピーカーが止まっていた間にたまった分を、遅れとして残さない。
        if self.samples.len() > self.target * 3 {
            self.samples.drain(..self.samples.len() - self.target);
        }
        for output in output.chunks_exact_mut(channels) {
            let [left, right] = self.pop();
            match output {
                [mono] => *mono = (left + right) / 2.0,
                [first, second, rest @ ..] => {
                    (*first, *second) = (left, right);
                    rest.fill(0.0);
                }
                [] => {}
            }
        }
    }
}

/// ゲーム機とスピーカーの、サンプルの細かさの違いを埋める。
#[derive(Default)]
struct Resampler {
    /// 最後の4つ。中の2つの間を、なめらかな曲線でつなぐ。
    recent: [Sample; 4],
    /// 中の2つの間の、次に出す位置（0〜1）。
    position: f64,
}

impl Resampler {
    /// `step` は、1つ出すごとに進む入力の数。
    fn convert(&mut self, samples: &[i16], step: f64, mut output: impl FnMut(Sample)) {
        for sample in samples.as_chunks::<2>().0 {
            self.recent.rotate_left(1);
            self.recent[3] = sample.map(|level| f32::from(level) / 32_768.0);
            while self.position < 1.0 {
                output(self.interpolate());
                self.position += step;
            }
            self.position -= 1.0;
        }
    }

    /// 4つの点を通る曲線（Catmull-Rom）。
    fn interpolate(&self) -> Sample {
        let t = self.position as f32;
        [0, 1].map(|side| {
            let [a, b, c, d] = self.recent.map(|sample| sample[side]);
            let linear = c - a;
            let square = 2.0 * a - 5.0 * b + 4.0 * c - d;
            let cube = 3.0 * (b - c) + d - a;
            b + t * (linear + t * (square + t * cube)) / 2.0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn sine(sample_rate: f64, pitch: f64, count: usize) -> Vec<i16> {
        (0..count)
            .flat_map(|index| {
                let angle = index as f64 * pitch / sample_rate * std::f64::consts::TAU;
                [(angle.sin() * 16_384.0) as i16, 0]
            })
            .collect()
    }

    #[test]
    fn resampling_keeps_the_pitch_and_the_shape() {
        for from in [32_768.0, 44_100.0, 48_000.0] {
            let input = sine(from, 1000.0, from as usize);
            let mut output = Vec::new();
            let mut resampler = Resampler::default();
            // 分けて渡しても、つなぎ目ができない。
            for part in input.chunks(1606) {
                resampler.convert(part, from / 48_000.0, |sample| output.push(sample));
            }
            assert!(output.len().abs_diff(48_000) <= 2, "{}", output.len());
            for (index, [left, right]) in output.iter().enumerate().skip(10) {
                // 曲線に使う分だけ、2つ遅れて出る。
                let time = index as f64 / 48_000.0 - 2.0 / from;
                let expected = (time * 1000.0 * std::f64::consts::TAU).sin() * 0.5;
                assert!(
                    (f64::from(*left) - expected).abs() < 0.002,
                    "{from} {index}"
                );
                assert_eq!(*right, 0.0);
            }
        }
    }

    #[test]
    fn playing_waits_until_enough_is_stored() {
        let mut buffer = Buffer::new(RATE);
        let target = buffer.target;
        for _ in 0..target - 1 {
            buffer.push([1.0; 2]);
        }
        assert_eq!(buffer.pop(), [0.0; 2]);
        buffer.push([1.0; 2]);
        for _ in 0..target {
            assert_eq!(buffer.pop(), [1.0; 2]);
        }
        // 足りなくなったら、また待つ。
        assert_eq!(buffer.pop(), [0.0; 2]);
        buffer.push([1.0; 2]);
        assert_eq!(buffer.pop(), [0.0; 2]);
    }

    #[test]
    fn storing_has_a_limit() {
        let mut buffer = Buffer::new(RATE);
        for _ in 0..RATE {
            buffer.push([0.0; 2]);
        }
        assert_eq!(buffer.samples.len(), buffer.target * 4);
    }

    #[test]
    fn a_stopped_speaker_does_not_leave_a_delay() {
        let mut buffer = Buffer::new(RATE);
        let target = buffer.target;
        for index in 0..target * 4 {
            buffer.push([index as f32; 2]);
        }
        let mut output = [0.0; 2];
        buffer.fill(&mut output, 2);
        // 古いほうを捨て、新しいほうから続ける。
        assert_eq!(output, [(target * 3) as f32; 2]);
        assert_eq!(buffer.samples.len(), target - 1);
    }

    #[test]
    fn different_clocks_never_run_out() {
        // スピーカーの時計が、ゲームより0.3%速い場合と遅い場合。
        for speed in [0.997, 1.003] {
            let mut buffer = Buffer::new(RATE);
            let mut resampler = Resampler::default();
            let samples = vec![16_384; 804 * 2];
            let (mut needed, mut has_started) = (0.0, false);
            for frame in 0..60 * 60 {
                let step = buffer.adjustment();
                resampler.convert(&samples, step, |sample| buffer.push(sample));
                assert!(buffer.samples.len() < buffer.target * 3, "{speed} {frame}");
                needed += 804.0 * speed;
                while needed >= 512.0 {
                    needed -= 512.0;
                    let mut output = [0.0; 1024];
                    buffer.fill(&mut output, 2);
                    let is_playing = buffer.is_playing;
                    assert!(is_playing || !has_started, "{speed} {frame}");
                    has_started |= is_playing;
                }
            }
            assert!(has_started);
        }
    }

    #[test]
    fn samples_fit_any_number_of_channels() {
        for (channels, expected) in [
            (1, &[0.5][..]),
            (2, &[1.0, 0.0]),
            (4, &[1.0, 0.0, 0.0, 0.0]),
        ] {
            let mut buffer = Buffer::new(RATE);
            for _ in 0..buffer.target {
                buffer.push([1.0, 0.0]);
            }
            let mut output = vec![9.0; channels];
            buffer.fill(&mut output, channels);
            assert_eq!(output, expected);
        }
    }
}
