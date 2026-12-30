//! ラベルに貼る、自分で選んだ画像と、自分で選んだゲームの画面。
//! 元の画像を動かしても消えないよう、縮めた写しを持つ。

use std::io;
use std::path::Path;

use cartbox_core_api::Frame;
use cartbox_library::write_with_folder;
use cartbox_text::text;
use eframe::egui::{Rect, Vec2, vec2};
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageReader};

use crate::labels;

/// 写しの、長いほうの辺の長さ。
const SIZE: u32 = 512;

/// `source` の画像の写しを、`to` に作る。
pub fn store(source: &Path, to: &Path) -> Result<(), String> {
    let picture = read(source)
        .or_else(|| convert(source))
        .ok_or(text!("cover.unreadable"))?;
    let picture = if picture.width().max(picture.height()) > SIZE {
        picture.resize(SIZE, SIZE, FilterType::Triangle)
    } else {
        picture
    };
    let picture = picture.into_rgba8();
    write(picture.width(), picture.height(), &picture, to)
}

/// ゲームの画面のうち、`range` の範囲を `to` に残す。
pub fn store_screen(frame: Frame<'_>, range: Rect, to: &Path) -> Result<(), String> {
    let cut = |from: f32, length: f32, size: usize| {
        let length = (length.round() as usize).clamp(1, size);
        let from = (from.round() as usize).min(size - length);
        from..from + length
    };
    let columns = cut(range.left(), range.width(), frame.width);
    let rows = cut(range.top(), range.height(), frame.height);
    let lines = frame.pixels.chunks_exact(4 * frame.width);
    let lines = lines.skip(rows.start).take(rows.len());
    let pixels: Vec<u8> = lines
        .flat_map(|line| &line[4 * columns.start..4 * columns.end])
        .copied()
        .collect();
    write(columns.len() as u32, rows.len() as u32, &pixels, to)
}

/// `pixels` は RGBA。
fn write(width: u32, height: u32, pixels: &[u8], to: &Path) -> Result<(), String> {
    labels::encode(width, height, pixels)
        .and_then(|data| write_with_folder(to, &data))
        .map_err(|error| text!("cover.not_saved", error = error))
}

/// `screen` に入る、縦横の比が `ratio` の、一番大きい四角。
pub fn widest(screen: Vec2, ratio: f32) -> Vec2 {
    let width = screen.x.min(screen.y * ratio);
    vec2(width, width / ratio)
}

/// ゲームの画面を、縦横の比 `ratio` のラベルに全部入るよう、まわりを足したもの。
pub struct Extended {
    pub width: usize,
    pub height: usize,
    pixels: Vec<u8>,
}

impl Extended {
    /// 1色だけの画面では、作れない。
    pub fn new(frame: Frame<'_>, ratio: f32) -> Result<Self, String> {
        // 暗転の途中などに押したもの。
        if labels::is_blank(frame) {
            return Err(text!("cover.blank").to_owned());
        }
        let stretched = labels::stretched(frame);
        let frame = stretched.as_ref().map_or(frame, labels::frame);
        let screen = vec2(frame.width as f32, frame.height as f32);
        // わずかな違いなら、足さずに切る。
        let longer = |length: f32, needed: f32| {
            let is_close = needed < length * 1.02;
            if is_close { length } else { needed.round() }
        };
        let width = longer(screen.x, screen.y * ratio) as usize;
        let height = longer(screen.y, screen.x / ratio) as usize;
        let left = (width - frame.width) / 2;
        let top = (height - frame.height) / 2;
        let pixels = (0..width * height).flat_map(|index| {
            let (x, y) = (index % width, index / width);
            let [r, g, b] = color_near(frame, [x, y], [left, top]);
            [r, g, b, 255]
        });
        Ok(Self {
            width,
            height,
            pixels: pixels.collect(),
        })
    }

    pub fn frame(&self) -> Frame<'_> {
        Frame::square(self.width, self.height, &self.pixels)
    }
}

