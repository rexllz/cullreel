//! Ready-made previews inside JPEG files.
//!
//! Many cameras store smaller copies of a picture behind the main one and list
//! them in a Multi-Picture Format segment (CIPA DC-007). A thumbnail made from
//! such a copy needs a few hundred kilobytes of the file instead of all of it,
//! which decides the speed on memory cards.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use image::{DynamicImage, GenericImageView, ImageFormat};

/// Enough for the metadata of most cameras; doubled up to the limit when not.
const HEAD_START: usize = 128 * 1024;
const HEAD_LIMIT: usize = 4 * 1024 * 1024;
const PREVIEW_LIMIT: u64 = 32 * 1024 * 1024;

pub struct Preview {
    pub image: DynamicImage,
    /// Size of the main picture, as stored (before the EXIF orientation).
    pub width: u32,
    pub height: u32,
}

/// The smallest stored preview with a longest side of at least `min_side`.
/// `None` when the file has none that shows the whole main picture.
pub fn load(path: &str, min_side: u32) -> Option<Preview> {
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    expect_scattered_reads(&file);
    let head = read_head(&mut file)?;
    let mut places = head.previews;
    places.sort_by_key(|p| p.len);
    for place in places {
        let end = place.offset.checked_add(place.len)?;
        if place.len > PREVIEW_LIMIT || end > file_len {
            continue;
        }
        let mut jpeg = vec![0u8; place.len as usize];
        if file.seek(SeekFrom::Start(place.offset)).is_err() || file.read_exact(&mut jpeg).is_err()
        {
            continue;
        }
        // Check the size before decoding, most of the time goes there.
        let Parsed::Head(small) = parse_head(&jpeg) else {
            continue;
        };
        if small.width.max(small.height) < min_side
            || !same_shape((small.width, small.height), (head.width, head.height))
        {
            continue;
        }
        let Ok(image) = image::load_from_memory_with_format(&jpeg, ImageFormat::Jpeg) else {
            continue;
        };
        if image.dimensions() == (small.width, small.height) {
            return Some(Preview {
                image,
                width: head.width,
                height: head.height,
            });
        }
    }
    None
}

/// Keep the system from reading megabytes ahead that are never used.
pub fn expect_scattered_reads(file: &File) {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open, and the call only sets a read hint.
        unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_RANDOM) };
    }
    #[cfg(not(target_os = "linux"))]
    let _ = file;
}

/// Previews are rounded to whole blocks, so allow 2 %. More means that the
/// preview is cropped or has black bars.
fn same_shape(a: (u32, u32), b: (u32, u32)) -> bool {
    let x = a.0 as u64 * b.1 as u64;
    let y = a.1 as u64 * b.0 as u64;
    x.abs_diff(y) * 50 <= x.max(y)
}

struct Place {
    offset: u64,
    len: u64,
}

struct Head {
    width: u32,
    height: u32,
    previews: Vec<Place>,
}

enum Parsed {
    Head(Head),
    /// The data ends before the picture size.
    Cut,
    Invalid,
}

fn read_head(file: &mut File) -> Option<Head> {
    let mut buf = Vec::new();
    let mut want = HEAD_START;
    loop {
        let mut filled = buf.len();
        buf.resize(want, 0);
        while filled < want {
            match file.read(&mut buf[filled..]).ok()? {
                0 => break,
                n => filled += n,
            }
        }
        buf.truncate(filled);
        match parse_head(&buf) {
            Parsed::Head(head) => return Some(head),
            Parsed::Cut if filled == want && want < HEAD_LIMIT => want *= 2,
            _ => return None,
        }
    }
}

