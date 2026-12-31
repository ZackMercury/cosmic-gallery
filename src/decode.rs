//! Pixel decoding for gallery tiles.
//!
//! Each tile is a square. Its side is `min(width, height)` of the source, so
//! the image is center-cropped and nothing sticks out. Two resolutions:
//! - **tiny** (`TINY_SIZE` px square): cached on disk; shown first, and kept
//!   in memory for the tiles around the viewport.
//! - **full**: the square at source resolution (capped at `FULL_MAX_SIDE`
//!   so a huge panorama can't exceed GPU texture limits). Decoded only for
//!   tiles inside the viewport.
//!
//! All functions here are CPU-bound. Call them from `spawn_blocking`.

use crate::cache;
use crate::heif;
use crate::media::MediaItem;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, RgbaImage};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// Edge of the cached preview.
pub const TINY_SIZE: u32 = 50;
/// Largest square side kept at full resolution. Tiles are 200 logical pixels,
/// so 400 px is 2× for sharp rendering on HiDPI screens. Larger images are
/// downscaled before upload to the GPU, which is the main-thread cost of
/// scrolling.
pub const FULL_MAX_SIDE: u32 = 400;
/// Smallest shorter side handed to iced. Images whose shorter side is smaller
/// (for example the 50 px previews, or 1–64 px source icons) are enlarged to
/// this size first. iced's atlas misplaces tiles that are only a few dozen
/// pixels in size; the isolation repro was clean at 256.
pub const GPU_MIN_SIDE: u32 = 256;

/// Which pixels a load should produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LoadKind {
    /// Read the cached preview from disk. Never decodes the source.
    TinyCached,
    /// Preview from cache, or decode the source and write the cache.
    TinyDecode,
    /// Full-resolution square. Also yields the preview.
    Full,
}

/// Raw RGBA pixels, ready for `iced::widget::image::Handle::from_rgba`.
#[derive(Clone, Debug)]
pub struct Tile {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Tile {
    pub fn from_rgba(img: RgbaImage) -> Self {
        let (width, height) = img.dimensions();
        Self {
            width,
            height,
            rgba: img.into_raw(),
        }
    }

    pub fn to_rgba_image(&self) -> Option<RgbaImage> {
        RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
    }
}

/// Produces the requested tiles for one item. Returns `(tiny, full)`;
/// `(None, None)` means the item could not be decoded (or, for
/// `TinyCached`, is not cached yet).
pub fn load(item: &MediaItem, kind: LoadKind) -> (Option<Tile>, Option<Tile>) {
    let cache_file = cache::tiny_path(&item.path, item.mtime, item.size);
    match kind {
        LoadKind::TinyCached => (cache::read_tiny(&cache_file).map(for_gpu), None),
        LoadKind::TinyDecode => {
            if let Some(tiny) = cache::read_tiny(&cache_file) {
                return (Some(for_gpu(tiny)), None);
            }
            let Some(square) = decode_square(item) else {
                return (None, None);
            };
            let tiny = Tile::from_rgba(make_tiny(&square));
            cache::write_tiny(&cache_file, &tiny);
            (Some(for_gpu(tiny)), None)
        }
        LoadKind::Full => {
            let Some(square) = decode_square(item) else {
                return (None, None);
            };
            // The preview comes from the disk cache when present. It is only
            // derived from the source the first time.
            let tiny = match cache::read_tiny(&cache_file) {
                Some(tiny) => tiny,
                None => {
                    let tiny = Tile::from_rgba(make_tiny(&square));
                    cache::write_tiny(&cache_file, &tiny);
                    tiny
                }
            };
            (Some(for_gpu(tiny)), Some(for_gpu(Tile::from_rgba(square))))
        }
    }
}

/// The cached 50 px preview, if one exists. A small PNG read, so it's cheap
/// enough to run without a decode permit.
pub fn cached_preview(item: &MediaItem) -> Option<Tile> {
    let cache_file = cache::tiny_path(&item.path, item.mtime, item.size);
    cache::read_tiny(&cache_file).map(for_gpu)
}

/// Enlarges a square tile so its shorter side is at least `GPU_MIN_SIDE`.
/// The disk cache keeps the original size; only the in-memory copy changes.
fn for_gpu(tile: Tile) -> Tile {
    let short = tile.width.min(tile.height);
    if short == 0 || short >= GPU_MIN_SIDE {
        return tile;
    }
    let Some(img) = tile.to_rgba_image() else {
        return tile;
    };
    let scale = f64::from(GPU_MIN_SIDE) / f64::from(short);
    let width = (f64::from(tile.width) * scale).round() as u32;
    let height = (f64::from(tile.height) * scale).round() as u32;
    Tile::from_rgba(imageops::resize(&img, width, height, FilterType::Triangle))
}

/// Source pixels at full resolution, uncropped. Used for copy and conversion.
pub fn full_source(item: &MediaItem) -> Option<RgbaImage> {
    decode_full(item)
}

/// How `label_tile` fits a non-square image into the square model input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelFit {
    /// Center-crop to the largest square (Gemma).
    Crop,
    /// Keep the whole image, padded with white on the short sides (WD tagger).
    Pad,
}

