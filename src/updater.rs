use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const GITHUB_REPO: &str = "OKURBITO/tmdb-renamer";
pub const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/OKURBITO/tmdb-renamer/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub title: String,
    pub notes: String,
    pub html_url: String,
    pub asset_name: String,
    pub download_url: String,
    pub asset_size: u64,
}

/// Parse semantic version into `(major, minor, patch, is_prerelease)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let (core, is_pre) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, is_pre))
}

/// Return true when `candidate` is strictly newer than `current`.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    let Some((cmaj, cmin, cpat, cpre)) = parse_semver(candidate) else {
        return false;
    };
    let Some((lmaj, lmin, lpat, lpre)) = parse_semver(current) else {
        return true;
    };
    match (cmaj, cmin, cpat).cmp(&(lmaj, lmin, lpat)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => !cpre && lpre,
    }
}

pub fn parse_release_json(v: &Value) -> Result<ReleaseInfo, String> {
    let tag_name = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag_name.is_empty() {
        return Err("GitHub Release 响应缺少 tag_name".to_string());
    }
    let version = tag_name.trim_start_matches(['v', 'V']).to_string();
    let title = v
        .get("name")
        .and_then(|x| x.as_str())
        .unwrap_or(&tag_name)
        .trim()
        .to_string();
    let notes = v
        .get("body")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let html_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let mut chosen: Option<(String, String, u64)> = None;
    if let Some(assets) = v.get("assets").and_then(|x| x.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();
            let dl = a
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim();
            let sz = a.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
            if name.is_empty() || dl.is_empty() {
                continue;
            }
            if name.eq_ignore_ascii_case("tmdb_renamer.exe") {
                chosen = Some((name.to_string(), dl.to_string(), sz));
                break;
            }
            if chosen.is_none() && name.to_ascii_lowercase().ends_with(".exe") {
                chosen = Some((name.to_string(), dl.to_string(), sz));
            }
        }
    }

    let (asset_name, download_url, asset_size) = chosen.unwrap_or_default();
    Ok(ReleaseInfo {
        tag_name,
        version,
        title,
        notes,
        html_url,
        asset_name,
        download_url,
        asset_size,
    })
}

fn build_http_agent(proxy: &str, timeout_secs: u64) -> Result<ureq::Agent, String> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(concat!("TMDB-Media-Renamer-RS/", env!("CARGO_PKG_VERSION")));

    #[cfg(windows)]
    {
        let tls = native_tls::TlsConnector::new()
            .map_err(|e| format!("TLS 初始化失败: {}", e))?;
        builder = builder.tls_connector(std::sync::Arc::new(tls));
    }

    let p_trim = proxy.trim();
    if !p_trim.is_empty() {
        let p = ureq::Proxy::new(p_trim)
            .map_err(|e| format!("代理地址无效 ({}): {}", p_trim, e))?;
        builder = builder.proxy(p);
    }
    Ok(builder.build())
}

/// Query GitHub Releases for the latest release and return `Some(ReleaseInfo)` if newer than `CARGO_PKG_VERSION`.
pub fn check_for_update(proxy: &str) -> Result<Option<ReleaseInfo>, String> {
    let agent = build_http_agent(proxy, 15)?;
    let resp = agent
        .get(LATEST_RELEASE_API)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("检查更新失败: {}", e))?;
    let json: Value = resp
        .into_json()
        .map_err(|e| format!("更新响应解析失败: {}", e))?;
    let info = parse_release_json(&json)?;
    if is_newer_version(&info.version, env!("CARGO_PKG_VERSION")) {
        Ok(Some(info))
    } else {
        Ok(None)
    }
}

pub fn old_backup_path(exe_path: &Path) -> PathBuf {
    let mut os = exe_path.as_os_str().to_os_string();
    os.push(".old");
    PathBuf::from(os)
}

pub fn staged_new_path(exe_path: &Path) -> PathBuf {
    let mut os = exe_path.as_os_str().to_os_string();
    os.push(".new");
    PathBuf::from(os)
}

/// Swap a staged binary into `target_exe` using atomic rename + `.old` backup (safe on Windows even while running).
pub fn install_staged_binary(target_exe: &Path, staged_new: &Path) -> Result<(), String> {
    let meta = fs::metadata(staged_new).map_err(|e| format!("读取下载包失败: {}", e))?;
    if meta.len() < 1024 {
        return Err("下载文件过小，已中止替换以防损坏程序".to_string());
    }

    let backup = old_backup_path(target_exe);
    if backup.exists() {
        let _ = fs::remove_file(&backup);
    }

    let moved_orig = if target_exe.exists() {
        fs::rename(target_exe, &backup)
            .map_err(|e| format!("无法重命名当前程序文件（请检查目录写入权限）: {}", e))?;
        true
    } else {
        false
    };

    if let Err(e) = fs::rename(staged_new, target_exe) {
        if moved_orig && !target_exe.exists() {
            let _ = fs::rename(&backup, target_exe);
        }
        return Err(format!("替换新版本失败（已回滚旧版本）: {}", e));
    }

    Ok(())
}

/// Download the release `.exe` asset to a sibling `.new` file, verify PE header & size, and swap into place.
pub fn download_and_install_update(release: &ReleaseInfo, proxy: &str) -> Result<PathBuf, String> {
    if release.download_url.trim().is_empty() {
        return Err("该 Release 未附带可下载的 .exe 安装包，请打开网页手动下载。".to_string());
    }
    let cur_exe = std::env::current_exe().map_err(|e| format!("无法定位当前程序路径: {}", e))?;
    let staged = staged_new_path(&cur_exe);
    if staged.exists() {
        let _ = fs::remove_file(&staged);
    }

    let agent = build_http_agent(proxy, 180)?;
    let resp = agent
        .get(&release.download_url)
        .call()
        .map_err(|e| format!("下载新版本失败: {}", e))?;

    const MAX_DOWNLOAD_BYTES: usize = 128 * 1024 * 1024;
    let mut buf: Vec<u8> = Vec::new();
    resp.into_reader()
        .take((MAX_DOWNLOAD_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取安装包数据流失败: {}", e))?;

    if buf.len() > MAX_DOWNLOAD_BYTES {
        return Err("安装包体积超出安全限制（>128MB），已中止下载".to_string());
    }
    if release.asset_size > 0 && buf.len() as u64 != release.asset_size {
        return Err(format!(
            "下载体积不匹配（预期 {} 字节，实际 {} 字节），请重试",
            release.asset_size,
            buf.len()
        ));
    }
    if release.asset_name.to_ascii_lowercase().ends_with(".exe")
        && (buf.len() < 2 || buf[0] != b'M' || buf[1] != b'Z')
    {
        return Err("下载内容不是有效的 Windows 可执行文件（可能被网络拦截或返回错误页）".to_string());
    }

    fs::write(&staged, &buf).map_err(|e| format!("写入临时更新包失败: {}", e))?;
    if let Err(e) = install_staged_binary(&cur_exe, &staged) {
        let _ = fs::remove_file(&staged);
        return Err(e);
    }

    Ok(cur_exe)
}

/// Remove any leftover `.old` executable left behind by a previous self-update.
pub fn cleanup_old_exe() {
    if let Ok(cur_exe) = std::env::current_exe() {
        let old = old_backup_path(&cur_exe);
        if old.exists() {
            let _ = fs::remove_file(old);
        }
        let staged = staged_new_path(&cur_exe);
        if staged.exists() {
            let _ = fs::remove_file(staged);
        }
    }
}

pub fn relaunch_exe(exe_path: &Path) -> Result<(), String> {
    Command::new(exe_path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("启动新版本失败: {}", e))
}
