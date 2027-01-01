use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use image::DynamicImage;
use serde_json::{json, Value};

use crate::media::{
    fingerprint, gray_stats, parse_iso_timestamp, resize_max, save_filmstrip, save_jpeg, tenengrad,
    to_gray,
};

const SAMPLE_SIDE: u32 = 320;
const STRIP_W: u32 = 160;
const STRIP_H: u32 = 90;

pub fn ffmpeg_ready() -> bool {
    static READY: OnceLock<bool> = OnceLock::new();
    *READY.get_or_init(|| {
        Command::new("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
            && Command::new("ffprobe")
                .arg("-version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
    })
}

pub fn op_video_fast(req: &Value) -> Value {
    let Some(path) = req.get("path").and_then(|v| v.as_str()) else {
        return json!({"error": "missing path"});
    };
    let (info, cover) = match crate::mp4::probe_and_cover(path) {
        Some(pair) => pair,
        None => match probe(path) {
            Some(info) => (info, crate::mp4::cover_jpeg(path)),
            None => return json!({"error": "unreadable"}),
        },
    };
    let thumb_path = req.get("thumb").and_then(|v| v.as_str()).unwrap_or("");
    let max_px = req.get("max_px").and_then(|v| v.as_u64()).unwrap_or(480) as u32;
    let mut out = json!({
        "ok": true,
        "duration": (info.duration * 100.0).round() / 100.0,
        "w": info.w,
        "h": info.h,
        "fps": (info.fps * 100.0).round() / 100.0,
        "has_audio": info.has_audio,
        "thumb": false,
    });
    if let Some(taken) = info.taken {
        out["taken"] = json!(taken);
    }
    if !thumb_path.is_empty() {
        if let Some(img) = video_thumb(path, info.duration, max_px, cover.as_deref()) {
            out["thumb"] = json!(save_jpeg(&img, thumb_path, 75));
        }
    }
    out
}

fn video_thumb(
    path: &str,
    duration: f64,
    max_px: u32,
    cover: Option<&[u8]>,
) -> Option<DynamicImage> {
    if let Some(jpeg) = cover {
        if let Ok(img) = image::load_from_memory(jpeg) {
            return Some(resize_max(&img, max_px));
        }
    }
    let src = crate::mp4::sibling_proxy(path).unwrap_or_else(|| path.to_string());
    let t = (duration * 0.25).min(1.0);
    crate::mp4::key_frame_clip(&src, t)
        .and_then(|clip| decode_clip_frame(&clip, max_px))
        .or_else(|| extract_frame(&src, t, max_px))
}

pub fn op_video_analyze(req: &Value) -> Value {
    let Some(path) = req.get("path").and_then(|v| v.as_str()) else {
        return json!({"error": "missing path"});
    };
    let Some(info) = probe(path) else {
        return json!({"error": "unreadable"});
    };
    let strip_path = req.get("strip").and_then(|v| v.as_str()).unwrap_or("");
    let thumb_path = req.get("thumb").and_then(|v| v.as_str()).unwrap_or("");
    let times = sample_times(info.duration);
    let frame_src = crate::mp4::sibling_proxy(path).unwrap_or_else(|| path.to_string());
    let decoded_frames = extract_frames(&frame_src, &times, info.duration, SAMPLE_SIDE);
    let mut frames = Vec::with_capacity(decoded_frames.len());
    let mut images = Vec::with_capacity(decoded_frames.len());
    for (t, img) in decoded_frames {
        let gray = to_gray(&img);
        let (gw, gh) = gray.dimensions();
        let sharp = tenengrad(gray.as_raw(), gw, 0, 0, gw, gh);
        let (mean, std_dev, blown, crushed) = gray_stats(gray.as_raw(), 4);
        let fp = fingerprint(&img);
        frames.push(Frame {
            t: (t * 100.0).round() / 100.0,
            sharp,
            mean,
            std_dev,
            blown,
            crushed,
            dhash: fp.dhash64,
            dhash_hex: fp.dhash_hex,
            color: fp.color,
            color_hex: fp.color_hex,
            motion_dhash: 0,
            motion_color: 0.0,
            cut: false,
            reason: String::new(),
        });
        images.push(img);
    }
    if frames.is_empty() {
        return json!({"error": "no_frames"});
    }

    for idx in 1..frames.len() {
        let prev = frames[idx - 1].dhash;
        let cur = frames[idx].dhash;
        frames[idx].motion_dhash = (prev ^ cur).count_ones();
        let mut cdiff = 0.0;
        for k in 0..48 {
            cdiff += (frames[idx - 1].color[k] as i32 - frames[idx].color[k] as i32).unsigned_abs()
                as f64;
        }
        frames[idx].motion_color = cdiff / 48.0;
    }
    if frames.len() > 1 {
        frames[0].motion_dhash = frames[1].motion_dhash;
        frames[0].motion_color = frames[1].motion_color;
    }

    let mut sorted_sharp: Vec<f64> = frames.iter().map(|f| f.sharp).collect();
    sorted_sharp.sort_by(|a, b| a.total_cmp(b));
    let ref_sharp =
        sorted_sharp[((sorted_sharp.len() as f64 * 0.75) as usize).min(sorted_sharp.len() - 1)];

    for frame in &mut frames {
        let mut reason = "";
        if frame.mean < 20.0 || frame.crushed > 0.72 {
            reason = "dark";
        } else if frame.blown > 0.65 || frame.mean > 240.0 {
            reason = "blank";
        } else if frame.std_dev < 15.0 {
            reason = "empty";
        } else if frame.sharp < 55.0 {
            reason = "blur";
        } else if frame.motion_dhash >= 24
            && frame.motion_color >= 28.0
            && frame.sharp < 180.0_f64.max(ref_sharp * 0.55)
        {
            reason = "shake";
        } else if ref_sharp > 260.0 && frame.sharp < ref_sharp * 0.24 {
            reason = "blur";
        }
        if !reason.is_empty() {
            frame.cut = true;
            frame.reason = reason.to_string();
        }
    }

    if frames.len() >= 3 {
        let orig = frames.clone();
        for idx in 1..(frames.len() - 1) {
            if orig[idx].cut && !orig[idx - 1].cut && !orig[idx + 1].cut {
                if orig[idx].reason == "shake" || orig[idx].reason == "blur" {
                    frames[idx].cut = false;
                    frames[idx].reason.clear();
                }
            } else if !orig[idx].cut && orig[idx - 1].cut && orig[idx + 1].cut {
                frames[idx].cut = true;
                frames[idx].reason = orig[idx - 1].reason.clone();
            }
        }
    }

    let mut bounds = vec![0.0];
    for idx in 0..(frames.len() - 1) {
        bounds.push((((frames[idx].t + frames[idx + 1].t) * 0.5) * 100.0).round() / 100.0);
    }
    bounds.push((info.duration * 100.0).round() / 100.0);

    let mut segments = Vec::new();
    let mut seg_idx = 0;
    while seg_idx < frames.len() {
        let is_cut = frames[seg_idx].cut;
        let mut end_idx = seg_idx;
        let mut counts: Vec<(String, usize)> = Vec::new();
        while end_idx < frames.len() && frames[end_idx].cut == is_cut {
            if !frames[end_idx].reason.is_empty() {
                if let Some(slot) = counts
                    .iter_mut()
                    .find(|(r, _)| r == &frames[end_idx].reason)
                {
                    slot.1 += 1;
                } else {
                    counts.push((frames[end_idx].reason.clone(), 1));
                }
            }
            end_idx += 1;
        }
        let main_reason = counts
            .into_iter()
            .max_by_key(|(_, n)| *n)
            .map(|(r, _)| r)
            .unwrap_or_default();
        segments.push(json!({
            "start": bounds[seg_idx],
            "end": bounds[end_idx],
            "cut": is_cut,
            "reason": main_reason
        }));
        seg_idx = end_idx;
    }

    let kept_sec: f64 = segments
        .iter()
        .filter(|s| !s.get("cut").and_then(|v| v.as_bool()).unwrap_or(false))
        .map(|s| {
            s.get("end").and_then(|v| v.as_f64()).unwrap_or(0.0)
                - s.get("start").and_then(|v| v.as_f64()).unwrap_or(0.0)
        })
        .sum();
    let cut_sec = (info.duration - kept_sec).max(0.0);
    let usable = (kept_sec / info.duration.max(0.01)).clamp(0.0, 1.0);
    let kept: Vec<&Frame> = frames.iter().filter(|f| !f.cut).collect();
    let eval: Vec<&Frame> = if kept.is_empty() {
        frames.iter().collect()
    } else {
        kept.clone()
    };
    let mut sharp_vals: Vec<f64> = eval.iter().map(|f| f.sharp).collect();
    sharp_vals.sort_by(|a, b| a.total_cmp(b));
    let med_sharp = sharp_vals[sharp_vals.len() / 2];
    let avg_exposure = eval
        .iter()
        .map(|f| exposure_score(f.mean, f.blown, f.crushed))
        .sum::<f64>()
        / eval.len() as f64;
    let avg_motion = eval
        .iter()
        .map(|f| f.motion_dhash as f64 * 2.5 + f.motion_color * 1.2)
        .sum::<f64>()
        / eval.len() as f64;
    let stability = (100.0 - (avg_motion - 12.0).max(0.0) * 1.4).clamp(0.0, 100.0);
    let mut reasons: Vec<String> = frames
        .iter()
        .filter(|f| f.cut && !f.reason.is_empty())
        .map(|f| f.reason.clone())
        .collect();
    reasons.sort();
    reasons.dedup();

    let kf_source: Vec<&Frame> = if kept.is_empty() {
        frames.iter().collect()
    } else {
        kept
    };
    let kf_count = kf_source.len().min(5);
    let mut keyframes = Vec::new();
    for k in 0..kf_count {
        let pick = if kf_count == 1 {
            kf_source.len() / 2
        } else {
            k * (kf_source.len() - 1) / (kf_count - 1)
        };
        let f = kf_source[pick];
        keyframes.push(json!({"t": f.t, "dhash": f.dhash_hex, "color": f.color_hex}));
    }

    if !thumb_path.is_empty() && !Path::new(thumb_path).exists() {
        let best = frames
            .iter()
            .position(|f| !f.cut)
            .unwrap_or(images.len() / 2);
        let _ = save_jpeg(&images[best.min(images.len() - 1)], thumb_path, 75);
    }
    let mut strip_saved = false;
    if !strip_path.is_empty() {
        strip_saved = save_filmstrip(&images, strip_path, STRIP_W, STRIP_H);
    }

    let mut out = json!({
        "v": crate::db::VIDEO_VERSION,
        "duration": (info.duration * 100.0).round() / 100.0,
        "w": info.w,
        "h": info.h,
        "fps": (info.fps * 100.0).round() / 100.0,
        "has_audio": info.has_audio,
        "usable_ratio": (usable * 1000.0).round() / 1000.0,
        "cut_seconds": (cut_sec * 100.0).round() / 100.0,
        "junk_clip": usable < 0.15 || (info.duration < 2.0 && usable < 0.5),
        "needs_trim": cut_sec >= 0.8 && usable >= 0.15,
        "sharp": (med_sharp * 10.0).round() / 10.0,
        "exposure": avg_exposure.round() as i64,
        "stability": stability.round() as i64,
        "faces": 0,
        "reasons": reasons,
        "keyframes": keyframes,
        "segments": segments,
        "strip_n": if strip_saved { images.len() } else { 0 },
        "strip_w": STRIP_W,
        "strip_h": STRIP_H,
    });
    if let Some(taken) = info.taken {
        out["taken"] = json!(taken);
    }
    out
}

pub fn trim(src: &str, dst: &str, keep: &[[f64; 2]]) -> Value {
    if keep.is_empty() {
        return json!({"error": "Invalid trim ranges."});
    }
    let Some(info) = probe(src) else {
        return json!({"error": "Could not read video duration."});
    };
    if !ffmpeg_ready() {
        return json!({"error": "ffmpeg is required to trim videos."});
    }
    let mut ranges = Vec::new();
    let mut out_dur = 0.0;
    for pair in keep {
        let s = pair[0].clamp(0.0, info.duration);
        let e = pair[1].clamp(0.0, info.duration);
        if e - s < 0.05 {
            continue;
        }
        ranges.push((s, e));
        out_dur += e - s;
    }
    if ranges.is_empty() || out_dur < 0.05 {
        return json!({"error": "Nothing left to keep after cutting."});
    }

    let dst_path = Path::new(dst);
    let faststart = is_mp4_like(dst_path);

    // Single keep range: write straight to destination without concat overhead.
    if ranges.len() == 1 {
        let (s, e) = ranges[0];
        let _ = fs::remove_file(dst);
        if extract_range(src, dst_path, s, e, true, faststart) {
            return json!({"ok": true, "duration": (out_dur * 100.0).round() / 100.0, "preset": "passthrough"});
        }
        let _ = fs::remove_file(dst);
        if extract_range(src, dst_path, s, e, false, faststart) {
            return json!({"ok": true, "duration": (out_dur * 100.0).round() / 100.0, "preset": "highest"});
        }
        let _ = fs::remove_file(dst);
        return json!({"error": "Export failed for this video format."});
    }

    let tmp = std::env::temp_dir().join(format!("cullreel-trim-{}", rand::random::<u64>()));
    if fs::create_dir_all(&tmp).is_err() {
        return json!({"error": "Could not create a temp folder for trim."});
    }

    // Try full passthrough first; if any segment or concat fails, re-encode every segment
    // uniformly so we never mix stream-copied and re-encoded segments in a single concat.
    let part_ext = intermediate_ext(dst_path);
    let preset = if trim_multi(src, dst_path, &tmp, &ranges, part_ext, true, faststart) {
        "passthrough"
    } else if trim_multi(src, dst_path, &tmp, &ranges, part_ext, false, faststart) {
        "highest"
    } else {
        let _ = fs::remove_file(dst);
        let _ = fs::remove_dir_all(&tmp);
        return json!({"error": "Export failed for this video format."});
    };
    let _ = fs::remove_dir_all(&tmp);
    json!({"ok": true, "duration": (out_dur * 100.0).round() / 100.0, "preset": preset})
}

fn is_mp4_like(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("mp4" | "m4v" | "mov")
    )
}

fn intermediate_ext(dst: &Path) -> &'static str {
    match dst
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4" | "m4v") => "mp4",
        Some("mov") => "mov",
        Some("avi") => "avi",
        _ => "mkv",
    }
}

