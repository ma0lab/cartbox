//! 座標の変換に使う割り算。実機は、表を使った速い方法で求めるので、少しずれる。

/// 逆数の、最初の見積もり。
const RECIPROCALS: [u8; 257] = {
    let mut table = [0; 257];
    let mut index = 0;
    while index < table.len() {
        let value = (0x40000 / (index as i32 + 0x100) + 1) / 2 - 0x101;
        table[index] = if value > 0 { value as u8 } else { 0 };
        index += 1;
    }
    table
};

/// `h / depth` を、小数点以下16ビットで求める。大きすぎるときは `None`。
pub fn divide(h: u16, depth: u16) -> Option<u32> {
    if u32::from(h) >= 2 * u32::from(depth) {
        return None;
    }
    let shift = depth.leading_zeros();
    let numerator = u64::from(h) << shift;
    let divisor = u32::from(depth) << shift;
    let estimate = u32::from(RECIPROCALS[(divisor as usize - 0x7FC0) >> 7]) + 0x101;
    let correction = (0x200_0080 - divisor * estimate) >> 8;
    let reciprocal = (0x80 + correction * estimate) >> 8;
    let quotient = (numerator * u64::from(reciprocal) + 0x8000) >> 16;
    Some(quotient.min(0x1FFFF) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_matches_the_documented_values() {
        assert_eq!(RECIPROCALS[..4], [0xFF, 0xFD, 0xFB, 0xF9]);
        assert_eq!(RECIPROCALS[0x40..0x44], [0x99, 0x97, 0x96, 0x95]);
        assert_eq!(RECIPROCALS[0x80..0x84], [0x54, 0x53, 0x53, 0x52]);
        assert_eq!(RECIPROCALS[0xFC..], [1, 1, 0, 0, 0]);
    }

    #[test]
    fn results_are_limited_only_when_too_large() {
        assert_eq!(divide(0, 1), Some(0));
        assert_eq!(divide(0x1000, 0x1000), Some(0x10000));
        assert_eq!(divide(2, 1), None);
        assert_eq!(divide(0, 0), None);
        // 計算の誤差で、わずかに超えるもの。
        assert_eq!(divide(0xFE3F, 0x7F20), Some(0x1FFFF));
        assert_eq!(divide(0xF015, 0x780B), Some(0x1FFFF));
    }
}
