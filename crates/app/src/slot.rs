//! カセットの抜き差しと、電源。時間の進み方だけを受け持ち、描かない。

use std::time::{Duration, Instant};

/// 前のカセットを、口から引き抜く時間と、棚の場所へ戻す時間。
pub const RISE: Duration = Duration::from_millis(230);
pub const RETURN: Duration = Duration::from_millis(270);
/// 新しいカセットが、口の上まで来る時間と、中へ下りる時間。
const COME: Duration = Duration::from_millis(600);
const SINK: Duration = Duration::from_millis(500);
/// 電源を入れてから暗くなり始めるまでの時間と、暗くなりきるまでの時間。
const LIGHT: Duration = Duration::from_millis(500);
const FADE: Duration = Duration::from_millis(330);

/// カセットの差し込み口。カセットは、一覧の番号で表す。
#[derive(Default)]
pub struct Slot {
    inserted: Option<usize>,
    motion: Option<Motion>,
    /// 電源を入れた時刻。
    powered_at: Option<Instant>,
}

/// 差そうとしているカセット。`inserted` が残っていれば、それを抜いてから差す。
struct Motion {
    cartridge: usize,
    started_at: Instant,
    /// 差し終わったら、電源を入れる。
    starts: bool,
}

/// カセットの動き。中の値は、0 から 1 までの進み具合。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// 差さっている。
    Resting,
    /// 口から上へ抜ける。
    Rising(f32),
    /// 口の上から、棚の場所へ戻る。
    Returning(f32),
    /// 棚の場所から、口の上へ来る。
    Coming(f32),
    /// 口の中へ下りる。
    Sinking(f32),
}

/// 動きの1区切りの、長さと種類。
type Part = (Duration, fn(f32) -> Step);
/// 差さっていたカセットの動きと、そのあとの新しいカセットの動き。
const LEAVING: [Part; 2] = [(RISE, Step::Rising), (RETURN, Step::Returning)];
const ENTERING: [Part; 2] = [(COME, Step::Coming), (SINK, Step::Sinking)];

impl Slot {
    pub fn new(inserted: Option<usize>) -> Self {
        Self {
            inserted,
            ..Self::default()
        }
    }

    /// 抜き差しと電源を、途中でやめる。
    pub fn cancel(&mut self) {
        *self = Self::new(self.inserted);
    }

    pub fn inserted(&self) -> Option<usize> {
        self.inserted
    }

    /// 抜き差しの途中か、電源が入っている。
    pub fn is_busy(&self) -> bool {
        self.motion.is_some() || self.is_on()
    }

    pub fn is_on(&self) -> bool {
        self.powered_at.is_some()
    }

    /// 電源ボタンを押せるか。差している途中に押すと、差し終わったときに電源が入る。
    pub fn is_ready(&self) -> bool {
        self.inserted.is_some() || self.motion.is_some()
    }

    pub fn press_power(&mut self) {
        if let Some(motion) = &mut self.motion {
            motion.starts = true;
        } else if self.inserted.is_some() && !self.is_on() {
            self.powered_at = Some(Instant::now());
        }
    }

    /// `cartridge` を差す。もう差さっているか、差している途中なら、電源を入れる。
    pub fn choose(&mut self, cartridge: usize) {
        let current = self.motion.as_ref().map(|motion| motion.cartridge);
        if current.or(self.inserted) == Some(cartridge) {
            self.press_power();
        } else {
            self.replace(cartridge);
        }
    }

    /// `cartridge` を、もう差さっていても、抜いてから差し直す。組の、ほかのディスクに替えるときに使う。
    pub fn replace(&mut self, cartridge: usize) {
        if !self.is_busy() {
            self.motion = Some(Motion {
                cartridge,
                started_at: Instant::now(),
                starts: false,
            });
        }
    }

    /// `cartridge` を、必要なら差して、電源を入れる。
    pub fn start(&mut self, cartridge: usize) {
        if !self.is_busy() && self.inserted != Some(cartridge) {
            self.choose(cartridge);
        }
        self.choose(cartridge);
    }

    /// 動いているカセットか、差さっているカセット。
    pub fn step(&self) -> Option<(usize, Step)> {
        let Some(motion) = &self.motion else {
            return Some((self.inserted?, Step::Resting));
        };
        let mut elapsed = motion.started_at.elapsed();
        let old = self.inserted.map(|old| LEAVING.map(|part| (old, part)));
        let new = ENTERING.map(|part| (motion.cartridge, part));
        for (cartridge, (duration, step)) in old.into_iter().flatten().chain(new) {
            if elapsed < duration {
                return Some((cartridge, step(elapsed.div_duration_f32(duration))));
            }
            elapsed -= duration;
        }
        None
    }

