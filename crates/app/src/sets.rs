//! 何枚かのディスクに分かれたゲームの組。1枚目のディスクで、組を見分ける。

use std::collections::{HashMap, HashSet};
use std::iter;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::records::Records;

/// 1つの組に入れられるディスクの数。
pub const MAX_DISCS: usize = 6;

/// 1つのゲームのファイル。カセットと、1枚だけのディスクでは、`others` が空になる。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameFiles {
    first: PathBuf,
    /// 2枚目からのディスク。
    others: Vec<PathBuf>,
    /// 本体に入れるディスクの番号。1枚目は0。
    inserted: usize,
}

impl GameFiles {
    pub fn single(path: PathBuf) -> Self {
        Self {
            first: path,
            ..Self::default()
        }
    }

    /// 覚えておいたものから、元に戻す。
    pub fn restored(first: PathBuf, others: Vec<PathBuf>, inserted: usize) -> Self {
        let mut files = Self {
            first,
            others,
            inserted: 0,
        };
        files.insert(inserted);
        files
    }

    /// 名前・セーブ・ラベルなどを決めるファイル。
    pub fn first(&self) -> &Path {
        &self.first
    }

    pub fn others(&self) -> &[PathBuf] {
        &self.others
    }

    pub fn iter(&self) -> impl Iterator<Item = &Path> {
        iter::once(&self.first)
            .chain(&self.others)
            .map(PathBuf::as_path)
    }

    pub fn count(&self) -> usize {
        1 + self.others.len()
    }

    pub fn inserted(&self) -> usize {
        self.inserted
    }

    /// 本体に入れるディスク。1枚目なら `None`。
    pub fn inserted_later(&self) -> Option<&PathBuf> {
        self.others.get(self.inserted.checked_sub(1)?)
    }

    /// `path` の番号。この組に無ければ `None`。
    pub fn position(&self, path: &Path) -> Option<usize> {
        self.iter().position(|disc| disc == path)
    }

    /// `index` 枚目を入れる。無い番号なら、1枚目にする。
    pub fn insert(&mut self, index: usize) {
        self.inserted = if index < self.count() { index } else { 0 };
    }

    /// 棚に出す名前。組のときは、何枚目かを書いた部分を除く。
    pub fn name(&self) -> String {
        let stem = stem(&self.first);
        match numbered(&stem) {
            Some((name, _)) if self.count() > 1 => name,
            _ => stem,
        }
    }
}

/// 拡張子を除いた、ファイルの名前。
pub fn stem(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}

/// 1枚目のディスクごとに覚えておくもの。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetRecord {
    /// 自分で選んだ、2枚目からのディスク。選んでいなければ、ファイルの名前で決める。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub others: Option<Vec<PathBuf>>,
    /// 最後に入れていたディスク。1枚目なら `None`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inserted: Option<PathBuf>,
}

pub type SetRecords = Records<SetRecord>;

