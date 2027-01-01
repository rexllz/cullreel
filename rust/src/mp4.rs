use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Probe {
    pub duration: f64,
    pub w: i64,
    pub h: i64,
    pub fps: f64,
    pub has_audio: bool,
    pub taken: Option<f64>,
}

pub fn probe(path: &str) -> Option<Probe> {
    let moov = read_moov(path)?;
    probe_moov(&moov)
}

pub fn cover_jpeg(path: &str) -> Option<Vec<u8>> {
    let moov = read_moov(path)?;
    find_cover(&moov)
}

pub fn probe_and_cover(path: &str) -> Option<(Probe, Option<Vec<u8>>)> {
    let moov = read_moov(path)?;
    let probe = probe_moov(&moov)?;
    Some((probe, find_cover(&moov)))
}

/// A clip in memory with only the key frame nearest to `t` seconds. Reading one
/// frame this way takes about a megabyte; `ffmpeg` reads tens of megabytes of a
/// high-bitrate file before it has one. The codec settings and the rotation are
/// copied as they are. `None` for anything unusual, such as fragmented files.
pub fn key_frame_clip(path: &str, t: f64) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    crate::previews::expect_scattered_reads(&file);
    let moov = read_moov_from(&mut file)?;
    let mut mvhd = None;
    let mut tracks = Vec::new();
    walk(&moov, 0, moov.len(), &mut |typ, body| {
        match typ {
            b"mvhd" => mvhd = Some(body),
            b"trak" => tracks.push(body),
            _ => {}
        }
        true
    });
    let trak = tracks
        .into_iter()
        .filter_map(|body| Some((parse_trak(body)?, body)))
        .filter(|(track, _)| track.video)
        .max_by_key(|(track, _)| track.w * track.h)?
        .1;
    let mut boxes: HashMap<[u8; 4], &[u8]> = HashMap::new();
    walk(trak, 0, trak.len(), &mut |typ, body| {
        boxes.entry(*typ).or_insert(body);
        true
    });
    let get = |typ: &[u8; 4]| boxes.get(typ).copied();

    let timescale = parse_mdhd_timescale(get(b"mdhd")?)?;
    let wanted = sample_at(get(b"stts")?, (t.max(0.0) * timescale as f64) as u64)?;
    let sample = match get(b"stss") {
        Some(stss) => nearest_sync_sample(stss, wanted)?,
        None => wanted, // every frame is a key frame
    };
    let place = locate_sample(
        get(b"stsz")?,
        get(b"stsc")?,
        get(b"stco").or_else(|| get(b"co64"))?,
        get(b"stco").is_none(),
        sample,
    )?;
    if place.len == 0 || place.len as u64 > MAX_FRAME_BYTES {
        return None;
    }
    let mut frame = vec![0u8; place.len as usize];
    file.seek(SeekFrom::Start(place.offset)).ok()?;
    file.read_exact(&mut frame).ok()?;

    let words = |v: &[u32]| v.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
    let ftyp = atom(b"ftyp", b"qt  \0\0\0\0qt  ");
    let moov_with = |data_offset: u32| {
        let stbl = [
            atom(b"stsd", get(b"stsd")?),
            atom(b"stts", &words(&[0, 1, 1, 1])),
            atom(b"stsc", &words(&[0, 1, 1, 1, place.description])),
            atom(b"stsz", &words(&[0, 0, 1, place.len])),
            atom(b"stco", &words(&[0, 1, data_offset])),
        ];
        let minf = atom(b"minf", &atom(b"stbl", &stbl.concat()));
        let mdia = [
            atom(b"mdhd", get(b"mdhd")?),
            atom(b"hdlr", get(b"hdlr")?),
            minf,
        ];
        let trak = [atom(b"tkhd", get(b"tkhd")?), atom(b"mdia", &mdia.concat())];
        let moov = [atom(b"mvhd", mvhd?), atom(b"trak", &trak.concat())];
        Some(atom(b"moov", &moov.concat()))
    };
    let data_offset = ftyp.len() + moov_with(0)?.len() + 8;
    let moov = moov_with(u32::try_from(data_offset).ok()?)?;
    Some([ftyp, moov, atom(b"mdat", &frame)].concat())
}