fn escape_concat_path(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "'\\''")
}

fn trim_multi(
    src: &str,
    dst: &Path,
    tmp: &Path,
    ranges: &[(f64, f64)],
    part_ext: &str,
    copy: bool,
    faststart: bool,
) -> bool {
    let prefix = if copy { "copy" } else { "enc" };
    let mut parts = Vec::with_capacity(ranges.len());
    for (i, &(s, e)) in ranges.iter().enumerate() {
        let part = tmp.join(format!("{prefix}_{i}.{part_ext}"));
        if !extract_range(src, &part, s, e, copy, false) {
            return false;
        }
        parts.push(part);
    }
    let list = tmp.join(format!("concat_{prefix}.txt"));
    let mut body = String::new();
    for p in &parts {
        body.push_str(&format!("file '{}'\n", escape_concat_path(p)));
    }
    if fs::write(&list, body).is_err() {
        return false;
    }
    let _ = fs::remove_file(dst);
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
    ])
    .arg(&list)
    .args([
        "-map",
        "0:v:0",
        "-map",
        "0:a?",
        "-c",
        "copy",
        "-map_metadata",
        "0",
    ]);
    if faststart {
        cmd.args(["-movflags", "+faststart"]);
    }
    cmd.arg(dst)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
        && fs::metadata(dst).map(|m| m.len() > 0).unwrap_or(false)
}

