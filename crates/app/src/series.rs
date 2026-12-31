//! 1つのゲームの動画の並び。何回かに分けて遊んだものを1つにつなぎ、決まった長さごとに区切る。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cartbox_library::write_with_folder;
use cartbox_text::text;
use serde::{Deserialize, Serialize};

use crate::plays::{self, Play};
use crate::records;

/// 動画にしたものを覚えておくファイル。プレイの記録と同じフォルダに置く。
const FILE: &str = "videos.json";

/// 1回のプレイの中の範囲（ミリ秒）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// [`Play::name`]。
    play: String,
    from: u64,
    to: u64,
}

/// 区切る所が決まった1本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Fixed {
    parts: Vec<Part>,
    /// 動画にしたか。
    is_made: bool,
    /// 動画が、遊んだとおりにならなかった。
    #[serde(default)]
    has_trouble: bool,
}

/// 1本の動画。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Episode {
    pub parts: Vec<Part>,
    pub is_made: bool,
    /// 動画が、遊んだとおりにならなかった。
    pub has_trouble: bool,
    /// 決まった長さまで遊んだか。まだなら、次に遊んだものが足される。
    pub is_full: bool,
}

impl Episode {
    pub fn length(&self) -> Duration {
        let lengths = self.parts.iter().map(|part| part.to - part.from);
        Duration::from_millis(lengths.sum())
    }
}

/// 動画に入れる、プレイとその中の範囲。
#[derive(Debug, PartialEq, Eq)]
pub struct Piece<'a> {
    pub play: &'a Play,
    pub from: Duration,
    pub to: Duration,
}

pub struct Series {
    /// 古い順。
    plays: Vec<Play>,
    /// [`Play::name`] から引く、`plays` の番号。
    numbers: HashMap<String, usize>,
    /// 区切る所が決まったもの。長さの設定を変えても、変わらない。
    fixed: Vec<Fixed>,
    path: PathBuf,
}

impl Series {
    /// `folders` は、ゲームのプレイの記録のフォルダ。最初のものに、動画にしたことを覚える。
    /// 1回も遊んでいなければ `None`。
    pub fn load(folders: &[PathBuf]) -> Option<Self> {
        let plays = plays::find(folders);
        let path = folders.first()?.join(FILE);
        if plays.is_empty() {
            return None;
        }
        // 置き場を選び直したあとは、ほかのフォルダにもある。後ろに足していくので、一番進んだものを使う。
        let fixed = folders
            .iter()
            .map(|folder| read(&folder.join(FILE)).unwrap_or_default());
        let made = |fixed: &Vec<Fixed>| fixed.iter().filter(|one| one.is_made).count();
        let fixed = fixed.max_by_key(|fixed| (fixed.len(), made(fixed)));
        // 同じ名前のものがあれば、前のものを使う。
        let numbers = plays.iter().enumerate().rev();
        let numbers = numbers.map(|(number, play)| (play.name().to_owned(), number));
        Some(Self {
            numbers: numbers.collect(),
            plays,
            fixed: fixed.unwrap_or_default(),
            path,
        })
    }

    /// 最後に遊んだプレイ。
    pub fn last_play(&self) -> &Play {
        self.plays.last().expect("1回は遊んでいる")
    }

    /// 遊んだものを `length` ごとに区切った動画。最後のものは、まだ短いことがある。
    pub fn episodes(&self, length: Duration) -> Vec<Episode> {
        let fixed = self.fixed.iter().map(|fixed| Episode {
            parts: fixed.parts.clone(),
            is_made: fixed.is_made,
            has_trouble: fixed.has_trouble,
            is_full: true,
        });
        let mut episodes: Vec<_> = fixed.collect();
        // 区切りが決まったものに、もう入れた所まで。
        let mut used = HashMap::<&str, u64>::new();
        for part in self.fixed.iter().flat_map(|fixed| &fixed.parts) {
            let end = used.entry(&part.play).or_default();
            *end = part.to.max(*end);
        }
        let room = (length.as_millis() as u64).max(1);
        let mut parts = Vec::new();
        let mut left = room;
        for play in &self.plays {
            let name = play.name();
            // 時計が戻ると、あとで遊んだものが前に並ぶので、並んだ順では決めない。
            let mut from = used.get(name).copied().unwrap_or(0);
            let end = play.length.as_millis() as u64;
            while from < end {
                let to = end.min(from + left);
                left -= to - from;
                parts.push(Part {
                    play: name.to_owned(),
                    from,
                    to,
                });
                from = to;
                if left == 0 {
                    left = room;
                    episodes.push(Episode {
                        parts: std::mem::take(&mut parts),
                        is_made: false,
                        has_trouble: false,
                        is_full: true,
                    });
                }
            }
        }
        if !parts.is_empty() {
            episodes.push(Episode {
                parts,
                is_made: false,
                has_trouble: false,
                is_full: false,
            });
        }
        episodes
    }

