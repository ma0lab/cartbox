//! バックアップの場所の見張り。手元に残したバックアップを、選んだ場所に写す。
//!
//! ディスクは遅いことがあるので、画面とゲームとは別のスレッドで動かす。選んだ場所に触るのは、ここだけ。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use cartbox_library::BackupPlace;

/// 見つかるかを調べ、写す間隔。
const INTERVAL: Duration = Duration::from_secs(2);
/// 失敗が続くときに、写すのを試す間隔の上限。[`INTERVAL`] の何回分かで数える。
const LONGEST_WAIT: u32 = (5 * 60 / INTERVAL.as_secs()) as u32;

/// 見張っていて、起きたこと。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// 場所が見つからなくなった。
    Lost,
    /// 書けなかったものか場所と、その理由。同じ失敗が続く間は、1回だけ知らせる。
    Failed(PathBuf, String),
    /// 知らせた問題が無くなり、残しておいたバックアップを、すべて写した。
    Sent,
    /// 知らせた問題が無くなった。写すものは無かった。
    Solved,
}

/// 捨てると、見張りをやめる。写している途中なら、次のファイルの手前でやめる。
pub struct Keeper {
    news: Receiver<News>,
    /// 最後にもう1回写して終わるよう、頼む先。
    last: Sender<()>,
    is_stopped: Arc<AtomicBool>,
    is_same_disk: Arc<AtomicBool>,
}

impl Keeper {
    /// `saves` は、全機種のセーブのフォルダ。
    pub fn start(place: BackupPlace, saves: PathBuf) -> Self {
        let (sender, news) = channel();
        let (last, orders) = channel();
        let is_stopped = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&is_stopped);
        let is_same_disk = Arc::new(AtomicBool::new(false));
        let same_disk = Arc::clone(&is_same_disk);
        thread::spawn(move || {
            let is_stopped = || stopped.load(Ordering::Relaxed);
            let mut watch = Watch::new(place);
            let check_disk = |place: &BackupPlace| {
                same_disk.store(place.is_on_disk_of(&saves), Ordering::Relaxed);
            };
            check_disk(&watch.place);
            while watch
                .look(&is_stopped)
                .into_iter()
                .all(|news| sender.send(news).is_ok())
            {
                match orders.recv_timeout(INTERVAL) {
                    Err(RecvTimeoutError::Timeout) => check_disk(&watch.place),
                    Err(RecvTimeoutError::Disconnected) => return,
                    Ok(()) => {
                        // 失敗しても、手元に残っているので、次に起動したときに写る。
                        let _ = watch.place.send_waiting(&is_stopped);
                        return;
                    }
                }
            }
        });
        Self {
            news,
            last,
            is_stopped,
            is_same_disk,
        }
    }

    /// セーブとバックアップが、同じディスクにあるか。見つからない間は `false`。
    pub fn is_same_disk(&self) -> bool {
        self.is_same_disk.load(Ordering::Relaxed)
    }

    pub fn news(&self) -> Option<News> {
        self.news.try_recv().ok()
    }

    /// 最後にもう1回写して、見張りを終える。`limit` までに終わらなければ、待つのをやめる。
    pub fn finish(self, limit: Duration) {
        let start = Instant::now();
        let _ = self.last.send(());
        // スレッドが終わると、知らせを受け取れなくなる。
        while self
            .news
            .recv_timeout(limit.saturating_sub(start.elapsed()))
            .is_ok()
        {}
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.is_stopped.store(true, Ordering::Relaxed);
    }
}

struct Watch {
    place: BackupPlace,
    /// 知らせてから、まだ無くなっていない問題。
    trouble: Option<News>,
    /// 選んだ場所に書けることを、確かめたか。
    is_checked: bool,
    /// 次に写すのを試すまで、休む回数。
    rest: u32,
    /// 次に失敗したときに、何回分の間をあけるか。
    wait: u32,
}

impl Watch {
    fn new(place: BackupPlace) -> Self {
        Self {
            place,
            trouble: None,
            is_checked: false,
            rest: 0,
            wait: 1,
        }
    }

