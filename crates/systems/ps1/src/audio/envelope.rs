//! 音の大きさを、時間とともに変える。

use super::{saturate, scale};

/// 大きくなるのが途中から遅くなる、その境目。
const SLOW_LEVEL: i16 = 0x6000;
/// 数えた値がここに届くと、大きさが1段変わる。
const COUNTER_END: u32 = 0x8000;

/// 変わり方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slope {
    /// 遅さ。0〜31。
    pub shift: u32,
    /// 1段の小ささ。0〜3。
    pub step: u32,
    /// いつまでも変わらない。
    pub is_still: bool,
    pub is_exponential: bool,
    pub is_falling: bool,
    /// 波の上下を逆にした側で変える。
    pub is_negative: bool,
}

impl Slope {
    /// `rate` は、遅さの5ビットと、1段の小ささの2ビット。
    pub fn new(rate: u16, is_exponential: bool, is_falling: bool) -> Self {
        let rate = u32::from(rate & 0x7F);
        Self {
            shift: rate >> 2,
            step: rate & 3,
            is_still: rate == 0x7F,
            is_exponential,
            is_falling,
            is_negative: false,
        }
    }

    /// 1段の大きさが決まっている、小さくなる変わり方。
    pub fn fall(shift: u16, is_exponential: bool) -> Self {
        Self {
            is_still: shift == 0x1F,
            ..Self::new(shift << 2, is_exponential, true)
        }
    }
}

/// 次に変わるまでを数える。
#[derive(Debug, Clone, Copy, Default)]
pub struct Counter(u32);

impl Counter {
    /// 1サンプル分進めて、新しい大きさを返す。
    pub fn advance(&mut self, slope: Slope, level: i16) -> i16 {
        if slope.is_still {
            return level;
        }
        let mut increment = COUNTER_END >> slope.shift.saturating_sub(11);
        let mut step = 7 - slope.step as i32;
        let is_fading = slope.is_exponential && slope.is_falling;
        // だんだん0に近づくときは、上下の向きは関係ない。
        if slope.is_falling != (slope.is_negative && !is_fading) {
            step = !step;
        }
        step <<= 11_u32.saturating_sub(slope.shift);
        if is_fading {
            step = scale(step, level);
        } else if slope.is_exponential && level > SLOW_LEVEL {
            match slope.shift {
                ..10 => step >>= 2,
                10 => {
                    step >>= 1;
                    increment >>= 1;
                }
                _ => increment >>= 2,
            }
        }
        self.0 += increment.max(1);
        if self.0 < COUNTER_END {
            return level;
        }
        self.0 = 0;
        let level = saturate(i32::from(level) + step);
        match (slope.is_falling, slope.is_negative) {
            (false, _) => level,
            (true, false) => level.max(0),
            (true, true) => level.min(0),
        }
    }
}

/// 左右どちらかの音量。決まった大きさか、時間とともに変わる大きさ。
#[derive(Debug, Clone, Copy, Default)]
pub struct Volume {
    pub level: i16,
    counter: Counter,
}

impl Volume {
    /// 1サンプル分進める。`setting` は、レジスタの値。
    pub fn advance(&mut self, setting: u16) {
        let has = |bit: u32| setting >> bit & 1 != 0;
        if !has(15) {
            self.level = (setting << 1) as i16;
            self.counter = Counter::default();
            return;
        }
        let slope = Slope {
            is_negative: has(12),
            ..Slope::new(setting, has(14), has(13))
        };
        self.level = self.counter.advance(slope, self.level);
    }

    pub fn apply(&self, sample: i32) -> i32 {
        scale(sample, self.level)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `is_done` になるまでのサンプル数。
    fn count(slope: Slope, mut level: i16, is_done: impl Fn(i16) -> bool) -> u32 {
        let mut counter = Counter::default();
        for count in 1..10_000_000 {
            level = counter.advance(slope, level);
            if is_done(level) {
                return count;
            }
        }
        panic!("{slope:?} が終わらない: {level}");
    }

    #[test]
    fn rising_takes_as_long_as_the_rate_says() {
        let is_full = |level| level == i16::MAX;
        // 1段が 7 << 11 なので、3回で届く。
        assert_eq!(count(Slope::new(0, false, false), 0, is_full), 3);
        // 1段が7で、2サンプルに1回。
        let slope = Slope::new(12 << 2, false, false);
        assert_eq!(count(slope, 0, is_full), 0x7FFF_u32.div_ceil(7) * 2);
        // 6000h を超えると、4倍かかる。
        let slope = Slope::new(12 << 2, true, false);
        let fast = (0x6001_u32).div_ceil(7);
        let slow = (0x7FFF - 7 * fast).div_ceil(7);
        assert_eq!(count(slope, 0, is_full), fast * 2 + slow * 8);
    }

    #[test]
    fn falling_reaches_zero() {
        let is_empty = |level| level == 0;
        let line = Slope::fall(11, false);
        assert_eq!(count(line, i16::MAX, is_empty), 0x1000);
        let curve = Slope::fall(11, true);
        assert!(count(curve, i16::MAX, is_empty) > 0x2000);
    }

    #[test]
    fn slowest_rates() {
        let has_changed = |level| level != 0x1000;
        assert_eq!(
            count(Slope::new(0x7E, false, false), 0x1000, has_changed),
            0x8000
        );
        assert_eq!(
            count(Slope::new(0x6A, false, false), 0x1000, has_changed),
            0x8000
        );
        for slope in [Slope::new(0x7F, false, false), Slope::fall(0x1F, false)] {
            let mut counter = Counter::default();
            assert!((0..0x20000).all(|_| counter.advance(slope, 0x1000) == 0x1000));
        }
    }

    #[test]
    fn volume_moves_from_the_last_fixed_level() {
        let mut volume = Volume::default();
        volume.advance(0x3FFF);
        assert_eq!(volume.level, 0x7FFE);
        assert_eq!(volume.apply(0x4000), 0x3FFF);
        volume.advance(0x4000);
        assert_eq!(volume.level, i16::MIN);
        volume.advance(0x2000);
        // 小さくなる。
        volume.advance(0xA000);
        assert_eq!(volume.level, 0);
        // 逆の側で大きくなる。
        (0..3).for_each(|_| volume.advance(0x9000));
        assert_eq!(volume.level, i16::MIN);
    }
}
