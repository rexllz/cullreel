use std::collections::HashMap;
use std::fs::{self, OpenOptions};
#[cfg(target_os = "linux")]
use std::future::Future;
use std::io::{ErrorKind, Write};
use std::net::Ipv4Addr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use image::{GrayImage, Luma};
use qrcode::{Color, QrCode};

use crate::db::home_dir;

/// How long a file manager may take to start before the plain way is tried.
#[cfg(target_os = "linux")]
const PORTAL_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

pub fn open_url(url: &str) -> bool {
    spawn_ok(open_cmd(), &[url])
}

pub fn reveal(path: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .args(["-R", path])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(target_os = "linux")]
    {
        if reveal_portal_linux(path) {
            return true;
        }
        let parent = Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string());
        spawn_ok(open_cmd(), &[&parent])
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let parent = Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string());
        spawn_ok(open_cmd(), &[&parent])
    }
}

/// Ask the desktop portal and wait for its answer. Call it from a blocking task.
///
/// The portal library keeps its first connection for the life of the program, and
/// that connection is served by the runtime it was made on. So always use the
/// server's runtime: with a short-lived one, every later request hangs.
#[cfg(target_os = "linux")]
fn ask_portal<T>(request: impl Future<Output = Option<T>>) -> Option<T> {
    tokio::runtime::Handle::try_current()
        .ok()?
        .block_on(request)
}

#[cfg(target_os = "linux")]
fn reveal_portal_linux(path: &str) -> bool {
    use ashpd::desktop::{open_uri::OpenDirectoryRequest, ResponseError};

    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    ask_portal(async {
        let request = OpenDirectoryRequest::default().send(&file);
        let answer = tokio::time::timeout(PORTAL_PATIENCE, request).await.ok()?;
        match answer.ok()?.response() {
            Ok(()) | Err(ashpd::Error::Response(ResponseError::Cancelled)) => Some(()),
            Err(_) => None,
        }
    })
    .is_some()
}

pub fn play(path: &str) -> bool {
    spawn_ok(open_cmd(), &[path])
}

fn open_cmd() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "open"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "xdg-open"
    }
}

