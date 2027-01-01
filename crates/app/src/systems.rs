//! 対応している機種の一覧。機種を足すときは、ここに1行足す。

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use cartbox_core_api::{
    CartridgeShape, Core, Disc, HEADER_SIZE, Media, SECTOR_SIZE, System, SystemInfo,
};
use cartbox_library::{DiscImage, GamePlace, Places, Saves, content_number};
use cartbox_text::text;

use crate::sets::GameFiles;

static SYSTEMS: &[&dyn System] = &[&cartbox_gb::Gb, &cartbox_gba::Gba, &cartbox_ps1::Ps1];

/// ディスクの目次の拡張子。
const DISC_EXTENSION: &str = "cue";
/// ディスクを見分けるために読むセクター数。
const IDENTITY_SECTORS: u32 = 32;

/// 拡張子から機種を選び、ゲームとセーブを読み込む。`root` はゲームの置き場。
/// 組のディスクは、どれから始めても、1枚目のセーブを使う。
pub fn open(
    files: &GameFiles,
    root: Option<&Path>,
    places: &Places,
) -> Result<(Box<dyn Core>, Saves), String> {
    let system = find(files.first()).ok_or(text!("game.unknown_file"))?;
    let (mut core, number) = start(system, files)?;
    let game = GamePlace {
        system: system.info().id,
        root,
        file: files.first(),
    };
    let saves = Saves::open(core.as_mut(), places, game, &game.backup_folder(number));
    Ok((core, saves.map_err(|error| error.to_string())?))
}

/// セーブを読まずに、ゲームだけを読み込む。
pub fn load(files: &GameFiles) -> Result<Box<dyn Core>, String> {
    let system = find(files.first()).ok_or(text!("game.unknown_file"))?;
    Ok(start(system, files)?.0)
}

/// ゲームを読み込む。ほかのゲームと見分けるための中身の番号も返す。
fn start(system: &dyn System, files: &GameFiles) -> Result<(Box<dyn Core>, u32), String> {
    let (media, number) = read(files)?;
    let mut core = system.load(media, &[]).map_err(|error| error.to_string())?;
    if files.inserted() > 0 {
        // 1枚目が入って始まるので、替えてから電源を入れ直す。
        if !core.insert_disc(Some(files.inserted())) {
            return Err(text!("disc.not_swapped").to_owned());
        }
        core.reset();
    }
    Ok((core, number))
}

/// ゲームを読む。ほかのゲームと見分けるための中身の番号も返す。
fn read(files: &GameFiles) -> Result<(Media, u32), String> {
    let path = files.first();
    let is_disc = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(DISC_EXTENSION));
    if !is_disc {
        let data = fs::read(path).map_err(|error| text!("game.unreadable_file", error = error))?;
        let number = content_number(&data);
        return Ok((Media::Cartridge(data), number));
    }
    let open = |path| DiscImage::open(path).map_err(|error| error.to_string());
    let mut disc = open(path)?;
    // ディスクは大きいので、題名や作られた日時の入っている、始めのほうだけを使う。
    let mut identity = Vec::new();
    for lba in 0..IDENTITY_SECTORS {
        let mut sector = [0; SECTOR_SIZE];
        if disc.read_sector(lba, &mut sector).is_ok() {
            identity.extend(sector);
        }
    }
    let number = content_number(&identity);
    let mut discs: Vec<Box<dyn Disc>> = vec![Box::new(disc)];
    for (index, path) in files.others().iter().enumerate() {
        let disc = open(path).map_err(|error| {
            let number = index + 2;
            text!("disc.set_broken", error = error, number = number)
        })?;
        discs.push(Box::new(disc));
    }
    Ok((Media::Discs(discs), number))
}

/// 対応している機種の情報。一覧に並べる順。
pub fn all() -> impl Iterator<Item = &'static SystemInfo> {
    SYSTEMS.iter().map(|system| system.info())
}

/// ゲームのファイルの機種。対応していなければ `None`。
pub fn info(path: &Path) -> Option<&'static SystemInfo> {
    Some(find(path)?.info())
}

/// `path` のゲームのタイトル。`name` は、組のディスクの番号を除いた、ファイルの名前。
/// 英数字と半角の記号のほかの文字が入った名前は、自分で付けたものとみなし、そのまま使えるよう `None` にする。
pub fn title(path: &Path, name: &str) -> Option<&'static str> {
    let system = find(path)?;
    if !name.is_ascii() {
        return None;
    }
    let mut header = Vec::new();
    // 読めなくても、ファイルの名前は出せる。
    if system.info().cartridge_shape != CartridgeShape::Disc
        && let Ok(file) = File::open(path)
    {
        let _ = file.take(HEADER_SIZE as u64).read_to_end(&mut header);
    }
    system.title(name, &header)
}

