//! 別のスレッドで、ファイルに書き足す。書き終わるのを待たないので、ゲームや音を止めない。

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use cartbox_text::text;
use chrono::{DateTime, Local, TimeDelta};

/// 始めた時刻を名前にするときの形。
pub const STARTED: &str = "%Y-%m-%d %H.%M.%S";
/// 書き終わるのを待つ時間の上限。ディスクが応答しなくても、固まらないようにする。
const FLUSH_LIMIT: Duration = Duration::from_secs(1);

/// `folder` に、いまの時刻の名前のファイルを、`create` で作る。
/// 同じ時刻に始めたものがあれば、その後の時刻にする。
pub fn create_dated<T>(
    folder: &Path,
    extension: &str,
    create: impl Fn(&Path) -> io::Result<T>,
) -> io::Result<(DateTime<Local>, PathBuf, T)> {
    let mut now = Local::now();
    loop {
        let path = folder.join(format!("{}.{extension}", now.format(STARTED)));
        match create(&path) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                now += TimeDelta::seconds(1);
            }
            created => return Ok((now, path, created?)),
        }
    }
}

enum Order {
    Write(Vec<u8>),
    /// ここまで書き終えたら知らせる。
    Flush(Sender<()>),
}

/// 捨てると、[`Writer::flush`] と同じだけ待つ。
pub struct Writer {
    orders: Sender<Order>,
}

impl Writer {
    /// 新しいファイルを作る。すでにあれば失敗する。
    pub fn create(path: &Path) -> io::Result<Self> {
        let file = File::create_new(path)?;
        let (sender, orders) = channel();
        thread::spawn(move || write(file, &orders));
        Ok(Self { orders: sender })
    }

    /// 書けなくなったもの。
    #[cfg(test)]
    pub fn broken() -> Self {
        Self {
            orders: channel().0,
        }
    }

    /// 前に書けなくなっていれば失敗する。
    pub fn write(&self, data: Vec<u8>) -> io::Result<()> {
        self.send(Order::Write(data))
    }

    /// ここまでを書き終えるまで、[`FLUSH_LIMIT`] を上限に待つ。
    pub fn flush(&self) {
        let (sender, done) = channel();
        if self.send(Order::Flush(sender)).is_ok() {
            let _ = done.recv_timeout(FLUSH_LIMIT);
        }
    }

    fn send(&self, order: Order) -> io::Result<()> {
        let sent = self.orders.send(order);
        sent.map_err(|_| io::Error::other(text!("log.writer_stopped")))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.flush();
    }
}

/// 書けなくなると終わり、次に頼んだ側に失敗が返る。
fn write(mut file: File, orders: &Receiver<Order>) {
    for order in orders {
        match order {
            Order::Write(data) => {
                if file.write_all(&data).is_err() {
                    return;
                }
            }
            Order::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;
    use std::fs;

    #[test]
    fn everything_is_written_in_order() {
        let folder = TestFolder::new();
        let path = folder.path().join("a");
        let writer = Writer::create(&path).unwrap();
        writer.write(b"a".to_vec()).unwrap();
        writer.flush();
        assert_eq!(fs::read(&path).unwrap(), b"a");
        for _ in 0..100 {
            writer.write(b"b".to_vec()).unwrap();
        }
        drop(writer);
        assert_eq!(fs::read(&path).unwrap().len(), 101);
        // 前のファイルを、上書きしない。
        assert!(Writer::create(&path).is_err());
    }
}