fn spawn_ok(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

pub fn pick_folder() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        pick_folder_macos()
    }
    #[cfg(target_os = "linux")]
    {
        pick_folder_linux()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn pick_folder_macos() -> Option<String> {
    let script = r#"
var app = Application.currentApplication();
app.includeStandardAdditions = true;
app.activate();
app.chooseFolder({withPrompt: "Choose the folder with your photos and videos"}).toString();
"#;
    let out = Command::new("osascript")
        .args(["-l", "JavaScript", "-e", script])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(target_os = "linux")]
fn pick_folder_linux() -> Option<String> {
    ask_portal(async {
        let files = ashpd::desktop::file_chooser::SelectedFiles::open_file()
            .title("Choose the folder with your photos and videos")
            .accept_label("Choose")
            .modal(true)
            .directory(true)
            .send()
            .await
            .ok()?
            .response()
            .ok()?;
        let uri = files.uris().first()?.to_string();
        file_uri_to_path(&uri)
    })
}

#[cfg(target_os = "linux")]
fn file_uri_to_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let raw = if let Some(after_host) = rest.strip_prefix("localhost") {
        if after_host.starts_with('/') {
            after_host
        } else {
            return None;
        }
    } else if rest.starts_with('/') {
        rest
    } else {
        return None;
    };
    let decoded = urlencoding::decode(raw).ok()?.into_owned();
    if decoded.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

pub fn qr_png(text: &str) -> Option<Vec<u8>> {
    let code = QrCode::new(text.as_bytes()).ok()?;
    let quiet = 4usize;
    let scale = 8usize;
    let modules = ((code.to_colors().len() as f64).sqrt() as usize).max(1);
    let dim = (modules + quiet * 2) * scale;
    let mut img = GrayImage::from_pixel(dim as u32, dim as u32, Luma([255]));
    for y in 0..modules {
        for x in 0..modules {
            if code[(x, y)] != Color::Dark {
                continue;
            }
            let x0 = (x + quiet) * scale;
            let y0 = (y + quiet) * scale;
            for dy in 0..scale {
                for dx in 0..scale {
                    img.put_pixel((x0 + dx) as u32, (y0 + dy) as u32, Luma([0]));
                }
            }
        }
    }
    let mut buf = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .ok()?;
    Some(buf)
}

pub fn move_to_trash(paths: &[String]) -> (Vec<String>, HashMap<String, Option<String>>) {
    #[cfg(target_os = "linux")]
    {
        trash_linux(paths)
    }
    #[cfg(not(target_os = "linux"))]
    {
        (paths.to_vec(), HashMap::new())
    }
}

pub fn restore_from_trash(trashed: &str, orig: &str) -> bool {
    let src = Path::new(trashed);
    let dst = Path::new(orig);
    if dst.exists() || !src.exists() {
        return false;
    }
    if let Some(parent) = dst.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::rename(src, dst).is_ok() {
        cleanup_trash_record(trashed);
        return true;
    }
    if src.is_dir() {
        return false;
    }
    if fs::copy(src, dst).is_err() {
        let _ = fs::remove_file(dst);
        return false;
    }
    if fs::remove_file(src).is_err() {
        let _ = fs::remove_file(dst);
        return false;
    }
    cleanup_trash_record(trashed);
    true
}

pub fn cleanup_trash_record(trashed: &str) {
    #[cfg(target_os = "linux")]
    {
        let p = Path::new(trashed);
        if let Some(files) = p.parent() {
            if files.file_name().and_then(|n| n.to_str()) == Some("files") {
                if let Some(root) = files.parent() {
                    if let Some(name) = p.file_name() {
                        let info = root
                            .join("info")
                            .join(format!("{}.trashinfo", name.to_string_lossy()));
                        let _ = fs::remove_file(info);
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = trashed;
    }
}

#[cfg(target_os = "linux")]
fn trash_linux(paths: &[String]) -> (Vec<String>, HashMap<String, Option<String>>) {
    let mut failed = Vec::new();
    let mut moved = HashMap::new();
    for p in paths {
        match trash_one(p) {
            Some(landed) => {
                moved.insert(p.clone(), Some(landed));
            }
            None => {
                if Path::new(p).exists() {
                    failed.push(p.clone());
                } else {
                    moved.insert(p.clone(), None);
                }
            }
        }
    }
    (failed, moved)
}

#[cfg(target_os = "linux")]
struct TrashTarget {
    dir: PathBuf,
    /// Mount point when trashing on a non-home volume (Path= must be relative to it).
    rel_base: Option<PathBuf>,
}

#[cfg(target_os = "linux")]
fn trash_one(path: &str) -> Option<String> {
    let src = Path::new(path);
    if !src.exists() {
        return None;
    }
    let target = trash_dir_for(src)?;
    let files = target.dir.join("files");
    let info = target.dir.join("info");
    fs::create_dir_all(&files).ok()?;
    fs::create_dir_all(&info).ok()?;
    let encoded = encode_trash_path(src, target.rel_base.as_deref());
    let body = format!(
        "[Trash Info]\nPath={encoded}\nDeletionDate={}\n",
        deletion_date()
    );
    let base_name = src.file_name()?.to_string_lossy();
    let (dest, info_path) = claim_trash_slot(&files, &info, &base_name, &body)?;
    if fs::rename(src, &dest).is_err() {
        if src.is_dir() {
            let _ = fs::remove_file(&info_path);
            return None;
        }
        if fs::copy(src, &dest).is_err() {
            let _ = fs::remove_file(&dest);
            let _ = fs::remove_file(&info_path);
            return None;
        }
        if fs::remove_file(src).is_err() {
            let _ = fs::remove_file(&dest);
            let _ = fs::remove_file(&info_path);
            return None;
        }
    }
    Some(dest.to_string_lossy().to_string())
}

#[cfg(target_os = "linux")]
fn home_trash_dir() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local").join("share"));
    data.join("Trash")
}

#[cfg(target_os = "linux")]
fn existing_dev(path: &Path) -> Option<u64> {
    let mut cur = path;
    loop {
        if let Ok(md) = fs::metadata(cur) {
            return Some(md.dev());
        }
        cur = cur.parent()?;
    }
}

#[cfg(target_os = "linux")]
fn trash_dir_for(path: &Path) -> Option<TrashTarget> {
    let home_trash = home_trash_dir();
    let home_dev =
        existing_dev(&home_trash).or_else(|| fs::metadata(home_dir()).ok().map(|m| m.dev()))?;
    let file_dev = fs::metadata(path).ok()?.dev();
    if file_dev == home_dev {
        return Some(TrashTarget {
            dir: home_trash,
            rel_base: None,
        });
    }
    let top = mount_point(path)?;
    let uid = fs::metadata("/proc/self").ok()?.uid();
    let shared_root = top.join(".Trash");
    if let Ok(md) = fs::symlink_metadata(&shared_root) {
        if md.is_dir() && (md.mode() & 0o1000) != 0 {
            return Some(TrashTarget {
                dir: shared_root.join(uid.to_string()),
                rel_base: Some(top),
            });
        }
    }
    Some(TrashTarget {
        dir: top.join(format!(".Trash-{uid}")),
        rel_base: Some(top),
    })
}

#[cfg(target_os = "linux")]
fn mount_point(path: &Path) -> Option<PathBuf> {
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let mut best = PathBuf::from("/");
    let mut best_len = 1usize;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let mount = parts.nth(4)?;
        let mount = unescape_mount(mount);
        let mount_path = PathBuf::from(&mount);
        if canon.starts_with(&mount_path) && mount.len() >= best_len {
            best_len = mount.len();
            best = mount_path;
        }
    }
    Some(best)
}

#[cfg(target_os = "linux")]
fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

#[cfg(target_os = "linux")]
fn claim_trash_slot(
    files: &Path,
    info: &Path,
    name: &str,
    body: &str,
) -> Option<(PathBuf, PathBuf)> {
    for n in 1u32..=10_000 {
        let candidate = if n == 1 {
            name.to_string()
        } else {
            format!("{name}.{n}")
        };
        let dest = files.join(&candidate);
        if dest.exists() {
            continue;
        }
        let info_path = info.join(format!("{candidate}.trashinfo"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&info_path)
        {
            Ok(mut f) => {
                if dest.exists() {
                    let _ = fs::remove_file(&info_path);
                    continue;
                }
                if f.write_all(body.as_bytes()).is_err() {
                    let _ = fs::remove_file(&info_path);
                    return None;
                }
                return Some((dest, info_path));
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn encode_trash_path(path: &Path, rel_base: Option<&Path>) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let target = match rel_base.and_then(|base| abs.strip_prefix(base).ok()) {
        Some(rel) => rel,
        None => abs.as_path(),
    };
    encode_path_segments(target)
}

#[cfg(target_os = "linux")]
fn encode_path_segments(path: &Path) -> String {
    let mut out = String::new();
    let mut first = true;
    for comp in path.components() {
        match comp {
            Component::RootDir => {
                out.push('/');
                first = true;
            }
            Component::Normal(seg) => {
                if !first {
                    out.push('/');
                }
                out.push_str(&urlencoding::encode_binary(seg.as_bytes()));
                first = false;
            }
            Component::CurDir | Component::ParentDir | Component::Prefix(_) => {}
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn deletion_date() -> String {
    // FreeDesktop Trash 1.0 requires local time with no timezone suffix.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return "1970-01-01T00:00:00".into();
        }
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

pub fn lan_address() -> Option<String> {
    // Ask the routing table which local address would be used for an outbound
    // packet. 192.0.2.1 is TEST-NET-1, so this never sends traffic.
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("192.0.2.1:9").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.starts_with("127.") {
                    return Some(ip);
                }
            }
        }
    }
    lan_ipv4_addrs().into_iter().next()
}

/// Every non-loopback IPv4 address currently assigned to this computer.
pub fn lan_ipv4_addrs() -> Vec<String> {
    ipv4_addrs(false)
}

/// LAN IPv4 addresses paired with the interface that owns them.
pub fn lan_ipv4_binds() -> Vec<(String, String)> {
    let mut out = ipv4_ifaces(false);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// Address to put in the phone QR code. A phone is almost always on Wi-Fi, so
/// prefer a wireless address when this computer has one. The listener still
/// binds every LAN address.
pub fn phone_qr_address() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if let Some(ip) = ipv4_addrs(true).into_iter().next() {
            return Some(ip);
        }
    }
    lan_address()
}

fn ipv4_addrs(wireless_only: bool) -> Vec<String> {
    let mut out: Vec<String> = ipv4_ifaces(wireless_only)
        .into_iter()
        .map(|(ip, _)| ip)
        .collect();
    out.sort();
    out.dedup();
    out
}

fn ipv4_ifaces(wireless_only: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return out;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            if !ifa.ifa_addr.is_null() && i32::from((*ifa.ifa_addr).sa_family) == libc::AF_INET {
                let flags = ifa.ifa_flags as i32;
                if flags & libc::IFF_UP != 0 && flags & libc::IFF_LOOPBACK == 0 {
                    let addr = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let ip = Ipv4Addr::from(u32::from_be(addr.sin_addr.s_addr));
                    let wireless = iface_is_wireless(ifa.ifa_name);
                    if !ip.is_unspecified()
                        && !ip.is_loopback()
                        && !ip.is_link_local()
                        && (!wireless_only || wireless)
                    {
                        let iface = if ifa.ifa_name.is_null() {
                            String::new()
                        } else {
                            std::ffi::CStr::from_ptr(ifa.ifa_name)
                                .to_str()
                                .unwrap_or("")
                                .to_string()
                        };
                        out.push((ip.to_string(), iface));
                    }
                }
            }
            cur = (*cur).ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    out
}

/// Bind a phone listener to one LAN address and keep replies on that address's
/// interface. A computer with both Ethernet and Wi-Fi on the same subnet often
/// sends every reply out the lower-metric Ethernet route, which a phone on
/// Wi-Fi never sees.
pub fn bind_lan_tcp(ip: &str, port: u16, iface: &str) -> std::io::Result<std::net::TcpListener> {
    use std::os::unix::io::FromRawFd;

    let parsed: Ipv4Addr = ip.parse().map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("Invalid LAN address: {e}"),
        )
    })?;
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let _ = libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        let close_fd = |fd: i32| {
            libc::close(fd);
        };
        let yes: libc::c_int = 1;
        if libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            &yes as *const _ as *const libc::c_void,
            std::mem::size_of_val(&yes) as libc::socklen_t,
        ) != 0
        {
            let err = std::io::Error::last_os_error();
            close_fd(fd);
            return Err(err);
        }
        bind_socket_to_iface(fd, iface);
        let mut addr: libc::sockaddr_in = std::mem::zeroed();
        addr.sin_family = libc::AF_INET as libc::sa_family_t;
        addr.sin_port = port.to_be();
        addr.sin_addr = libc::in_addr {
            s_addr: u32::from(parsed).to_be(),
        };
        if libc::bind(
            fd,
            &addr as *const _ as *const libc::sockaddr,
            std::mem::size_of_val(&addr) as libc::socklen_t,
        ) != 0
        {
            let err = std::io::Error::last_os_error();
            close_fd(fd);
            return Err(err);
        }
        if libc::listen(fd, 128) != 0 {
            let err = std::io::Error::last_os_error();
            close_fd(fd);
            return Err(err);
        }
        Ok(std::net::TcpListener::from_raw_fd(fd))
    }
}

fn bind_socket_to_iface(fd: libc::c_int, iface: &str) {
    if iface.is_empty() {
        return;
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(name) = std::ffi::CString::new(iface) {
            let _ = unsafe {
                libc::setsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_BINDTODEVICE,
                    name.as_ptr() as *const libc::c_void,
                    (iface.len() + 1) as libc::socklen_t,
                )
            };
        }
    }
    #[cfg(target_os = "macos")]
    {
        let Ok(name) = std::ffi::CString::new(iface) else {
            return;
        };
        let idx = unsafe { libc::if_nametoindex(name.as_ptr()) };
        if idx != 0 {
            let idx = idx as libc::c_int;
            let _ = unsafe {
                libc::setsockopt(
                    fd,
                    libc::IPPROTO_IP,
                    libc::IP_BOUND_IF,
                    &idx as *const _ as *const libc::c_void,
                    std::mem::size_of_val(&idx) as libc::socklen_t,
                )
            };
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (fd, iface);
    }
}

fn iface_is_wireless(name: *const libc::c_char) -> bool {
    #[cfg(target_os = "linux")]
    {
        if name.is_null() {
            return false;
        }
        let Ok(name) = unsafe { std::ffi::CStr::from_ptr(name) }.to_str() else {
            return false;
        };
        let base = Path::new("/sys/class/net").join(name);
        base.join("wireless").exists() || base.join("phy80211").exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = name;
        false
    }
}

pub fn is_lan_ipv4(host: &str) -> bool {
    lan_ipv4_addrs().iter().any(|ip| ip == host)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Like the portal library's connection: made by the first request, served by a
    /// task in the background and used again by the next request.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn portal_connection_survives_the_first_request() {
        use tokio::sync::{mpsc, oneshot};
        let connect = || {
            let (tx, mut rx) = mpsc::channel::<oneshot::Sender<u8>>(1);
            tokio::spawn(async move {
                while let Some(reply) = rx.recv().await {
                    let _ = reply.send(7);
                }
            });
            tx
        };
        let connection = tokio::task::spawn_blocking(move || ask_portal(async { Some(connect()) }))
            .await
            .unwrap()
            .unwrap();
        let answer = tokio::task::spawn_blocking(move || {
            ask_portal(async {
                let (tx, rx) = oneshot::channel();
                connection.send(tx).await.ok()?;
                rx.await.ok()
            })
        });
        assert_eq!(answer.await.unwrap(), Some(7));
    }

    #[test]
    fn qr_png_has_png_header() {
        let bytes = qr_png("http://127.0.0.1:8777/?k=test").expect("qr");
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn trash_and_restore_round_trip() {
        let dir = std::env::temp_dir().join(format!("cullreel-trash-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("my shot #1.jpg");
        fs::write(&file, b"demo").unwrap();
        let path = file.to_string_lossy().to_string();
        let (failed, moved) = move_to_trash(std::slice::from_ref(&path));
        assert!(failed.is_empty(), "trash failed: {failed:?}");
        let landed = moved.get(&path).and_then(|x| x.clone()).expect("landed");
        assert!(!file.exists());
        assert!(Path::new(&landed).exists());
        let landed_path = Path::new(&landed);
        let info_file = landed_path
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("info")
            .join(format!(
                "{}.trashinfo",
                landed_path.file_name().unwrap().to_string_lossy()
            ));
        let info_body = fs::read_to_string(&info_file).expect("trashinfo");
        let path_line = info_body
            .lines()
            .find(|l| l.starts_with("Path="))
            .expect("Path=");
        assert!(
            !path_line.contains("%2F"),
            "slashes must stay unencoded: {path_line}"
        );
        assert!(
            path_line.contains("my%20shot%20%231.jpg"),
            "spaces/hash encoded: {path_line}"
        );
        assert!(restore_from_trash(&landed, &path));
        assert!(file.exists());
        assert!(
            !info_file.exists(),
            "trashinfo should be removed on restore"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn file_uri_and_trash_path_encoding() {
        assert_eq!(
            file_uri_to_path("file:///home/user/My%20Photos"),
            Some("/home/user/My Photos".into())
        );
        assert_eq!(
            file_uri_to_path("file://localhost/home/user/My%20Photos"),
            Some("/home/user/My Photos".into())
        );
        assert_eq!(file_uri_to_path("file://otherhost/home/user"), None);
        assert_eq!(
            encode_path_segments(Path::new("/home/user/My Photos/shot #1.jpg")),
            "/home/user/My%20Photos/shot%20%231.jpg"
        );
        assert_eq!(
            encode_path_segments(Path::new("DCIM/100NIKON/DSC 01.NEF")),
            "DCIM/100NIKON/DSC%2001.NEF"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn trash_deletion_date_uses_local_time() {
        let stamp = deletion_date();
        let local = std::process::Command::new("date")
            .arg("+%Y-%m-%dT%H")
            .output()
            .expect("date");
        let prefix = String::from_utf8_lossy(&local.stdout);
        assert!(
            stamp.starts_with(prefix.trim()),
            "DeletionDate {stamp} should use local time, date said {}",
            prefix.trim()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn trash_on_optional_volume_uses_relative_path() {
        let Ok(root) = std::env::var("CULLREEL_TEST_VOLUME") else {
            return;
        };
        let dir = PathBuf::from(&root);
        if !dir.is_dir() {
            return;
        }
        let file = dir.join(format!("cullreel-trash-vol-{}.jpg", rand::random::<u64>()));
        fs::write(&file, b"demo").unwrap();
        let path = file.to_string_lossy().to_string();
        let (failed, moved) = move_to_trash(std::slice::from_ref(&path));
        assert!(failed.is_empty(), "trash failed: {failed:?}");
        let landed = moved.get(&path).and_then(|x| x.clone()).expect("landed");
        let landed_path = Path::new(&landed);
        let info_file = landed_path
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("info")
            .join(format!(
                "{}.trashinfo",
                landed_path.file_name().unwrap().to_string_lossy()
            ));
        let info_body = fs::read_to_string(&info_file).expect("trashinfo");
        let path_line = info_body
            .lines()
            .find(|l| l.starts_with("Path="))
            .expect("Path=");
        assert!(
            !path_line.contains("%2F")
                && !path_line.starts_with("Path=/")
                && !path_line.starts_with("Path=%2"),
            "volume trash Path= must be relative: {path_line}"
        );
        assert!(restore_from_trash(&landed, &path));
        assert!(file.exists());
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn lan_ipv4_addrs_skips_loopback() {
        for ip in lan_ipv4_addrs() {
            assert_ne!(ip, "127.0.0.1");
            assert!(ip.parse::<std::net::Ipv4Addr>().is_ok(), "{ip}");
        }
        if let Some(ip) = lan_address() {
            assert!(
                lan_ipv4_addrs().iter().any(|a| a == &ip) || is_lan_ipv4(&ip),
                "default LAN address {ip} should be listed"
            );
        }
        if let Some(ip) = phone_qr_address() {
            assert!(
                is_lan_ipv4(&ip),
                "QR address {ip} should be a local LAN address"
            );
        }
        for (ip, iface) in lan_ipv4_binds() {
            assert!(is_lan_ipv4(&ip), "{ip}");
            assert!(
                !iface.is_empty(),
                "LAN address {ip} should name its interface"
            );
        }
    }

    #[test]
    fn bind_lan_tcp_accepts_loopback() {
        #[cfg(target_os = "macos")]
        let iface = "lo0";
        #[cfg(not(target_os = "macos"))]
        let iface = "lo";
        let listener = bind_lan_tcp("127.0.0.1", 0, iface).expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let _client = std::net::TcpStream::connect(addr).expect("connect");
        let (_accepted, _) = listener.accept().expect("accept");
    }
}
