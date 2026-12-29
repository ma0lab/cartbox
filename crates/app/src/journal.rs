//! 起きたことの記録（ログ）。画面に出し、起動ごとに1つのファイルにも書く。
//!
//! 記録は、このパソコンの中だけに置く。

use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cartbox_text::text;
use chrono::{DateTime, Local, TimeDelta};

use crate::writer::Writer;

/// 画面に出すために覚えておく数。
const KEPT: usize = 1000;
/// 残しておく、起動の回数。
const LAUNCHES: usize = 20;
/// 1つのファイルの大きさの上限。
const MAX_SIZE: usize = 5 << 20;
/// 上限のあとも、エラーだけは、これだけ書ける。
const SPARE: usize = 1 << 20;
/// ファイルの名前の始めの、起動した時刻。
const STARTED: &str = "%Y-%m-%d %H.%M.%S";
/// [`STARTED`] の長さ。
const STARTED_LENGTH: usize = 19;
/// ログのファイルの拡張子。
const EXTENSION: &str = "log";

/// 記録の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Game,
    Action,
    Save,
    /// 失敗ではないが、調べたほうがよいこと。
    Notice,
    Error,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Game => text!("log.game"),
            Self::Action => text!("log.action"),
            Self::Save => text!("log.save"),
            Self::Notice => text!("log.notice"),
            Self::Error => text!("log.error"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub at: DateTime<Local>,
    pub kind: Kind,
    pub text: String,
    /// 続けて起きた回数。
    pub count: usize,
    /// 下に小さく出す、詳しいこと。
    pub details: Vec<String>,
}

/// 写したものも、同じ記録に書く。
#[derive(Clone, Default)]
pub struct Journal(Arc<Mutex<Book>>);

#[derive(Default)]
struct Book {
    entries: VecDeque<Entry>,
    started_at: Option<DateTime<Local>>,
    /// ファイルの置き場。ファイルに書かないときは `None`。
    folder: Option<PathBuf>,
    writer: Option<Writer>,
    written: usize,
    is_full: bool,
    /// この起動で始めた、操作の記録の数。
    recordings: usize,
}

impl Journal {
    /// `folder` に、新しいファイルを作る。作れなければ、画面にだけ出す。
    pub fn open(folder: &Path) -> Self {
        let created = fs::create_dir_all(folder).and_then(|()| {
            remove_old(folder);
            create(folder)
        });
        let (now, writer) = match created {
            Ok((now, writer)) => (now, Ok(writer)),
            Err(error) => (Local::now(), Err(error)),
        };
        let journal = Self(Arc::new(Mutex::new(Book {
            started_at: Some(now),
            folder: Some(folder.to_owned()),
            ..Book::default()
        })));
        match writer {
            Ok(writer) => journal.book().writer = Some(writer),
            Err(error) => journal.write(Kind::Error, text!("log.not_written", error = error)),
        }
        let heading = format!(
            "cartbox {} ({} {}) {}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            now.format("%Y-%m-%d %H:%M:%S")
        );
        journal.book().put(heading, Kind::Game);
        journal
    }

    pub fn write(&self, kind: Kind, text: impl Into<String>) {
        self.write_with(kind, text, Vec::new());
    }

    pub fn write_with(&self, kind: Kind, text: impl Into<String>, details: Vec<String>) {
        self.book().add(Local::now(), kind, text.into(), details);
    }

    pub fn folder(&self) -> Option<PathBuf> {
        self.book().folder.clone()
    }

    /// 覚えている記録を、写さずに読む。
    pub fn read<T>(&self, read: impl FnOnce(&VecDeque<Entry>) -> T) -> T {
        read(&self.book().entries)
    }

    /// ここまでをファイルに書き終えるまで待つ。
    pub fn flush(&self) {
        if let Some(writer) = &self.book().writer {
            writer.flush();
        }
    }

    /// `is_shown` に合う記録を、古い順に返す。
    #[cfg(test)]
    pub fn entries(&self, is_shown: impl Fn(Kind) -> bool) -> Vec<Entry> {
        let book = self.book();
        let entries = book.entries.iter();
        entries
            .filter(|entry| is_shown(entry.kind))
            .cloned()
            .collect()
    }

