//! 全機種共通の窓口。
//!
//! `app` は [`System`] でゲームを読み込み、返ってきた [`Core`] を1フレームずつ進める。
//! コアは、ファイル・画面・音の装置・時計に直接触らない。時刻は [`Input::clock`] で受け取る。

mod core;
mod error;
mod input;
mod media;
mod output;
mod save;
mod system;

pub use crate::core::Core;
pub use error::{LoadError, StateError};
pub use input::{Button, Buttons, Clock, Input, MAX_PADS, Pad, PadKind, Stick, Tilt};
pub use media::{
    DATA_SIZE, Disc, LEAD_IN, Media, SECTOR_SIZE, SECTORS_PER_SECOND, Track, TrackKind, disc_time,
    to_bcd,
};
pub use output::{Audio, Detail, Frame};
pub use save::{CARTRIDGE_SAVE, SaveError, SaveInfo};
pub use system::{
    CartridgeShape, Firmware, FirmwareInfo, HEADER_SIZE, System, SystemInfo, find_title,
};
