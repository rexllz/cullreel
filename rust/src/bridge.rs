use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::sync::OnceLock;

#[cfg(target_os = "macos")]
use serde_json::json;
use serde_json::Value;

#[cfg(target_os = "macos")]
use crate::db::{cache_root, sha1_hex};
use crate::platform;

#[cfg(target_os = "macos")]
use std::fs;
#[cfg(target_os = "macos")]
use std::io::{BufRead, BufReader, Write};
#[cfg(target_os = "macos")]
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

#[cfg(target_os = "macos")]
static BRIDGE_BIN: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Where the Swift helper's source is, to compile it on first use.
#[cfg(target_os = "macos")]
fn repo_root() -> PathBuf {
    if let Ok(p) = std::env::var("CULLREEL_ROOT") {
        let pb = PathBuf::from(p);
        if pb.join("cullreel").exists() {
            return pb;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors() {
            if anc.join("cullreel").join("web").join("index.html").exists() {
                return anc.to_path_buf();
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn engine_ready() -> bool {
    #[cfg(target_os = "macos")]
    {
        bridge_binary().is_some()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

pub fn engine_label() -> String {
    #[cfg(target_os = "macos")]
    {
        match bridge_binary() {
            Some(bin) => bin
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            None => "unavailable".into(),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if crate::video::ffmpeg_ready() {
            "Rust media engine + ffmpeg".into()
        } else {
            "Rust media engine (photos; install ffmpeg for video)".into()
        }
    }
}

pub fn bridge_binary() -> Option<PathBuf> {
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
    #[cfg(target_os = "macos")]
    {
        BRIDGE_BIN
            .get_or_init(|| {
                let src = repo_root().join("cullreel").join("mediabridge.swift");
                let bytes = fs::read(&src).ok()?;
                let tag = &sha1_hex(&String::from_utf8_lossy(&bytes))[..10];
                let out = cache_root()
                    .join("bin")
                    .join(format!("mediabridge-{}", tag));
                if out.exists() {
                    return Some(out);
                }
                if let Some(p) = out.parent() {
                    let _ = fs::create_dir_all(p);
                }
                let status = Command::new("swiftc")
                    .args(["-O", "-o"])
                    .arg(&out)
                    .arg(&src)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .ok()?;
                if status.success() && out.exists() {
                    Some(out)
                } else {
                    None
                }
            })
            .clone()
    }
}

pub struct BridgeWorker {
    #[cfg(target_os = "macos")]
    child: Child,
    #[cfg(target_os = "macos")]
    stdin: ChildStdin,
    #[cfg(target_os = "macos")]
    stdout: BufReader<ChildStdout>,
}

impl BridgeWorker {
    pub fn spawn() -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            let bin = bridge_binary()?;
            let mut child = Command::new(bin)
                .arg("worker")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let stdin = child.stdin.take()?;
            let stdout = BufReader::new(child.stdout.take()?);
            Some(Self {
                child,
                stdin,
                stdout,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            Some(Self {})
        }
    }

    pub fn call(&mut self, req: &Value) -> Option<Value> {
        #[cfg(target_os = "macos")]
        {
            let mut line = serde_json::to_string(req).ok()?;
            line.push('\n');
            self.stdin.write_all(line.as_bytes()).ok()?;
            self.stdin.flush().ok()?;
            let mut resp = String::new();
            let n = self.stdout.read_line(&mut resp).ok()?;
            if n == 0 {
                return None;
            }
            serde_json::from_str(&resp).ok()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Some(crate::media::handle(req))
        }
    }
}

impl Drop for BridgeWorker {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

pub fn trim_video(src: &str, dst: &str, keep_ranges: &[[f64; 2]]) -> Value {
    #[cfg(target_os = "macos")]
    {
        let Some(bin) = bridge_binary() else {
            return json!({"error": "Swift compiler is required to trim videos."});
        };
        let ranges_json = serde_json::to_string(keep_ranges).unwrap_or_else(|_| "[]".into());
        match Command::new(bin)
            .args(["trim", src, dst, &ranges_json])
            .output()
        {
            Ok(out) => serde_json::from_slice(&out.stdout)
                .unwrap_or_else(|_| json!({"error": "Trim returned invalid output."})),
            Err(e) => json!({"error": format!("Trim failed: {}", e)}),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        crate::video::trim(src, dst, keep_ranges)
    }
}

pub fn make_preview(src: &str, dst: &str, max_px: i64, quality: i64) -> bool {
    #[cfg(target_os = "macos")]
    {
        if let Some(mut w) = BridgeWorker::spawn() {
            if let Some(res) = w.call(&json!({
                "op": "preview", "path": src, "dst": dst, "max_px": max_px, "quality": quality
            })) {
                return res.get("ok").and_then(|v| v.as_bool()).unwrap_or(false)
                    && Path::new(dst).exists();
            }
        }
        false
    }
    #[cfg(not(target_os = "macos"))]
    {
        crate::media::preview(src, dst, max_px, quality)
    }
}

pub fn move_to_trash(paths: &[String]) -> (Vec<String>, HashMap<String, Option<String>>) {
    #[cfg(target_os = "macos")]
    {
        let mut failed = Vec::new();
        let mut moved: HashMap<String, Option<String>> = HashMap::new();
        let Some(bin) = bridge_binary() else {
            return (paths.to_vec(), moved);
        };
        for chunk in paths.chunks(200) {
            let out = Command::new(&bin).arg("trash").args(chunk).output();
            let parsed: HashMap<String, Option<String>> = out
                .ok()
                .and_then(|o| serde_json::from_slice(&o.stdout).ok())
                .unwrap_or_default();
            for p in chunk {
                if let Some(Some(landed)) = parsed.get(p) {
                    moved.insert(p.clone(), Some(landed.clone()));
                } else if Path::new(p).exists() {
                    failed.push(p.clone());
                } else {
                    moved.insert(p.clone(), None);
                }
            }
        }
        (failed, moved)
    }
    #[cfg(not(target_os = "macos"))]
    {
        platform::move_to_trash(paths)
    }
}

pub fn put_back(moved: &HashMap<String, Option<String>>) -> Vec<String> {
    let mut restored = Vec::new();
    for (orig, trashed_opt) in moved {
        let Some(trashed) = trashed_opt else { continue };
        if platform::restore_from_trash(trashed, orig) {
            restored.push(orig.clone());
        }
    }
    restored
}

pub fn qr_png(text: &str) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        let bin = bridge_binary()?;
        let tmp = std::env::temp_dir().join(format!("cullreel-qr-{}.png", rand::random::<u64>()));
        let status = Command::new(bin)
            .arg("qr")
            .arg(text)
            .arg(&tmp)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?;
        let bytes = if status.success() {
            std::fs::read(&tmp).ok()
        } else {
            None
        };
        let _ = std::fs::remove_file(&tmp);
        bytes
    }
    #[cfg(not(target_os = "macos"))]
    {
        platform::qr_png(text)
    }
}

pub fn pick_folder() -> Option<String> {
    platform::pick_folder()
}

pub fn lan_address() -> Option<String> {
    platform::lan_address()
}