    /// 次の、操作の記録のファイル。ファイルに書かないときは `None`。
    pub fn next_recording(&self) -> Option<PathBuf> {
        let mut book = self.book();
        book.writer.as_ref()?;
        let started = book.started_at?.format(STARTED);
        let name = format!("{started}-{}.input", book.recordings + 1);
        let path = book.folder.as_ref()?.join(name);
        book.recordings += 1;
        Some(path)
    }

    /// アプリが異常終了したときに、その理由を残す。
    pub fn catch_panics(&self) {
        let journal = self.clone();
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // 書いている途中で起きたときは、待つと、そのまま止まってしまう。
            if let Ok(mut book) = journal.0.try_lock() {
                let text = text!("log.crashed", info = info);
                book.add(Local::now(), Kind::Error, text, Vec::new());
                if let Some(writer) = &book.writer {
                    writer.flush();
                }
            }
            before(info);
        }));
    }

    /// 書いている途中で異常終了しても、続きを書けるようにする。
    fn book(&self) -> MutexGuard<'_, Book> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Book {
    fn add(&mut self, at: DateTime<Local>, kind: Kind, text: String, details: Vec<String>) {
        let mut lines = format!("{} [{}] {text}\n", at.format("%H:%M:%S%.3f"), kind.name());
        for detail in &details {
            lines.push_str(&format!("             {detail}\n"));
        }
        self.put(lines, kind);
        // 画面では、続けて起きた同じことを、1つにまとめる。
        if let Some(last) = self.entries.back_mut()
            && (last.kind, &last.text, &last.details) == (kind, &text, &details)
        {
            last.at = at;
            last.count += 1;
            return;
        }
        if self.entries.len() == KEPT {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry {
            at,
            kind,
            text,
            count: 1,
            details,
        });
    }

    /// ファイルに書く。書けなくなったら、画面にだけ出す。
    fn put(&mut self, text: String, kind: Kind) {
        let spare = if kind == Kind::Error { SPARE } else { 0 };
        if self.written + text.len() > MAX_SIZE + spare {
            if !std::mem::replace(&mut self.is_full, true) {
                self.send(text!("log.full").to_owned());
            }
            return;
        }
        self.written += text.len();
        self.send(text);
    }

    fn send(&mut self, text: String) {
        if let Some(writer) = &self.writer
            && writer.write(text.into_bytes()).is_err()
        {
            self.writer = None;
        }
    }
}

/// いまの時刻のファイルを作る。同じ時刻に起動したものがあれば、その後の時刻にする。
fn create(folder: &Path) -> io::Result<(DateTime<Local>, Writer)> {
    let mut now = Local::now();
    loop {
        let name = format!("{}.{EXTENSION}", now.format(STARTED));
        match Writer::create(&folder.join(name)) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                now += TimeDelta::seconds(1);
            }
            created => return Ok((now, created?)),
        }
    }
}

/// この記録が作るファイルなら、その起動の時刻を返す。
fn launch(name: &str) -> Option<&str> {
    let (started, rest) = name.split_at_checked(STARTED_LENGTH)?;
    chrono::NaiveDateTime::parse_from_str(started, STARTED).ok()?;
    let recording = rest
        .strip_prefix('-')
        .and_then(|rest| rest.strip_suffix(".input"));
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    (rest == ".log" || recording.is_some_and(is_number)).then_some(started)
}