fn extract_range(src: &str, dst: &Path, start: f64, end: f64, copy: bool, faststart: bool) -> bool {
    let dur = (end - start).max(0.05);
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-ss",
        &format!("{start:.3}"),
        "-i",
        src,
        "-t",
        &format!("{dur:.3}"),
        "-map",
        "0:v:0",
        "-map",
        "0:a?",
        "-map_metadata",
        "0",
    ]);
    if copy {
        cmd.args(["-c", "copy", "-avoid_negative_ts", "make_zero"]);
    } else {
        cmd.args([
            "-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p", "-c:a",
            "aac",
        ]);
    }
    if faststart {
        cmd.args(["-movflags", "+faststart"]);
    }
    cmd.arg(dst)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
        && fs::metadata(dst).map(|m| m.len() > 0).unwrap_or(false)
}

use crate::mp4::Probe;

fn probe(path: &str) -> Option<Probe> {
    if let Some(info) = crate::mp4::probe(path) {
        return Some(info);
    }
    probe_ffprobe(path)
}

fn probe_ffprobe(path: &str) -> Option<Probe> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            path,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let streams = v.get("streams")?.as_array()?;
    let video = streams.iter().find(|s| {
        s.get("codec_type").and_then(|x| x.as_str()) == Some("video")
            && s.get("disposition")
                .and_then(|d| d.get("attached_pic"))
                .and_then(|x| x.as_i64())
                .unwrap_or(0)
                == 0
    })?;
    let duration = v
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|d| d.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| {
            video
                .get("duration")
                .and_then(|d| d.as_str())
                .and_then(|s| s.parse().ok())
        })
        .unwrap_or(0.0);
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let mut w = video.get("width").and_then(|x| x.as_i64()).unwrap_or(0);
    let mut h = video.get("height").and_then(|x| x.as_i64()).unwrap_or(0);
    if is_quarter_turn_rotation(stream_rotation(video)) {
        std::mem::swap(&mut w, &mut h);
    }
    let fps = parse_rate(
        video
            .get("avg_frame_rate")
            .and_then(|x| x.as_str())
            .unwrap_or("0/1"),
    )
    .or_else(|| {
        parse_rate(
            video
                .get("r_frame_rate")
                .and_then(|x| x.as_str())
                .unwrap_or("0/1"),
        )
    })
    .unwrap_or(0.0);
    let has_audio = streams
        .iter()
        .any(|s| s.get("codec_type").and_then(|x| x.as_str()) == Some("audio"));
    let taken = v
        .get("format")
        .and_then(|f| f.get("tags"))
        .and_then(|t| t.get("creation_time"))
        .and_then(|x| x.as_str())
        .or_else(|| {
            video
                .get("tags")
                .and_then(|t| t.get("creation_time"))
                .and_then(|x| x.as_str())
        })
        .and_then(parse_iso_timestamp);
    Some(Probe {
        duration,
        w,
        h,
        fps,
        has_audio,
        taken,
    })
}

