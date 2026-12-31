//! カセットのラベル。最後に遊んだときの画面を、画像にして残す。

use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use cartbox_core_api::Frame;
use cartbox_library::write_with_folder;
use eframe::egui::ColorImage;
use image::imageops::{FilterType, resize};
use image::{ImageBuffer, Rgba, RgbaImage};

/// これより大きい画像は、自分で作ったものではない。
const MAX_SIZE: usize = 4096;

/// `game` のラベルの場所。
pub fn path(root: &Path, system: &str, game: &Path) -> PathBuf {
    root.join(id(system, game) + ".png")
}

/// `game` を見分ける名前。別のフォルダにある同じ名前のゲームと混ざらないよう、場所の番号を付ける。
pub fn id(system: &str, game: &Path) -> String {
    let stem = game.file_stem().unwrap_or_default().to_string_lossy();
    let number = number(game.as_os_str().as_encoded_bytes());
    format!("{system}/{stem} [{number:08x}]")
}

/// 名前や場所から決まる番号（FNV-1a）。アプリの版が変わっても、同じ値になる。
pub fn number(data: &[u8]) -> u32 {
    data.iter().fold(0x811C_9DC5, |number, byte| {
        (number ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

/// いまの画面を、残す画像にする。1色だけの画面は、暗転の途中などなので `None`。
pub fn picture(frame: Frame<'_>) -> io::Result<Option<Vec<u8>>> {
    if is_blank(frame) {
        return Ok(None);
    }
    let stretched = stretched(frame);
    let frame = stretched.as_ref().map_or(frame, self::frame);
    encode(frame.width as u32, frame.height as u32, frame.pixels).map(Some)
}

/// [`picture`] をラベルにする。`None` なら、遊んだ日だけを新しくする。
/// 前のラベルが無ければ、日付を残すために、空のファイルを作る。
pub fn save(path: &Path, picture: Option<&[u8]>) -> io::Result<()> {
    let Some(picture) = picture else {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let file = File::options().append(true).create(true).open(path)?;
        return file.set_modified(SystemTime::now());
    };
    write_with_folder(path, picture)
}

/// ドットが正方形でない画面を、見えるとおりの形に広げたもの。正方形なら `None`。
pub fn stretched(frame: Frame<'_>) -> Option<RgbaImage> {
    let (width, height) = frame.shown_size;
    let (across, down) = (frame.width as f32 / width, frame.height as f32 / height);
    if across == down {
        return None;
    }
    // 細かいほうの向きのドットを減らさない。
    let [width, height] = [width, height].map(|side| (side * across.max(down)).round() as u32);
    let (from_width, from_height) = (frame.width as u32, frame.height as u32);
    let image = ImageBuffer::<Rgba<u8>, _>::from_raw(from_width, from_height, frame.pixels)?;
    Some(resize(&image, width, height, FilterType::Triangle))
}

/// 正方形のドットの画面として扱う。
pub fn frame(image: &RgbaImage) -> Frame<'_> {
    Frame::square(image.width() as usize, image.height() as usize, image)
}

/// 1色だけの画面か。
pub fn is_blank(frame: Frame<'_>) -> bool {
    let first = &frame.pixels[..4];
    frame.pixels.chunks_exact(4).all(|pixel| pixel == first)
}

/// [`load`] で読める形にする。`pixels` は RGBA。
pub fn encode(width: u32, height: u32, pixels: &[u8]) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(pixels)?;
    Ok(data)
}

/// 最後に遊んだ時刻。遊んだことが無ければ `None`。
pub fn played_at(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

pub fn load(path: &Path) -> Option<ColorImage> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path).ok()?));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    let size = [info.width as usize, info.height as usize];
    if size.iter().any(|length| *length > MAX_SIZE) {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    (info.color_type == png::ColorType::Rgba)
        .then(|| ColorImage::from_rgba_unmultiplied(size, &pixels[..info.buffer_size()]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;
    use std::time::Duration;

    fn save(path: &Path, frame: Frame<'_>) -> io::Result<()> {
        super::save(path, picture(frame)?.as_deref())
    }

    #[test]
    fn pictures_are_kept_unless_blank() {
        let folder = TestFolder::new();
        let path = path(folder.path(), "gb", Path::new("/ゲーム/a.gb"));
        let frame = |pixels| Frame::square(2, 1, pixels);
        let blank = [9, 9, 9, 255, 9, 9, 9, 255];
        save(&path, frame(&blank)).unwrap();
        assert!(played_at(&path).is_some() && load(&path).is_none());

        let pixels = [1, 2, 3, 255, 4, 5, 6, 255];
        save(&path, frame(&pixels)).unwrap();
        assert!(played_at(&path).is_some());
        let image = load(&path).unwrap();
        assert_eq!(image.size, [2, 1]);
        assert_eq!(image, ColorImage::from_rgba_unmultiplied([2, 1], &pixels));

        // 1色の画面で終わっても、遊んだ日は新しくする。
        let old = SystemTime::now() - Duration::from_secs(86_400);
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(old).unwrap();
        drop(file);
        let before = fs::read(&path).unwrap();
        save(&path, frame(&blank)).unwrap();
        assert!(played_at(&path).unwrap() > old + Duration::from_secs(3_600));
        assert_eq!(fs::read(&path).unwrap(), before);

        fs::write(&path, "画像ではない").unwrap();
        assert!(load(&path).is_none());
    }

    #[test]
    fn games_with_the_same_name_have_their_own_labels() {
        let label = |game| path(Path::new("labels"), "gb", Path::new(game));
        assert_ne!(label("a/x.gb"), label("b/x.gb"));
        assert_eq!(label("a/x.gb"), label("a/x.gb"));
    }

    #[test]
    fn narrow_dots_are_stretched_to_the_shown_shape() {
        // 左が赤、右が青の、横に細かい画面。
        let pixels = [[200, 0, 0, 255], [0, 0, 200, 255]].map(|color| color.repeat(4));
        let pixels = pixels.concat().repeat(2);
        let frame = Frame {
            shown_size: (4.0, 2.0),
            ..Frame::square(8, 2, &pixels)
        };
        let image = stretched(frame).unwrap();
        assert_eq!(image.dimensions(), (8, 4));
        assert_eq!(image.get_pixel(0, 3).0, [200, 0, 0, 255]);
        assert_eq!(image.get_pixel(7, 0).0, [0, 0, 200, 255]);
        assert!(stretched(self::frame(&image)).is_none());

        let folder = TestFolder::new();
        let path = folder.path().join("a.png");
        save(&path, frame).unwrap();
        assert_eq!(load(&path).unwrap().size, [8, 4]);
    }
}