/// Walk the JPEG segments up to the one with the picture size.
fn parse_head(b: &[u8]) -> Parsed {
    if b.len() < 2 {
        return Parsed::Cut;
    }
    if b[..2] != [0xFF, 0xD8] {
        return Parsed::Invalid;
    }
    let mut previews = Vec::new();
    let mut i = 2;
    loop {
        let Some(h) = b.get(i..i + 4) else {
            return Parsed::Cut;
        };
        if h[0] != 0xFF {
            return Parsed::Invalid;
        }
        if h[1] == 0xFF {
            i += 1; // fill byte
            continue;
        }
        let len = u16::from_be_bytes([h[2], h[3]]) as usize;
        if len < 2 {
            return Parsed::Invalid;
        }
        let Some(body) = b.get(i + 4..i + 2 + len) else {
            return Parsed::Cut;
        };
        match h[1] {
            // Start of frame: every variant except the table segments in that range.
            0xC0..=0xCF if !matches!(h[1], 0xC4 | 0xC8 | 0xCC) => {
                let Some(s) = body.get(1..5) else {
                    return Parsed::Invalid;
                };
                let height = u16::from_be_bytes([s[0], s[1]]) as u32;
                let width = u16::from_be_bytes([s[2], s[3]]) as u32;
                if width == 0 || height == 0 {
                    return Parsed::Invalid;
                }
                return Parsed::Head(Head {
                    width,
                    height,
                    previews,
                });
            }
            0xD8..=0xDA => return Parsed::Invalid,
            0xE2 => {
                if let Some(index) = body.strip_prefix(b"MPF\0") {
                    let base = (i + 4 + 4) as u64;
                    previews = large_thumbnails(index, base).unwrap_or_default();
                }
            }
            _ => {}
        }
        i += 2 + len;
    }
}

