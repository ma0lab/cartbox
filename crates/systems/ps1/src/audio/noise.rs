//! 雑音。24の音で、同じものを使う。

#[derive(Default)]
pub struct Noise {
    timer: i32,
    level: u16,
}

impl Noise {
    /// 1サンプル分進める。`shift` は遅さ、`step` は速さの細かい調整。
    pub fn advance(&mut self, shift: u32, step: u32) -> i16 {
        self.timer -= 4 + step as i32;
        if self.timer < 0 {
            let bit = |index: u32| self.level >> index & 1;
            let next = bit(15) ^ bit(12) ^ bit(11) ^ bit(10) ^ 1;
            self.level = self.level << 1 | next;
            // 一番速いときは、1回では足りない。
            for _ in 0..2 {
                if self.timer < 0 {
                    self.timer += 0x2_0000 >> shift;
                }
            }
        }
        self.level as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 値が `count` 回変わるまでのサンプル数。
    fn count(shift: u32, step: u32, count: u32) -> u32 {
        let mut noise = Noise::default();
        let mut last = noise.level;
        let (mut changes, mut samples) = (0, 0);
        while changes < count {
            noise.advance(shift, step);
            samples += 1;
            changes += u32::from(noise.level != last);
            last = noise.level;
        }
        samples
    }

    #[test]
    fn speed_follows_the_setting() {
        assert_eq!(count(15, 0, 1000), 1000);
        // 1回につき、20000h >> 10 を4ずつ減らす。
        assert_eq!(count(10, 0, 101) - count(10, 0, 1), 100 * 32);
        assert!(count(10, 3, 101) < count(10, 0, 101));
    }

    #[test]
    fn values_do_not_repeat_soon() {
        let mut noise = Noise::default();
        let values: Vec<_> = (0..20_000).map(|_| noise.advance(15, 0)).collect();
        let first = &values[100..116];
        assert!(!values[116..].windows(16).any(|part| part == first));
        let sum: i64 = values.iter().map(|value| i64::from(*value)).sum();
        assert!((sum / values.len() as i64).abs() < 1000, "{sum}");
    }
}