fn atom(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
    out.extend_from_slice(typ);
    out.extend_from_slice(body);
    out
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    let bytes = b.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(bytes))
}

/// Number (from 0) of the sample shown at `time`, or the last one.
fn sample_at(stts: &[u8], time: u64) -> Option<u32> {
    let (mut first, mut start) = (0u64, 0u64);
    for i in 0..be32(stts, 4)? as usize {
        let count = be32(stts, 8 + i * 8)? as u64;
        let delta = be32(stts, 12 + i * 8)? as u64;
        let len = count.checked_mul(delta)?;
        if time < start.checked_add(len)? {
            return u32::try_from(first + (time - start) / delta).ok();
        }
        first = first.checked_add(count)?;
        start += len;
    }
    u32::try_from(first.checked_sub(1)?).ok()
}

fn nearest_sync_sample(stss: &[u8], wanted: u32) -> Option<u32> {
    (0..be32(stss, 4)? as usize)
        .map_while(|i| be32(stss, 8 + i * 4)?.checked_sub(1))
        .min_by_key(|sample| sample.abs_diff(wanted))
}

struct SamplePlace {
    offset: u64,
    len: u32,
    description: u32,
}

fn locate_sample(
    stsz: &[u8],
    stsc: &[u8],
    chunks: &[u8],
    wide_offsets: bool,
    sample: u32,
) -> Option<SamplePlace> {
    let fixed = be32(stsz, 4)?;
    let size = |n: u64| -> Option<u32> {
        if fixed > 0 {
            return Some(fixed);
        }
        be32(
            stsz,
            usize::try_from(n).ok()?.checked_mul(4)?.checked_add(12)?,
        )
    };
    let chunk_count = be32(chunks, 4)? as u64;
    let runs = be32(stsc, 4)? as usize;
    let sample = sample as u64;
    let mut before = 0u64;
    for i in 0..runs {
        let at = 8 + i * 12;
        let first = (be32(stsc, at)? as u64).checked_sub(1)?;
        let per_chunk = be32(stsc, at + 4)? as u64;
        let next = if i + 1 < runs {
            (be32(stsc, at + 12)? as u64).checked_sub(1)?
        } else {
            chunk_count
        };
        let samples = next.checked_sub(first)?.checked_mul(per_chunk)?;
        if sample >= before.checked_add(samples)? {
            before += samples;
            continue;
        }
        let chunk = usize::try_from(first + (sample - before) / per_chunk).ok()?;
        let mut offset = if wide_offsets {
            let high = be32(chunks, 8 + chunk * 8)? as u64;
            high << 32 | be32(chunks, 12 + chunk * 8)? as u64
        } else {
            be32(chunks, 8 + chunk * 4)? as u64
        };
        for earlier in sample - (sample - before) % per_chunk..sample {
            offset = offset.checked_add(size(earlier)? as u64)?;
        }
        return Some(SamplePlace {
            offset,
            len: size(sample)?,
            description: be32(stsc, at + 8)?,
        });
    }
    None
}

const MAX_MOOV_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FRAME_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ATOM_DEPTH: usize = 16;

fn read_moov(path: &str) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    crate::previews::expect_scattered_reads(&file);
    read_moov_from(&mut file)
}

