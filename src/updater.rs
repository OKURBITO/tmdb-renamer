use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const GITHUB_REPO: &str = "OKURBITO/tmdb-renamer";
pub const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/OKURBITO/tmdb-renamer/releases/latest";
pub const RELEASE_DOWNLOAD_PREFIX: &str =
    "https://github.com/OKURBITO/tmdb-renamer/releases/download/";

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
    pub asset_sha256: Option<String>,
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

/// Only allow HTTPS downloads directly from `OKURBITO/tmdb-renamer` official GitHub Releases path.
pub fn is_allowed_download_url(url: &str) -> bool {
    let u = url.trim();
    if !u.starts_with(RELEASE_DOWNLOAD_PREFIX) || u.len() <= RELEASE_DOWNLOAD_PREFIX.len() {
        return false;
    }
    !u.chars().any(char::is_whitespace)
        && !u[RELEASE_DOWNLOAD_PREFIX.len()..].contains('@')
        && !u.contains("..")
}

fn parse_sha256_digest(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    let hex = s
        .strip_prefix("sha256:")
        .or_else(|| s.strip_prefix("SHA256:"))?;
    let clean = hex.trim().to_ascii_lowercase();
    if clean.len() == 64 && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(clean)
    } else {
        None
    }
}

/// Pure-Rust FIPS 180-4 SHA-256 hex digest helper (zero external dependencies).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (dst, bytes) in w.iter_mut().zip(chunk.as_chunks::<4>().0) {
            *dst = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(hex, "{:08x}", word);
    }
    hex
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

    struct ChosenAsset {
        name: String,
        url: String,
        size: u64,
        sha256: Option<String>,
    }

    let mut chosen: Option<ChosenAsset> = None;
    if let Some(assets) = v.get("assets").and_then(|x| x.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();
            let dl = a
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim();
            let sz = a.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
            let digest = parse_sha256_digest(a.get("digest").and_then(|x| x.as_str()));
            if name.is_empty() || dl.is_empty() {
                continue;
            }
            if name.eq_ignore_ascii_case("tmdb_renamer.exe") {
                chosen = Some(ChosenAsset {
                    name: name.to_string(),
                    url: dl.to_string(),
                    size: sz,
                    sha256: digest,
                });
                break;
            }
            if chosen.is_none() && name.to_ascii_lowercase().ends_with(".exe") {
                chosen = Some(ChosenAsset {
                    name: name.to_string(),
                    url: dl.to_string(),
                    size: sz,
                    sha256: digest,
                });
            }
        }
    }

    let (asset_name, download_url, asset_size, asset_sha256) = match chosen {
        Some(c) => (c.name, c.url, c.size, c.sha256),
        None => (String::new(), String::new(), 0, None),
    };
    Ok(ReleaseInfo {
        tag_name,
        version,
        title,
        notes,
        html_url,
        asset_name,
        download_url,
        asset_size,
        asset_sha256,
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

fn timestamped_old_backup_path(exe_path: &Path) -> PathBuf {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    for seq in 0..16u128 {
        let mut os = exe_path.as_os_str().to_os_string();
        os.push(format!(".old.{}", ms + seq));
        let p = PathBuf::from(os);
        if !p.exists() {
            return p;
        }
    }
    old_backup_path(exe_path)
}

/// Swap a staged binary into `target_exe` using atomic rename + `.old` backup (safe on Windows even while running).
/// If a previous `.old` file is locked by AV/another handle, automatically rotates to a timestamped `.old.<ts>` name.
pub fn install_staged_binary(target_exe: &Path, staged_new: &Path) -> Result<(), String> {
    let meta = fs::metadata(staged_new).map_err(|e| format!("读取下载包失败: {}", e))?;
    if meta.len() < 1024 {
        return Err("下载文件过小，已中止替换以防损坏程序".to_string());
    }

    let mut backup = old_backup_path(target_exe);
    if backup.exists() && fs::remove_file(&backup).is_err() {
        backup = timestamped_old_backup_path(target_exe);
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

/// Download the release `.exe` asset to a sibling `.new` file, verify HTTPS origin, size, SHA-256 digest & PE header,
/// and swap into place on Windows.
pub fn download_and_install_update(release: &ReleaseInfo, proxy: &str) -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Err("自动下载替换仅支持 Windows 可执行程序，请前往 Release 页面手动下载对应平台版本。".to_string());
    }
    if release.download_url.trim().is_empty() {
        return Err("该 Release 未附带可下载的 .exe 安装包，请打开网页手动下载。".to_string());
    }
    if !is_allowed_download_url(&release.download_url) {
        return Err(format!(
            "更新下载地址不在官方 GitHub Release 白名单内，已拦截：{}",
            release.download_url
        ));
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
    if let Some(ref expected_sha) = release.asset_sha256 {
        let actual_sha = sha256_hex(&buf);
        if &actual_sha != expected_sha {
            return Err(format!(
                "SHA-256 完整性校验失败（预期 {}，实际 {}），已中止更新",
                expected_sha, actual_sha
            ));
        }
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

/// Remove `.old`, `.old.<ts>`, and `.new` update leftovers adjacent to `exe_path`. Returns true if any leftover remains.
pub fn cleanup_update_leftovers_for(exe_path: &Path) -> bool {
    let Some(parent) = exe_path.parent() else {
        return false;
    };
    let Some(base_name) = exe_path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let old_prefix = format!("{}.old", base_name).to_ascii_lowercase();
    let new_name = format!("{}.new", base_name).to_ascii_lowercase();

    let mut remaining = false;
    if let Ok(rd) = fs::read_dir(parent) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let fname_l = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if (fname_l.starts_with(&old_prefix) || fname_l == new_name)
                && fs::remove_file(&p).is_err()
            {
                remaining = true;
            }
        }
    }
    remaining
}

/// Remove leftover `.exe.old*` / `.exe.new` files in a background thread with short retries so relaunch handoff settles cleanly.
pub fn cleanup_old_exe() {
    if let Ok(cur_exe) = std::env::current_exe() {
        std::thread::spawn(move || {
            for attempt in 0..5 {
                if !cleanup_update_leftovers_for(&cur_exe) {
                    break;
                }
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        });
    }
}

pub fn relaunch_exe(exe_path: &Path) -> Result<(), String> {
    Command::new(exe_path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("启动新版本失败: {}", e))
}