fn stream_rotation(video: &Value) -> Option<i64> {
    if let Some(rot) = video
        .get("tags")
        .and_then(|t| t.get("rotate"))
        .and_then(parse_rotation_value)
    {
        return Some(rot);
    }
    video
        .get("side_data_list")
        .and_then(|v| v.as_array())?
        .iter()
        .find_map(|sd| sd.get("rotation").and_then(parse_rotation_value))
}

fn parse_rotation_value(v: &Value) -> Option<i64> {
    if let Some(i) = v.as_i64() {
        return Some(i);
    }
    if let Some(f) = v.as_f64() {
        return Some(f.round() as i64);
    }
    v.as_str()?
        .trim()
        .parse::<f64>()
        .ok()
        .map(|f| f.round() as i64)
}

fn is_quarter_turn_rotation(rot: Option<i64>) -> bool {
    let Some(r) = rot else {
        return false;
    };
    let norm = r.rem_euclid(360);
    norm == 90 || norm == 270
}

fn parse_rate(s: &str) -> Option<f64> {
    let (a, b) = s.split_once('/')?;
    let n: f64 = a.parse().ok()?;
    let d: f64 = b.parse().ok()?;
    if d == 0.0 {
        None
    } else {
        Some(n / d)
    }
}

fn sample_times(duration: f64) -> Vec<f64> {
    if duration <= 0.05 {
        return vec![0.0];
    }
    let max_frames = 18;
    let step = if duration <= 8.0 {
        0.65
    } else if duration <= 22.0 {
        1.25
    } else {
        duration / max_frames as f64
    };
    let mut times = Vec::new();
    let mut t = (step * 0.35).min(duration * 0.2);
    while t < duration - 0.05 && times.len() < max_frames {
        times.push(t);
        t += step;
    }
    if times.is_empty() {
        times.push(duration / 2.0);
    }
    times
}