    /// 前のカセットが、口から出て、棚へ戻る途中か。
    pub fn is_leaving(&self) -> bool {
        let step = self.step().map(|(_, step)| step);
        matches!(step, Some(Step::Rising(_) | Step::Returning(_)))
    }

    /// 一覧から出ているカセット。動き終わって、まだ [`Slot::advance`] で片付けていないときも含む。
    pub fn away(&self) -> Option<usize> {
        let moving = self.motion.as_ref().map(|motion| motion.cartridge);
        self.step().map(|(cartridge, _)| cartridge).or(moving)
    }

    /// 終わった動きを片付ける。電源を入れて暗くなりきったら、始めるカセットを返す。
    pub fn advance(&mut self) -> Option<usize> {
        if self.step().is_none()
            && let Some(motion) = self.motion.take()
        {
            self.inserted = Some(motion.cartridge);
            if motion.starts {
                self.press_power();
            }
        }
        self.powered_at
            .take_if(|at| at.elapsed() >= LIGHT + FADE)
            .and(self.inserted)
    }

    /// 画面の暗さ。1 で真っ暗。
    pub fn darkness(&self) -> f32 {
        let elapsed = self.powered_at.map(|at| at.elapsed()).unwrap_or_default();
        let faded = elapsed.saturating_sub(LIGHT);
        faded.div_duration_f32(FADE).min(1.0)
    }
}

#[cfg(test)]
impl Slot {
    /// 差そうとしているカセットか、電源を入れたカセット。
    pub fn moving(&self) -> Option<usize> {
        let motion = self.motion.as_ref().map(|motion| motion.cartridge);
        motion.or(self.powered_at.and(self.inserted))
    }

    /// `duration` だけ、時間が過ぎたことにする。
    pub fn skip(&mut self, duration: Duration) {
        let started_at = self.motion.as_mut().map(|motion| &mut motion.started_at);
        for at in started_at.into_iter().chain(&mut self.powered_at) {
            *at -= duration;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn the_old_cartridge_leaves_before_the_new_one_comes() {
        let mut slot = Slot::new(Some(0));
        assert_eq!(slot.step(), Some((0, Step::Resting)));
        slot.choose(1);
        let mut seen = Vec::new();
        for duration in [RISE, RETURN, COME, SINK] {
            let (cartridge, step) = slot.step().unwrap();
            seen.push((cartridge, std::mem::discriminant(&step)));
            assert_eq!(slot.advance(), None);
            slot.skip(duration);
        }
        let expected = [
            (0, Step::Rising(0.0)),
            (0, Step::Returning(0.0)),
            (1, Step::Coming(0.0)),
            (1, Step::Sinking(0.0)),
        ];
        assert_eq!(
            seen,
            expected.map(|(index, step)| (index, std::mem::discriminant(&step)))
        );
        // 差しただけでは、始まらない。
        assert_eq!(slot.advance(), None);
        assert_eq!(slot.step(), Some((1, Step::Resting)));
        assert!(!slot.is_busy());
    }

    #[test]
    fn the_power_starts_the_inserted_cartridge() {
        let mut slot = Slot::default();
        slot.press_power();
        assert!(!slot.is_ready() && !slot.is_busy());
        slot.choose(2);
        slot.skip(LONG);
        assert_eq!(slot.advance(), None);
        slot.choose(2);
        assert!(slot.is_on() && slot.darkness() < 0.1);
        // 電源が入ったあとは、ほかのカセットを選べない。
        slot.choose(0);
        slot.press_power();
        assert_eq!(slot.advance(), None);
        slot.skip(LONG);
        assert_eq!(slot.darkness(), 1.0);
        assert_eq!(slot.advance(), Some(2));
        assert_eq!((slot.advance(), slot.is_busy()), (None, false));
    }

    #[test]
    fn choosing_twice_starts_after_the_cartridge_is_inserted() {
        let twice = |slot: &mut Slot| {
            slot.choose(1);
            slot.choose(1);
        };
        for choose in [twice, |slot: &mut Slot| slot.start(1)] {
            let mut slot = Slot::new(Some(0));
            choose(&mut slot);
            // 動いている間に、ほかのカセットを選んでも、変わらない。
            slot.choose(0);
            assert!(!slot.is_on() && slot.moving() == Some(1));
            slot.skip(LONG);
            assert_eq!(slot.advance(), None);
            assert!(slot.is_on());
            slot.skip(LONG);
            assert_eq!(slot.advance(), Some(1));
        }
        // もう差さっていれば、すぐに電源が入る。
        let mut slot = Slot::new(Some(1));
        slot.start(1);
        assert!(slot.is_on());
    }

    #[test]
    fn canceling_leaves_the_old_cartridge() {
        let mut slot = Slot::new(Some(0));
        slot.choose(1);
        slot.cancel();
        assert_eq!(slot.step(), Some((0, Step::Resting)));
    }
}