/// `corner` に画面を置いたときの、`at` の色。
/// 画面の外では、一番近い端の色にする。離れるほど、広い範囲の平均にして、ぼかす。
/// 横じまなどがまっすぐ続いて見えるよう、端に沿った向きには、少しだけ広げる。
fn color_near(frame: Frame<'_>, at: [usize; 2], corner: [usize; 2]) -> [u8; 3] {
    let size = [frame.width, frame.height];
    let near = [0, 1].map(|axis| at[axis].saturating_sub(corner[axis]).min(size[axis] - 1));
    let away = [0, 1].map(|axis| at[axis].abs_diff(near[axis] + corner[axis]));
    let [columns, rows] = [0, 1].map(|axis| {
        let reach = away[axis] / 2 + away[1 - axis] / 8;
        near[axis].saturating_sub(reach)..(near[axis] + reach + 1).min(size[axis])
    });
    let count = (columns.len() * rows.len()) as u32;
    let mut sum = [0; 3];
    for row in rows {
        let line = &frame.pixels[4 * row * frame.width..];
        for pixel in line[4 * columns.start..4 * columns.end].chunks_exact(4) {
            for (sum, channel) in sum.iter_mut().zip(pixel) {
                *sum += u32::from(*channel);
            }
        }
    }
    sum.map(|sum| (sum / count) as u8)
}

/// 無いときも、消せたことにする。
pub fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(text!("cover.not_removed", error = error))
        }
        _ => Ok(()),
    }
}

/// 写真に付いている、上の向きの印にも合わせる。
fn read(path: &Path) -> Option<DynamicImage> {
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    Some(picture)
}

/// iPhone の写真（HEIC）などは、macOS に JPEG へ直してもらう。
#[cfg(target_os = "macos")]
fn convert(source: &Path) -> Option<DynamicImage> {
    use std::process::{Command, Stdio};

    let name = format!("cartbox-{}.jpg", std::process::id());
    let copy = std::env::temp_dir().join(name);
    let status = Command::new("/usr/bin/sips")
        .args(["-s", "format", "jpeg", "-Z", "2048"])
        .arg(source)
        .arg("--out")
        .arg(&copy)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let picture = status.ok()?.success().then(|| read(&copy)).flatten();
    let _ = std::fs::remove_file(&copy);
    picture
}