fn extract_frames(
    path: &str,
    times: &[f64],
    duration: f64,
    max_px: u32,
) -> Vec<(f64, DynamicImage)> {
    // For short clips (<= 25s), decode all sampled frames in a single ffmpeg pass instead of
    // spawning up to 18 separate processes. For longer clips, fast input-seeking avoids full decode.
    if times.len() > 2 && duration <= 25.0 {
        if let Some(batch) = extract_frames_single_pass(path, times, max_px) {
            if batch.len() == times.len() {
                return batch;
            }
        }
    }
    let mut out = Vec::with_capacity(times.len());
    for &t in times {
        if let Some(img) = extract_frame(path, t, max_px) {
            out.push((t, img));
        }
    }
    out
}

fn extract_frames_single_pass(
    path: &str,
    times: &[f64],
    max_px: u32,
) -> Option<Vec<(f64, DynamicImage)>> {
    if times.len() < 2 {
        return None;
    }
    let step = times[1] - times[0];
    if !step.is_finite() || step <= 0.01 {
        return None;
    }
    let fps = 1.0 / step;
    // `round=up` picks the frame on screen at each time. The default picks one half a step later.
    let vf = format!(
        "fps=fps={fps:.6}:start_time={t0:.4}:round=up:eof_action=pass,scale='min({max_px},iw)':'min({max_px},ih)':force_original_aspect_ratio=decrease",
        t0 = times[0]
    );
    let out = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            path,
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &vf,
            "-frames:v",
            &times.len().to_string(),
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    let chunks = split_mjpeg_stream(&out.stdout);
    if chunks.is_empty() {
        return None;
    }
    let mut decoded = Vec::with_capacity(chunks.len());
    for (idx, bytes) in chunks.into_iter().take(times.len()).enumerate() {
        if let Ok(img) = image::load_from_memory(bytes) {
            decoded.push((times[idx], img));
        }
    }
    Some(decoded)
}