fn read_moov_from(file: &mut File) -> Option<Vec<u8>> {
    let size = file.seek(SeekFrom::End(0)).ok()?;
    let mut offset = 0u64;
    while offset.checked_add(8).is_some_and(|end| end <= size) {
        let (typ, atom_size, header) = read_atom_header(file, offset, size)?;
        if &typ == b"moov" {
            if atom_size > MAX_MOOV_BYTES {
                return None;
            }
            let mut buf = vec![0u8; atom_size as usize];
            file.seek(SeekFrom::Start(offset)).ok()?;
            file.read_exact(&mut buf).ok()?;
            return Some(buf);
        }
        if atom_size < header {
            return None;
        }
        offset = offset.checked_add(atom_size)?;
    }
    None
}

fn read_atom_header(file: &mut File, offset: u64, limit: u64) -> Option<([u8; 4], u64, u64)> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut hdr = [0u8; 8];
    file.read_exact(&mut hdr).ok()?;
    let mut size = u32::from_be_bytes(hdr[0..4].try_into().ok()?) as u64;
    let typ: [u8; 4] = hdr[4..8].try_into().ok()?;
    let mut header = 8u64;
    if size == 1 {
        let mut ext = [0u8; 8];
        file.read_exact(&mut ext).ok()?;
        size = u64::from_be_bytes(ext);
        header = 16;
    } else if size == 0 {
        size = limit.saturating_sub(offset);
    }
    if size < header || offset.checked_add(size).is_none_or(|end| end > limit) {
        return None;
    }
    Some((typ, size, header))
}

fn probe_moov(moov: &[u8]) -> Option<Probe> {
    let mut duration = 0.0;
    let mut taken = None;
    let mut w = 0i64;
    let mut h = 0i64;
    let mut fps = 0.0;
    let mut has_audio = false;
    walk(moov, 0, moov.len(), &mut |typ, body| {
        if typ == b"mvhd" {
            if let Some((dur, created)) = parse_mvhd(body) {
                duration = dur;
                taken = created;
            }
        } else if typ == b"trak" {
            if let Some(track) = parse_trak(body) {
                if track.audio {
                    has_audio = true;
                }
                if track.video && track.w * track.h > w * h {
                    w = track.w;
                    h = track.h;
                    if track.fps > 0.0 {
                        fps = track.fps;
                    }
                }
            }
        }
        true
    });
    if duration <= 0.0 || w <= 0 || h <= 0 {
        return None;
    }
    Some(Probe {
        duration,
        w,
        h,
        fps,
        has_audio,
        taken,
    })
}

struct Track {
    video: bool,
    audio: bool,
    w: i64,
    h: i64,
    fps: f64,
}

fn parse_trak(trak: &[u8]) -> Option<Track> {
    let mut track = Track {
        video: false,
        audio: false,
        w: 0,
        h: 0,
        fps: 0.0,
    };
    let mut timescale = 0u32;
    let mut stts_totals: Option<(u128, u128)> = None;
    walk(trak, 0, trak.len(), &mut |typ, body| {
        match typ {
            b"tkhd" => {
                if let Some((tw, th)) = parse_tkhd_size(body) {
                    track.w = tw;
                    track.h = th;
                }
            }
            b"hdlr" if body.len() >= 12 => match &body[8..12] {
                b"vide" => track.video = true,
                b"soun" => track.audio = true,
                _ => {}
            },
            b"mdhd" => {
                timescale = parse_mdhd_timescale(body).unwrap_or(0);
            }
            b"stts" => {
                stts_totals = parse_stts_totals(body);
            }
            _ => {}
        }
        true
    });
    if timescale > 0 {
        if let Some((samples, total_delta)) = stts_totals {
            if samples > 0 && total_delta > 0 {
                track.fps = (samples as f64 * timescale as f64) / total_delta as f64;
            }
        }
    }
    Some(track)
}

