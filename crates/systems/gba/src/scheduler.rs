//! GBA の予定表。

/// 予定の種類。同じ時刻なら、上から順に起きる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Event {
    /// 画面の行や、行の中の区切りが変わる。
    Video,
    /// V-Blank の割り込みが出る。
    VBlankInterrupt,
    /// 画面の、ほかの割り込みが出る。
    VideoInterrupt,
    /// どれかのタイマーがあふれる。
    TimerOverflow,
    /// タイマーのレジスタへの書き込みが効く。
    TimerWrite,
    /// DMA が動き始める。
    DmaStart,
}

impl cartbox_scheduler::Event for Event {
    const ALL: &'static [Self] = &[
        Self::Video,
        Self::VBlankInterrupt,
        Self::VideoInterrupt,
        Self::TimerOverflow,
        Self::TimerWrite,
        Self::DmaStart,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

pub type Scheduler = cartbox_scheduler::Scheduler<Event, 6>;