/// Square tile for a search engine model. Decodes the source (or a video
/// frame), then crops or pads it to `side × side`. CPU-bound.
pub fn label_tile(item: &MediaItem, side: u32, fit: LabelFit) -> Option<Tile> {
    let img = decode_full(item)?;
    Some(Tile::from_rgba(fit_label(img, side, fit)))
}

fn fit_label(img: RgbaImage, side: u32, fit: LabelFit) -> RgbaImage {
    match fit {
        LabelFit::Crop => {
            let (w, h) = img.dimensions();
            let s = w.min(h);
            let crop = if w == h {
                img
            } else {
                imageops::crop_imm(&img, (w - s) / 2, (h - s) / 2, s, s).to_image()
            };
            imageops::resize(&crop, side, side, FilterType::Triangle)
        }
        LabelFit::Pad => {
            let (w, h) = img.dimensions();
            let largest = w.max(h).max(1);
            let scale = f64::from(side) / f64::from(largest);
            let nw = ((f64::from(w) * scale).round() as u32).max(1);
            let nh = ((f64::from(h) * scale).round() as u32).max(1);
            let resized = imageops::resize(&img, nw, nh, FilterType::CatmullRom);
            let mut canvas = RgbaImage::from_pixel(side, side, image::Rgba([255, 255, 255, 255]));
            let x = i64::from((side.saturating_sub(nw)) / 2);
            let y = i64::from((side.saturating_sub(nh)) / 2);
            imageops::overlay(&mut canvas, &resized, x, y);
            canvas
        }
    }
}

/// Tiles to label for one item. Images yield one tile. Videos yield one frame
/// unless `sampling` is `Some((seconds, max_frames))`, which samples a frame
/// at 0 s, `seconds`, `2 * seconds`, … up to `max_frames` frames.
pub fn label_tiles(
    item: &MediaItem,
    side: u32,
    fit: LabelFit,
    sampling: Option<(u32, u32)>,
) -> Vec<Tile> {
    if !item.is_video {
        return label_tile(item, side, fit).into_iter().collect();
    }
    let Some((secs, max_frames)) = sampling else {
        return label_tile(item, side, fit).into_iter().collect();
    };
    let interval = f64::from(secs.max(1));
    let limit = max_frames.max(1) as usize;
    let mut timestamps = Vec::new();
    match video_duration(&item.path) {
        Some(duration) if duration > 0.0 => {
            let mut t = 0.0;
            while t < duration && timestamps.len() < limit {
                timestamps.push(t);
                t += interval;
            }
        }
        _ => timestamps.push(0.0),
    }
    let mut tiles: Vec<Tile> = timestamps
        .into_iter()
        .filter_map(|ts| ffmpeg_frame_at(&item.path, ts))
        .map(|img| Tile::from_rgba(fit_label(img, side, fit)))
        .collect();
    if tiles.is_empty() {
        if let Some(tile) = label_tile(item, side, fit) {
            tiles.push(tile);
        }
    }
    tiles
}

