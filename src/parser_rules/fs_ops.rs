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

fn is_cross_device_error(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        err.raw_os_error() == Some(17) // ERROR_NOT_SAME_DEVICE
    }
    #[cfg(not(windows))]
    {
        err.raw_os_error() == Some(18) // EXDEV
    }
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
        Err(rename_err) => {
            if !is_cross_device_error(&rename_err) {
                return Err(format!(
                    "直接移动失败（文件可能正被下载器做种或播放器占用）: {}",
                    rename_err
                ));
            }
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

pub type RenameBatchRecord = (u64, Vec<(PathBuf, PathBuf)>);

/// Load the most recent batch of moves `(timestamp_unix, [(src, dst)])` from `rename_history.jsonl`.
pub fn load_last_rename_batch(history_path: &Path) -> Result<Option<RenameBatchRecord>, String> {
    if !history_path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(history_path).map_err(|e| format!("读取历史记录失败: {}", e))?;
    for raw_line in text.lines().rev() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let ts = val.get("timestamp_unix").and_then(|v| v.as_u64()).unwrap_or(0);
        let mut moves = Vec::new();
        if let Some(arr) = val.get("moves").and_then(|v| v.as_array()) {
            for entry in arr {
                if let (Some(s), Some(d)) = (
                    entry.get("src").and_then(|v| v.as_str()),
                    entry.get("dst").and_then(|v| v.as_str()),
                ) {
                    moves.push((PathBuf::from(s), PathBuf::from(d)));
                }
            }
        }
        if !moves.is_empty() {
            return Ok(Some((ts, moves)));
        }
    }
    Ok(None)
}

/// Remove the last valid batch record from `rename_history.jsonl` after undo completes cleanly.
pub fn pop_last_rename_batch(history_path: &Path) -> Result<(), String> {
    if !history_path.is_file() {
        return Ok(());
    }
    let text = fs::read_to_string(history_path).map_err(|e| format!("读取历史记录失败: {}", e))?;
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return Ok(());
    }
    lines.pop();
    let new_body = if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    };
    fs::write(history_path, new_body).map_err(|e| format!("更新历史记录失败: {}", e))
}