/// 新しい [`LAUNCHES`] 回分より古いものを消す。この記録が作るもののほかは、触らない。
fn remove_old(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().into_string().ok()?;
            Some((launch(&name)?.to_owned(), path))
        })
        .collect();
    let launches: BTreeSet<&str> = files.iter().map(|(started, _)| started.as_str()).collect();
    // これから作る分を、1つ空けておく。
    let Some(oldest) = launches.iter().rev().nth(LAUNCHES - 2) else {
        return;
    };
    for (started, path) in &files {
        if started.as_str() < *oldest {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::{TestFolder, sorted_files};

    fn texts(journal: &Journal) -> Vec<(String, usize)> {
        let entries = journal.entries(|_| true).into_iter();
        entries.map(|entry| (entry.text, entry.count)).collect()
    }

    #[test]
    fn everything_is_written_to_the_file_at_once() {
        let folder = TestFolder::new();
        let journal = Journal::open(&folder.path().join("logs"));
        journal.write(Kind::Game, "始めました");
        let details = vec!["CPU 0100".to_owned()];
        journal
            .clone()
            .write_with(Kind::Notice, "止まった", details);
        journal.flush();
        let files = sorted_files(&folder.path().join("logs"));
        assert_eq!(files.len(), 1);
        let text = fs::read_to_string(&files[0]).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert!(lines[0].starts_with("cartbox "));
        assert!(lines[1].ends_with(" [Game] 始めました"));
        assert!(lines[2].ends_with(" [Warning] 止まった"));
        assert_eq!(lines[3].trim(), "CPU 0100");
    }

    #[test]
    fn repeated_entries_are_shown_once() {
        let journal = Journal::default();
        for text in ["A", "A", "B", "A"] {
            journal.write(Kind::Action, text);
        }
        let expected = [("A", 2), ("B", 1), ("A", 1)];
        assert_eq!(
            texts(&journal),
            expected.map(|(text, count)| (text.to_owned(), count))
        );
        journal.write(Kind::Error, "失敗");
        assert_eq!(journal.entries(|kind| kind == Kind::Error).len(), 1);
    }

    #[test]
    fn only_recent_entries_are_kept_on_the_screen() {
        let journal = Journal::default();
        for index in 0..KEPT + 5 {
            journal.write(Kind::Action, index.to_string());
        }
        let texts = texts(&journal);
        assert_eq!((texts.len(), texts[0].0.as_str()), (KEPT, "5"));
    }

    #[test]
    fn the_file_does_not_grow_forever() {
        let folder = TestFolder::new();
        let journal = Journal::open(folder.path());
        let long = "x".repeat(MAX_SIZE / 3);
        for _ in 0..6 {
            journal.write(Kind::Action, long.as_str());
        }
        // 上限のあとも、エラーは残る。
        journal.write(Kind::Error, "失敗しました");
        journal.flush();
        let text = fs::read_to_string(&sorted_files(folder.path())[0]).unwrap();
        assert!(text.len() <= MAX_SIZE + 200);
        assert!(text.ends_with("[Error] 失敗しました\n"));
    }

    #[test]
    fn old_launches_are_removed_with_their_recordings() {
        let folder = TestFolder::new();
        let path = |name: &str| folder.path().join(name);
        for day in 1..=25 {
            fs::write(path(&format!("2020-01-{day:02} 10.00.00.log")), "").unwrap();
            fs::write(path(&format!("2020-01-{day:02} 10.00.00-1.input")), "").unwrap();
        }
        // ほかのファイルは、消さない。
        let others = [
            "メモ.log",
            "2020-01-01 10.00.00.txt",
            "2020-01-01 10.00.00-1 止まった所.input",
        ];
        for name in others {
            fs::write(path(name), "").unwrap();
        }
        let journal = Journal::open(folder.path());
        let logs = || {
            let files = sorted_files(folder.path()).into_iter();
            let names = files.map(|file| file.file_name().unwrap().to_string_lossy().into_owned());
            names.collect::<Vec<_>>()
        };
        let names = logs();
        assert!(!names.contains(&"2020-01-06 10.00.00.log".to_owned()));
        assert!(!names.contains(&"2020-01-06 10.00.00-1.input".to_owned()));
        assert!(names.contains(&"2020-01-07 10.00.00.log".to_owned()));
        assert!(
            others
                .iter()
                .all(|name| names.contains(&(*name).to_owned()))
        );
        // 19回分のログと記録、いまのログ、ほかの3つ。
        assert_eq!(names.len(), 19 * 2 + 1 + 3);
        let first = journal.next_recording().unwrap();
        assert!(first.to_string_lossy().ends_with("-1.input"));
        assert_ne!(journal.next_recording().unwrap(), first);
    }

    #[test]
    fn two_launches_do_not_share_a_file() {
        let folder = TestFolder::new();
        let journals = [(); 3].map(|()| Journal::open(folder.path()));
        assert_eq!(sorted_files(folder.path()).len(), 3);
        let recordings: BTreeSet<_> = journals.iter().map(Journal::next_recording).collect();
        assert_eq!(recordings.len(), 3);
    }

    #[test]
    fn it_works_without_a_folder() {
        let folder = TestFolder::new();
        fs::write(folder.path().join("logs"), "フォルダではない").unwrap();
        let journal = Journal::open(&folder.path().join("logs"));
        assert!(texts(&journal)[0].0.starts_with("Can't write the log"));
        assert_eq!(Journal::default().next_recording(), None);
    }
}
