use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use exif::{In, Reader, Tag, Value};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, GrayImage, RgbImage};
use serde_json::{json, Value as Json};

const SCORE_MAX_SIDE: u32 = 3024;
const HASH_SIDE: u32 = 16;
const COLOR_GRID: u32 = 4;

pub fn handle(req: &Json) -> Json {
    let op = req.get("op").and_then(|v| v.as_str()).unwrap_or("");
    match op {
        "photo" => op_photo(req),
        "preview" => op_preview(req),
        "score" => op_score(req),
        "video_fast" => crate::video::op_video_fast(req),
        "video_analyze" => crate::video::op_video_analyze(req),
        _ => json!({"error": "unknown_op"}),
    }
}

pub fn preview(src: &str, dst: &str, max_px: i64, quality: i64) -> bool {
    op_preview(&json!({
        "path": src,
        "dst": dst,
        "max_px": max_px,
        "quality": quality
    }))
    .get("ok")
    .and_then(|v| v.as_bool())
    .unwrap_or(false)
        && Path::new(dst).exists()
}

fn op_photo(req: &Json) -> Json {
    let Some(path) = req.get("path").and_then(|v| v.as_str()) else {
        return json!({"error": "missing path"});
    };
    let thumb_path = req.get("thumb").and_then(|v| v.as_str()).unwrap_or("");
    let max_px = req.get("max_px").and_then(|v| v.as_u64()).unwrap_or(480) as u32;
    let Some(decoded) = decode_small(path, max_px).or_else(|| decode_oriented(path)) else {
        return json!({"error": "unreadable"});
    };
    let thumb = resize_max(&decoded.image, max_px);
    let mut thumb_ok = false;
    if !thumb_path.is_empty() {
        thumb_ok = save_jpeg(&thumb, thumb_path, 75);
    }
    let fp = fingerprint(&thumb);
    let mut out = json!({
        "ok": true,
        "thumb": thumb_ok,
        "dhash": fp.dhash_hex,
        "color": fp.color_hex,
        "w": decoded.width,
        "h": decoded.height,
    });
    if let Some(taken) = decoded.taken {
        out["taken"] = json!(taken);
    }
    out
}

fn op_preview(req: &Json) -> Json {
    let Some(path) = req.get("path").and_then(|v| v.as_str()) else {
        return json!({"error": "missing args"});
    };
    let Some(dst) = req.get("dst").and_then(|v| v.as_str()) else {
        return json!({"error": "missing args"});
    };
    let max_px = req.get("max_px").and_then(|v| v.as_u64()).unwrap_or(2400) as u32;
    let quality = req.get("quality").and_then(|v| v.as_u64()).unwrap_or(85) as u8;
    let Some(decoded) = decode_oriented(path) else {
        return json!({"error": "unreadable"});
    };
    let img = resize_max(&decoded.image, max_px);
    json!({"ok": save_jpeg(&img, dst, quality)})
}

fn op_score(req: &Json) -> Json {
    let Some(path) = req.get("path").and_then(|v| v.as_str()) else {
        return json!({"error": "missing path"});
    };
    let mut out = json!({"v": 1});
    let Some(decoded) = decode_oriented(path) else {
        out["error"] = json!("unreadable");
        return out;
    };
    let image = resize_max(&decoded.image, SCORE_MAX_SIDE);
    let gray = to_gray(&image);
    let (w, h) = gray.dimensions();
    let px = gray.as_raw();

    let small = resize_gray_width(&gray, 640);
    let line = horizon_tilt(small.as_raw(), small.width(), small.height());
    out["roll"] = json!(line.0);
    out["roll_length"] = json!(line.1);

    let mut tiles = Vec::with_capacity(64);
    for ty in 0..8 {
        for tx in 0..8 {
            tiles.push(tenengrad(
                px,
                w,
                tx * w / 8,
                ty * h / 8,
                (tx + 1) * w / 8,
                (ty + 1) * h / 8,
            ));
        }
    }
    tiles.sort_by(|a, b| b.total_cmp(a));
    let top = tiles.iter().take(16).sum::<f64>() / 16.0;
    out["subject"] = json!("whole");
    out["sharp"] = json!(top);
    out["sharp_top"] = json!(top);

    let (mean, _std_dev, blown, crushed) = gray_stats(px, 7);
    out["blown"] = json!(blown);
    out["crushed"] = json!(crushed);
    out["mean"] = json!(mean);
    out
}

