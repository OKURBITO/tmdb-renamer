use std::collections::BTreeSet;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[link(name = "shell32")]
extern "system" {
    fn SHChangeNotify(wEventId: i32, uFlags: u32, dwItem1: *const u16, dwItem2: *const u16);
}

fn sh_notify_path(event_id: i32, flags: u32, path: &Path) {
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        SHChangeNotify(event_id, flags, wide.as_ptr(), std::ptr::null());
    }
}

/// Notify Windows File Explorer to invalidate stale directory views (especially on SMB UNC shares).
pub fn notify_explorer_refresh(updated_dirs: &BTreeSet<PathBuf>, removed_dirs: &[PathBuf]) {
    const SHCNE_RMDIR: i32 = 0x0000_0010;
    const SHCNE_UPDATEDIR: i32 = 0x0000_1000;
    const SHCNF_PATHW: u32 = 0x0005;
    const SHCNF_FLUSH: u32 = 0x1000;

    for dp in removed_dirs {
        sh_notify_path(SHCNE_RMDIR, SHCNF_PATHW, dp);
    }
    let mut iter = updated_dirs.iter().peekable();
    while let Some(dir) = iter.next() {
        if dir.exists() {
            let flags = if iter.peek().is_none() {
                SHCNF_PATHW | SHCNF_FLUSH
            } else {
                SHCNF_PATHW
            };
            sh_notify_path(SHCNE_UPDATEDIR, flags, dir);
        }
    }
}

pub fn open_path_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    if path.is_file() {
        let escaped = path.to_string_lossy().replace('"', "");
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", escaped))
            .spawn();
        return;
    }
    let target = if path.is_dir() {
        Some(path)
    } else {
        path.parent().filter(|p| p.is_dir())
    };
    if let Some(dir) = target {
        let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
    }
}

pub fn parse_custom_extra_dirs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in text.split([',', '，', '\n', '\r']) {
        let t = part.trim();
        if !t.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
        }
    }
    out
}
