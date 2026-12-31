//! フォルダや画像を選ぶ、OS の画面。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{io, thread};

use cartbox_text::text;
/// この OS で、選ぶ画面を出せるか。出せなければ、ドラッグしてもらう。
pub const IS_AVAILABLE: bool = cfg!(target_os = "macos");

/// 選ばずに閉じたときは `None`。選び終わるまで待つ。
pub fn pick_folder() -> Option<PathBuf> {
    pick(true, text!("picker.games"), text!("picker.use_folder"))
}

/// バックアップを残す場所を選ぶ。選ばずに閉じたときは `None`。選び終わるまで待つ。
pub fn pick_backups() -> Option<PathBuf> {
    pick(true, text!("picker.backups"), text!("picker.use_folder"))
}

/// 動画を保存する場所を選ぶ。選ばずに閉じたときは `None`。選び終わるまで待つ。
pub fn pick_videos() -> Option<PathBuf> {
    pick(true, text!("picker.videos"), text!("picker.use_folder"))
}

/// 選ばずに閉じたときは `None`。選び終わるまで待つ。
pub fn pick_picture() -> Option<PathBuf> {
    pick(false, text!("picker.label"), text!("picker.use_image"))
}

/// `folder` を、OS のフォルダの画面で開く。
pub fn reveal(folder: &Path) -> io::Result<()> {
    // 無いフォルダを渡しても、開くほうのプログラムの失敗は、ここに届かない。
    folder.metadata()?;
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut child = Command::new(program).arg(folder).spawn()?;
    // 終わったプロセスを残さない。
    thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(target_os = "macos")]
fn pick(is_folder: bool, message: &str, prompt: &str) -> Option<PathBuf> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::NSString;

    let panel = NSOpenPanel::openPanel(MainThreadMarker::new()?);
    panel.setCanChooseFiles(!is_folder);
    panel.setCanChooseDirectories(is_folder);
    panel.setCanCreateDirectories(is_folder);
    panel.setMessage(Some(&NSString::from_str(message)));
    panel.setPrompt(Some(&NSString::from_str(prompt)));
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    Some(PathBuf::from(panel.URL()?.path()?.to_string()))
}

#[cfg(not(target_os = "macos"))]
fn pick(_: bool, _: &str, _: &str) -> Option<PathBuf> {
    None
}