/// The "large thumbnail" entries of a Multi-Picture index. Other entries are
/// different pictures: panorama parts, other angles, brightness maps.
fn large_thumbnails(index: &[u8], base: u64) -> Option<Vec<Place>> {
    const MP_ENTRY: u16 = 0xB002;
    const ENTRY_BYTES: usize = 16;
    let le = match index.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let u16_at = |at: usize| -> Option<u16> {
        let b = index.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b = index.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let ifd = u32_at(4)? as usize;
    let mut places = Vec::new();
    for n in 0..u16_at(ifd)? as usize {
        let field = ifd + 2 + n * 12;
        if u16_at(field)? != MP_ENTRY {
            continue;
        }
        let count = u32_at(field + 4)? as usize / ENTRY_BYTES;
        let table = u32_at(field + 8)? as usize;
        for k in 0..count {
            let entry = table.checked_add(k * ENTRY_BYTES)?;
            let (attributes, len, offset) =
                (u32_at(entry)?, u32_at(entry + 4)?, u32_at(entry + 8)?);
            // Bits 24-26 are the data format (0 is JPEG), the lowest 24 the type.
            let (format, kind) = (attributes >> 24 & 7, attributes & 0xFF_FFFF);
            if format == 0 && kind >> 8 == 0x0100 && offset != 0 && len != 0 {
                places.push(Place {
                    offset: base + offset as u64,
                    len: len as u64,
                });
            }
        }
    }
    Some(places)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;
    use image::{Rgb, RgbImage};

    pub const LARGE_THUMBNAIL: u32 = 0x01_0001;

    pub fn jpeg(w: u32, h: u32, color: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&RgbImage::from_pixel(w, h, Rgb(color)))
            .unwrap();
        out
    }

    /// A camera-like file: main picture, then the other pictures, with an index.
    /// `filler` bytes of other metadata come before the index.
    pub fn with_index(main: &[u8], others: &[(u32, Vec<u8>)], le: bool, filler: usize) -> Vec<u8> {
        let p16 = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let p32 = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let mut head = vec![0xFF, 0xD8];
        let mut left = filler;
        while left > 0 {
            let n = left.min(65_000);
            head.extend([0xFF, 0xE1]);
            head.extend(((n + 2) as u16).to_be_bytes());
            head.extend(std::iter::repeat_n(0u8, n));
            left -= n;
        }
        let index_len = 8 + 2 + 12 + 4 + 16 * (others.len() + 1);
        let base = head.len() + 8;
        let main_end = head.len() + 8 + index_len + main.len() - 2;
        head.extend([0xFF, 0xE2]);
        head.extend(((2 + 4 + index_len) as u16).to_be_bytes());
        head.extend(b"MPF\0");
        head.extend(if le { b"II*\0" } else { b"MM\0*" });
        head.extend(p32(8));
        head.extend(p16(1));
        head.extend(p16(0xB002));
        head.extend(p16(7));
        head.extend(p32(16 * (others.len() as u32 + 1)));
        head.extend(p32(26));
        head.extend(p32(0));
        let mut entry = |kind: u32, len: usize, offset: usize| {
            head.extend(p32(kind));
            head.extend(p32(len as u32));
            head.extend(p32(offset as u32));
            head.extend(p32(0));
        };
        entry(0x2003_0000, main_end, 0);
        let mut at = main_end;
        for (kind, data) in others {
            entry(*kind, data.len(), at - base);
            at += data.len();
        }
        head.extend(&main[2..]);
        for (_, data) in others {
            head.extend(data);
        }
        head
    }

    fn load_bytes(bytes: &[u8], min_side: u32) -> Option<Preview> {
        let path =
            std::env::temp_dir().join(format!("cullreel-previews-{}.jpg", rand::random::<u64>()));
        std::fs::write(&path, bytes).unwrap();
        let out = load(path.to_str().unwrap(), min_side);
        let _ = std::fs::remove_file(&path);
        out
    }

    fn red_main() -> Vec<u8> {
        jpeg(1200, 800, [200, 30, 30])
    }

    #[test]
    fn picks_the_smallest_preview_that_is_large_enough() {
        for le in [true, false] {
            let others = [
                (0x01_0002, jpeg(900, 600, [30, 30, 200])),
                (LARGE_THUMBNAIL, jpeg(600, 400, [30, 200, 30])),
                (LARGE_THUMBNAIL, jpeg(300, 200, [9, 9, 9])),
            ];
            let file = with_index(&red_main(), &others, le, 0);
            let p = load_bytes(&file, 480).unwrap();
            assert_eq!(p.image.dimensions(), (600, 400));
            assert_eq!((p.width, p.height), (1200, 800));
            assert_eq!(
                load_bytes(&file, 700).unwrap().image.dimensions(),
                (900, 600)
            );
            assert!(load_bytes(&file, 1000).is_none());
        }
    }

    #[test]
    fn finds_the_index_behind_long_metadata() {
        let others = [(LARGE_THUMBNAIL, jpeg(600, 400, [30, 200, 30]))];
        let file = with_index(&red_main(), &others, true, HEAD_START * 3);
        assert!(load_bytes(&file, 480).is_some());
    }

    #[test]
    fn ignores_other_pictures_and_other_shapes() {
        let main = red_main();
        for other in [
            (0x02_0001, jpeg(600, 400, [1, 2, 3])),       // panorama part
            (0, jpeg(600, 400, [1, 2, 3])),               // unspecified, e.g. a brightness map
            (LARGE_THUMBNAIL, jpeg(640, 480, [1, 2, 3])), // black bars
        ] {
            assert!(load_bytes(&with_index(&main, &[other], true, 0), 480).is_none());
        }
        assert!(load_bytes(&main, 480).is_none());
    }

    #[test]
    fn survives_damaged_files() {
        let others = [(LARGE_THUMBNAIL, jpeg(600, 400, [30, 200, 30]))];
        let file = with_index(&red_main(), &others, true, 0);
        // An editor that keeps the index but drops what it points to.
        let main_only = file.len() - others[0].1.len();
        assert!(load_bytes(&file[..main_only], 480).is_none());
        for cut in (0..700).chain([main_only + 1, file.len() - 1]) {
            assert!(load_bytes(&file[..cut], 480).is_none(), "cut at {cut}");
        }
        for at in 0..700 {
            let mut bad = file.clone();
            bad[at] ^= 0xFF;
            let _ = load_bytes(&bad, 480);
        }
    }
}
