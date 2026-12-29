//! 計算とシフト。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shift {
    Left,
    LogicalRight,
    ArithmeticRight,
    RotateRight,
}

impl Shift {
    pub fn from_bits(bits: u32) -> Self {
        match bits & 3 {
            0 => Self::Left,
            1 => Self::LogicalRight,
            2 => Self::ArithmeticRight,
            _ => Self::RotateRight,
        }
    }

    /// 命令に書かれた量（0〜31）でずらし、結果とキャリーを返す。
    ///
    /// 量の0は、左シフトでは「ずらさない」、右シフトでは32、回転では「キャリーを通す1ビットの回転」。
    pub fn by_immediate(self, value: u32, amount: u32, carry: bool) -> (u32, bool) {
        match (self, amount) {
            (Self::LogicalRight | Self::ArithmeticRight, 0) => self.by_register(value, 32, carry),
            (Self::RotateRight, 0) => (u32::from(carry) << 31 | value >> 1, value & 1 != 0),
            _ => self.by_register(value, amount, carry),
        }
    }

    /// レジスタの値（0〜255）でずらし、結果とキャリーを返す。
    pub fn by_register(self, value: u32, amount: u32, carry: bool) -> (u32, bool) {
        if amount == 0 {
            return (value, carry);
        }
        // 1つ少なくずらすと、最後に押し出されるビットが端に残る。
        let last = amount - 1;
        match self {
            Self::Left => {
                let value = value.checked_shl(last).unwrap_or(0);
                (value << 1, value >> 31 != 0)
            }
            Self::LogicalRight => {
                let value = value.checked_shr(last).unwrap_or(0);
                (value >> 1, value & 1 != 0)
            }
            Self::ArithmeticRight => {
                let value = value.cast_signed() >> last.min(31);
                ((value >> 1).cast_unsigned(), value & 1 != 0)
            }
            Self::RotateRight => {
                let result = value.rotate_right(amount);
                (result, result >> 31 != 0)
            }
        }
    }
}

/// 足し算の結果・キャリー・オーバーフロー。引き算は、`b` を反転して足す。
pub(super) fn add(a: u32, b: u32, carry: bool) -> (u32, bool, bool) {
    let wide = u64::from(a) + u64::from(b) + u64::from(carry);
    let result = wide as u32;
    let overflow = (a ^ result) & (b ^ result);
    (result, wide >> 32 != 0, overflow >> 31 != 0)
}

/// 掛け算にかかる内部サイクル数。`multiplier` の上の方が0ばかり（符号つきなら1ばかりも）なら、早く終わる。
pub(super) fn multiply_cycles(multiplier: u32, is_signed: bool) -> u32 {
    let sign = multiplier.cast_signed() >> 31;
    let significant = if is_signed {
        multiplier ^ sign.cast_unsigned()
    } else {
        multiplier
    };
    (32 - significant.leading_zeros()).div_ceil(8).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiply_ends_early_for_small_multipliers() {
        let cases = [
            (0, 1, 1),
            (0xFF, 1, 1),
            (0x100, 2, 2),
            (0xFFFF, 2, 2),
            (0x1_0000, 3, 3),
            (0x100_0000, 4, 4),
            (0xFFFF_FFFF, 1, 4),
            (0xFFFF_FF00, 1, 4),
            (0xFFFF_FEFF, 2, 4),
            (0xFF00_0000, 3, 4),
            (0x8000_0000, 4, 4),
        ];
        for (multiplier, signed, unsigned) in cases {
            assert_eq!(multiply_cycles(multiplier, true), signed, "{multiplier:x}");
            assert_eq!(
                multiply_cycles(multiplier, false),
                unsigned,
                "{multiplier:x}"
            );
        }
    }
}