/// Split a concatenated MJPEG `image2pipe` stream into individual JPEG frames by walking
/// JPEG marker segments so embedded bytes cannot trigger false splits.
fn split_mjpeg_stream(buf: &[u8]) -> Vec<&[u8]> {
    let mut frames = Vec::new();
    let mut i = 0usize;
    while i + 2 <= buf.len() {
        // Find SOI (FF D8)
        let Some(rel) = buf[i..].windows(2).position(|w| w == [0xFF, 0xD8]) else {
            break;
        };
        let start = i + rel;
        let mut pos = start + 2;
        let mut end = None;
        while pos + 2 <= buf.len() {
            if buf[pos] != 0xFF {
                pos += 1;
                continue;
            }
            while pos < buf.len() && buf[pos] == 0xFF {
                pos += 1;
            }
            if pos >= buf.len() {
                break;
            }
            let marker = buf[pos];
            pos += 1;
            if marker == 0xD9 {
                end = Some(pos);
                break;
            }
            if marker == 0x00 || (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
                continue;
            }
            if marker == 0xDA {
                // Start of Scan: skip header length, then scan entropy data until unescaped FF D9.
                if pos + 2 > buf.len() {
                    break;
                }
                let seg_len = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
                if seg_len < 2 || pos + seg_len > buf.len() {
                    break;
                }
                pos += seg_len;
                while pos + 1 < buf.len() {
                    if buf[pos] == 0xFF {
                        let next = buf[pos + 1];
                        if next == 0x00 || (0xD0..=0xD7).contains(&next) {
                            pos += 2;
                            continue;
                        }
                        if next == 0xFF {
                            pos += 1;
                            continue;
                        }
                        if next == 0xD9 {
                            end = Some(pos + 2);
                            pos += 2;
                            break;
                        }
                        break;
                    }
                    pos += 1;
                }
                if end.is_some() {
                    break;
                }
                continue;
            }
            if pos + 2 > buf.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
            if seg_len < 2 || pos + seg_len > buf.len() {
                break;
            }
            pos += seg_len;
        }
        if let Some(frame_end) = end {
            frames.push(&buf[start..frame_end]);
            i = frame_end;
        } else {
            break;
        }
    }
    frames
}

fn fit_filter(max_px: u32) -> String {
    format!(
        "scale='min({0},iw)':'min({0},ih)':force_original_aspect_ratio=decrease",
        max_px
    )
}

