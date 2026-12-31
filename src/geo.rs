//! Geolocation of a file: where it was taken, in decimal degrees.
//!
//! Sources, in the order they are tried:
//! - EXIF GPS IFD (degrees, minutes, seconds with N/S and E/W refs). Used by JPEG,
//!   TIFF, PNG `eXIf`, WebP, HEIC and AVIF. Read through `kamadak-exif`.
//! - XMP `exif:GPSLatitude` / `exif:GPSLongitude`, in `DDD,MM.mmmR`, `DDD,MM,SSR`
//!   or signed decimal form. Found inside JPEG, PNG and HEIF metadata.
//! - QuickTime / ISO 6709 location strings (`+52.5200+013.4050+034.000/`), from
//!   `com.apple.quicktime.location.ISO6709`, `location` or `©xyz`. Read through
//!   `ffprobe` for MOV, MP4, 3GP, MKV and WebM.
//!
//! Files without any of these have no location and are left off the map.

use crate::cache;
use crate::media::MediaItem;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const HEAD_BYTES: u64 = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

impl LatLon {
    /// A real position: inside the globe, and not the null island (0, 0) that
    /// cameras write when they have no fix.
    pub fn new(lat: f64, lon: f64) -> Option<Self> {
        let ok = lat.is_finite()
            && lon.is_finite()
            && (-90.0..=90.0).contains(&lat)
            && (-180.0..=180.0).contains(&lon)
            && !(lat == 0.0 && lon == 0.0);
        ok.then_some(Self { lat, lon })
    }
}

/// Where the file was taken, if its metadata says so.
pub fn read(path: &Path, is_video: bool) -> Option<LatLon> {
    if is_video {
        return video_location(path);
    }
    let from_exif = exif_location(path);
    from_exif.or_else(|| {
        let head = read_head(path)?;
        xmp_location(&head)
    })
}

fn read_head(path: &Path) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    File::open(path)
        .ok()?
        .take(HEAD_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

// ---------- EXIF GPS IFD ----------

fn exif_location(path: &Path) -> Option<LatLon> {
    let file = File::open(path).ok()?;
    let exif = exif::Reader::new()
        .read_from_container(&mut BufReader::new(file))
        .ok()?;
    let lat = dms_field(&exif, exif::Tag::GPSLatitude, exif::Tag::GPSLatitudeRef)?;
    let lon = dms_field(&exif, exif::Tag::GPSLongitude, exif::Tag::GPSLongitudeRef)?;
    LatLon::new(lat, lon)
}

fn dms_field(exif: &exif::Exif, value: exif::Tag, reference: exif::Tag) -> Option<f64> {
    let field = exif.get_field(value, exif::In::PRIMARY)?;
    let exif::Value::Rational(parts) = &field.value else {
        return None;
    };
    let [d, m, s, ..] = parts.as_slice() else {
        return None;
    };
    if d.denom == 0 || m.denom == 0 || s.denom == 0 {
        return None;
    }
    let degrees = d.to_f64() + m.to_f64() / 60.0 + s.to_f64() / 3600.0;
    let r = exif.get_field(reference, exif::In::PRIMARY)?;
    let exif::Value::Ascii(text) = &r.value else {
        return None;
    };
    let letter = text.first()?.first()?.to_ascii_uppercase();
    match letter {
        b'N' | b'E' => Some(degrees),
        b'S' | b'W' => Some(-degrees),
        _ => None,
    }
}

// ---------- XMP ----------

fn xmp_location(head: &[u8]) -> Option<LatLon> {
    let lat = xmp_value(head, b"exif:GPSLatitude").and_then(parse_xmp_coord)?;
    let lon = xmp_value(head, b"exif:GPSLongitude").and_then(parse_xmp_coord)?;
    LatLon::new(lat, lon)
}

/// Value of an XMP property, in attribute or element form. Same scan as the date reader.
fn xmp_value<'a>(head: &'a [u8], key: &[u8]) -> Option<&'a str> {
    let at = head.windows(key.len()).position(|w| w == key)? + key.len();
    let rest = &head[at..];
    let start = rest
        .iter()
        .position(|c| !matches!(c, b'=' | b'"' | b'\'' | b'>' | b' ' | b'\t' | b'\r' | b'\n'))?;
    let len = rest[start..]
        .iter()
        .position(|c| matches!(c, b'"' | b'\'' | b'<'))
        .unwrap_or(rest.len() - start)
        .min(64);
    std::str::from_utf8(&rest[start..start + len]).ok()
}

