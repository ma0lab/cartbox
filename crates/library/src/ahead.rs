//! ディスクの中身を、遊んでいる裏で先に読んでおく。
//!
//! 一度読んだところは OS が覚えているので、ゲームが読むときに、遅い置き場を待たずに済む。
//! 読んだものは捨てる。OS は、メモリが足りなくなれば、覚えたものを自分で片付ける。

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

/// 一度に読む大きさ。大きいと、ゲームが別の場所を読みたいときに、待たせてしまう。
const CHUNK: u64 = 256 << 10;

/// 先に読むスレッド。捨てると、いまの分を読んだところでやめる。遅い置き場を待たないよう、終わりは待たない。
pub struct Ahead {
    shared: Arc<Shared>,
    /// それぞれのファイルの、最初の区切りの番号。
    starts: Vec<usize>,
}

#[derive(Default)]
struct Shared {
    /// ゲームが読んでいる区切り。ここから後ろを、先に読む。
    aim: AtomicUsize,
    is_stopped: AtomicBool,
}

impl Ahead {
    /// `file` 番目のファイルの `offset` から読み始める。`places` は、それぞれのファイルの場所と大きさ。
    pub fn start(places: &[(PathBuf, u64)], file: usize, offset: u64) -> Self {
        let mut starts = Vec::new();
        let mut chunks = Vec::new();
        for (path, size) in places {
            starts.push(chunks.len());
            chunks.extend((0..size.div_ceil(CHUNK)).map(|index| (path.clone(), index * CHUNK)));
        }
        let ahead = Self {
            shared: Arc::default(),
            starts,
        };
        ahead.aim(file, offset);
        let shared = Arc::clone(&ahead.shared);
        thread::spawn(move || {
            let mut reader = Reader::default();
            visit(&shared, chunks.len(), |index| {
                let (path, offset) = &chunks[index];
                reader.read(path, *offset)
            });
        });
        ahead
    }

    /// ゲームが読む場所を知らせる。
    pub fn aim(&self, file: usize, offset: u64) {
        let chunk = self.starts[file] + (offset / CHUNK) as usize;
        self.shared.aim.store(chunk, Ordering::Relaxed);
    }

    /// 最後に知らされた区切り。
    #[cfg(test)]
    pub fn aimed(&self) -> usize {
        self.shared.aim.load(Ordering::Relaxed)
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.shared.is_stopped.store(true, Ordering::Relaxed);
    }
}

/// すべての区切りを1回ずつ読む。いつも、ゲームが読んでいるところから後ろを先にする。
/// 読めなければ、置き場が外されたかもしれないので、そこでやめる。
fn visit(shared: &Shared, count: usize, mut read: impl FnMut(usize) -> io::Result<()>) {
    let mut is_read = vec![false; count];
    while !shared.is_stopped.load(Ordering::Relaxed) {
        let aim = shared.aim.load(Ordering::Relaxed).min(count);
        let Some(next) = (aim..count).chain(0..aim).find(|index| !is_read[*index]) else {
            return;
        };
        is_read[next] = true;
        if read(next).is_err() {
            return;
        }
    }
}

/// 続きを読む間は、ファイルを開いたままにする。
#[derive(Default)]
struct Reader {
    opened: Option<(PathBuf, File)>,
    buffer: Vec<u8>,
}

impl Reader {
    fn read(&mut self, path: &Path, offset: u64) -> io::Result<()> {
        let file = match &mut self.opened {
            Some((opened, file)) if opened == path => file,
            opened => &mut opened.insert((path.to_owned(), File::open(path)?)).1,
        };
        file.seek(SeekFrom::Start(offset))?;
        self.buffer.clear();
        file.take(CHUNK).read_to_end(&mut self.buffer)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;

    /// 読んだ順。`react` は、読むたびに呼ぶ。
    fn order(count: usize, aim: usize, react: impl Fn(&Shared, usize)) -> Vec<usize> {
        let shared = Shared::default();
        shared.aim.store(aim, Ordering::Relaxed);
        let mut order = Vec::new();
        visit(&shared, count, |index| {
            order.push(index);
            react(&shared, index);
            Ok(())
        });
        order
    }

    #[test]
    fn everything_is_read_once_from_where_the_game_reads() {
        assert_eq!(order(5, 3, |_, _| {}), [3, 4, 0, 1, 2]);
        assert_eq!(order(3, 9, |_, _| {}), [0, 1, 2]);
        assert!(order(0, 0, |_, _| {}).is_empty());
    }

    #[test]
    fn follows_the_game_to_another_place() {
        let jump = |shared: &Shared, index| {
            if index == 1 {
                shared.aim.store(4, Ordering::Relaxed);
            }
        };
        assert_eq!(order(6, 0, jump), [0, 1, 4, 5, 2, 3]);
    }

    #[test]
    fn stops_when_the_game_ends_or_the_place_is_gone() {
        let stop = |shared: &Shared, _| shared.is_stopped.store(true, Ordering::Relaxed);
        assert_eq!(order(5, 2, stop), [2]);
        let mut count = 0;
        visit(&Shared::default(), 5, |_| {
            count += 1;
            Err(io::ErrorKind::NotFound.into())
        });
        assert_eq!(count, 1);
    }

    #[test]
    fn reads_each_part_of_each_file() {
        let folder = TestFolder::new();
        let [a, b] = ["a.bin", "b.bin"].map(|name| folder.path().join(name));
        std::fs::write(&a, vec![1; CHUNK as usize + 3]).unwrap();
        std::fs::write(&b, [2; 5]).unwrap();
        let mut reader = Reader::default();
        for (path, offset, expected) in [
            (&a, 0, vec![1; CHUNK as usize]),
            (&a, CHUNK, vec![1; 3]),
            (&b, 0, vec![2; 5]),
        ] {
            reader.read(path, offset).unwrap();
            assert!(reader.buffer == expected);
        }
        assert!(reader.read(&folder.path().join("c.bin"), 0).is_err());
    }

    #[test]
    fn files_are_placed_one_after_another() {
        let folder = TestFolder::new();
        let places = [("a.bin", CHUNK + 1), ("空.bin", 0), ("b.bin", 1)]
            .map(|(name, size)| (folder.path().join(name), size));
        let ahead = Ahead::start(&places, 2, 0);
        assert_eq!(ahead.starts, [0, 2, 2]);
        assert_eq!(ahead.aimed(), 2);
        ahead.aim(0, CHUNK);
        assert_eq!(ahead.aimed(), 1);
        let shared = Arc::clone(&ahead.shared);
        drop(ahead);
        assert!(shared.is_stopped.load(Ordering::Relaxed));
    }
}
