//! ゲームの一覧と、ディスクの読み込み、セーブの保存・バックアップ。

mod backups;
mod discs;
mod error;
mod games;
mod saves;

pub use discs::{DiscError, DiscImage};
pub use error::Error;
pub use games::{find_games, name_order};
pub use saves::{
    Changes, GAMES_FOLDER, SAVES_FOLDER, Saves, backup_folder, saved_at, write_atomically,
};