fn parse_mvhd(body: &[u8]) -> Option<(f64, Option<f64>)> {
    if body.len() < 20 {
        return None;
    }
    let version = body[0];
    let (timescale, duration, created) = if version == 1 {
        if body.len() < 32 {
            return None;
        }
        let created = u64::from_be_bytes(body[4..12].try_into().ok()?);
        let timescale = u32::from_be_bytes(body[20..24].try_into().ok()?);
        let duration = u64::from_be_bytes(body[24..32].try_into().ok()?);
        (timescale, duration, created)
    } else {
        let created = u32::from_be_bytes(body[4..8].try_into().ok()?) as u64;
        let timescale = u32::from_be_bytes(body[12..16].try_into().ok()?);
        let duration = u32::from_be_bytes(body[16..20].try_into().ok()?) as u64;
        (timescale, duration, created)
    };
    if timescale == 0 {
        return None;
    }
    let taken = if created > 2_082_844_800 {
        Some((created - 2_082_844_800) as f64)
    } else {
        None
    };
    Some((duration as f64 / timescale as f64, taken))
}

fn parse_mdhd_timescale(body: &[u8]) -> Option<u32> {
    if body.is_empty() {
        return None;
    }
    if body[0] == 1 {
        if body.len() < 24 {
            return None;
        }
        Some(u32::from_be_bytes(body[20..24].try_into().ok()?))
    } else {
        if body.len() < 16 {
            return None;
        }
        Some(u32::from_be_bytes(body[12..16].try_into().ok()?))
    }
}

fn parse_stts_totals(body: &[u8]) -> Option<(u128, u128)> {
    if body.len() < 16 {
        return None;
    }
    let count = u32::from_be_bytes(body[4..8].try_into().ok()?) as usize;
    if count == 0 {
        return None;
    }
    let max_entries = (body.len() - 8) / 8;
    let entries = count.min(max_entries);
    let mut total_samples = 0u128;
    let mut total_delta = 0u128;
    for i in 0..entries {
        let off = 8 + i * 8;
        let samples = u32::from_be_bytes(body[off..off + 4].try_into().ok()?) as u128;
        let delta = u32::from_be_bytes(body[off + 4..off + 8].try_into().ok()?) as u128;
        total_samples = total_samples.saturating_add(samples);
        total_delta = total_delta.saturating_add(samples.saturating_mul(delta));
    }
    if total_samples > 0 && total_delta > 0 {
        Some((total_samples, total_delta))
    } else {
        None
    }
}

fn parse_tkhd_size(body: &[u8]) -> Option<(i64, i64)> {
    if body.len() < 84 {
        return None;
    }
    let (matrix_off, size_off) = if body[0] == 1 {
        if body.len() < 96 {
            return None;
        }
        (52usize, 88usize)
    } else {
        (40usize, 76usize)
    };
    let w_raw = u32::from_be_bytes(body[size_off..size_off + 4].try_into().ok()?);
    let h_raw = u32::from_be_bytes(body[size_off + 4..size_off + 8].try_into().ok()?);
    let mut w = (w_raw >> 16) as i64;
    let mut h = (h_raw >> 16) as i64;
    if w <= 0 || h <= 0 {
        return None;
    }
    // Check 3x3 display matrix [a, b, u, c, d, v, x, y, w] for 90/270 deg rotation.
    let a = i32::from_be_bytes(body[matrix_off..matrix_off + 4].try_into().ok()?);
    let b = i32::from_be_bytes(body[matrix_off + 4..matrix_off + 8].try_into().ok()?);
    let c = i32::from_be_bytes(body[matrix_off + 12..matrix_off + 16].try_into().ok()?);
    let d = i32::from_be_bytes(body[matrix_off + 16..matrix_off + 20].try_into().ok()?);
    if b.unsigned_abs() > a.unsigned_abs() && c.unsigned_abs() > d.unsigned_abs() {
        std::mem::swap(&mut w, &mut h);
    }
    Some((w, h))
}

fn find_cover(moov: &[u8]) -> Option<Vec<u8>> {
    let mut found = None;
    walk(moov, 0, moov.len(), &mut |typ, body| {
        if typ == b"covr" {
            found = jpeg_from_covr(body);
            return false;
        }
        true
    });
    found
}