fn find(path: &Path) -> Option<&'static dyn System> {
    let extension = path.extension()?.to_str()?.to_lowercase();
    SYSTEMS
        .iter()
        .copied()
        .find(|system| system.info().extensions.contains(&extension.as_str()))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use cartbox_core_api::Input;
    use cartbox_library::BackupPlace;
    use cartbox_test_support::TestFolder;
    use std::path::PathBuf;

    /// 起動するものが入っていないディスクを置く。
    pub fn put_disc(folder: &Path, name: &str) -> PathBuf {
        let mut image = vec![0; 40 * SECTOR_SIZE];
        image[16 * SECTOR_SIZE + 24..][..6].copy_from_slice(b"\x01CD001");
        fs::write(folder.join(format!("{name}.bin")), image).unwrap();
        let track = "TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n";
        let sheet = format!("FILE \"{name}.bin\" BINARY\n  {track}");
        let path = folder.join(format!("{name}.cue"));
        fs::write(&path, sheet).unwrap();
        path
    }

    #[test]
    fn finds_the_system_by_extension() {
        assert_eq!(find(Path::new("a/ゲーム.GB")).unwrap().info().id, "gb");
        assert_eq!(find(Path::new("a.gba")).unwrap().info().id, "gba");
        assert_eq!(find(Path::new("a.cue")).unwrap().info().id, "ps1");
        assert!(find(Path::new("a.txt")).is_none());
        assert!(find(Path::new("gb")).is_none());
    }

    /// `folder` の中の、セーブとバックアップの置き場。
    pub fn places(folder: &Path) -> Places {
        Places {
            saves: folder.join("data/saves"),
            backups: BackupPlace::new(folder.join("data/backups"), None),
            earlier_roots: Vec::new(),
        }
    }

    #[test]
    fn titles_come_from_the_system() {
        let title = |path| title(Path::new(path), "SLPS-02205");
        assert_eq!(title("SLPS-02205.cue"), Some("チョロQワンダフォー!"));
        assert_eq!(title("SLPS-02205.gb"), None);
        assert_eq!(title("SLPS-02205.txt"), None);
    }

    #[test]
    fn titles_of_cartridges_come_from_the_inside() {
        let folder = TestFolder::new();
        let path = folder.path().join("a.gba");
        let mut rom = vec![0; HEADER_SIZE + 1];
        rom[0xAC..0xB0].copy_from_slice(b"AXVJ");
        fs::write(&path, rom).unwrap();
        assert_eq!(title(&path, "a"), Some("ポケットモンスター ルビー"));
        // 自分で付けた名前は、変えない。
        assert_eq!(title(&path, "ルビー 2周目"), None);
        fs::write(&path, "").unwrap();
        assert_eq!(title(&path, "a"), None);
        assert_eq!(title(&folder.path().join("無い.gba"), "a"), None);
    }

    #[test]
    fn systems_tell_where_their_saves_are() {
        let folder = TestFolder::new();
        let disc = put_disc(folder.path(), "a");
        let (core, _) = open(&GameFiles::single(disc), None, &places(folder.path())).unwrap();
        let saves: Vec<_> = core.saves().iter().map(|save| save.id).collect();
        assert_eq!(saves, find(Path::new("a.cue")).unwrap().info().saves);
    }

    #[test]
    fn memory_cards_are_kept_apart_from_the_games() {
        let folder = TestFolder::new();
        let root = folder.path();
        for kind in ["games/PS1", "saves/PS1"] {
            fs::create_dir_all(root.join(kind)).unwrap();
        }
        let files = GameFiles::single(put_disc(&root.join("games/PS1"), "a"));
        // 使えない中身なので、読んだことが、失敗でわかる。
        fs::write(root.join("saves/PS1/a.memcard1.sav"), "1").unwrap();
        let places = places(root);
        let error = open(&files, Some(root), &places).err().unwrap();
        assert!(
            error.starts_with("Can't use the save “a.memcard1.sav”"),
            "{error}"
        );
        assert!(open(&files, None, &places).is_ok());
    }

    #[test]
    fn extensions_belong_to_one_system() {
        let mut extensions: Vec<_> = SYSTEMS
            .iter()
            .flat_map(|system| system.info().extensions)
            .collect();
        let count = extensions.len();
        extensions.sort();
        extensions.dedup();
        assert_eq!(extensions.len(), count);
    }

    #[test]
    fn discs_are_opened_from_the_sheet() {
        let folder = TestFolder::new();
        let path = put_disc(folder.path(), "a");
        let (mut core, _) = open(&GameFiles::single(path), None, &places(folder.path())).unwrap();
        core.run_frame(&Input::default());
        assert!(!core.frame().pixels.is_empty());
        assert!(!core.insert_disc(Some(1)));
    }

    #[test]
    fn every_disc_of_a_set_is_opened() {
        let folder = TestFolder::new();
        let discs = ["G (Disc 1)", "G (Disc 2)"].map(|name| put_disc(folder.path(), name));
        let sets = crate::sets::group(&discs, |_| Default::default(), |_| None);
        for inserted in [0, 1] {
            let mut files = sets[0].clone();
            files.insert(inserted);
            let (mut core, saves) = open(&files, None, &places(folder.path())).unwrap();
            core.run_frame(&Input::default());
            assert!(core.insert_disc(Some(1)) && !core.insert_disc(Some(2)));
            drop(saves);
        }
        fs::remove_file(&discs[1]).unwrap();
        let error = open(&sets[0], None, &places(folder.path())).err().unwrap();
        assert!(error.starts_with("Can't read “G (Disc 2).cue”"), "{error}");
        let advice = "\nRemove disc 2 in “Change look” to start with the rest";
        assert!(error.ends_with(advice), "{error}");
    }

    #[test]
    fn reports_why_a_file_cannot_be_opened() {
        let error = |path: &str| {
            let files = GameFiles::single(path.into());
            open(&files, None, &places(Path::new("無い")))
                .err()
                .unwrap()
        };
        assert_eq!(error("a.txt"), "This type of file isn't supported");
        assert!(error("/存在しない/a.gb").starts_with("Can't read the file"));
        assert!(error("/存在しない/a.cue").starts_with("Can't read “a.cue”"));
    }
}
