//! 自動テストで共用する部品。

mod disc;
mod titles;

use std::fs::File;
use std::io::BufReader;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use std::{env, fs, process, thread};

pub use disc::TestDisc;
pub use titles::check_titles;

/// テストごとの一時フォルダ。使い終わると消える。
pub struct TestFolder(PathBuf);

impl TestFolder {
    pub fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("cartbox-test-{}-{count}", process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Default for TestFolder {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 機種 `system` のテストデータの場所。無ければ、取得の方法を示して失敗する。
pub fn testdata(system: &str, path: &str) -> PathBuf {
    let root = std::env::var_os("CARTBOX_TESTDATA").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata"),
        PathBuf::from,
    );
    let path = root.join(system).join(path);
    assert!(
        path.exists(),
        "{} がありません。tools/fetch-testdata.sh で取得してください",
        path.display()
    );
    path
}

/// `step` が何かを返すまで、くり返す。
pub fn wait_for<T>(mut step: impl FnMut() -> Option<T>) -> T {
    for _ in 0..10_000 {
        if let Some(result) = step() {
            return result;
        }
        thread::sleep(Duration::from_millis(1));
    }
    panic!("終わらない");
}

/// 読む側が、書く側の開くまで止まるファイルを作る。応答しないディスクの代わりに使う。
#[cfg(unix)]
pub fn make_pipe(path: &Path) {
    let made = process::Command::new("mkfifo").arg(path).status().unwrap();
    assert!(made.success());
}

/// `folder` にあるものを、名前の順に返す。
pub fn sorted_files(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).unwrap();
    let mut files: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
    files.sort();
    files
}

/// `failures` があれば、数と、先頭の40件までを出して失敗する。
#[track_caller]
pub fn assert_no_failures(failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} 件が失敗\n{}",
        failures.len(),
        failures[..failures.len().min(40)].join("\n")
    );
}

/// PNG の画像の、幅・高さ・各ドットの RGB。
pub fn read_png(path: &Path) -> (usize, usize, Vec<[u8; 3]>) {
    let file = File::open(path).unwrap();
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().unwrap();
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buffer).unwrap();
    let samples = info.color_type.samples();
    let colors = buffer[..info.buffer_size()]
        .chunks_exact(samples)
        .map(|pixel| match pixel {
            [red, green, blue, ..] => [*red, *green, *blue],
            _ => [pixel[0]; 3],
        })
        .collect();
    (info.width as usize, info.height as usize, colors)
}

/// `items` を手分けして `check` に渡し、残ったものを、元の順に集める。
pub fn filter_map_parallel<'a, T: Sync, R: Send>(
    items: &'a [T],
    check: impl Fn(&'a T) -> Option<R> + Sync,
) -> Vec<R> {
    let threads = thread::available_parallelism().map_or(1, NonZero::get);
    let check = &check;
    thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(items.len().div_ceil(threads).max(1))
            .map(|items| scope.spawn(move || items.iter().filter_map(check).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect()
    })
}
