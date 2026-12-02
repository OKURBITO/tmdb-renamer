use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};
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

/// Execute a batch of `(src, dst)` moves in dependency-safe topological order,
/// breaking cycles (e.g. `A <-> B` or `A -> B -> C -> A`) with same-directory temporary files.
pub fn execute_chained_moves<F>(
    moves: &[(PathBuf, PathBuf)],
    mut on_step: F,
) -> Vec<Result<bool, String>>
where
    F: FnMut(usize, usize),
{
    let total = moves.len();
    let mut results: Vec<Result<bool, String>> = (0..total).map(|_| Ok(false)).collect();
    if total == 0 {
        return results;
    }

    let mut completed = 0usize;
    let mut report_progress = |completed: &mut usize| {
        *completed += 1;
        on_step(*completed, total);
    };

    let src_keys: Vec<String> = moves.iter().map(|(s, _)| path_key(s)).collect();
    let dst_keys: Vec<String> = moves.iter().map(|(_, d)| path_key(d)).collect();

    let mut active: Vec<usize> = Vec::new();
    for (i, (src, dst)) in moves.iter().enumerate() {
        if src == dst {
            results[i] = Ok(false);
            report_progress(&mut completed);
        } else if src_keys[i] == dst_keys[i] {
            results[i] = safe_move(src, dst);
            report_progress(&mut completed);
        } else {
            active.push(i);
        }
    }

    if active.is_empty() {
        return results;
    }

    let mut src_owner: HashMap<String, usize> = HashMap::new();
    for &i in &active {
        src_owner.entry(src_keys[i].clone()).or_insert(i);
    }

    // Edge blocker[i] = Some(j): move `j` currently occupies `dst[i]`, so `j` should run before `i`.
    let mut blocker: Vec<Option<usize>> = vec![None; total];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); total];
    let mut in_degree: Vec<usize> = vec![0; total];
    let mut done: Vec<bool> = vec![true; total];
    let mut temp_paths: Vec<Option<PathBuf>> = vec![None; total];
    let mut remaining = 0usize;

    for &i in &active {
        done[i] = false;
        remaining += 1;
        if let Some(&j) = src_owner.get(&dst_keys[i]) {
            if j != i {
                blocker[i] = Some(j);
                dependents[j].push(i);
                in_degree[i] += 1;
            }
        }
    }

    let mut ready: VecDeque<usize> = VecDeque::new();
    for &i in &active {
        if in_degree[i] == 0 {
            ready.push_back(i);
        }
    }

    while remaining > 0 {
        if let Some(i) = ready.pop_front() {
            if done[i] {
                continue;
            }
            let (ref orig_src, ref dst) = moves[i];
            let res = if let Some(ref tmp_src) = temp_paths[i] {
                let r = safe_move(tmp_src, dst);
                if r.is_err() && !orig_src.exists() {
                    let _ = fs::rename(tmp_src, orig_src);
                }
                r
            } else {
                safe_move(orig_src, dst)
            };
            results[i] = res;
            done[i] = true;
            remaining -= 1;
            report_progress(&mut completed);

            for &dep in &dependents[i] {
                if !done[dep] && in_degree[dep] > 0 {
                    in_degree[dep] -= 1;
                    if in_degree[dep] == 0 {
                        ready.push_back(dep);
                    }
                }
            }
            continue;
        }

        // Break a remaining dependency cycle by temporarily parking an unparked cycle member next to itself.
        let Some(&start) = active.iter().find(|&&idx| !done[idx] && temp_paths[idx].is_none()) else {
            break;
        };
        let mut pivot = start;
        for _ in 0..remaining {
            if let Some(next_j) = blocker[pivot] {
                if !done[next_j] && temp_paths[next_j].is_none() {
                    pivot = next_j;
                } else {
                    break;
                }
            } else {
                break;
            }
        }

        let src_p = &moves[pivot].0;
        let parent = src_p.parent().unwrap_or_else(|| Path::new("."));
        let tmp_p = parent.join(format!(".__tmp_chain_{}__", next_unique_suffix()));
        match safe_move(src_p, &tmp_p) {
            Ok(true) => {
                temp_paths[pivot] = Some(tmp_p);
            }
            Ok(false) => {
                results[pivot] = Ok(false);
                done[pivot] = true;
                remaining -= 1;
                report_progress(&mut completed);
            }
            Err(e) => {
                results[pivot] = Err(e);
                done[pivot] = true;
                remaining -= 1;
                report_progress(&mut completed);
            }
        }
        // Pivot either vacated `src_p` (via temp) or finished/failed, so unblock dependents waiting on `src_p`.
        for &dep in &dependents[pivot] {
            if !done[dep] && in_degree[dep] > 0 {
                in_degree[dep] -= 1;
                if in_degree[dep] == 0 {
                    ready.push_back(dep);
                }
            }
        }
    }

    results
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

/// Prune empty directories created along `cur_dst`'s ancestor chain after undoing `moves`,
/// stopping before filesystem/UNC roots, explicit `stop_roots` (e.g. `media_dir`, `extras_dir`),
/// and the deepest shared ancestor of each `(orig_src, cur_dst)` pair.
pub fn prune_empty_undo_dirs(moves: &[(PathBuf, PathBuf)], stop_roots: &[&Path]) -> Vec<PathBuf> {
    let mut stop_keys: HashSet<String> = HashSet::new();
    for root in stop_roots {
        if !root.as_os_str().is_empty() {
            let k = path_key(root);
            if !k.is_empty() {
                stop_keys.insert(k);
            }
        }
    }

    let mut per_move_starts: Vec<(PathBuf, Option<String>)> = Vec::new();
    for (orig_src, cur_dst) in moves {
        let start_dir = match cur_dst.parent() {
            Some(p) => p.to_path_buf(),
            None => continue,
        };
        let src_dir_key = orig_src.parent().map(path_key).unwrap_or_default();
        let src_prefix = if src_dir_key.is_empty() {
            String::new()
        } else {
            format!("{}/", src_dir_key)
        };
        let common_key = if !src_dir_key.is_empty() {
            start_dir.ancestors().find_map(|anc| {
                let ak = path_key(anc);
                if ak.is_empty() {
                    return None;
                }
                if ak == src_dir_key || src_prefix.starts_with(&format!("{}/", ak)) {
                    Some(ak)
                } else {
                    None
                }
            })
        } else {
            None
        };
        per_move_starts.push((start_dir, common_key));
    }

    let mut removed = Vec::new();
    let mut removed_keys: HashSet<String> = HashSet::new();
    // Sort deepest starting paths first so nested folders empty cleanly bottom-up
    per_move_starts.sort_by_key(|(p, _)| std::cmp::Reverse(p.components().count()));

    for (start_dir, common_key) in per_move_starts {
        let mut cur_opt = Some(start_dir);
        while let Some(cur) = cur_opt {
            if cur
                .components()
                .filter(|c| matches!(c, Component::Normal(_)))
                .count()
                == 0
            {
                break;
            }
            let cur_key = path_key(&cur);
            if cur_key.is_empty()
                || stop_keys.contains(&cur_key)
                || common_key.as_deref() == Some(cur_key.as_str())
            {
                break;
            }
            if removed_keys.contains(&cur_key) {
                cur_opt = cur.parent().map(|p| p.to_path_buf());
                continue;
            }
            let is_empty = fs::read_dir(&cur)
                .map(|mut rd| rd.next().is_none())
                .unwrap_or(false);
            if is_empty && fs::remove_dir(&cur).is_ok() {
                removed_keys.insert(cur_key);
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
