//! 端数まで求めた、頂点の位置。
//!
//! ゲームには1ドット単位の位置だけが渡り、端数と奥行きは消えてしまう。細かい絵を描くために、
//! ゲームが受け取った値の行き先を追って、画像の部品に届いたときに思い出す。

use super::pack;

/// ゲームの値と、これより離れた位置（ドット）は使わない。
const LONGEST_ERROR: f64 = 8.0;

/// ゲームが受け取った値と、そのもとの位置。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Exact {
    value: u32,
    place: Place,
}

/// 画面での位置（ドット）と奥行き。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    /// 0なら、位置が分からない。
    pub depth: f32,
}

impl Exact {
    /// `sums` は、頂点を回して動かした値（小数点より下が12ビット）。`distance` は画面までの距離で、
    /// `center` は画面の中心（小数点より下が16ビット）。`point` は、ゲームが受け取る位置。
    pub(super) fn new(sums: [i64; 3], distance: u16, center: [i32; 2], point: [i16; 2]) -> Self {
        let depth = sums[2] as f64;
        let offsets = [0, 1].map(|axis| sums[axis] as f64 * f64::from(distance) / depth);
        let place = [0, 1].map(|axis| f64::from(center[axis]) / 65536.0 + offsets[axis]);
        // 近すぎる頂点や、画面から大きく外れた頂点は、ゲームの値が正しくない。それに合わせて描く。
        // ゲームの値は、もとの座標と奥行きの端数を捨てて求めるので、近い頂点ほど大きくずれる。
        let is_near = |axis: usize| {
            let lost = 4096.0 * (f64::from(distance) + offsets[axis].abs()) / depth;
            (place[axis] - f64::from(point[axis])).abs() <= (2.0 + lost).min(LONGEST_ERROR)
        };
        if depth <= 0.0 || !is_near(0) || !is_near(1) {
            return Self::default();
        }
        Self {
            value: pack(point),
            place: Place {
                x: place[0] as f32,
                y: place[1] as f32,
                depth: (depth / 4096.0) as f32,
            },
        }
    }

    /// 行き先にあった値が `value` のときの位置。書き変わっていれば、もう使えない。
    pub fn for_value(self, value: u32) -> Self {
        if self.value == value {
            self
        } else {
            Self::default()
        }
    }

    pub fn place(self) -> Option<Place> {
        (self.place.depth > 0.0).then_some(self.place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions_and_depth_are_kept() {
        let sums = [3 << 12, -(5 << 12), 8 << 12];
        let exact = Exact::new(sums, 100, [160 << 16, 120 << 16], [197, 57]);
        let place = exact.for_value(pack([197, 57])).place().unwrap();
        assert_eq!((place.x, place.y, place.depth), (197.5, 57.5, 8.0));
        assert_eq!(exact.for_value(pack([197, 58])).place(), None);
    }

    #[test]
    fn limited_points_have_no_exact_place() {
        let center = [0; 2];
        // 画面の外で、端の値にされた。
        let far = Exact::new([90 << 12, 0, 1 << 12], 100, center, [0x3FF, 0]);
        assert_eq!(far.place(), None);
        for depth in [0, -(1 << 12)] {
            let behind = Exact::new([0, 0, depth], 100, center, [0, 0]);
            assert_eq!(behind.place(), None);
        }
    }
}