    /// `episode` に入れるもの。記録が無くなったプレイがあれば `None`。
    pub fn pieces(&self, episode: &Episode) -> Option<Vec<Piece<'_>>> {
        let find = |part: &Part| {
            let play = &self.plays[*self.numbers.get(&part.play)?];
            Some(Piece {
                play,
                from: Duration::from_millis(part.from),
                to: Duration::from_millis(part.to),
            })
        };
        episode.parts.iter().map(find).collect()
    }

    /// `episodes` の最後のものを、動画にしたことを覚える。`episodes` は、最初の動画から並べる。
    ///
    /// そこまでの区切りが決まり、あとで長さの設定を変えても、番号と中身は変わらない。
    /// ほかのウィンドウで動画にしたものを消さないよう、読み直してから変える。区切りが違えば、失敗にする。
    /// `has_trouble` は、動画が、遊んだとおりにならなかったか。
    pub fn mark_made(&mut self, episodes: &[Episode], has_trouble: bool) -> io::Result<()> {
        let fixed = self.marked(read(&self.path)?, episodes);
        let mut fixed = fixed.ok_or_else(|| io::Error::other(text!("video.cut_elsewhere")))?;
        if let Some(last) = episodes.len().checked_sub(1) {
            // 作り直してうまくいけば、印を消す。
            fixed[last].has_trouble = has_trouble;
        }
        write_with_folder(&self.path, &serde_json::to_vec(&fixed)?)?;
        self.fixed = fixed;
        Ok(())
    }

    /// `episodes` の区切りが、ファイルにあるものと合うか。合わなければ、ファイルのものに直す。
    /// 作り終えてから失敗しないよう、作る前に確かめる。
    pub fn check_cuts(&mut self, episodes: &[Episode]) -> bool {
        // 読めないことは、覚えるときに知らせる。
        let Ok(known) = read(&self.path) else {
            return true;
        };
        let is_same = self.marked(known.clone(), episodes).is_some();
        if !is_same {
            self.fixed = known;
        }
        is_same
    }

    /// ファイルにある `fixed` に、`episodes` の最後のものを動画にしたことを足す。区切りが違えば `None`。
    fn marked(&self, mut fixed: Vec<Fixed>, episodes: &[Episode]) -> Option<Vec<Fixed>> {
        let count = episodes.len();
        let wanted = episodes.iter().enumerate().map(|(index, episode)| Fixed {
            parts: episode.parts.clone(),
            is_made: episode.is_made || index + 1 == count,
            has_trouble: episode.has_trouble,
        });
        // ほかのフォルダから読んだ、後ろの区切りも残す。
        let rest = self.fixed.iter().skip(count).cloned();
        for (index, one) in wanted.chain(rest).enumerate() {
            match fixed.get_mut(index) {
                Some(known) if known.parts != one.parts => return None,
                Some(known) => known.is_made |= one.is_made,
                None => fixed.push(one),
            }
        }
        Some(fixed)
    }
}