pub struct Decoded {
    pub image: DynamicImage,
    pub width: u32,
    pub height: u32,
    pub taken: Option<f64>,
}

pub fn decode_oriented(path: &str) -> Option<Decoded> {
    let (image, already_oriented) = decode_any_oriented(path)?;
    let meta = read_exif(path);
    let image = if already_oriented {
        image
    } else {
        apply_orientation(image, meta.orientation)
    };
    let (width, height) = image.dimensions();
    Some(Decoded {
        image,
        width,
        height,
        taken: meta.taken,
    })
}

/// Like `decode_oriented`, from a preview inside the file with at least `min_side`
/// pixels on its longest side. The size is the one of the main picture.
fn decode_small(path: &str, min_side: u32) -> Option<Decoded> {
    let preview = crate::previews::load(path, min_side)?;
    let meta = read_exif(path);
    let (width, height) = if meta.orientation >= 5 {
        (preview.height, preview.width)
    } else {
        (preview.width, preview.height)
    };
    Some(Decoded {
        image: apply_orientation(preview.image, meta.orientation),
        width,
        height,
        taken: meta.taken,
    })
}

#[cfg(test)]
pub fn decode_any(path: &str) -> Option<DynamicImage> {
    decode_any_oriented(path).map(|(img, _)| img)
}

fn is_raw_ext(ext: &str) -> bool {
    matches!(
        ext,
        "nef" | "nrw" | "cr2" | "arw" | "dng" | "orf" | "rw2" | "pef" | "srw"
    )
}

/// Returns `(image, already_oriented)`. External converters (`heif-convert`, `ffmpeg`)
/// already apply rotation metadata, whereas `image::open` and embedded RAW JPEGs do not.
fn decode_any_oriented(path: &str) -> Option<(DynamicImage, bool)> {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if is_raw_ext(&ext) {
        if let Some(img) = extract_raw_embedded_jpeg(path) {
            return Some((img, false));
        }
    }
    if let Ok(img) = image::open(path) {
        return Some((img, false));
    }
    if matches!(ext.as_str(), "heic" | "heif") {
        if let Some(img) = convert_with(path, "heif-convert", &["-q", "90"]) {
            return Some((img, true));
        }
    }
    convert_with_ffmpeg(path).map(|img| (img, true))
}