/// The first frame of a small MP4/MOV in memory.
fn decode_clip_frame(clip: &[u8], max_px: u32) -> Option<DynamicImage> {
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error"])
        // One frame gains nothing from the many decoder threads ffmpeg would start.
        .args(["-threads", "1", "-f", "mov", "-i", "pipe:0"])
        .args(["-frames:v", "1", "-vf", &fit_filter(max_px)])
        .args(["-f", "image2pipe", "-vcodec", "mjpeg", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let out = std::thread::scope(|s| {
        // ffmpeg may stop reading early, which is fine.
        s.spawn(move || stdin.write_all(clip));
        child.wait_with_output()
    })
    .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    image::load_from_memory(&out.stdout).ok()
}

fn extract_frame(path: &str, t: f64, max_px: u32) -> Option<DynamicImage> {
    let vf = fit_filter(max_px);
    let out = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &format!("{t:.3}"),
            "-i",
            path,
            "-an",
            "-sn",
            "-dn",
            "-frames:v",
            "1",
            "-vf",
            &vf,
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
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

fn exposure_score(mean: f64, blown: f64, crushed: f64) -> f64 {
    (100.0
        - 250.0 * (blown - 0.05).max(0.0)
        - 150.0 * (crushed - 0.30).max(0.0)
        - 2.5 * (45.0 - mean).max(0.0)
        - 2.5 * (mean - 215.0).max(0.0))
    .clamp(0.0, 100.0)
}

#[derive(Clone)]
struct Frame {
    t: f64,
    sharp: f64,
    mean: f64,
    std_dev: f64,
    blown: f64,
    crushed: f64,
    dhash: u64,
    dhash_hex: String,
    color: [u8; 48],
    color_hex: String,
    motion_dhash: u32,
    motion_color: f64,
    cut: bool,
    reason: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;
    use image::{Rgb, RgbImage};

    #[test]
    fn reads_rotation_from_side_data_and_tags() {
        let sd = json!({
            "side_data_list": [
                {"side_data_type": "Display Matrix", "rotation": -90}
            ]
        });
        assert!(is_quarter_turn_rotation(stream_rotation(&sd)));

        let sd_180 = json!({
            "side_data_list": [{"rotation": -180}]
        });
        assert!(!is_quarter_turn_rotation(stream_rotation(&sd_180)));

        let tag = json!({"tags": {"rotate": "270"}});
        assert!(is_quarter_turn_rotation(stream_rotation(&tag)));
    }

    #[test]
    fn splits_concatenated_mjpeg_frames() {
        let mut combined = Vec::new();
        for c in [[200u8, 40, 40], [40, 200, 40]] {
            let mut img = RgbImage::new(32, 24);
            for p in img.pixels_mut() {
                *p = Rgb(c);
            }
            let mut frame = Vec::new();
            JpegEncoder::new_with_quality(&mut frame, 80)
                .encode_image(&img)
                .unwrap();
            combined.extend_from_slice(&frame);
        }
        let frames = split_mjpeg_stream(&combined);
        assert_eq!(frames.len(), 2);
        for bytes in frames {
            let img = image::load_from_memory(bytes).expect("valid jpeg");
            assert_eq!(img.width(), 32);
            assert_eq!(img.height(), 24);
        }
    }

    #[test]
    fn escapes_single_quotes_in_concat_paths() {
        let escaped = escape_concat_path(Path::new("/tmp/rex's clip/part 0.mp4"));
        assert_eq!(escaped, "/tmp/rex'\\''s clip/part 0.mp4");
    }

    /// A moving test picture with a key frame every half second.
    fn make_clip(dst: &Path, codec: &[&str]) -> bool {
        Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi"])
            .args(["-i", "testsrc=duration=3:size=320x240:rate=10"])
            .args(codec)
            .args(["-g", "5", "-pix_fmt", "yuv420p"])
            .arg(dst)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[test]
    fn key_frame_clip_shows_the_same_picture_as_ffmpeg() {
        if !ffmpeg_ready() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("cullreel-key-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let upright = dir.join("upright.mp4");
        assert!(make_clip(&upright, &["-c:v", "libx264", "-bf", "2"]));
        let all_key = dir.join("all-key.mov");
        assert!(make_clip(&all_key, &["-c:v", "mjpeg", "-an"]));
        let turned = dir.join("turned.mov");
        assert!(Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-display_rotation",
                "90",
                "-i"
            ])
            .arg(&upright)
            .args(["-c", "copy"])
            .arg(&turned)
            .status()
            .unwrap()
            .success());
        for (src, size) in [
            (&upright, (320, 240)),
            (&all_key, (320, 240)),
            (&turned, (240, 320)),
        ] {
            let src = src.to_str().unwrap();
            let clip = crate::mp4::key_frame_clip(src, 1.0).expect(src);
            assert!((clip.len() as u64) < fs::metadata(src).unwrap().len());
            let ours = decode_clip_frame(&clip, 480).expect(src).to_rgb8();
            let theirs = extract_frame(src, 1.0, 480).unwrap().to_rgb8();
            assert_eq!(ours.dimensions(), size, "{src}");
            assert_eq!(theirs.dimensions(), size, "{src}");
            let diff: u64 = (ours.as_raw().iter().zip(theirs.as_raw()))
                .map(|(a, b)| a.abs_diff(*b) as u64)
                .sum();
            let mean = diff as f64 / ours.as_raw().len() as f64;
            assert!(mean < 1.0, "{src}: mean difference {mean}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn analyzed_frames_are_the_ones_at_their_times() {
        if !ffmpeg_ready() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("cullreel-times-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        for duration in [6.0, 10.0] {
            // The picture gets brighter all the time, so its brightness tells its age.
            let src = dir.join(format!("{duration}.mp4"));
            assert!(Command::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i"
                ])
                .arg(format!(
                    "color=c=black:s=160x90:r=30:d={duration},format=gray,geq=lum=30+15*T"
                ))
                .args(["-c:v", "libx264", "-crf", "4", "-pix_fmt", "yuv420p"])
                .arg(&src)
                .status()
                .unwrap()
                .success());
            let src = src.to_str().unwrap();
            let times = sample_times(duration);
            let frames = extract_frames_single_pass(src, &times, 160).unwrap();
            assert_eq!(frames.len(), times.len());
            for (t, img) in &frames {
                let wanted = extract_frame(src, *t, 160).unwrap();
                let level = |img: &DynamicImage| gray_stats(to_gray(img).as_raw(), 1).0;
                let late = (level(img) - level(&wanted)) / 15.0;
                assert!(late.abs() < 0.15, "{duration} s clip at {t}: {late} s late");
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn analyze_and_trim_round_trip_with_ffmpeg() {
        if !ffmpeg_ready() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("cullreel-vid-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("clip.mp4");
        let ok = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=3:size=320x240:rate=10",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&src)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "failed to synthesize test video");

        let strip = dir.join("strip.jpg");
        let thumb = dir.join("thumb.jpg");
        let analyzed = op_video_analyze(&json!({
            "path": src.to_string_lossy(),
            "strip": strip.to_string_lossy(),
            "thumb": thumb.to_string_lossy(),
        }));
        assert!(analyzed.get("error").is_none(), "analyze error: {analyzed}");
        assert!(
            analyzed
                .get("strip_n")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                >= 3
        );
        assert!(strip.exists());
        assert!(thumb.exists());

        // Single-range trim
        let dst_single = dir.join("single.mp4");
        let r1 = trim(
            src.to_str().unwrap(),
            dst_single.to_str().unwrap(),
            &[[0.5, 2.0]],
        );
        assert_eq!(
            r1.get("ok").and_then(|v| v.as_bool()),
            Some(true),
            "single trim: {r1}"
        );
        assert!(dst_single.exists());
        let p1 = probe(dst_single.to_str().unwrap()).expect("probe single");
        assert!(
            p1.duration > 0.5 && p1.duration <= 2.6,
            "dur={}",
            p1.duration
        );

        // Multi-range trim
        let dst_multi = dir.join("multi.mp4");
        let r2 = trim(
            src.to_str().unwrap(),
            dst_multi.to_str().unwrap(),
            &[[0.0, 1.0], [2.0, 3.0]],
        );
        assert_eq!(
            r2.get("ok").and_then(|v| v.as_bool()),
            Some(true),
            "multi trim: {r2}"
        );
        assert!(dst_multi.exists());
        let p2 = probe(dst_multi.to_str().unwrap()).expect("probe multi");
        assert!(p2.duration > 1.0, "dur={}", p2.duration);

        let _ = fs::remove_dir_all(&dir);
    }
}
