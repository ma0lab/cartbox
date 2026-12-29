//! 外のツール。画面を出し、棚にゲームを足せる。描くのは [`crate::page`]。
//!
//! アプリのデータの置き場の `tools` フォルダに、実行できるファイルを置くと、起動してつなぐ。
//! 無いとき・つなげないときは、何も出さない。
//!
//! 1行に1つの JSON を、ツールの標準出力と標準入力でやり取りする（[`Message`] と [`Command`]）。
//! ツールは、最初に `hello` を送る。標準入力が閉じたら、途中のものを片付けて終わる。
//! 標準エラー出力に書いたことは、ログに残る。標準入力が閉じたあとは、書けないことがある。

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;

use cartbox_text::text;
use serde::{Deserialize, Serialize};

use crate::journal::{Journal, Kind};
use crate::page::Page;

/// やり取りの形の番号。形を変えたら、増やす。
const VERSION: u32 = 5;

/// ツールから届くもの。
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Message {
    /// 最初に届く。番号が違えば、つながない。
    Hello {
        version: u32,
        /// 入口のボタンの名前。
        name: String,
    },
    /// 画面に出すもの。変わるたびに、全部が届く。
    Page(Page),
    Status(Status),
    /// 棚のフォルダに、ゲームを足した。
    Added(Added),
    /// 画面を閉じている間に、知らせたいこと。
    Report {
        text: String,
    },
}

/// 画面を閉じていてもわかるようにする状態。
#[derive(Debug, Clone, Copy, Default, Deserialize)]
struct Status {
    /// 入口のボタンに、印を付けるか。
    has_news: bool,
    /// 途中で止まったら、知らせるか。
    is_busy: bool,
}

/// ツールに送るもの。
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Command<'a> {
    /// 棚のフォルダと、そこにあるゲーム。読み直すたびに送る。
    Shelf(&'a Listing),
    /// 画面を、開いたか閉じた。
    Open { is_open: bool },
    /// この番号のボタンを押した。
    Press { id: &'a str },
    /// 前の画面に戻る。
    Back,
}

/// 棚にあるもの。
#[derive(Debug, Serialize)]
pub struct Listing {
    /// 名前を文字にできなければ `None`。
    pub folder: Option<String>,
    pub games: Vec<Listed>,
}

#[derive(Debug, Serialize)]
pub struct Listed {
    /// 機種のID。
    pub system: &'static str,
    /// 拡張子を除いたファイルの名前。
    pub name: String,
}

/// 棚に足したゲーム。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Added {
    pub game: PathBuf,
    /// したことを知らせる文字（例: `コピーしました`）。
    pub note: String,
}

/// 棚に知らせること。
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Added(Added),
    Report(String),
}

/// 起動しているツール。捨てると、標準入力が閉じて、ツールは自分で終わる。
struct Link {
    /// テストでは `None`。
    child: Option<Child>,
    commands: Option<Box<dyn Write>>,
    messages: Receiver<Message>,
    /// `hello` が届いたか。
    is_open: bool,
}

impl Link {
    /// 起動できなければ `None`。
    fn new(program: &Path, journal: &Journal) -> Option<Self> {
        let mut command = process::Command::new(program);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        // ターミナルの Ctrl-C で、片付ける前に止まらないようにする。
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command
            .spawn()
            .inspect_err(|error| {
                let text = text!("tool.not_started", name = program.display(), error = error);
                journal.write(Kind::Error, text);
            })
            .ok()?;
        let commands: Option<ChildStdin> = child.stdin.take();
        let output = child.stdout.take()?;
        // 標準エラー出力に書かれたことも、記録に残す。
        if let Some(errors) = child.stderr.take() {
            let journal = journal.clone();
            thread::spawn(move || {
                // 文字として読めないものがあっても、最後まで読む。途中でやめると、ツールが書けずに止まる。
                let mut errors = BufReader::new(errors);
                let mut line = Vec::new();
                while errors
                    .read_until(b'\n', &mut line)
                    .is_ok_and(|size| size > 0)
                {
                    let text = String::from_utf8_lossy(&line);
                    journal.write(Kind::Notice, text!("tool.says", text = text.trim_end()));
                    line.clear();
                }
            });
        }
        let (sender, messages) = channel();
        let journal = journal.clone();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                match serde_json::from_str(&line) {
                    Ok(message) => {
                        if sender.send(message).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let text = text!("tool.unreadable", error = error);
                        journal.write(Kind::Error, text);
                    }
                }
            }
        });
        Some(Self {
            child: Some(child),
            commands: commands.map(|commands| Box::new(commands) as _),
            messages,
            is_open: false,
        })
    }

    /// JSON にできなければ `false`。送れなければ、次に受け取るときに、切れたことがわかる。
    fn send(&mut self, command: &Command) -> bool {
        let Ok(mut line) = serde_json::to_string(command) else {
            return false;
        };
        line.push('\n');
        if let Some(commands) = &mut self.commands {
            let _ = commands.write_all(line.as_bytes());
        }
        true
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.commands = None;
        if let Some(mut child) = self.child.take() {
            // 決まりを知らないものは、標準入力を閉じても終わらない。
            if !self.is_open {
                let _ = child.kill();
            }
            thread::spawn(move || child.wait());
        }
    }
}

