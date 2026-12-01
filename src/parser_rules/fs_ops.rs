use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use walkdir::WalkDir;

use super::query::path_key;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_unique_suffix() -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}_{}", stamp, seq)
}

pub fn safe_move(src: &Path, dst: &Path) -> Result<bool, String> {
    if src == dst {
        return Ok(false);
    }
    if path_key(src) == path_key(dst) {
        let parent = src.parent().unwrap_or_else(|| Path::new("."));
        let tmp = parent.join(format!(".__tmp_rename_{}__", next_unique_suffix()));
        fs::rename(src, &tmp).map_err(|e| format!("临时重命名失败: {}", e))?;
        if let Err(e) = fs::rename(&tmp, dst) {
            let _ = fs::rename(&tmp, src);
            return Err(format!("大小写重命名失败: {}", e));
        }
        return Ok(true);
    }

    if dst.exists() {
        return Err(format!("目标已存在: {}", dst.display()));
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {}", e))?;
    }

    match fs::rename(src, dst) {
        Ok(()) => Ok(true),
        Err(_) => {
            // Atomic cross-drive / SMB copy via temporary file to prevent half-written files on interruption
            let parent = dst.parent().unwrap_or_else(|| Path::new("."));
            let tmp_dst = parent.join(format!(".__tmdb_copy_tmp_{}__", next_unique_suffix()));
            if let Err(e) = fs::copy(src, &tmp_dst) {
                let _ = fs::remove_file(&tmp_dst);
                return Err(format!("跨盘复制失败: {}", e));
            }
            if let Err(e) = fs::rename(&tmp_dst, dst) {
                let _ = fs::remove_file(&tmp_dst);
                return Err(format!("跨盘落盘重命名失败: {}", e));
            }
            if let Err(e) = fs::remove_file(src) {
                let _ = fs::remove_file(dst);
                return Err(format!("删除源文件失败: {}", e));
            }
            Ok(true)
        }
    }
}

pub fn prune_empty_dirs(src_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    for sdir in src_dirs {
        if !sdir.is_dir() {
            continue;
        }
        let mut dirs: Vec<PathBuf> = WalkDir::new(sdir)
            .contents_first(true)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_dir())
            .map(|e| e.into_path())
            .collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for dp in dirs {
            // Drop ReadDir handle before RemoveDirectoryW to avoid SMB STATUS_DELETE_PENDING / sharing glitches
            let is_empty = fs::read_dir(&dp)
                .map(|mut rd| rd.next().is_none())
                .unwrap_or(false);
            if is_empty && fs::remove_dir(&dp).is_ok() {
                removed.push(dp);
            }
        }
    }
    removed
}

/// Prune empty ancestor directories strictly below `stop_at` using case-insensitive normalized paths (never removes `stop_at`).
pub fn prune_empty_ancestors_below(dirs: &[PathBuf], stop_at: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let stop_key = path_key(stop_at);
    if stop_key.is_empty() {
        return removed;
    }
    let stop_prefix = format!("{}/", stop_key);
    for d in dirs {
        let mut cur_opt = d.parent().map(|p| p.to_path_buf());
        while let Some(cur) = cur_opt {
            let cur_key = path_key(&cur);
            if cur_key == stop_key || !cur_key.starts_with(&stop_prefix) {
                break;
            }
            let is_empty = fs::read_dir(&cur)
                .map(|mut rd| rd.next().is_none())
                .unwrap_or(false);
            if is_empty && fs::remove_dir(&cur).is_ok() {
                let next_parent = cur.parent().map(|p| p.to_path_buf());
                removed.push(cur);
                cur_opt = next_parent;
            } else {
                break;
            }
        }
    }
    removed
}

pub fn append_rename_history(history_path: &Path, moves: &[(PathBuf, PathBuf)]) {
    if moves.is_empty() {
        return;
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let entries: Vec<serde_json::Value> = moves
        .iter()
        .map(|(src, dst)| {
            serde_json::json!({
                "src": src.to_string_lossy(),
                "dst": dst.to_string_lossy(),
            })
        })
        .collect();
    let line = serde_json::json!({
        "timestamp_unix": ts,
        "count": entries.len(),
        "moves": entries,
    });
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(history_path)
    {
        use std::io::Write;
        let _ = writeln!(file, "{}", line);
    }
}