fn video_duration(path: &Path) -> Option<f64> {
    let out = Command::new(crate::tools::program("ffprobe"))
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .ok()
}

/// One frame at `secs` seconds into the video, decoded to RGBA.
fn ffmpeg_frame_at(path: &Path, secs: f64) -> Option<RgbaImage> {
    let seek = format!("{secs:.2}");
    let out = Command::new(crate::tools::program("ffmpeg"))
        .args(["-hide_banner", "-loglevel", "error", "-ss", &seek, "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Png)
        .ok()
        .map(|img| img.to_rgba8())
}

fn decode_square(item: &MediaItem) -> Option<RgbaImage> {
    decode_full(item).map(square_fit)
}

fn decode_full(item: &MediaItem) -> Option<RgbaImage> {
    if item.is_video {
        return ffmpeg_frame(&item.path);
    }
    if is_heif_file(&item.path) {
        let bytes = fs::read(&item.path).ok()?;
        let (w, h, rgba) = heif::decode_rgba(&bytes)?;
        return RgbaImage::from_raw(w, h, rgba);
    }
    open_image(&item.path)
}

/// True when the file is a HEIF/HEIC/AVIF still, judged by its contents. Extensions
/// lie: phones often store JPEGs named `.HEIC`, which libheif rejects.
fn is_heif_file(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 12];
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    if file.read_exact(&mut head).is_err() {
        return false;
    }
    &head[4..8] == b"ftyp"
        && matches!(
            &head[8..12],
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"avif" | b"avis"
        )
}

/// Decodes with the `image` crate and applies the EXIF orientation tag, so
/// portrait camera JPEGs are upright.
fn open_image(path: &Path) -> Option<RgbaImage> {
    let mut decoder = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    Some(img.to_rgba8())
}

/// One frame ~1 s into the video, at native resolution. ffmpeg applies the
/// container's rotation metadata itself. Clips shorter than 1 s fall back to
/// the first frame.
fn ffmpeg_frame(path: &Path) -> Option<RgbaImage> {
    ffmpeg_png(path, &["-ss", "1"]).or_else(|| ffmpeg_png(path, &[]))
}

fn ffmpeg_png(path: &Path, seek: &[&str]) -> Option<RgbaImage> {
    let out = Command::new(crate::tools::program("ffmpeg"))
        .args(["-hide_banner", "-loglevel", "error"])
        .args(seek)
        .arg("-i")
        .arg(path)
        .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Png)
        .ok()
        .map(|img| img.to_rgba8())
}

/// Center-crops to a square of side `min(width, height)`, then caps the side
/// at `FULL_MAX_SIDE`.
pub fn square_fit(img: RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let side = w.min(h);
    let square = if w == h {
        img
    } else {
        imageops::crop_imm(&img, (w - side) / 2, (h - side) / 2, side, side).to_image()
    };
    if side > FULL_MAX_SIDE {
        imageops::resize(&square, FULL_MAX_SIDE, FULL_MAX_SIDE, FilterType::Triangle)
    } else {
        square
    }
}

/// Downscales a square to the preview size.
fn make_tiny(square: &RgbaImage) -> RgbaImage {
    imageops::resize(square, TINY_SIZE, TINY_SIZE, FilterType::Triangle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_fit_crops_to_min_side_centered() {
        let img = RgbaImage::from_pixel(300, 200, image::Rgba([1, 2, 3, 255]));
        let sq = square_fit(img);
        assert_eq!(sq.dimensions(), (200, 200));
    }

    #[test]
    fn square_fit_keeps_square_and_caps_side() {
        let sq = square_fit(RgbaImage::new(64, 64));
        assert_eq!(sq.dimensions(), (64, 64));
        let big = square_fit(RgbaImage::new(FULL_MAX_SIDE + 500, FULL_MAX_SIDE + 900));
        assert_eq!(big.dimensions(), (FULL_MAX_SIDE, FULL_MAX_SIDE));
    }
}
