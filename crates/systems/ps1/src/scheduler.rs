//! PS1 の予定表。

/// 予定の種類。同じ時刻なら、上から順に起きる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Event {
    /// 画面の行や、行の中の区切りが変わる。
    Video,
    /// どれかのタイマーが、割り込みを出す値に着く。
    Timer,
    /// コントローラーとの通信が、次に進む。
    Serial,
    /// ディスクが動くか、ドライブが答える。
    Disc,
    /// 音が、1サンプル進む。
    Sound,
    /// 動画の部品が、ブロックを1つほどき終える。
    Movie,
    /// DMA が、次のまとまりを移す。
    Dma,
}

impl cartbox_scheduler::Event for Event {
    const ALL: &'static [Self] = &[
        Self::Video,
        Self::Timer,
        Self::Serial,
        Self::Disc,
        Self::Sound,
        Self::Movie,
        Self::Dma,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

pub type Scheduler = cartbox_scheduler::Scheduler<Event, 7>;