#[derive(Default)]
pub struct Tool {
    /// ツールのファイル。`None` なら、つながない。
    program: Option<PathBuf>,
    link: Option<Link>,
    /// 入口のボタンの名前。つながっている間だけある。
    name: Option<String>,
    page: Option<Page>,
    status: Status,
    /// 画面を出しているか。
    is_shown: bool,
    listing: Option<Listing>,
    journal: Journal,
}

impl Tool {
    /// `folder` にあるツールを起動する。
    pub fn connect(&mut self, folder: &Path, journal: Journal) {
        self.journal = journal;
        self.program = find_tool(folder);
        self.open();
    }

    fn open(&mut self) {
        self.name = None;
        self.page = None;
        self.status = Status::default();
        let program = self.program.as_deref();
        self.link = program.and_then(|program| Link::new(program, &self.journal));
    }

    /// 入口のボタンの名前。つながっていなければ `None`。
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn page(&self) -> Option<&Page> {
        self.page.as_ref()
    }

    /// 入口のボタンに、印を付けるか。
    pub fn has_news(&self) -> bool {
        self.status.has_news
    }

    /// ツールから届いたものを受け取る。棚に知らせることがあれば返す。
    pub fn update(&mut self) -> Option<Event> {
        loop {
            match self.link.as_ref()?.messages.try_recv() {
                Ok(message) => {
                    let event = self.receive(message);
                    if event.is_some() {
                        return event;
                    }
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => return self.close(),
            }
        }
    }

    fn receive(&mut self, message: Message) -> Option<Event> {
        let link = self.link.as_mut()?;
        if !link.is_open {
            match message {
                Message::Hello {
                    version: VERSION,
                    name,
                } => {
                    link.is_open = true;
                    self.name = Some(name);
                    if let Some(listing) = &self.listing {
                        link.send(&Command::Shelf(listing));
                    }
                    if self.is_shown {
                        link.send(&Command::Open { is_open: true });
                    }
                }
                _ => self.link = None,
            }
            return None;
        }
        match message {
            Message::Hello { .. } => None,
            Message::Page(page) => {
                self.page = Some(page);
                None
            }
            Message::Status(status) => {
                self.status = status;
                None
            }
            Message::Added(added) => Some(Event::Added(added)),
            Message::Report { text } => Some(Event::Report(text)),
        }
    }

    /// ツールが終わっていた。していたことがあれば、知らせて、つなぎ直す。
    fn close(&mut self) -> Option<Event> {
        let name = self.name.take();
        let is_busy = self.status.is_busy;
        self.link = None;
        self.page = None;
        self.status = Status::default();
        if !is_busy {
            return None;
        }
        self.open();
        let name = name.unwrap_or_default();
        Some(Event::Report(text!("tool.stopped", name = name)))
    }

    /// 棚にあるものを知らせる。
    pub fn share(&mut self, listing: Listing) {
        self.ask(&Command::Shelf(&listing));
        self.listing = Some(listing);
    }

    /// 画面を、開いたか閉じたことを知らせる。
    pub fn set_shown(&mut self, is_shown: bool) {
        if std::mem::replace(&mut self.is_shown, is_shown) != is_shown {
            self.ask(&Command::Open { is_open: is_shown });
        }
    }

    /// 番号が `id` のボタンを押した。
    pub fn press(&mut self, id: &str) {
        self.ask(&Command::Press { id });
    }

    pub fn can_go_back(&self) -> bool {
        self.page.as_ref().is_some_and(|page| page.can_go_back)
    }

    /// 前の画面に戻るように頼む。戻る所が無ければ `false`。
    pub fn go_back(&mut self) -> bool {
        self.can_go_back() && self.ask(&Command::Back)
    }

    /// つながっていれば送る。
    fn ask(&mut self, command: &Command) -> bool {
        let link = self.link.as_mut().filter(|link| link.is_open);
        link.is_some_and(|link| link.send(command))
    }
}

/// `folder` の中の、実行できるファイル。いくつもあれば、名前の順で最初のもの。
fn find_tool(folder: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(folder).ok()?;
    let paths = entries.filter_map(|entry| Some(entry.ok()?.path()));
    paths.filter(|path| is_program(path)).min()
}

#[cfg(unix)]
fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(path: &Path) -> bool {
    path.is_file() && path.extension().is_some_and(|extension| extension == "exe")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io;
    use std::rc::Rc;
    use std::sync::mpsc::Sender;

    const HELLO: &str = r#"{"type":"hello","version":5,"name":"道具"}"#;
    /// 2つから選ぶ画面。
    pub const CHOICES: &str = r#"{"type":"page","heading":{"text":"道具","chip":null,"note":""},"body":{"type":"choices","title":"どれにしますか","choices":[{"id":"1つ目","system":"gb","text":"左"},{"id":"2つ目","system":"ps1","text":"右"}]},"can_go_back":false}"#;
    /// ボタンのある画面。
    pub const BUTTON: &str = r#"{"type":"page","heading":{"text":"左","chip":{"text":"札","color":[1,2,3,255]},"note":"道具"},"body":{"type":"detail","drawing":{"size":[100,120],"shapes":[{"type":"cartridge","area":[0,0,100,110],"system":"gb","name":"GAME-1","spins":false}]},"tone":"good","title":"見出し","detail":"説明","action":{"type":"button","id":"始める","text":"始める"}},"can_go_back":true}"#;
    /// 進み具合と、やめるボタンのある画面。
    pub const PROGRESS: &str = r#"{"type":"page","heading":{"text":"左","chip":null,"note":"道具"},"body":{"type":"detail","drawing":{"size":[100,120],"shapes":[{"type":"cartridge","area":[0,0,100,110],"system":"ps1","name":"GAME-1","spins":true}]},"tone":"plain","title":"見出し","detail":"説明","action":{"type":"progress","ratio":0.5,"id":"やめる","text":"やめる"}},"can_go_back":false}"#;
    /// 押すものが無い画面。
    pub const PLAIN: &str = r#"{"type":"page","heading":{"text":"左","chip":null,"note":"道具"},"body":{"type":"detail","drawing":{"size":[100,120],"shapes":[]},"tone":"done","title":"見出し","detail":"説明","action":{"type":"none"}},"can_go_back":true}"#;
    pub const BUSY: &str = r#"{"type":"status","has_news":true,"is_busy":true}"#;
    const NEWS: &str = r#"{"type":"status","has_news":true,"is_busy":false}"#;

    #[derive(Clone, Default)]
    struct Sent(Rc<RefCell<Vec<u8>>>);

    impl Write for Sent {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().write(data)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// プロセスを起動せずに、ツールの代わりをする。
    pub struct FakeTool {
        messages: Sender<Message>,
        sent: Sent,
    }

    impl FakeTool {
        /// `tool` につなぎ、挨拶まで済ませる。
        pub fn connect(tool: &mut Tool) -> Self {
            let fake = Self::silent(tool);
            fake.say(HELLO);
            fake
        }

        fn silent(tool: &mut Tool) -> Self {
            let (sender, messages) = channel();
            let sent = Sent::default();
            tool.link = Some(Link {
                child: None,
                commands: Some(Box::new(sent.clone())),
                messages,
                is_open: false,
            });
            Self {
                messages: sender,
                sent,
            }
        }

        pub fn say(&self, line: &str) {
            let _ = self.messages.send(serde_json::from_str(line).unwrap());
        }

        /// `game` を足し終わったと知らせる。
        pub fn add(&self, game: &Path) -> Added {
            let added = Added {
                game: game.to_owned(),
                note: "足しました".to_owned(),
            };
            let _ = self.messages.send(Message::Added(added.clone()));
            added
        }

        /// 棚にあるものの知らせを除いて、いままでに受け取った行。
        pub fn heard(&self) -> Vec<String> {
            let lines = self.lines().into_iter();
            let is_shelf = |line: &String| line.starts_with(r#"{"type":"shelf""#);
            lines.filter(|line| !is_shelf(line)).collect()
        }

        pub fn lines(&self) -> Vec<String> {
            let sent = String::from_utf8(self.sent.0.borrow().clone()).unwrap();
            sent.lines().map(str::to_owned).collect()
        }
    }

    fn listing() -> Listing {
        Listing {
            folder: Some("/棚".to_owned()),
            games: vec![Listed {
                system: "gb",
                name: "GAME-1".to_owned(),
            }],
        }
    }
    const SHELF: &str =
        r#"{"type":"shelf","folder":"/棚","games":[{"system":"gb","name":"GAME-1"}]}"#;

    #[test]
    fn what_happens_on_the_page_is_sent() {
        let mut tool = Tool::default();
        let fake = FakeTool::connect(&mut tool);
        assert_eq!(tool.update(), None);
        assert_eq!(tool.name(), Some("道具"));
        assert!(tool.page().is_none() && !tool.go_back());
        tool.set_shown(true);
        tool.set_shown(true);
        fake.say(CHOICES);
        assert_eq!(tool.update(), None);
        assert!(tool.page().is_some() && !tool.go_back());
        tool.press("1つ目");
        fake.say(BUTTON);
        assert_eq!(tool.update(), None);
        assert!(tool.go_back());
        tool.set_shown(false);
        let expected = [
            r#"{"type":"open","is_open":true}"#,
            r#"{"type":"press","id":"1つ目"}"#,
            r#"{"type":"back"}"#,
            r#"{"type":"open","is_open":false}"#,
        ];
        assert_eq!(fake.heard(), expected);
    }

    #[test]
    fn events_are_received_one_by_one() {
        let mut tool = Tool::default();
        let fake = FakeTool::connect(&mut tool);
        assert!(!tool.has_news());
        fake.say(NEWS);
        let added = fake.add(Path::new("/棚/a.gb"));
        fake.say(r#"{"type":"report","text":"知らせ"}"#);
        assert_eq!(tool.update(), Some(Event::Added(added)));
        assert!(tool.has_news());
        assert_eq!(tool.update(), Some(Event::Report("知らせ".to_owned())));
        assert_eq!(tool.update(), None);
    }

    #[test]
    fn what_was_told_before_the_hello_is_sent_after_it() {
        let mut tool = Tool::default();
        let fake = FakeTool::silent(&mut tool);
        tool.share(listing());
        tool.set_shown(true);
        assert!(fake.lines().is_empty());
        fake.say(HELLO);
        assert_eq!(tool.update(), None);
        let open = r#"{"type":"open","is_open":true}"#;
        assert_eq!(fake.lines(), [SHELF, open]);
        tool.share(listing());
        assert_eq!(fake.lines(), [SHELF, open, SHELF]);
    }

    #[test]
    fn tools_that_do_not_fit_are_not_shown() {
        for first in [&HELLO.replace(":5,", ":4,"), CHOICES] {
            let mut tool = Tool::default();
            let fake = FakeTool::silent(&mut tool);
            fake.say(first);
            fake.say(BUTTON);
            assert_eq!(tool.update(), None);
            assert!(tool.link.is_none() && tool.name().is_none() && tool.page().is_none());
        }
        // 知らない機種は、読めない行として捨てる。
        let unknown = CHOICES.replace("ps1", "ps9");
        assert!(serde_json::from_str::<Message>(&unknown).is_err());
    }

    #[test]
    fn a_stopped_tool_is_reported_only_when_it_was_busy() {
        for is_busy in [false, true] {
            let mut tool = Tool::default();
            let fake = FakeTool::connect(&mut tool);
            fake.say(CHOICES);
            fake.say(if is_busy { BUSY } else { NEWS });
            assert_eq!(tool.update(), None);
            drop(fake);
            let report = || Event::Report("“道具” stopped unexpectedly".to_owned());
            assert_eq!(tool.update(), is_busy.then(report));
            assert!(tool.name().is_none() && tool.page().is_none() && !tool.has_news());
            assert_eq!(tool.update(), None);
        }
    }

    #[cfg(unix)]
    mod programs {
        use super::*;
        use cartbox_test_support::TestFolder;
        use std::os::unix::fs::PermissionsExt;
        use std::time::Duration;

        /// `step` が何かを返すまで、くり返す。
        fn wait_for<T>(mut step: impl FnMut() -> Option<T>) -> T {
            for _ in 0..5_000 {
                if let Some(result) = step() {
                    return result;
                }
                thread::sleep(Duration::from_millis(1));
            }
            panic!("終わらない");
        }

        fn write(folder: &TestFolder, name: &str, mode: u32, script: &str) {
            let path = folder.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }

        #[test]
        fn a_program_in_the_folder_is_connected() {
            let folder = TestFolder::new();
            let place = folder.path().join("終わり");
            write(&folder, "a.txt", 0o644, "");
            // 受け取った行をそのまま残し、標準入力が閉じたら終わる。
            let script = format!(
                "echo '{HELLO}'\necho '{BUTTON}'\ncat > '{0}.part'\nmv '{0}.part' '{0}'",
                place.display()
            );
            write(&folder, "b", 0o755, &script);
            let mut tool = Tool::default();
            tool.connect(folder.path(), Journal::default());
            wait_for(|| {
                tool.update();
                tool.page().map(|_| ())
            });
            tool.press("始める");
            drop(tool);
            wait_for(|| place.exists().then_some(()));
            let heard = fs::read_to_string(place).unwrap();
            assert_eq!(heard, "{\"type\":\"press\",\"id\":\"始める\"}\n");
        }

        /// 文字として読めないものの後ろも、記録に残る。
        #[test]
        fn what_is_written_to_the_errors_is_logged() {
            let folder = TestFolder::new();
            let script = format!("printf 'one\\n\\203\\100\\ntwo\\n' >&2\necho '{HELLO}'\ncat");
            write(&folder, "a", 0o755, &script);
            let journal = Journal::default();
            let mut tool = Tool::default();
            tool.connect(folder.path(), journal.clone());
            let entries = wait_for(|| {
                let entries = journal.entries(|kind| kind == Kind::Notice);
                (entries.len() == 3).then_some(entries)
            });
            assert_eq!(entries[0].text, "Tool: one");
            assert_eq!(entries[2].text, "Tool: two");
        }

        #[test]
        fn a_program_without_a_hello_is_killed() {
            let folder = TestFolder::new();
            let place = folder.path().join("番号");
            let script = format!(
                "echo $$ > '{0}.part'\nmv '{0}.part' '{0}'\nexec sleep 60",
                place.display()
            );
            write(&folder, "a", 0o755, &script);
            let mut tool = Tool::default();
            tool.connect(folder.path(), Journal::default());
            let id = wait_for(|| fs::read_to_string(&place).ok());
            drop(tool);
            wait_for(|| {
                let mut kill = process::Command::new("kill");
                kill.args(["-0", id.trim()]).stderr(Stdio::null());
                (!kill.status().unwrap().success()).then_some(())
            });
        }

        #[test]
        fn a_stopped_program_is_connected_again() {
            let folder = TestFolder::new();
            // 1回目は、押すと止まる。
            let script = format!(
                "echo '{HELLO}'\necho '{BUSY}'\necho '{BUTTON}'\n[ -e '{0}' ] && exec cat\nread line\n: > '{0}'",
                folder.path().join("2回目").display()
            );
            write(&folder, "a", 0o755, &script);
            let mut tool = Tool::default();
            tool.connect(folder.path(), Journal::default());
            wait_for(|| {
                assert_eq!(tool.update(), None);
                tool.page().map(|_| ())
            });
            tool.press("始める");
            let event = wait_for(|| tool.update());
            assert!(matches!(event, Event::Report(_)));
            wait_for(|| {
                assert_eq!(tool.update(), None);
                tool.page().map(|_| ())
            });
        }

        #[test]
        fn a_program_that_ends_is_not_shown() {
            let folder = TestFolder::new();
            write(&folder, "a", 0o755, "echo '壊れた行'");
            let mut tool = Tool::default();
            tool.connect(folder.path(), Journal::default());
            assert!(tool.link.is_some());
            wait_for(|| {
                tool.update();
                tool.link.is_none().then_some(())
            });
            assert!(tool.page().is_none());
        }

        #[test]
        fn nothing_happens_without_a_program() {
            let folder = TestFolder::new();
            let mut tool = Tool::default();
            tool.connect(&folder.path().join("無い"), Journal::default());
            assert!(tool.program.is_none());
            write(&folder, "a", 0o644, "");
            fs::create_dir(folder.path().join("b")).unwrap();
            tool.connect(folder.path(), Journal::default());
            assert!(tool.program.is_none());
            assert_eq!(tool.update(), None);
            // 起動できないもの。
            let path = folder.path().join("c");
            fs::write(&path, "#!/無い\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            tool.connect(folder.path(), Journal::default());
            assert!(tool.program.is_some());
            assert!(tool.link.is_none());
            assert_eq!(tool.update(), None);
        }
    }
}