fn jpeg_from_covr(covr: &[u8]) -> Option<Vec<u8>> {
    let mut jpeg = None;
    walk(covr, 0, covr.len(), &mut |typ, body| {
        if typ == b"data" && body.len() > 8 {
            let payload = &body[8..];
            if payload.starts_with(&[0xFF, 0xD8, 0xFF]) {
                jpeg = Some(payload.to_vec());
                return false;
            }
        }
        true
    });
    if jpeg.is_some() {
        return jpeg;
    }
    let start = covr.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF])?;
    let end = covr[start..]
        .windows(2)
        .rposition(|w| w == [0xFF, 0xD9])
        .map(|i| start + i + 2)?;
    Some(covr[start..end].to_vec())
}

fn walk<'a>(
    buf: &'a [u8],
    offset: usize,
    end: usize,
    f: &mut dyn FnMut(&[u8; 4], &'a [u8]) -> bool,
) {
    walk_depth(buf, offset, end, 0, f);
}

fn walk_depth<'a>(
    buf: &'a [u8],
    mut offset: usize,
    end: usize,
    depth: usize,
    f: &mut dyn FnMut(&[u8; 4], &'a [u8]) -> bool,
) {
    if depth >= MAX_ATOM_DEPTH || end > buf.len() {
        return;
    }
    while offset.checked_add(8).is_some_and(|hdr_end| hdr_end <= end) {
        let Ok(size_bytes) = buf[offset..offset + 4].try_into() else {
            break;
        };
        let Ok(typ) = <[u8; 4]>::try_from(&buf[offset + 4..offset + 8]) else {
            break;
        };
        let size32 = u32::from_be_bytes(size_bytes) as usize;
        let (size, header) = if size32 == 1 {
            if offset.checked_add(16).is_none_or(|ext_end| ext_end > end) {
                break;
            }
            let Ok(ext_bytes) = buf[offset + 8..offset + 16].try_into() else {
                break;
            };
            let Ok(size) = usize::try_from(u64::from_be_bytes(ext_bytes)) else {
                break;
            };
            (size, 16usize)
        } else if size32 == 0 {
            (end - offset, 8usize)
        } else {
            (size32, 8usize)
        };
        let Some(atom_end) = offset.checked_add(size) else {
            break;
        };
        if size < header || atom_end > end {
            break;
        }
        let body = &buf[offset + header..atom_end];
        if !f(&typ, body) {
            return;
        }
        if matches!(
            &typ,
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"udta" | b"meta" | b"ilst" | b"covr"
        ) {
            let nested = if &typ == b"meta" {
                let is_quicktime_meta = body.len() >= 8
                    && matches!(&body[4..8], b"hdlr" | b"ilst" | b"keys" | b"data" | b"free");
                if is_quicktime_meta || body.len() < 4 {
                    body
                } else {
                    &body[4..]
                }
            } else {
                body
            };
            walk_depth(nested, 0, nested.len(), depth + 1, f);
        }
        offset = atom_end;
    }
}