/// 読めない・残せないときは失敗にする。壊れていれば、何も動画にしていないことにする。
fn read(path: &Path) -> io::Result<Vec<Fixed>> {
    let fixed: Vec<Fixed> = records::read(path)?;
    let is_right = |fixed: &Fixed| {
        !fixed.parts.is_empty() && fixed.parts.iter().all(|part| part.from < part.to)
    };
    // 正しくない範囲があれば、そこから後ろは使わない。
    Ok(fixed.into_iter().take_while(is_right).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::tests::recorded;
    use cartbox_test_support::TestFolder;
    use std::fs;

    const TEN: Duration = Duration::from_secs(10);

    /// `at` 時に始めて、`seconds` 秒遊んだ記録を置く。
    fn play(folder: &Path, at: u32, seconds: u64) {
        let text = recorded(Duration::from_secs(seconds));
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join(format!("2026-12-30 {at:02}.00.00.input")), text).unwrap();
    }

    fn load(folder: &Path) -> Series {
        Series::load(&[folder.to_owned()]).unwrap()
    }

    /// 1本ごとの、プレイの始めた時刻と範囲（秒）。
    fn shape(series: &Series, length: Duration) -> Vec<Vec<(String, u64, u64)>> {
        let part = |part: &Part| {
            (
                part.play[11..13].to_owned(),
                part.from / 1000,
                part.to / 1000,
            )
        };
        let episodes = series.episodes(length).into_iter();
        episodes
            .map(|episode| episode.parts.iter().map(part).collect())
            .collect()
    }

    fn at(hour: &str, from: u64, to: u64) -> (String, u64, u64) {
        (hour.to_owned(), from, to)
    }

    #[test]
    fn plays_are_joined_and_cut_to_the_same_length() {
        let folder = TestFolder::new();
        assert!(Series::load(&[folder.path().to_owned()]).is_none());
        play(folder.path(), 10, 25);
        play(folder.path(), 11, 3);
        play(folder.path(), 12, 6);
        let series = load(folder.path());
        let expected = [
            vec![at("10", 0, 10)],
            vec![at("10", 10, 20)],
            vec![at("10", 20, 25), at("11", 0, 3), at("12", 0, 2)],
            vec![at("12", 2, 6)],
        ];
        assert_eq!(shape(&series, TEN), expected);
        let episodes = series.episodes(TEN);
        let full: Vec<_> = episodes.iter().map(|episode| episode.is_full).collect();
        assert_eq!(full, [true, true, true, false]);
        assert_eq!(episodes[3].length(), Duration::from_secs(4));
        let pieces = series.pieces(&episodes[2]).unwrap();
        assert_eq!(pieces.len(), 3);
        assert_eq!(pieces[2].to, Duration::from_secs(2));
        // ちょうどの長さなら、短いものは残らない。
        assert_eq!(series.episodes(Duration::from_secs(34)).len(), 1);
    }

    /// `length` ごとに区切ったときの、`index` 番目を動画にしたことにする。
    fn make(series: &mut Series, index: usize, length: Duration) -> io::Result<()> {
        series.mark_made(&series.episodes(length)[..=index], false)
    }

    fn made(series: &Series) -> Vec<bool> {
        let episodes = series.episodes(TEN).into_iter();
        episodes.map(|episode| episode.is_made).collect()
    }

    #[test]
    fn made_videos_stay_when_the_length_changes() {
        let folder = TestFolder::new();
        play(folder.path(), 10, 45);
        let mut series = load(folder.path());
        let before = shape(&series, TEN);
        // 1本飛ばして作っても、番号は変わらない。
        make(&mut series, 1, TEN).unwrap();
        for series in [&series, &load(folder.path())] {
            let made: Vec<_> = series
                .episodes(Duration::from_secs(20))
                .iter()
                .map(|episode| episode.is_made)
                .collect();
            assert_eq!(made, [false, true, false, false]);
            let after = shape(series, Duration::from_secs(20));
            assert_eq!(after[..2], before[..2]);
            assert_eq!(after[2..], [vec![at("10", 20, 40)], vec![at("10", 40, 45)]]);
        }
        // 前のものを作っても、後ろの区切りは残る。
        make(&mut series, 0, Duration::from_secs(20)).unwrap();
        let episodes = load(folder.path()).episodes(TEN);
        assert!(episodes[0].is_made && episodes[1].is_made && !episodes[2].is_made);
        assert_eq!(shape(&load(folder.path()), TEN), before);

        // 遊び足すと、続きに入る。
        play(folder.path(), 11, 5);
        let after = shape(&load(folder.path()), TEN);
        assert_eq!(after[4], [at("10", 40, 45), at("11", 0, 5)]);
    }

    /// 置き場を選び直して、元に戻しても、一番進んだものを使う。
    #[test]
    fn made_videos_are_found_after_the_folder_is_changed() {
        let folder = TestFolder::new();
        let [first, second] = ["first", "second"].map(|name| folder.path().join(name));
        play(&first, 10, 40);
        make(&mut load(&first), 0, TEN).unwrap();
        let changed = [second.clone(), first.clone()];
        let mut series = Series::load(&changed).unwrap();
        assert_eq!(made(&series), [true, false, false, false]);
        make(&mut series, 1, TEN).unwrap();
        assert!(second.join(FILE).exists());
        let back = [first, second];
        let mut series = Series::load(&back).unwrap();
        assert_eq!(made(&series), [true, true, false, false]);
        // 前の回を作り直しても、後ろの回の印は残る。
        make(&mut series, 0, TEN).unwrap();
        assert_eq!(made(&series), [true, true, false, false]);
        make(&mut series, 2, TEN).unwrap();
        assert_eq!(
            made(&Series::load(&back).unwrap()),
            [true, true, true, false]
        );
    }

    /// 時計が戻ると、あとで遊んだものの名前が、前のものより小さくなる。
    #[test]
    fn plays_after_the_clock_goes_back_are_not_lost() {
        let folder = TestFolder::new();
        play(folder.path(), 15, 25);
        make(&mut load(folder.path()), 1, TEN).unwrap();
        play(folder.path(), 9, 5);
        // 動画にしたあとで、先に始めたほうが伸びた。
        play(folder.path(), 15, 28);
        let after = shape(&load(folder.path()), TEN);
        assert_eq!(after.len(), 4);
        assert_eq!(after[2], [at("09", 0, 5), at("15", 20, 25)]);
        assert_eq!(after[3], [at("15", 25, 28)]);
    }

    #[test]
    fn videos_made_in_another_window_are_kept() {
        let folder = TestFolder::new();
        play(folder.path(), 10, 40);
        let [mut one, mut other, mut third] = [(); 3].map(|()| load(folder.path()));
        make(&mut one, 0, TEN).unwrap();
        make(&mut other, 2, TEN).unwrap();
        assert_eq!(made(&load(folder.path())), [true, false, true, false]);
        // 違う長さで区切ったものは、上書きしない。
        assert!(make(&mut third, 0, Duration::from_secs(20)).is_err());
        assert_eq!(made(&load(folder.path())), [true, false, true, false]);
        // 作る前に確かめると、覚えてある区切りに直り、続きを作れる。
        let twenty = Duration::from_secs(20);
        let wanted = third.episodes(twenty);
        assert!(!third.check_cuts(&wanted[..1]));
        assert_eq!(shape(&third, twenty), shape(&one, TEN));
        let wanted = third.episodes(twenty);
        assert!(third.check_cuts(&wanted[..2]));
        make(&mut third, 1, twenty).unwrap();
        assert_eq!(made(&load(folder.path())), [true, true, true, false]);
    }

    #[test]
    fn trouble_is_remembered_until_the_video_is_made_again() {
        let folder = TestFolder::new();
        play(folder.path(), 10, 40);
        let has_trouble = || {
            let episodes = load(folder.path()).episodes(TEN).into_iter();
            episodes
                .map(|episode| episode.has_trouble)
                .collect::<Vec<_>>()
        };
        let mut series = load(folder.path());
        series.mark_made(&series.episodes(TEN)[..2], true).unwrap();
        assert_eq!(has_trouble(), [false, true, false, false]);
        // ほかのものを作っても、残る。
        make(&mut series, 0, TEN).unwrap();
        make(&mut series, 2, TEN).unwrap();
        assert_eq!(has_trouble(), [false, true, false, false]);
        make(&mut series, 1, TEN).unwrap();
        assert_eq!(has_trouble(), [false; 4]);
    }

    #[test]
    fn missing_plays_are_noticed() {
        let folder = TestFolder::new();
        play(folder.path(), 10, 5);
        play(folder.path(), 11, 15);
        make(&mut load(folder.path()), 0, TEN).unwrap();
        fs::remove_file(folder.path().join("2026-12-30 10.00.00.input")).unwrap();
        let series = load(folder.path());
        let episodes = series.episodes(TEN);
        assert!(series.pieces(&episodes[0]).is_none());
        assert!(series.pieces(&episodes[1]).is_some());
    }

    #[test]
    fn broken_notes_do_not_hide_the_plays() {
        let folder = TestFolder::new();
        play(folder.path(), 10, 25);
        for text in [
            "違うもの",
            r#"[{"parts":[{"play":"a","from":9,"to":1}],"is_made":true}]"#,
        ] {
            fs::write(folder.path().join(FILE), text).unwrap();
            assert_eq!(load(folder.path()).episodes(TEN).len(), 3, "{text}");
        }
    }
}
