/// 1画面分の映像。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame<'a> {
    pub width: usize,
    pub height: usize,
    /// RGBA各8ビット。左上から右下へ、`width * height * 4` バイト。
    pub pixels: &'a [u8],
    /// 画面に出すときの幅と高さ。ドットが正方形でない機種では、`width` と `height` と違う。
    /// ドットの数が途中で変わる機種でも、変えない。
    pub shown_size: (f32, f32),
}

impl<'a> Frame<'a> {
    /// ドットが正方形の映像。
    pub fn square(width: usize, height: usize, pixels: &'a [u8]) -> Self {
        Self {
            width,
            height,
            pixels,
            shown_size: (width as f32, height as f32),
        }
    }
}

/// 3D を描く細かさ。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Detail {
    /// 元のまま。細かい画面は作らない。
    #[default]
    Original,
    /// 縦と横に2倍。
    Double,
    /// 縦と横に4倍。遊びながらでは、間に合わないことがある。
    Quadruple,
}

impl Detail {
    /// 1ドットを、縦と横に分ける数。
    pub fn scale(self) -> usize {
        match self {
            Self::Original => 1,
            Self::Double => 2,
            Self::Quadruple => 4,
        }
    }
}

/// 音。左右交互に並ぶ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Audio<'a> {
    pub sample_rate: u32,
    pub samples: &'a [i16],
}