    /// いまの様子を見て、写せるものを写す。
    fn look(&mut self, is_stopped: &dyn Fn() -> bool) -> Option<News> {
        if !self.place.is_found() {
            return self.lose();
        }
        if self.rest > 0 {
            self.rest -= 1;
            return None;
        }
        let checked = if self.is_checked {
            Ok(())
        } else {
            self.place.check()
        };
        self.is_checked = checked.is_ok();
        let sent = checked.and_then(|()| self.place.send_waiting(is_stopped));
        // 写している間に外れたら、残りがあるかもしれないので、写したとは言わない。
        if !self.place.is_found() {
            return self.lose();
        }
        match sent {
            Ok(count) => {
                self.wait = 1;
                self.trouble.take()?;
                Some(if count > 0 { News::Sent } else { News::Solved })
            }
            Err((path, error)) => {
                self.rest = self.wait - 1;
                self.wait = (self.wait * 2).min(LONGEST_WAIT);
                self.tell(News::Failed(path, error.to_string()))
            }
        }
    }

    /// 見つかり直したら、書けるかを確かめるところから、すぐに試す。
    fn lose(&mut self) -> Option<News> {
        self.is_checked = false;
        (self.rest, self.wait) = (0, 1);
        self.tell(News::Lost)
    }

    /// 問題を覚える。前と同じものなら、もう知らせない。
    fn tell(&mut self, trouble: News) -> Option<News> {
        let is_new = self.trouble.as_ref() != Some(&trouble);
        self.trouble = Some(trouble.clone());
        is_new.then_some(trouble)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::{TestFolder, wait_for};
    use std::fs;
    use std::path::Path;

    const WAITING: &str = "手元/gb/a [00000000]/cartridge";
    const SENT: &str = "外付け/cartbox-backups/gb/a [00000000]/cartridge";
    /// テストが重なって遅いときも、終わるまで待つ長さ。
    const LONG: Duration = Duration::from_secs(60);

    /// 写すのを待つバックアップを、手元に置く。見張りが途中のものを写さないよう、作ってから移す。
    fn put(folder: &TestFolder, name: &str) {
        let path = |name| folder.path().join(name);
        let made = path("準備/gb/a [00000000]/cartridge");
        fs::create_dir_all(&made).unwrap();
        fs::write(made.join(name), name).unwrap();
        fs::create_dir_all(path("手元")).unwrap();
        fs::rename(path("準備/gb"), path("手元/gb")).unwrap();
    }

    fn place(folder: &TestFolder) -> BackupPlace {
        let path = |name| folder.path().join(name);
        put(folder, "2026-01-01_120000.sav");
        BackupPlace::new(path("手元"), Some(path("外付け")))
    }

    fn look(watch: &mut Watch) -> Option<News> {
        watch.look(&|| false)
    }

    #[test]
    fn each_change_is_told_once() {
        let folder = TestFolder::new();
        let mut watch = Watch::new(place(&folder));
        assert_eq!(look(&mut watch), Some(News::Lost));
        assert_eq!(look(&mut watch), None);
        // フォルダを作れない場所。
        let chosen = folder.path().join("外付け");
        fs::create_dir(&chosen).unwrap();
        fs::write(chosen.join("cartbox-backups"), "").unwrap();
        assert!(matches!(look(&mut watch), Some(News::Failed(..))));
        assert_eq!(look(&mut watch), None);
        fs::remove_file(chosen.join("cartbox-backups")).unwrap();
        watch.rest = 0;
        assert_eq!(look(&mut watch), Some(News::Sent));
        assert_eq!(look(&mut watch), None);
        // 普段の保存は、写しても知らせない。
        put(&folder, "2026-01-01_120001.sav");
        assert_eq!(look(&mut watch), None);
        assert!(!folder.path().join(WAITING).exists());
        fs::remove_dir_all(&chosen).unwrap();
        assert_eq!(look(&mut watch), Some(News::Lost));
        // 写すものが無くても、問題が無くなったことは伝える。
        fs::create_dir(&chosen).unwrap();
        assert_eq!(look(&mut watch), Some(News::Solved));
        assert_eq!(look(&mut watch), None);
    }

    /// 写すものが無くても、書けない場所は、見つかったときにわかる。
    #[test]
    fn a_place_that_cannot_be_written_is_told_at_once() {
        let folder = TestFolder::new();
        let mut watch = Watch::new(place(&folder));
        fs::remove_dir_all(folder.path().join("手元")).unwrap();
        let inside = folder.path().join("外付け/cartbox-backups");
        fs::create_dir(folder.path().join("外付け")).unwrap();
        fs::write(&inside, "").unwrap();
        assert!(matches!(look(&mut watch), Some(News::Failed(path, _)) if path == inside));
        fs::remove_file(&inside).unwrap();
        assert_eq!(look(&mut watch), Some(News::Solved));
        // 確かめるのは、見つかったときだけ。
        fs::remove_dir(&inside).unwrap();
        assert_eq!(look(&mut watch), None);
        assert!(!inside.exists());
    }

    #[test]
    fn a_different_failure_is_told_again() {
        let folder = TestFolder::new();
        let mut watch = Watch::new(place(&folder));
        let blocked = folder.path().join(SENT);
        fs::create_dir_all(blocked.parent().unwrap()).unwrap();
        fs::write(&blocked, "").unwrap();
        let failed = |news, at: &Path| matches!(news, Some(News::Failed(path, _)) if path == at);
        assert!(failed(look(&mut watch), &blocked));
        assert_eq!(look(&mut watch), None);

        // 書けるようになったが、手元のものが読めない。
        fs::remove_file(&blocked).unwrap();
        let waiting = folder.path().join(WAITING).join("2026-01-01_120000.sav");
        fs::remove_file(&waiting).unwrap();
        fs::create_dir(&waiting).unwrap();
        watch.rest = 0;
        assert!(failed(look(&mut watch), &waiting));

        // 外れている間に、前の失敗は忘れる。
        let chosen = folder.path().join("外付け");
        fs::remove_dir_all(&chosen).unwrap();
        assert_eq!(look(&mut watch), Some(News::Lost));
        fs::create_dir(&chosen).unwrap();
        assert!(failed(look(&mut watch), &waiting));
    }

    #[test]
    fn failures_are_retried_less_and_less_often() {
        let folder = TestFolder::new();
        let mut watch = Watch::new(place(&folder));
        let chosen = folder.path().join("外付け");
        let block = || {
            fs::create_dir(&chosen).unwrap();
            fs::write(chosen.join("cartbox-backups"), "").unwrap();
        };
        block();
        // 試したあとに、次に試すまで休む回数。
        let mut rests = Vec::new();
        for _ in 0..10 {
            look(&mut watch);
            rests.push(watch.rest);
            for _ in 0..watch.rest {
                look(&mut watch);
            }
            assert_eq!(watch.rest, 0);
        }
        assert_eq!(rests, [0, 1, 3, 7, 15, 31, 63, 127, 149, 149]);

        // 外れて見つかり直すと、初めの間隔に戻る。
        fs::remove_dir_all(&chosen).unwrap();
        assert_eq!(look(&mut watch), Some(News::Lost));
        block();
        look(&mut watch);
        look(&mut watch);
        assert_eq!((watch.rest, watch.wait), (1, 4));
        fs::remove_file(chosen.join("cartbox-backups")).unwrap();
        assert_eq!(look(&mut watch), None);
        assert_eq!(look(&mut watch), Some(News::Sent));
        assert_eq!(watch.wait, 1);
    }

    #[test]
    fn it_works_on_its_own() {
        let folder = TestFolder::new();
        let keeper = Keeper::start(place(&folder), folder.path().to_owned());
        assert_eq!(wait_for(|| keeper.news()), News::Lost);
        fs::create_dir(folder.path().join("外付け")).unwrap();
        assert_eq!(wait_for(|| keeper.news()), News::Sent);
        // 最後に残したものも、終える前に写す。
        put(&folder, "2026-01-01_130000.sav");
        keeper.finish(LONG);
        let sent = fs::read_dir(folder.path().join(SENT)).unwrap();
        assert_eq!(sent.count(), 2);
        assert!(!folder.path().join(WAITING).exists());
    }

    /// ディスクが応答しなくても、アプリを終えられる。
    #[cfg(unix)]
    #[test]
    fn finishing_does_not_wait_for_a_stuck_disk() {
        let folder = TestFolder::new();
        let stuck = folder.path().join(SENT).join("2026-01-01_120000.sav");
        fs::create_dir_all(stuck.parent().unwrap()).unwrap();
        cartbox_test_support::make_pipe(&stuck);
        Keeper::start(place(&folder), folder.path().to_owned()).finish(Duration::from_millis(10));
        assert!(folder.path().join(WAITING).exists());
    }
}
