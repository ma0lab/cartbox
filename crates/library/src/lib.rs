//! ゲームの一覧と、ディスクの読み込み、セーブの保存・バックアップ。

mod ahead;
mod backups;
mod discs;
mod error;
mod games;
mod saves;

pub use backups::{BackupPlace, is_connected};
pub use discs::{DiscError, DiscImage};
pub use error::Error;
pub use games::{find_games, name_order};
pub use saves::{
    Changes, GAMES_FOLDER, GamePlace, Places, SAVES_FOLDER, Saves, content_number,
    write_atomically, write_with_folder,
};