/// ディスクを組に分ける。`record` は、そのディスクについて覚えているもの。
/// `title` は、ファイルの名前が型番のときの、そのディスクの題名。
/// 自分で選んだ組を先に作り、残りを、「(Disc 1)」のように何枚目かを書いた名前か題名でまとめる。
pub fn group(
    discs: &[PathBuf],
    record: impl Fn(&Path) -> SetRecord,
    title: impl Fn(&Path) -> Option<String>,
) -> Vec<GameFiles> {
    let records: Vec<_> = discs.iter().map(|disc| record(disc)).collect();
    let existing: HashSet<_> = discs.iter().collect();
    // ほかの組に入れたディスクは、自分の組を持っていても、そちらに入れる。
    let claimed: HashSet<_> = records
        .iter()
        .flat_map(|record| record.others.iter().flatten())
        .collect();
    let mut chosen: Vec<_> = iter::zip(discs, &records)
        .filter_map(|(disc, record)| Some((disc, record.others.as_ref()?)))
        .collect();
    chosen.sort_by_key(|(disc, others)| (others.is_empty(), claimed.contains(disc)));

    let mut used = HashSet::new();
    let mut sets = Vec::new();
    for (first, others) in chosen {
        if !used.insert(first) {
            continue;
        }
        let others = others
            .iter()
            .filter(|disc| existing.contains(disc) && used.insert(disc))
            .take(MAX_DISCS - 1);
        sets.push((first, others.cloned().collect()));
    }

    // 同じ組になるものを見分ける、フォルダと名前。それと、何枚目か。
    let names: Vec<_> = discs
        .iter()
        .map(|disc| {
            let stem = stem(disc);
            let named = numbered(&stem);
            let is_titled = named.is_none();
            let (name, number) = named.or_else(|| numbered_title(&stem, &title(disc)?))?;
            Some(((disc.parent(), name.to_lowercase(), is_titled), number))
        })
        .collect();
    let mut same_names: HashMap<_, Vec<_>> = HashMap::new();
    for (disc, name) in iter::zip(discs, &names) {
        if let Some((name, number)) = name {
            same_names.entry(name).or_default().push((number, disc));
        }
    }
    // 1枚でも自分で選んだ組は、残りを勝手にまとめない。
    let mut kept: HashSet<_> = iter::zip(&names, &records)
        .filter(|(_, record)| record.others.is_some())
        .filter_map(|(name, _)| Some(&name.as_ref()?.0))
        .collect();
    for (disc, name) in iter::zip(discs, &names) {
        if used.contains(disc) {
            continue;
        }
        let mut members = vec![disc];
        if let Some((name, _)) = name
            && !kept.contains(name)
        {
            let mut same = same_names[name].clone();
            same.retain(|(_, disc)| !used.contains(disc));
            same.sort();
            // 同じ番号が重なるものは、同じゲームの別の写しなど、1つの組ではない。
            let is_set = same.windows(2).all(|pair| pair[0].0 != pair[1].0);
            // 題名でまとめるときは、1枚目からそろっているものだけにする。棚では、並び順を番号として出す。
            let is_whole = (1..).zip(&same).all(|(number, (own, _))| **own == number);
            let is_set = is_set && (is_whole || !name.2);
            if is_set && same.len() <= MAX_DISCS {
                members = same.into_iter().map(|(_, disc)| disc).collect();
            } else {
                // 残りだけで、別の組を作らない。
                kept.insert(name);
            }
        }
        used.extend(&members);
        let others = members[1..].iter().copied().cloned().collect();
        sets.push((members[0], others));
    }

    sets.into_iter()
        .map(|(first, others)| {
            let mut files = GameFiles {
                first: first.clone(),
                others,
                inserted: 0,
            };
            let inserted = record(first).inserted;
            let inserted = inserted.and_then(|disc| files.position(&disc));
            files.insert(inserted.unwrap_or(0));
            files
        })
        .collect()
}

/// 「ゲーム (Disc 2)」のような名前を、何枚目かを除いた名前と、その番号に分ける。
fn numbered(stem: &str) -> Option<(String, u32)> {
    for (open, close) in [('(', ')'), ('[', ']'), ('（', '）')] {
        for (start, _) in stem.match_indices(open) {
            let (before, rest) = stem.split_at(start);
            let Some((inside, after)) = rest[open.len_utf8()..].split_once(close) else {
                continue;
            };
            let Some(number) = disc_number(inside) else {
                continue;
            };
            let name = format!("{} {}", before.trim_end(), after.trim_start());
            let name = name.trim();
            return (!name.is_empty()).then(|| (name.to_owned(), number));
        }
    }
    None
}

/// 型番 `stem` のディスクを、同じ組のものを見分ける名前と、何枚目かに分ける。
/// 1枚目の題名には、番号が無い。組の型番は続いているので、1枚目の型番を名前に入れて、同じ題名の別の版と分ける。
fn numbered_title(stem: &str, title: &str) -> Option<(String, u32)> {
    let (name, number) = numbered(title).unwrap_or_else(|| (title.to_owned(), 1));
    let digits: String = stem.chars().filter(char::is_ascii_digit).collect();
    let maker: String = stem.chars().filter(char::is_ascii_alphabetic).collect();
    let first = digits.parse::<u32>().ok()?.checked_sub(number)? + 1;
    Some((format!("{name} {maker} {first}"), number))
}