pub fn sibling_proxy(path: &str) -> Option<String> {
    let p = Path::new(path);
    for ext in ["LRF", "lrf", "LRV", "lrv"] {
        let cand = p.with_extension(ext);
        if cand.is_file() {
            return Some(cand.to_string_lossy().into_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_cover_and_probe_from_trailing_moov() {
        let jpeg = [0xFF, 0xD8, 0xFF, 0xD9];
        let mut data_body = vec![0, 0, 0, 13, 0, 0, 0, 0];
        data_body.extend_from_slice(&jpeg);
        let covr = atom(b"covr", &atom(b"data", &data_body));
        let ilst = atom(b"ilst", &covr);
        let mut meta_body = vec![0, 0, 0, 0];
        meta_body.extend_from_slice(&ilst);
        let meta = atom(b"meta", &meta_body);
        let udta = atom(b"udta", &meta);

        let mut mvhd = vec![0, 0, 0, 0];
        mvhd.extend_from_slice(&0u32.to_be_bytes());
        mvhd.extend_from_slice(&0u32.to_be_bytes());
        mvhd.extend_from_slice(&1000u32.to_be_bytes());
        mvhd.extend_from_slice(&2500u32.to_be_bytes());
        mvhd.extend_from_slice(&[0u8; 80]);
        let mvhd = atom(b"mvhd", &mvhd);

        let mut tkhd = vec![0u8; 84];
        let n = tkhd.len();
        tkhd[n - 8..n - 4].copy_from_slice(&(1920u32 << 16).to_be_bytes());
        tkhd[n - 4..].copy_from_slice(&(1080u32 << 16).to_be_bytes());
        let tkhd = atom(b"tkhd", &tkhd);
        let mut hdlr = vec![0u8; 12];
        hdlr[8..12].copy_from_slice(b"vide");
        let hdlr = atom(b"hdlr", &hdlr);
        let mdia = atom(b"mdia", &hdlr);
        let trak = atom(b"trak", &[tkhd, mdia].concat());
        let moov = atom(b"moov", &[mvhd, trak, udta].concat());
        let ftyp = atom(b"ftyp", b"isom");

        let dir = std::env::temp_dir().join(format!("cullreel-mp4-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clip.mp4");
        let mut f = File::create(&path).unwrap();
        f.write_all(&ftyp).unwrap();
        f.write_all(&atom(b"mdat", &[0u8; 32])).unwrap();
        f.write_all(&moov).unwrap();
        drop(f);

        let p = path.to_str().unwrap();
        let probe = probe(p).expect("probe");
        assert!((probe.duration - 2.5).abs() < 0.001);
        assert_eq!((probe.w, probe.h), (1920, 1080));
        assert_eq!(cover_jpeg(p).unwrap(), jpeg);
        let (probe2, cover2) = probe_and_cover(p).expect("probe_and_cover");
        assert!((probe2.duration - 2.5).abs() < 0.001);
        assert_eq!(cover2.unwrap(), jpeg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotates_portrait_tkhd_and_computes_vfr_fps() {
        let mut mvhd = vec![0u8; 96];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&3317u32.to_be_bytes());
        let mvhd = atom(b"mvhd", &mvhd);

        let mut tkhd = vec![0u8; 84];
        // 90-degree rotation matrix at offset 40: a=0, b=+1<<16, c=-1<<16, d=0
        tkhd[44..48].copy_from_slice(&(1i32 << 16).to_be_bytes());
        tkhd[52..56].copy_from_slice(&(-(1i32 << 16)).to_be_bytes());
        tkhd[76..80].copy_from_slice(&(1920u32 << 16).to_be_bytes());
        tkhd[80..84].copy_from_slice(&(1080u32 << 16).to_be_bytes());
        let tkhd = atom(b"tkhd", &tkhd);

        let mut hdlr = vec![0u8; 12];
        hdlr[8..12].copy_from_slice(b"vide");
        let hdlr = atom(b"hdlr", &hdlr);

        let mut mdhd = vec![0u8; 20];
        mdhd[12..16].copy_from_slice(&6000u32.to_be_bytes()); // timescale 6000
        let mdhd = atom(b"mdhd", &mdhd);

        // VFR stts: 1 frame @ delta 100 (60fps) + 99 frames @ delta 200 (30fps) => avg ~30.15 fps
        let mut stts = vec![0u8; 24];
        stts[4..8].copy_from_slice(&2u32.to_be_bytes());
        stts[8..12].copy_from_slice(&1u32.to_be_bytes());
        stts[12..16].copy_from_slice(&100u32.to_be_bytes());
        stts[16..20].copy_from_slice(&99u32.to_be_bytes());
        stts[20..24].copy_from_slice(&200u32.to_be_bytes());
        let stbl = atom(b"stbl", &atom(b"stts", &stts));
        let minf = atom(b"minf", &stbl);
        let mdia = atom(b"mdia", &[mdhd, hdlr, minf].concat());
        let trak = atom(b"trak", &[tkhd, mdia].concat());
        let moov = atom(b"moov", &[mvhd, trak].concat());

        let p = probe_moov(&moov).expect("probe_moov");
        assert_eq!((p.w, p.h), (1080, 1920));
        assert!(
            (p.fps - 30.15).abs() < 0.05,
            "expected ~30.15 fps, got {}",
            p.fps
        );
    }

    #[test]
    fn rejects_oversized_moov_without_panic() {
        let dir = std::env::temp_dir().join(format!("cullreel-badmp4-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("corrupt.mp4");
        let mut f = File::create(&path).unwrap();
        // Extended 64-bit size box claiming 2 GiB moov inside a 24-byte file.
        f.write_all(&1u32.to_be_bytes()).unwrap();
        f.write_all(b"moov").unwrap();
        f.write_all(&(2u64 << 30).to_be_bytes()).unwrap();
        f.write_all(&[0u8; 8]).unwrap();
        drop(f);
        assert!(probe(path.to_str().unwrap()).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_samples_in_the_tables() {
        let words = |v: &[u32]| v.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
        // 4 samples of 10 ticks, then 6 of 5.
        let stts = words(&[0, 2, 4, 10, 6, 5]);
        assert_eq!(sample_at(&stts, 0), Some(0));
        assert_eq!(sample_at(&stts, 39), Some(3));
        assert_eq!(sample_at(&stts, 46), Some(5));
        assert_eq!(sample_at(&stts, 9999), Some(9));
        assert_eq!(sample_at(&words(&[0, 0]), 5), None);
        let stss = words(&[0, 3, 1, 5, 9]);
        assert_eq!(nearest_sync_sample(&stss, 0), Some(0));
        assert_eq!(nearest_sync_sample(&stss, 5), Some(4));
        assert_eq!(nearest_sync_sample(&stss, 9), Some(8));
        assert_eq!(nearest_sync_sample(&words(&[0, 0]), 3), None);

        // Chunks 1-2 hold 3 samples each, chunk 3 holds 4.
        let stsz = words(&[0, 0, 10, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        let stsc = words(&[0, 2, 1, 3, 1, 3, 4, 2]);
        let stco = words(&[0, 3, 100, 200, 300]);
        let at = |n| locate_sample(&stsz, &stsc, &stco, false, n).map(|p| (p.offset, p.len));
        assert_eq!(at(0), Some((100, 1)));
        assert_eq!(at(5), Some((209, 6)));
        assert_eq!(at(8), Some((315, 9)));
        assert_eq!(at(10), None);
        let co64 = words(&[0, 3, 0, 100, 1, 200, 2, 300]);
        let p = locate_sample(&stsz, &stsc, &co64, true, 6).unwrap();
        assert_eq!((p.offset, p.len, p.description), ((2 << 32) + 300, 7, 2));
        // Damaged tables end the search.
        for cut in 0..stsc.len() {
            let _ = locate_sample(&stsz, &stsc[..cut], &stco, false, 8);
        }
        assert!(locate_sample(&stsz, &words(&[0, 1, 1, 0, 1]), &stco, false, 0).is_none());
    }

    #[test]
    fn probe_optional_external_mp4() {
        let Ok(path) = std::env::var("CULLREEL_TEST_MP4") else {
            return;
        };
        let (info, cover) = probe_and_cover(&path).expect("external mp4 probe");
        assert!(info.duration > 0.0);
        assert!(info.w > 0 && info.h > 0);
        if let Some(jpeg) = cover {
            assert!(jpeg.starts_with(&[0xFF, 0xD8, 0xFF]));
        }
    }
}