/// Extract the largest embedded JPEG preview from a TIFF-based camera RAW file (e.g. Nikon NEF/NRW).
/// Avoids decoding the tiny 160x120 IFD0 thumbnail that `image::open` returns for NEF files.
fn extract_raw_embedded_jpeg(path: &str) -> Option<DynamicImage> {
    const MAX_EMBEDDED_JPEG: u64 = 32 * 1024 * 1024;
    let mut file = File::open(path).ok()?;
    let file_len = file.seek(SeekFrom::End(0)).ok()?;
    if file_len < 16 {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut hdr = [0u8; 8];
    file.read_exact(&mut hdr).ok()?;
    let le = match &hdr[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let read_u16 = |b: &[u8]| -> u16 {
        if le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    };
    let read_u32 = |b: &[u8]| -> u32 {
        if le {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        }
    };
    if read_u16(&hdr[2..4]) != 42 {
        return None;
    }

    let mut queue = vec![read_u32(&hdr[4..8]) as u64];
    let mut visited = HashSet::new();
    let mut best: Option<(u64, u64)> = None;

    while let Some(ifd_off) = queue.pop() {
        if ifd_off == 0 || ifd_off + 2 > file_len || !visited.insert(ifd_off) || visited.len() > 32
        {
            continue;
        }
        if file.seek(SeekFrom::Start(ifd_off)).is_err() {
            continue;
        }
        let mut cnt_buf = [0u8; 2];
        if file.read_exact(&mut cnt_buf).is_err() {
            continue;
        }
        let count = read_u16(&cnt_buf) as usize;
        let entries_bytes = count.checked_mul(12)?;
        if ifd_off.checked_add(2)?.checked_add(entries_bytes as u64)? > file_len {
            continue;
        }
        let mut entries = vec![0u8; entries_bytes];
        if file.read_exact(&mut entries).is_err() {
            continue;
        }
        let mut next_buf = [0u8; 4];
        if file.read_exact(&mut next_buf).is_ok() {
            let next = read_u32(&next_buf) as u64;
            if next != 0 {
                queue.push(next);
            }
        }

        let mut jpeg_off = None;
        let mut jpeg_len = None;
        let mut strip_off = None;
        let mut strip_len = None;
        let mut compression = 0u32;

        for e in entries.as_chunks::<12>().0 {
            let tag = read_u16(&e[0..2]);
            let typ = read_u16(&e[2..4]);
            let num = read_u32(&e[4..8]) as usize;
            let val_u32 = if typ == 3 && num == 1 {
                read_u16(&e[8..10]) as u32
            } else {
                read_u32(&e[8..12])
            };
            match tag {
                0x0103 => compression = val_u32,
                0x0111 if num == 1 => strip_off = Some(val_u32 as u64),
                0x0117 if num == 1 => strip_len = Some(val_u32 as u64),
                0x0201 => jpeg_off = Some(val_u32 as u64),
                0x0202 => jpeg_len = Some(val_u32 as u64),
                0x014A => {
                    // SubIFDs
                    if num == 1 {
                        queue.push(val_u32 as u64);
                    } else if num <= 16 && typ == 4 {
                        let arr_off = val_u32 as u64;
                        if let Some(arr_end) = arr_off.checked_add((num * 4) as u64) {
                            if arr_end <= file_len && file.seek(SeekFrom::Start(arr_off)).is_ok() {
                                let mut buf = vec![0u8; num * 4];
                                if file.read_exact(&mut buf).is_ok() {
                                    for chunk in buf.as_chunks::<4>().0 {
                                        queue.push(read_u32(chunk) as u64);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        let candidates = [
            jpeg_off.zip(jpeg_len),
            if matches!(compression, 6 | 7) {
                strip_off.zip(strip_len)
            } else {
                None
            },
        ];
        for cand in candidates.into_iter().flatten() {
            let (off, len) = cand;
            if !(4096..=MAX_EMBEDDED_JPEG).contains(&len) {
                continue;
            }
            let Some(end) = off.checked_add(len) else {
                continue;
            };
            if end > file_len {
                continue;
            }
            if best.map(|(_, bl)| len > bl).unwrap_or(true) {
                let mut sig = [0u8; 3];
                if file.seek(SeekFrom::Start(off)).is_ok()
                    && file.read_exact(&mut sig).is_ok()
                    && sig == [0xFF, 0xD8, 0xFF]
                {
                    best = Some((off, len));
                }
            }
        }
    }

    let (off, len) = best?;
    file.seek(SeekFrom::Start(off)).ok()?;
    let mut jpeg = vec![0u8; len as usize];
    file.read_exact(&mut jpeg).ok()?;
    image::load_from_memory(&jpeg).ok()
}

fn convert_with(path: &str, cmd: &str, extra: &[&str]) -> Option<DynamicImage> {
    let tmp = temp_jpeg();
    let mut command = Command::new(cmd);
    command.args(extra).arg(path).arg(&tmp);
    let status = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    let img = if status.success() {
        image::open(&tmp).ok()
    } else {
        None
    };
    let _ = fs::remove_file(&tmp);
    img
}

fn convert_with_ffmpeg(path: &str) -> Option<DynamicImage> {
    let out = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            path,
            "-frames:v",
            "1",
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "-q:v",
            "2",
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    image::load_from_memory(&out.stdout).ok()
}

fn temp_jpeg() -> PathBuf {
    std::env::temp_dir().join(format!("cullreel-decode-{}.jpg", rand::random::<u64>()))
}

struct ExifMeta {
    orientation: u32,
    taken: Option<f64>,
}

fn read_exif(path: &str) -> ExifMeta {
    let mut meta = ExifMeta {
        orientation: 1,
        taken: None,
    };
    let Ok(file) = fs::File::open(path) else {
        return meta;
    };
    let mut buf = std::io::BufReader::new(file);
    let Ok(exif) = Reader::new().read_from_container(&mut buf) else {
        return meta;
    };
    if let Some(field) = exif.get_field(Tag::Orientation, In::PRIMARY) {
        if let Some(v) = field.value.get_uint(0) {
            if (1..=8).contains(&v) {
                meta.orientation = v;
            }
        }
    }
    for (tag, offset_tag) in [
        (Tag::DateTimeOriginal, Tag::OffsetTimeOriginal),
        (Tag::DateTimeDigitized, Tag::OffsetTimeDigitized),
        (Tag::DateTime, Tag::OffsetTime),
    ] {
        if meta.taken.is_some() {
            break;
        }
        if let Some(raw) = exif_ascii(&exif, tag) {
            let offset = exif_ascii(&exif, offset_tag)
                .and_then(|b| std::str::from_utf8(b).ok())
                .and_then(parse_tz_offset);
            meta.taken = parse_exif_datetime(raw, offset);
        }
    }
    meta
}

fn exif_ascii(exif: &exif::Exif, tag: Tag) -> Option<&[u8]> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    if let Value::Ascii(ref vals) = field.value {
        vals.first().map(|v| v.as_slice())
    } else {
        None
    }
}

fn parse_exif_datetime(raw: &[u8], offset_secs: Option<i64>) -> Option<f64> {
    let s = std::str::from_utf8(raw).ok()?.trim();
    let base = parse_civil_prefix(s)?;
    let tz = offset_secs
        .or_else(|| parse_tz_offset(s.get(19..)?.trim()))
        .unwrap_or(0);
    Some((base - tz) as f64)
}

/// Parse an ISO-8601 timestamp (e.g. `2024-06-01T12:00:00.000000Z` or `2024-06-01T12:00:00+08:00`)
/// into Unix seconds.
pub fn parse_iso_timestamp(s: &str) -> Option<f64> {
    let s = s.trim();
    let base = parse_civil_prefix(s)?;
    let tail = s.get(19..).unwrap_or("");
    let rest = if let Some(after_dot) = tail.strip_prefix('.') {
        after_dot.trim_start_matches(|c: char| c.is_ascii_digit())
    } else {
        tail
    };
    let tz = parse_tz_offset(rest.trim()).unwrap_or(0);
    Some((base - tz) as f64)
}

fn parse_civil_prefix(s: &str) -> Option<i64> {
    if s.len() < 19 {
        return None;
    }
    let year: i32 = s.get(0..4)?.parse().ok()?;
    let month: u32 = s.get(5..7)?.parse().ok()?;
    let day: u32 = s.get(8..10)?.parse().ok()?;
    let hour: u32 = s.get(11..13)?.parse().ok()?;
    let min: u32 = s.get(14..16)?.parse().ok()?;
    let sec: u32 = s.get(17..19)?.parse().ok()?;
    if !(1900..=2200).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || min > 59
        || sec > 60
    {
        return None;
    }
    Some(civil_to_unix(year, month, day, hour, min, sec))
}

fn parse_tz_offset(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let sign = match s.as_bytes().first()? {
        b'+' => 1i64,
        b'-' => -1i64,
        _ => return None,
    };
    let digits = &s[1..];
    let (hh, mm) = if let Some((h, m)) = digits.split_once(':') {
        (
            h.parse::<i64>().ok()?,
            m.get(..2).unwrap_or(m).parse::<i64>().ok()?,
        )
    } else if digits.len() >= 4 {
        (
            digits[0..2].parse::<i64>().ok()?,
            digits[2..4].parse::<i64>().ok()?,
        )
    } else if digits.len() == 2 {
        (digits.parse::<i64>().ok()?, 0)
    } else {
        return None;
    };
    if hh > 23 || mm > 59 {
        return None;
    }
    Some(sign * (hh * 3600 + mm * 60))
}

fn civil_to_unix(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era as i64 * 146097 + doe as i64 - 719468;
    days * 86400 + hour as i64 * 3600 + min as i64 * 60 + sec as i64
}

fn apply_orientation(img: DynamicImage, orientation: u32) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

pub fn resize_max(img: &DynamicImage, max_side: u32) -> DynamicImage {
    let (w, h) = img.dimensions();
    let longest = w.max(h);
    if longest <= max_side || max_side == 0 {
        return img.clone();
    }
    img.resize(max_side, max_side, FilterType::Triangle)
}

pub fn save_jpeg(img: &DynamicImage, path: &str, quality: u8) -> bool {
    if let Some(parent) = Path::new(path).parent() {
        let _ = fs::create_dir_all(parent);
    }
    let rgb = img.to_rgb8();
    let mut buf = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut buf, quality.clamp(1, 100));
    if enc.encode_image(&rgb).is_err() {
        return false;
    }
    fs::write(path, buf).is_ok()
}

pub fn to_gray(img: &DynamicImage) -> GrayImage {
    img.to_luma8()
}

fn resize_gray_width(gray: &GrayImage, width: u32) -> GrayImage {
    let (w, h) = gray.dimensions();
    if w == 0 {
        return gray.clone();
    }
    let height = ((h as u64 * width as u64) / w as u64).max(8) as u32;
    image::imageops::resize(gray, width, height, FilterType::Triangle)
}

pub struct Fingerprint {
    pub dhash64: u64,
    pub dhash_hex: String,
    pub color: [u8; 48],
    pub color_hex: String,
}

pub fn fingerprint(img: &DynamicImage) -> Fingerprint {
    let small = img.resize_exact(HASH_SIDE + 1, HASH_SIDE, FilterType::Triangle);
    let rgb = small.to_rgb8();
    let w = HASH_SIDE + 1;
    let h = HASH_SIDE;
    let mut hex = String::with_capacity(64);
    let mut nibble = 0u8;
    let mut nbits = 0;
    let mut hash64 = 0u64;
    for y in 0..h {
        for x in 0..HASH_SIDE {
            let p0 = rgb.get_pixel(x, y).0;
            let p1 = rgb.get_pixel(x + 1, y).0;
            let g0 = p0[0] as i32 * 299 + p0[1] as i32 * 587 + p0[2] as i32 * 114;
            let g1 = p1[0] as i32 * 299 + p1[1] as i32 * 587 + p1[2] as i32 * 114;
            let bit = if g0 > g1 { 1 } else { 0 };
            nibble = (nibble << 1) | bit;
            nbits += 1;
            if nbits == 4 {
                hex.push(char::from_digit(nibble as u32, 16).unwrap_or('0'));
                nibble = 0;
                nbits = 0;
            }
            if y % 2 == 0 && x % 2 == 0 {
                hash64 = (hash64 << 1) | bit as u64;
            }
        }
    }
    let cell = HASH_SIDE / COLOR_GRID;
    let mut color = [0u8; 48];
    let mut color_hex = String::with_capacity(96);
    let mut idx = 0;
    for gy in 0..COLOR_GRID {
        for gx in 0..COLOR_GRID {
            let mut sr = 0u32;
            let mut sg = 0u32;
            let mut sb = 0u32;
            let mut cnt = 0u32;
            for y in (gy * cell)..((gy + 1) * cell) {
                for x in (gx * cell)..((gx + 1) * cell) {
                    let p = rgb.get_pixel(x, y).0;
                    sr += p[0] as u32;
                    sg += p[1] as u32;
                    sb += p[2] as u32;
                    cnt += 1;
                }
            }
            let r = (sr / cnt) as u8;
            let g = (sg / cnt) as u8;
            let b = (sb / cnt) as u8;
            color[idx] = r;
            color[idx + 1] = g;
            color[idx + 2] = b;
            idx += 3;
            color_hex.push_str(&format!("{:02x}{:02x}{:02x}", r, g, b));
        }
    }
    let _ = w;
    Fingerprint {
        dhash64: hash64,
        dhash_hex: hex,
        color,
        color_hex,
    }
}

pub fn tenengrad(px: &[u8], w: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> f64 {
    if x1 < x0 + 3 || y1 < y0 + 3 {
        return 0.0;
    }
    let w = w as usize;
    let mut sum = 0.0;
    for y in (y0 + 1)..(y1 - 1) {
        let a = (y as usize - 1) * w;
        let b = y as usize * w;
        let c = (y as usize + 1) * w;
        let mut row_sum = 0i64;
        for x in (x0 + 1)..(x1 - 1) {
            let x = x as usize;
            let tl = px[a + x - 1] as i64;
            let tc = px[a + x] as i64;
            let tr = px[a + x + 1] as i64;
            let ml = px[b + x - 1] as i64;
            let mr = px[b + x + 1] as i64;
            let bl = px[c + x - 1] as i64;
            let bc = px[c + x] as i64;
            let br = px[c + x + 1] as i64;
            let gx = (tr + 2 * mr + br) - (tl + 2 * ml + bl);
            let gy = (bl + 2 * bc + br) - (tl + 2 * tc + tr);
            row_sum += gx * gx + gy * gy;
        }
        sum += row_sum as f64;
    }
    sum / ((x1 - x0 - 2) as f64 * (y1 - y0 - 2) as f64)
}

pub fn horizon_tilt(px: &[u8], w: u32, h: u32) -> (f64, f64) {
    let span = 8.0;
    let step = 0.25;
    let n_angles = ((2.0 * span / step) as i32) + 1;
    let mut sines = Vec::with_capacity(n_angles as usize);
    let mut cosines = Vec::with_capacity(n_angles as usize);
    for k in 0..n_angles {
        let t = (k as f64 * step - span) * std::f64::consts::PI / 180.0;
        sines.push(t.sin());
        cosines.push(t.cos());
    }
    let n_rho = (h + w / 4 * 2 + 2) as usize;
    let rho_offset = (w / 4 + 1) as i32;
    let mut votes = vec![0i32; n_angles as usize * n_rho];
    let cx = w as f64 / 2.0;
    let w = w as usize;
    let h = h as usize;
    if h < 5 || w < 3 {
        return (0.0, 0.0);
    }
    for y in 2..(h - 2) {
        for x in 1..(w - 1) {
            let up = px[(y - 1) * w + x - 1] as i32
                + 2 * px[(y - 1) * w + x] as i32
                + px[(y - 1) * w + x + 1] as i32;
            let dn = px[(y + 1) * w + x - 1] as i32
                + 2 * px[(y + 1) * w + x] as i32
                + px[(y + 1) * w + x + 1] as i32;
            let gy = (dn - up).abs();
            if gy < 70 {
                continue;
            }
            let gx = ((px[(y - 1) * w + x + 1] as i32
                + 2 * px[y * w + x + 1] as i32
                + px[(y + 1) * w + x + 1] as i32)
                - (px[(y - 1) * w + x - 1] as i32
                    + 2 * px[y * w + x - 1] as i32
                    + px[(y + 1) * w + x - 1] as i32))
                .abs();
            if gx * 3 > gy {
                continue;
            }
            let above =
                ((px[y * w + x - 1] as i32 + 2 * px[y * w + x] as i32 + px[y * w + x + 1] as i32)
                    - (px[(y - 2) * w + x - 1] as i32
                        + 2 * px[(y - 2) * w + x] as i32
                        + px[(y - 2) * w + x + 1] as i32))
                    .abs();
            let below = ((px[(y + 2) * w + x - 1] as i32
                + 2 * px[(y + 2) * w + x] as i32
                + px[(y + 2) * w + x + 1] as i32)
                - (px[y * w + x - 1] as i32 + 2 * px[y * w + x] as i32 + px[y * w + x + 1] as i32))
                .abs();
            if gy < above || gy <= below {
                continue;
            }
            let dx = x as f64 - cx;
            for k in 0..n_angles as usize {
                let y0 = y as f64 - dx * sines[k] / cosines[k];
                let r = y0.round() as i32 + rho_offset;
                if r >= 0 && (r as usize) < n_rho {
                    votes[k * n_rho + r as usize] += 1;
                }
            }
        }
    }
    let mut best = 0;
    let mut best_k = 0;
    for k in 0..n_angles as usize {
        for r in 1..(n_rho - 1) {
            let v = votes[k * n_rho + r - 1] + votes[k * n_rho + r] + votes[k * n_rho + r + 1];
            if v > best {
                best = v;
                best_k = k;
            }
        }
    }
    (
        best_k as f64 * step - span,
        (best as f64 / w as f64).min(1.0),
    )
}

pub fn gray_stats(px: &[u8], step: usize) -> (f64, f64, f64, f64) {
    let mut hist = [0u32; 256];
    let mut i = 0;
    while i < px.len() {
        hist[px[i] as usize] += 1;
        i += step.max(1);
    }
    let total = hist.iter().sum::<u32>().max(1) as f64;
    let blown = hist[250..].iter().sum::<u32>() as f64 / total;
    let crushed = hist[..=5].iter().sum::<u32>() as f64 / total;
    let mean = hist
        .iter()
        .enumerate()
        .map(|(v, c)| v as f64 * *c as f64)
        .sum::<f64>()
        / total;
    let mut var_sum = 0.0;
    for (val, cnt) in hist.iter().enumerate() {
        if *cnt == 0 {
            continue;
        }
        let d = val as f64 - mean;
        var_sum += d * d * *cnt as f64;
    }
    (mean, (var_sum / total).sqrt(), blown, crushed)
}

pub fn save_filmstrip(images: &[DynamicImage], path: &str, tile_w: u32, tile_h: u32) -> bool {
    if images.is_empty() {
        return false;
    }
    let mut canvas = RgbImage::from_pixel(
        images.len() as u32 * tile_w,
        tile_h,
        image::Rgb([13, 13, 13]),
    );
    for (idx, img) in images.iter().enumerate() {
        let rgb = img.to_rgb8();
        let (iw, ih) = rgb.dimensions();
        if iw == 0 || ih == 0 {
            continue;
        }
        let scale = (tile_w as f32 / iw as f32).max(tile_h as f32 / ih as f32);
        let dw = ((iw as f32 * scale).round() as u32).max(1);
        let dh = ((ih as f32 * scale).round() as u32).max(1);
        let resized = image::imageops::resize(&rgb, dw, dh, FilterType::Triangle);
        let x0 = idx as i64 * tile_w as i64 + (tile_w as i64 - dw as i64) / 2;
        let y0 = (tile_h as i64 - dh as i64) / 2;
        for y in 0..dh {
            for x in 0..dw {
                let dx = x0 + x as i64;
                let dy = y0 + y as i64;
                let tile_x0 = idx as i64 * tile_w as i64;
                if dx < tile_x0 || dx >= tile_x0 + tile_w as i64 || dy < 0 || dy >= tile_h as i64 {
                    continue;
                }
                canvas.put_pixel(dx as u32, dy as u32, *resized.get_pixel(x, y));
            }
        }
    }
    save_jpeg(&DynamicImage::ImageRgb8(canvas), path, 70)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn write_sample(path: &Path, color: [u8; 3]) {
        let mut img = RgbImage::new(64, 48);
        for p in img.pixels_mut() {
            *p = Rgb(color);
        }
        DynamicImage::ImageRgb8(img).save(path).unwrap();
    }

    #[test]
    fn photo_ingest_writes_thumb_and_fingerprint() {
        let dir = std::env::temp_dir().join(format!("cullreel-media-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("shot.jpg");
        let thumb = dir.join("thumb.jpg");
        write_sample(&src, [200, 40, 40]);
        let out = handle(&json!({
            "op": "photo",
            "path": src.to_string_lossy(),
            "thumb": thumb.to_string_lossy(),
            "max_px": 32
        }));
        assert_eq!(out.get("ok").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(
            out.get("dhash").and_then(|v| v.as_str()).map(|s| s.len()),
            Some(64)
        );
        assert_eq!(
            out.get("color").and_then(|v| v.as_str()).map(|s| s.len()),
            Some(96)
        );
        assert!(thumb.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn similar_images_have_close_hashes() {
        let dir = std::env::temp_dir().join(format!("cullreel-hash-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.jpg");
        let b = dir.join("b.jpg");
        write_sample(&a, [30, 80, 160]);
        write_sample(&b, [32, 82, 158]);
        let fa = fingerprint(&decode_any(a.to_str().unwrap()).unwrap());
        let fb = fingerprint(&decode_any(b.to_str().unwrap()).unwrap());
        let dist = (fa.dhash64 ^ fb.dhash64).count_ones();
        assert!(dist <= 8, "hash distance {dist}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_timestamps_with_offsets_and_rejects_zero_date() {
        assert_eq!(parse_exif_datetime(b"0000:00:00 00:00:00", None), None);
        let utc = parse_iso_timestamp("2024-06-01T12:00:00Z").unwrap();
        let plus8 = parse_iso_timestamp("2024-06-01T20:00:00+08:00").unwrap();
        let minus7 = parse_iso_timestamp("2024-06-01T05:00:00.123456-0700").unwrap();
        assert_eq!(utc, plus8);
        assert_eq!(utc, minus7);
        let exif_plus8 =
            parse_exif_datetime(b"2024:06:01 20:00:00", parse_tz_offset("+08:00")).unwrap();
        assert_eq!(exif_plus8, utc);
    }

    #[test]
    fn extracts_embedded_jpeg_from_tiff_raw() {
        let dir = std::env::temp_dir().join(format!("cullreel-raw-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        // Build a valid JPEG > 4096 bytes.
        let mut img = RgbImage::new(256, 192);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8]);
        }
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&img)
            .unwrap();
        assert!(jpeg.len() > 4096);

        // Minimal little-endian TIFF with IFD0 -> SubIFD -> JPEGInterchangeFormat/Length.
        let mut buf = Vec::new();
        buf.extend_from_slice(b"II");
        buf.extend_from_slice(&42u16.to_le_bytes());
        buf.extend_from_slice(&8u32.to_le_bytes()); // IFD0 at offset 8
                                                    // IFD0: 1 entry (SubIFDs = 0x014A pointing to offset 26)
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&0x014Au16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes()); // LONG
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&26u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // next IFD
        assert_eq!(buf.len(), 26);

        // SubIFD at 26: 2 entries (0x0201 offset, 0x0202 length) -> 2 + 24 + 4 = 30 bytes -> JPEG at 56
        let jpeg_off = 56u32;
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&0x0201u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&jpeg_off.to_le_bytes());
        buf.extend_from_slice(&0x0202u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&(jpeg.len() as u32).to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(buf.len(), jpeg_off as usize);
        buf.extend_from_slice(&jpeg);

        let nef = dir.join("DSC_0001.NEF");
        fs::write(&nef, &buf).unwrap();
        let extracted = extract_raw_embedded_jpeg(nef.to_str().unwrap()).expect("embedded jpeg");
        assert_eq!(extracted.dimensions(), (256, 192));
        let _ = fs::remove_dir_all(&dir);
    }
}