/// 「Disc 2」「Disc 2 of 3」「CD2」などの番号。
fn disc_number(text: &str) -> Option<u32> {
    let text = text.trim().to_lowercase();
    let rest = ["disc", "disk", "cd", "ディスク"]
        .into_iter()
        .find_map(|word| text.strip_prefix(word))?
        .trim_start();
    let end = rest.find(|letter: char| !letter.is_ascii_digit());
    let (number, rest) = rest.split_at(end.unwrap_or(rest.len()));
    let is_whole = rest.is_empty() || rest.starts_with(" of ");
    number.parse().ok().filter(|_| is_whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 組ごとに、名前を並べたもの。
    fn grouped(discs: &[&str], records: &[(&str, &[&str])]) -> Vec<Vec<String>> {
        let discs: Vec<_> = discs.iter().map(PathBuf::from).collect();
        let records: HashMap<_, _> = records
            .iter()
            .map(|(first, others)| {
                let others = Some(others.iter().map(PathBuf::from).collect());
                let record = SetRecord {
                    others,
                    inserted: None,
                };
                (PathBuf::from(first), record)
            })
            .collect();
        let record = |disc: &Path| records.get(disc).cloned().unwrap_or_default();
        let sets = group(&discs, record, title);
        let count: usize = sets.iter().map(GameFiles::count).sum();
        assert_eq!(count, discs.len());
        let mut sets: Vec<Vec<_>> = sets
            .iter()
            .map(|set| {
                set.iter()
                    .map(|disc| disc.to_string_lossy().into_owned())
                    .collect()
            })
            .collect();
        sets.sort();
        sets
    }

    /// 型番だけの名前の題名。
    fn title(disc: &Path) -> Option<String> {
        let title = match stem(disc).as_str() {
            "SLPS-00101" | "SLPM-00901" => "F",
            "SLPS-00102" | "SLPM-00902" => "F（ディスク2）",
            "SLPS_001.03" => "F（ディスク3）",
            "SLPS-00200" => "H",
            _ => return None,
        };
        Some(title.to_owned())
    }

    #[test]
    fn discs_named_by_serial_are_grouped_by_their_titles() {
        for (discs, expected) in [
            (
                &[
                    "SLPS-00102.cue",
                    "SLPS-00200.cue",
                    "SLPS_001.03.cue",
                    "SLPS-00101.cue",
                ][..],
                vec![
                    vec!["SLPS-00101.cue", "SLPS-00102.cue", "SLPS_001.03.cue"],
                    vec!["SLPS-00200.cue"],
                ],
            ),
            // 同じ題名の別の版とは、混ぜない。
            (
                &[
                    "SLPM-00901.cue",
                    "SLPM-00902.cue",
                    "SLPS-00101.cue",
                    "SLPS-00102.cue",
                ],
                vec![
                    vec!["SLPM-00901.cue", "SLPM-00902.cue"],
                    vec!["SLPS-00101.cue", "SLPS-00102.cue"],
                ],
            ),
            // ほかのフォルダのものとは、混ぜない。
            (
                &["a/SLPS-00101.cue", "b/SLPS-00102.cue"],
                vec![vec!["a/SLPS-00101.cue"], vec!["b/SLPS-00102.cue"]],
            ),
            // 途中が無ければ、番号がずれて見えるので、まとめない。
            (
                &["SLPS-00101.cue", "SLPS_001.03.cue"],
                vec![vec!["SLPS-00101.cue"], vec!["SLPS_001.03.cue"]],
            ),
            (
                &["SLPS-00102.cue", "SLPS_001.03.cue"],
                vec![vec!["SLPS-00102.cue"], vec!["SLPS_001.03.cue"]],
            ),
        ] {
            assert_eq!(grouped(discs, &[]), expected);
        }
        // 自分で外したものは、まとめ直さない。
        let discs = ["SLPS-00101.cue", "SLPS-00102.cue"];
        assert_eq!(grouped(&discs, &[(discs[0], &[])]).len(), 2);
    }

    #[test]
    fn disc_numbers_are_found_in_names() {
        for (name, expected) in [
            ("ゲーム (Disc 1)", Some(("ゲーム", 1))),
            (
                "Game (Japan) (Disc 2) (Rev 1)",
                Some(("Game (Japan) (Rev 1)", 2)),
            ),
            ("Game [CD3]", Some(("Game", 3))),
            ("Game (disk 2 of 4)", Some(("Game", 2))),
            ("ゲーム（ディスク2）", Some(("ゲーム", 2))),
            ("(Disc 1)", None),
            ("Game (Discovery 1)", None),
            ("Game (Disc)", None),
            ("Game (Disc 1", None),
            ("Game 2", None),
            ("SLPS-00001", None),
        ] {
            let found = numbered(name);
            let found = found
                .as_ref()
                .map(|(name, number)| (name.as_str(), *number));
            assert_eq!(found, expected, "{name}");
        }
    }

    #[test]
    fn numbered_discs_are_grouped_by_themselves() {
        let discs = [
            "a/G (Disc 2).cue",
            "a/G (Disc 1).cue",
            "a/g (disc 10).cue",
            "b/G (Disc 1).cue",
            "a/G.cue",
        ];
        assert_eq!(
            grouped(&discs, &[]),
            [
                vec!["a/G (Disc 1).cue", "a/G (Disc 2).cue", "a/g (disc 10).cue"],
                vec!["a/G.cue"],
                vec!["b/G (Disc 1).cue"],
            ]
        );
    }

    #[test]
    fn unclear_discs_are_not_grouped() {
        // 1枚目が2つあるときは、どちらの組か分からない。どの順に並んでいても同じ。
        let [one, other, two] = ["G (Disc 1).cue", "G [Disc 1].cue", "G (Disc 2).cue"];
        for discs in [[one, other, two], [one, two, other], [two, other, one]] {
            assert_eq!(grouped(&discs, &[]).len(), 3, "{discs:?}");
        }
        let discs: Vec<_> = (1..=MAX_DISCS + 1)
            .map(|disc| format!("G (Disc {disc}).cue"))
            .collect();
        let discs: Vec<_> = discs.iter().map(String::as_str).collect();
        assert_eq!(grouped(&discs[..MAX_DISCS], &[]).len(), 1);
        assert_eq!(grouped(&discs, &[]).len(), discs.len());
    }

    #[test]
    fn chosen_discs_come_before_names() {
        let discs = [
            "G (Disc 1).cue",
            "G (Disc 2).cue",
            "G (Disc 3).cue",
            "X.cue",
        ];
        let [one, two, three, x] = discs;
        for (records, expected) in [
            // はずした2枚目は、残りとまとめ直さない。
            (
                &[(one, &[three][..])][..],
                vec![vec![one, three], vec![two], vec![x]],
            ),
            (
                &[(one, &[][..])],
                vec![vec![one], vec![two], vec![three], vec![x]],
            ),
            // 選んだ順に並べる。
            (&[(x, &[three, one])], vec![vec![two], vec![x, three, one]]),
            // 無いファイルは、とばす。
            (&[(x, &["Y.cue"])], vec![vec![one, two, three], vec![x]]),
            // 自分の組を持つディスクも、ほかの組に入れられる。
            (
                &[(one, &[]), (x, &[one])],
                vec![vec![two], vec![three], vec![x, one]],
            ),
            (
                &[(one, &["Y.cue"]), (x, &[one])],
                vec![vec![two], vec![three], vec![x, one]],
            ),
        ] {
            assert_eq!(grouped(&discs, records), expected);
        }
    }

    #[test]
    fn the_last_disc_stays_inserted() {
        let discs = ["G (Disc 1).cue", "G (Disc 2).cue"].map(PathBuf::from);
        for (inserted, expected) in [(None, 0), (Some(1), 1)] {
            let record = SetRecord {
                others: None,
                inserted: inserted.map(|index: usize| discs[index].clone()),
            };
            let sets = group(&discs, |_| record.clone(), |_| None);
            assert_eq!(sets[0].inserted(), expected);
            assert_eq!(sets[0].name(), "G");
        }
        // 入れていたディスクが無くなったら、1枚目にする。
        let record = SetRecord {
            others: Some(Vec::new()),
            inserted: Some(discs[1].clone()),
        };
        let sets = group(&discs, |_| record.clone(), |_| None);
        assert_eq!((sets[0].inserted(), sets[0].count()), (0, 1));
        assert_eq!(sets[0].name(), "G (Disc 1)");
    }
}