/// Parses one XMP coordinate. Accepts `DDD,MM.mmmR`, `DDD,MM,SSR` and signed decimal
/// (`-33.8688`, optionally with a trailing N/S/E/W).
pub fn parse_xmp_coord(text: &str) -> Option<f64> {
    let t = text.trim();
    let (body, sign) = match t.chars().last()?.to_ascii_uppercase() {
        'N' | 'E' => (&t[..t.len() - 1], 1.0),
        'S' | 'W' => (&t[..t.len() - 1], -1.0),
        _ => (t, 1.0),
    };
    let body = body.trim();
    if body.contains(',') {
        let mut parts = body.split(',');
        let deg: f64 = parts.next()?.trim().parse().ok()?;
        let min: f64 = parts.next()?.trim().parse().ok()?;
        let sec: f64 = match parts.next() {
            Some(s) => s.trim().parse().ok()?,
            None => 0.0,
        };
        if parts.next().is_some() {
            return None;
        }
        // A negative degree part is a signed coordinate; keep the sign on the whole value.
        let magnitude = deg.abs() + min / 60.0 + sec / 3600.0;
        let signed = if deg < 0.0 { -magnitude } else { magnitude };
        return Some(signed * sign);
    }
    body.parse::<f64>().ok().map(|v| v * sign)
}

// ---------- ISO 6709 (QuickTime, Matroska via ffprobe) ----------

/// Parses `±DD.DDDD±DDD.DDDD[±AAA.AAA]/`. Altitude is ignored.
pub fn parse_iso6709(text: &str) -> Option<LatLon> {
    let t = text.trim().trim_end_matches('/');
    let bytes = t.as_bytes();
    // The first sign starts latitude; the next sign starts longitude.
    if bytes.first().is_none_or(|b| *b != b'+' && *b != b'-') {
        return None;
    }
    let second = (1..bytes.len()).find(|&i| bytes[i] == b'+' || bytes[i] == b'-')?;
    let lat: f64 = t[..second].parse().ok()?;
    let rest = &t[second..];
    let end = (1..rest.len())
        .find(|&i| rest.as_bytes()[i] == b'+' || rest.as_bytes()[i] == b'-')
        .unwrap_or(rest.len());
    let lon: f64 = rest[..end].parse().ok()?;
    LatLon::new(lat, lon)
}

fn video_location(path: &Path) -> Option<LatLon> {
    let out = Command::new(crate::tools::program("ffprobe"))
        .args([
            "-v",
            "error",
            "-show_entries",
            "format_tags:stream_tags",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            let key = key.trim_start_matches("TAG:").to_ascii_lowercase();
            let is_location =
                key.contains("location") || key.contains("gps") || key.ends_with("xyz");
            if is_location {
                parse_iso6709(value)
            } else {
                None
            }
        })
}

// ---------- library-wide cache ----------

/// Progress of a location read, shared with the UI while it runs.
#[derive(Default)]
pub struct Progress {
    pub done: std::sync::atomic::AtomicUsize,
    pub total: std::sync::atomic::AtomicUsize,
}

/// Saved results are rewritten this often while reading, so an interrupted read keeps its work.
const FLUSH_EVERY: usize = 300;