#[cfg(not(target_os = "macos"))]
fn convert(_: &Path) -> Option<DynamicImage> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;
    use eframe::egui::pos2;
    use image::{Rgb, RgbImage};
    use std::fs;

    /// 左が赤、右が青の、横長の画像。
    fn picture() -> RgbImage {
        RgbImage::from_fn(1000, 500, |x, _| {
            Rgb(if x < 500 { [200, 0, 0] } else { [0, 0, 200] })
        })
    }

    #[test]
    fn pictures_are_kept_as_small_copies() {
        let folder = TestFolder::new();
        let to = folder.path().join("covers/gb/a.png");
        for name in ["a.png", "a.jpg"] {
            let source = folder.path().join(name);
            picture().save(&source).unwrap();
            store(&source, &to).unwrap();
            fs::remove_file(&source).unwrap();
            let copy = labels::load(&to).unwrap();
            assert_eq!(copy.size, [512, 256], "{name}");
            let [left, right] = [copy.pixels[0], copy.pixels[511]];
            assert!(left.r() > 150 && left.b() < 50, "{name}");
            assert!(right.b() > 150 && right.r() < 50, "{name}");
        }
        remove(&to).unwrap();
        assert!(!to.exists());
        remove(&to).unwrap();
    }

    /// iPhone の写真の形。
    #[cfg(target_os = "macos")]
    #[test]
    fn heic_photos_can_be_used() {
        let folder = TestFolder::new();
        let [png, heic, to] = ["a.png", "a.heic", "b.png"].map(|name| folder.path().join(name));
        picture().save(&png).unwrap();
        let mut sips = std::process::Command::new("/usr/bin/sips");
        sips.args(["-s", "format", "heic"]).arg(&png);
        let output = sips.arg("--out").arg(&heic).output().unwrap();
        assert!(output.status.success());
        assert!(read(&heic).is_none());
        store(&heic, &to).unwrap();
        assert_eq!(labels::load(&to).unwrap().size, [512, 256]);
    }

    #[test]
    fn the_whole_screen_fits_with_blurred_sides() {
        // 左半分が赤、右半分が青で、上の1段だけ白い画面。
        let pixels: Vec<u8> = (0..20 * 10)
            .flat_map(|index| match (index / 20, index % 20) {
                (0, _) => [255, 255, 255, 255],
                (_, 0..10) => [200, 0, 0, 255],
                _ => [0, 0, 200, 255],
            })
            .collect();
        let frame = Frame::square(20, 10, &pixels);
        let wide = Extended::new(frame, 4.0).unwrap();
        assert_eq!((wide.width, wide.height), (40, 10));
        let pixel = |x: usize, y: usize| &wide.frame().pixels[4 * (y * 40 + x)..][..4];
        // 画面はそのまま、まん中に入る。
        for (x, y) in [(0, 0), (9, 5), (19, 9)] {
            assert_eq!(pixel(x + 10, y), &pixels[4 * (y * 20 + x)..][..4]);
        }
        // 端のすぐ外は同じ色で、離れるとぼける。
        assert_eq!((pixel(9, 5), pixel(30, 5)), (pixel(10, 5), pixel(29, 5)));
        assert_eq!(pixel(9, 1), [200, 0, 0, 255]);
        assert!(pixel(0, 1)[1] > 20 && pixel(0, 1)[1] < 200);

        // 縦に長いラベルでは、上下に足す。ほとんど同じ形なら、足さない。
        let tall = Extended::new(frame, 1.0).unwrap();
        assert_eq!((tall.width, tall.height), (20, 20));
        let same = Extended::new(frame, 2.02).unwrap();
        assert_eq!((same.width, same.height), (20, 10));
        // ドットが縦に長い画面は、見える形に広げてから足す。
        let narrow = Frame {
            shown_size: (20.0, 20.0),
            ..frame
        };
        for (ratio, size) in [(1.0, (20, 20)), (2.0, (40, 20))] {
            let extended = Extended::new(narrow, ratio).unwrap();
            assert_eq!((extended.width, extended.height), size);
        }
        let blank = [9, 9, 9, 255].repeat(200);
        let blank = Frame {
            pixels: &blank,
            ..frame
        };
        assert!(Extended::new(blank, 1.0).is_err());
    }

    #[test]
    fn a_part_of_the_screen_can_be_kept() {
        let folder = TestFolder::new();
        let to = folder.path().join("a.png");
        let pixels: Vec<u8> = (0..20)
            .flat_map(|row| [row, 0, 0, 255].repeat(10))
            .collect();
        let frame = Frame::square(10, 20, &pixels);
        // 端数は、近いドットに合わせる。
        let range = Rect::from_min_size(pos2(2.4, 6.6), vec2(5.2, 5.2));
        store_screen(frame, range, &to).unwrap();
        let label = labels::load(&to).unwrap();
        assert_eq!((label.size, label.pixels[0].r()), ([5, 5], 7));
    }

    #[test]
    fn other_files_leave_the_copy_as_it_is() {
        let folder = TestFolder::new();
        let to = folder.path().join("a.png");
        fs::write(&to, "前の写し").unwrap();
        let source = folder.path().join("a.txt");
        fs::write(&source, "画像ではない").unwrap();
        assert!(store(&source, &to).is_err());
        assert!(store(&folder.path().join("無い.png"), &to).is_err());
        assert_eq!(fs::read_to_string(&to).unwrap(), "前の写し");
    }
}