/// Locations for every library item. Files whose cached entry still matches (path,
/// mtime, size) are not read again. The rest are read on all cores, and the cache
/// is saved every `FLUSH_EVERY` files and at the end.
pub fn locations(items: &[MediaItem], progress: &Progress) -> Vec<(PathBuf, LatLon)> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    let path = cache::root().join("geo.tsv");
    let mut known: std::collections::HashMap<PathBuf, (i64, u64, Option<LatLon>)> =
        std::collections::HashMap::new();
    if let Ok(text) = std::fs::read_to_string(&path) {
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() != 5 {
                continue;
            }
            let (Ok(mtime), Ok(size)) = (parts[1].parse::<i64>(), parts[2].parse::<u64>()) else {
                continue;
            };
            let pos = match (parts[3].parse::<f64>(), parts[4].parse::<f64>()) {
                (Ok(lat), Ok(lon)) => LatLon::new(lat, lon),
                _ => None,
            };
            known.insert(PathBuf::from(parts[0]), (mtime, size, pos));
        }
    }

    progress.total.store(items.len(), Ordering::Relaxed);
    progress.done.store(0, Ordering::Relaxed);

    let line_for = |item: &MediaItem, pos: Option<LatLon>| {
        format!(
            "{}\t{}\t{}\t{}\t{}\n",
            item.path.display(),
            item.mtime,
            item.size,
            pos.map(|p| p.lat.to_string()).unwrap_or_default(),
            pos.map(|p| p.lon.to_string()).unwrap_or_default(),
        )
    };

    // Cache hits are answered at once. Everything else goes to the worker pool.
    let mut lines: Vec<String> = Vec::with_capacity(items.len());
    let mut out: Vec<(PathBuf, LatLon)> = Vec::new();
    let mut todo: Vec<&MediaItem> = Vec::new();
    for item in items {
        match known.get(&item.path) {
            Some((mtime, size, pos)) if *mtime == item.mtime && *size == item.size => {
                lines.push(line_for(item, *pos));
                if let Some(p) = pos {
                    out.push((item.path.clone(), *p));
                }
                progress.done.fetch_add(1, Ordering::Relaxed);
            }
            _ => todo.push(item),
        }
    }

    let results: Mutex<(Vec<String>, Vec<(PathBuf, LatLon)>)> = Mutex::new((lines, out));
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = todo.get(i) else {
                    break;
                };
                let pos = read(&item.path, item.is_video);
                let finished = progress.done.fetch_add(1, Ordering::Relaxed) + 1;
                let mut guard = results.lock().unwrap_or_else(|e| e.into_inner());
                guard.0.push(line_for(item, pos));
                if let Some(p) = pos {
                    guard.1.push((item.path.clone(), p));
                }
                if finished % FLUSH_EVERY == 0 {
                    save_lines(&path, &guard.0);
                }
            });
        }
    });

    let (lines, out) = results.into_inner().unwrap_or_else(|e| e.into_inner());
    save_lines(&path, &lines);
    out
}

/// Writes the cache file. Failures are ignored: the cache is only an optimisation.
fn save_lines(path: &Path, lines: &[String]) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, lines.concat());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmp_dms_and_decimal_forms() {
        let v = parse_xmp_coord("52,31.2N").unwrap();
        assert!((v - (52.0 + 31.2 / 60.0)).abs() < 1e-9);
        let v = parse_xmp_coord("13,24,30.5E").unwrap();
        assert!((v - (13.0 + 24.0 / 60.0 + 30.5 / 3600.0)).abs() < 1e-9);
        assert!((parse_xmp_coord("33,52.128S").unwrap() + (33.0 + 52.128 / 60.0)).abs() < 1e-9);
        assert!((parse_xmp_coord("-33.8688").unwrap() + 33.8688).abs() < 1e-9);
        assert!((parse_xmp_coord("151.2093W").unwrap() + 151.2093).abs() < 1e-9);
        assert!(parse_xmp_coord("garbage").is_none());
    }

    #[test]
    fn iso6709_apple_and_plain_forms() {
        let p = parse_iso6709("+52.5200+013.4050+034.000/").unwrap();
        assert!((p.lat - 52.52).abs() < 1e-9 && (p.lon - 13.405).abs() < 1e-9);
        let p = parse_iso6709("-33.8688+151.2093/").unwrap();
        assert!((p.lat + 33.8688).abs() < 1e-9 && (p.lon - 151.2093).abs() < 1e-9);
        let p = parse_iso6709("+27.5916+086.5640+8850/").unwrap();
        assert!((p.lon - 86.564).abs() < 1e-9);
        assert!(parse_iso6709("52.5200").is_none());
    }

    #[test]
    fn null_island_and_out_of_range_are_rejected() {
        assert!(LatLon::new(0.0, 0.0).is_none());
        assert!(LatLon::new(91.0, 10.0).is_none());
        assert!(LatLon::new(10.0, 181.0).is_none());
        assert!(LatLon::new(52.5, 13.4).is_some());
    }
}
