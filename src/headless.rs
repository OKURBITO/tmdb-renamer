use crate::config::{AppConfig, MediaServerKind, MediaType, ScanMode, TransferMode};
use crate::parser_rules::{
    append_transfer_history, execute_chained_transfers, path_key, prune_empty_ancestors_below,
    prune_empty_dirs, safe_move, strip_year_suffix, FolderPlan, ItemKind, PlanStatus,
};
use crate::planner::{run_scan_pipeline, run_scan_pipeline_for_entries, PlanExecConfig};
use crate::tmdb_client::TMDBClient;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

const INCOMPLETE_SUFFIXES: &[&str] = &[
    ".!qb",
    ".part",
    ".tmp",
    ".crdownload",
    ".aria2",
    ".ut",
    ".!ut",
    ".downloading",
    ".bc!",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliRunOpts {
    pub target_dir: PathBuf,
    pub output_dir: Option<PathBuf>,
    pub transfer_mode: Option<TransferMode>,
    pub quarantine_dir: Option<String>,
    pub dry_run: bool,
    pub stable_secs: u64,
    pub poll_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Gui,
    Help,
    CheckUpdate,
    SelfUpdate,
    AutoRun(CliRunOpts),
    Watch(CliRunOpts),
}

pub fn cli_help_text() -> &'static str {
    concat!(
        "TMDB 影视规范重命名工具 (v",
        env!("CARGO_PKG_VERSION"),
        ")\n\n",
        "用法:\n",
        "  tmdb_renamer.exe                       启动桌面 GUI\n",
        "  tmdb_renamer.exe --auto-run <dir>      无头扫描并执行一次自动分类入库\n",
        "  tmdb_renamer.exe --watch <dir>         常驻监听下载目录（忽略未完成文件并防抖）\n",
        "  tmdb_renamer.exe --check-update        检查 GitHub 最新 Release\n",
        "  tmdb_renamer.exe --update              检查并自动下载替换新版可执行程序\n\n",
        "可选参数:\n",
        "  --output <dir>         覆盖目标媒体库根目录（启用自动二级分类路由）\n",
        "  --mode <move|hardlink|copy>  覆盖转移模式\n",
        "  --quarantine <dir>     将低置信度/异常项隔离到指定目录（支持相对路径）\n",
        "  --stable-secs <N>      Watch 模式体积稳定等待秒数（默认 10）\n",
        "  --poll-secs <N>        Watch 模式轮询间隔秒数（默认 3）\n",
        "  --dry-run              仅预览并输出决策日志，不实际移动/写入文件\n",
        "  -h, --help             显示帮助\n"
    )
}

pub fn parse_cli_args(args: &[String]) -> Result<CliAction, String> {
    if args.is_empty() {
        return Ok(CliAction::Gui);
    }

    let mut is_auto = false;
    let mut is_watch = false;
    let mut target_dir: Option<PathBuf> = None;
    let mut output_dir: Option<PathBuf> = None;
    let mut transfer_mode: Option<TransferMode> = None;
    let mut quarantine_dir: Option<String> = None;
    let mut dry_run = false;
    let mut stable_secs = 10u64;
    let mut poll_secs = 3u64;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--check-update" => return Ok(CliAction::CheckUpdate),
            "--update" => return Ok(CliAction::SelfUpdate),
            "--auto-run" => {
                is_auto = true;
                let dir = args
                    .get(i + 1)
                    .ok_or_else(|| "--auto-run 需要指定目录路径".to_string())?;
                target_dir = Some(PathBuf::from(dir));
                i += 2;
            }
            "--watch" => {
                is_watch = true;
                let dir = args
                    .get(i + 1)
                    .ok_or_else(|| "--watch 需要指定目录路径".to_string())?;
                target_dir = Some(PathBuf::from(dir));
                i += 2;
            }
            "--output" | "-o" => {
                let dir = args
                    .get(i + 1)
                    .ok_or_else(|| "--output 需要指定目录路径".to_string())?;
                output_dir = Some(PathBuf::from(dir));
                i += 2;
            }
            "--mode" | "-m" => {
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| "--mode 需要指定 move / hardlink / copy".to_string())?;
                transfer_mode = Some(match raw.trim().to_ascii_lowercase().as_str() {
                    "move" => TransferMode::Move,
                    "hardlink" => TransferMode::Hardlink,
                    "copy" => TransferMode::Copy,
                    _ => return Err(format!("未知转移模式: {}（支持 move|hardlink|copy）", raw)),
                });
                i += 2;
            }
            "--quarantine" | "-q" => {
                let qd = args
                    .get(i + 1)
                    .ok_or_else(|| "--quarantine 需要指定目录路径".to_string())?;
                quarantine_dir = Some(qd.clone());
                i += 2;
            }
            "--stable-secs" => {
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| "--stable-secs 需要指定整数秒数".to_string())?;
                stable_secs = raw
                    .parse::<u64>()
                    .map_err(|_| format!("--stable-secs 参数无效: {}", raw))?;
                i += 2;
            }
            "--poll-secs" => {
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| "--poll-secs 需要指定整数秒数".to_string())?;
                poll_secs = raw
                    .parse::<u64>()
                    .map_err(|_| format!("--poll-secs 参数无效: {}", raw))?
                    .max(1);
                i += 2;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            other => return Err(format!("未知命令行参数: {}", other)),
        }
    }

    if is_auto && is_watch {
        return Err("--auto-run 与 --watch 不能同时指定".to_string());
    }
    let dir = target_dir.ok_or_else(|| "请指定 --auto-run <dir> 或 --watch <dir>".to_string())?;
    let opts = CliRunOpts {
        target_dir: dir,
        output_dir,
        transfer_mode,
        quarantine_dir,
        dry_run,
        stable_secs,
        poll_secs,
    };
    if is_watch {
        Ok(CliAction::Watch(opts))
    } else {
        Ok(CliAction::AutoRun(opts))
    }
}

/// Return true if `name` is an in-progress download/temporary artifact (`.!qB`, `.part`, `.tmp`, etc.).
pub fn is_incomplete_download_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.starts_with("~$") {
        return true;
    }
    INCOMPLETE_SUFFIXES.iter().any(|suf| low.ends_with(suf))
}

/// Return true if a file or any descendant inside a directory is an incomplete download file.
pub fn path_has_incomplete_download(path: &Path) -> bool {
    if path.is_file() {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        return is_incomplete_download_name(name);
    }
    if path.is_dir() {
        for entry in WalkDir::new(path).into_iter().flatten() {
            let name = entry.file_name().to_string_lossy();
            if is_incomplete_download_name(&name) {
                return true;
            }
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeSignature {
    pub file_count: usize,
    pub total_bytes: u64,
    pub max_mtime_ms: u128,
}

pub fn compute_tree_signature(path: &Path) -> Option<TreeSignature> {
    if !path.exists() {
        return None;
    }
    let mut sig = TreeSignature {
        file_count: 0,
        total_bytes: 0,
        max_mtime_ms: 0,
    };
    let mut record = |meta: &fs::Metadata| {
        if meta.is_file() {
            sig.file_count += 1;
            sig.total_bytes = sig.total_bytes.saturating_add(meta.len());
            if let Ok(mt) = meta.modified() {
                if let Ok(dur) = mt.duration_since(UNIX_EPOCH) {
                    sig.max_mtime_ms = sig.max_mtime_ms.max(dur.as_millis());
                }
            }
        }
    };
    if path.is_file() {
        if let Ok(m) = fs::metadata(path) {
            record(&m);
        }
        return Some(sig);
    }
    for entry in WalkDir::new(path).into_iter().flatten() {
        if entry.file_type().is_file() {
            if let Ok(m) = entry.metadata() {
                record(&m);
            }
        }
    }
    Some(sig)
}

#[derive(Debug, Clone)]
struct WatchState {
    sig: TreeSignature,
    unchanged_since: Instant,
    dispatched: bool,
}

/// Track per-entry size/mtime signatures inside a watched download directory and release entries
/// only once they have no incomplete `.!qB`/`.part`/`.tmp` files and remain unchanged for `stable_for`.
#[derive(Debug)]
pub struct WatchDebouncer {
    stable_for: Duration,
    entries: HashMap<String, WatchState>,
}

impl WatchDebouncer {
    pub fn new(stable_for: Duration) -> Self {
        Self {
            stable_for,
            entries: HashMap::new(),
        }
    }

    pub fn poll_ready(&mut self, watch_dir: &Path, now: Instant, quarantine_name: &str) -> Vec<PathBuf> {
        let mut live_keys: HashSet<String> = HashSet::new();
        let mut ready: Vec<PathBuf> = Vec::new();
        let q_trim = quarantine_name.trim();

        let Ok(rd) = fs::read_dir(watch_dir) else {
            return ready;
        };
        let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        paths.sort();

        for p in paths {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.starts_with('.') || is_incomplete_download_name(name) {
                continue;
            }
            if !q_trim.is_empty() && name.eq_ignore_ascii_case(q_trim) {
                continue;
            }
            if path_has_incomplete_download(&p) {
                continue;
            }
            let Some(sig) = compute_tree_signature(&p) else {
                continue;
            };
            if sig.file_count == 0 {
                continue;
            }
            let key = path_key(&p);
            live_keys.insert(key.clone());

            match self.entries.get_mut(&key) {
                Some(st) if st.sig == sig => {
                    if !st.dispatched && now.duration_since(st.unchanged_since) >= self.stable_for {
                        st.dispatched = true;
                        ready.push(p);
                    }
                }
                Some(st) => {
                    st.sig = sig;
                    st.unchanged_since = now;
                    st.dispatched = false;
                }
                None => {
                    if self.stable_for.is_zero() {
                        self.entries.insert(
                            key,
                            WatchState {
                                sig,
                                unchanged_since: now,
                                dispatched: true,
                            },
                        );
                        ready.push(p);
                    } else {
                        self.entries.insert(
                            key,
                            WatchState {
                                sig,
                                unchanged_since: now,
                                dispatched: false,
                            },
                        );
                    }
                }
            }
        }

        self.entries.retain(|k, _| live_keys.contains(k));
        ready
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Write a minimal Emby/Jellyfin/Plex-compatible `movie.nfo` or `tvshow.nfo` inside `work_root`
/// containing `<tmdbid>` and basic title/year only when `work_root` has no existing `.nfo`.
pub fn write_minimal_nfo_if_missing(
    work_root: &Path,
    media_type: MediaType,
    tmdb_id: i64,
    display_title: &str,
    year: &str,
) -> Result<bool, String> {
    if tmdb_id <= 0 || !work_root.is_dir() {
        return Ok(false);
    }
    let has_any_nfo = fs::read_dir(work_root)
        .ok()
        .map(|rd| {
            rd.flatten().any(|e| {
                e.path().is_file()
                    && e.path()
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("nfo"))
            })
        })
        .unwrap_or(false);
    if has_any_nfo {
        return Ok(false);
    }

    let clean_title = strip_year_suffix(display_title);
    let title_str = if clean_title.is_empty() {
        display_title
    } else {
        clean_title.as_str()
    };
    let root_tag = match media_type {
        MediaType::Movie => "movie",
        MediaType::Tv => "tvshow",
    };
    let nfo_name = match media_type {
        MediaType::Movie => "movie.nfo",
        MediaType::Tv => "tvshow.nfo",
    };
    let year_xml = if year.trim().is_empty() {
        String::new()
    } else {
        format!("  <year>{}</year>\n", xml_escape(year.trim()))
    };
    let content = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<{tag}>\n  <title>{title}</title>\n{year}  <tmdbid>{id}</tmdbid>\n  <uniqueid type=\"tmdb\" default=\"true\">{id}</uniqueid>\n</{tag}>\n",
        tag = root_tag,
        title = xml_escape(title_str),
        year = year_xml,
        id = tmdb_id,
    );
    fs::write(work_root.join(nfo_name), content).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Extract 4-digit year from `year_hint` or fall back to trailing `(YYYY)` in `display_title`.
pub fn extract_display_year(display_title: &str, year_hint: Option<&str>) -> String {
    if let Some(y) = year_hint {
        let t = y.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    let dt = display_title.trim();
    if let Some((_, yr)) = dt.strip_suffix(')').and_then(|s| s.rsplit_once('(')) {
        if yr.len() == 4 && yr.chars().all(|c| c.is_ascii_digit()) {
            return yr.to_string();
        }
    }
    String::new()
}

pub fn resolve_plan_work_root(fp: &FolderPlan) -> Option<PathBuf> {
    let first_main = fp.items.iter().find(|it| it.kind == ItemKind::Main)?;
    let parent = first_main.dst.parent()?;
    if fp.media_type == MediaType::Movie
        && (first_main.dst.is_dir() || first_main.src.is_dir())
        && path_key(parent) == path_key(&fp.target_parent_dir)
    {
        return Some(first_main.dst.clone());
    }
    if fp.media_type == MediaType::Tv {
        let p_name = parent.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if p_name.starts_with("Season ") {
            return parent.parent().map(Path::to_path_buf);
        }
    }
    Some(parent.to_path_buf())
}

/// Only physically move unapproved source folders into quarantine in `Move` mode;
/// in `Hardlink` / `Copy` modes, hold them in place so active BT/PT seeding is never broken.
pub fn should_quarantine_move(isolate_needs_review: bool, mode: TransferMode) -> bool {
    isolate_needs_review && mode == TransferMode::Move
}

pub fn is_plan_auto_approved(fp: &FolderPlan) -> bool {
    fp.tmdb_id != 0
        && fp.collisions.is_empty()
        && !fp.items.is_empty()
        && matches!(
            fp.status,
            PlanStatus::Ready
                | PlanStatus::ReadySeason(_)
                | PlanStatus::ReadySubdirSeasons
                | PlanStatus::ReadyMergedSeasons
                | PlanStatus::ReadyIndependentSequel
        )
}

pub fn inspect_target_conflicts(fp: &mut FolderPlan) {
    let existing = fp
        .items
        .iter()
        .filter(|it| path_key(&it.src) != path_key(&it.dst) && it.dst.exists())
        .count();
    if existing > 0 {
        fp.status = PlanStatus::TargetExists(existing);
    }
}

pub fn quarantine_needs_review(
    fp: &FolderPlan,
    watch_root: &Path,
    quarantine_cfg: &str,
) -> Result<Option<PathBuf>, String> {
    let qt = quarantine_cfg.trim();
    if qt.is_empty() {
        return Ok(None);
    }
    let q_path = PathBuf::from(qt);
    let q_root = if q_path.is_absolute() {
        q_path
    } else {
        watch_root.join(q_path)
    };
    fs::create_dir_all(&q_root).map_err(|e| e.to_string())?;

    if fp.src_files.is_empty() {
        let mut last_moved: Option<PathBuf> = None;
        for sdir in &fp.src_dirs {
            if !sdir.exists() || path_key(sdir) == path_key(watch_root) {
                continue;
            }
            let base = sdir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown");
            let mut dst = q_root.join(base);
            if dst.exists() {
                dst = q_root.join(format!("{}_{}", base, unix_now_secs()));
            }
            safe_move(sdir, &dst)?;
            last_moved = Some(dst);
        }
        return Ok(last_moved);
    }

    let sub = if fp.folder_name.trim().is_empty() {
        "unsorted"
    } else {
        fp.folder_name.trim()
    };
    let target_dir = q_root.join(sub);
    fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;
    for sf in &fp.src_files {
        if sf.exists() {
            if let Some(bn) = sf.file_name() {
                let dst = target_dir.join(bn);
                if !dst.exists() {
                    safe_move(sf, &dst)?;
                }
            }
        }
    }
    Ok(Some(target_dir))
}

fn is_local_endpoint(url: &str) -> bool {
    let rest = url
        .trim()
        .strip_prefix("http://")
        .or_else(|| url.trim().strip_prefix("https://"))
        .unwrap_or(url.trim());
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    }
    .to_ascii_lowercase();
    if host == "localhost" || host == "::1" {
        return true;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        return ip.is_loopback() || ip.is_private() || ip.is_link_local();
    }
    false
}

fn build_http_agent(proxy: &str) -> Result<ureq::Agent, String> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(10));

    #[cfg(windows)]
    {
        let tls = native_tls::TlsConnector::new()
            .map_err(|e| format!("TLS 初始化失败: {}", e))?;
        builder = builder.tls_connector(std::sync::Arc::new(tls));
    }

    let proxy_trimmed = proxy.trim();
    if !proxy_trimmed.is_empty() {
        let p = ureq::Proxy::new(proxy_trimmed)
            .map_err(|e| format!("代理地址无效 ({}): {}", proxy_trimmed, e))?;
        builder = builder.proxy(p);
    }

    Ok(builder.build())
}

pub fn notify_media_server(cfg: &AppConfig) -> Result<bool, String> {
    if cfg.media_server_kind == MediaServerKind::None {
        return Ok(false);
    }
    let base = cfg.media_server_url.trim().trim_end_matches('/');
    let token = cfg.media_server_token.trim();
    if base.is_empty() || token.is_empty() {
        return Ok(false);
    }

    let proxy = if is_local_endpoint(base) {
        ""
    } else {
        cfg.proxy.as_str()
    };
    let agent = build_http_agent(proxy)?;

    let resp = match cfg.media_server_kind {
        MediaServerKind::Emby => {
            let root = base.strip_suffix("/emby").unwrap_or(base);
            let url = format!("{}/emby/Library/Refresh?api_key={}", root, urlencoding::encode(token));
            agent
                .post(&url)
                .set("X-Emby-Token", token)
                .call()
        }
        MediaServerKind::Jellyfin => {
            let url = format!("{}/Library/Refresh?api_key={}", base, urlencoding::encode(token));
            agent
                .post(&url)
                .set("X-Emby-Token", token)
                .call()
        }
        MediaServerKind::Plex => {
            let url = format!(
                "{}/library/sections/all/refresh?X-Plex-Token={}",
                base,
                urlencoding::encode(token)
            );
            agent.get(&url).call()
        }
        MediaServerKind::None => return Ok(false),
    };

    resp.map(|_| true).map_err(|e| format!("媒体库刷新请求失败: {}", e))
}

pub fn send_webhook_notification(
    webhook_url: &str,
    payload: &serde_json::Value,
) -> Result<bool, String> {
    send_webhook_notification_with_proxy(webhook_url, payload, "")
}

pub fn send_webhook_notification_with_proxy(
    webhook_url: &str,
    payload: &serde_json::Value,
    proxy: &str,
) -> Result<bool, String> {
    let url = webhook_url.trim();
    if url.is_empty() {
        return Ok(false);
    }
    let eff_proxy = if is_local_endpoint(url) { "" } else { proxy };
    let agent = build_http_agent(eff_proxy)?;
    agent
        .post(url)
        .set("Content-Type", "application/json")
        .send_json(payload.clone())
        .map(|_| true)
        .map_err(|e| format!("Webhook 推送失败: {}", e))
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize)]
pub struct StructuredPlanEvent {
    pub timestamp: u64,
    pub folder: String,
    pub tmdb_id: i64,
    pub display_title: String,
    pub status: String,
    pub action: String,
    pub items_ok: usize,
    pub items_err: usize,
    pub nfo_written: bool,
    pub quarantine_path: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AutoBatchReport {
    pub approved_count: usize,
    pub isolated_count: usize,
    pub failed_count: usize,
    pub nfo_written_count: usize,
    pub events: Vec<StructuredPlanEvent>,
    pub warnings: Vec<String>,
}

pub fn append_structured_log(log_path: &Path, event: &StructuredPlanEvent) {
    if let Ok(line) = serde_json::to_string(event) {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
            let _ = writeln!(f, "{}", line);
        }
    }
}

pub fn run_auto_batch(
    client: &TMDBClient,
    scan_dir: &Path,
    cfg: &AppConfig,
    opts: &CliRunOpts,
) -> AutoBatchReport {
    run_auto_batch_for_entries(client, scan_dir, None, cfg, opts)
}

pub fn run_auto_batch_for_entries(
    client: &TMDBClient,
    scan_dir: &Path,
    ready_entries: Option<&[PathBuf]>,
    cfg: &AppConfig,
    opts: &CliRunOpts,
) -> AutoBatchReport {
    let out_dir_buf = opts.output_dir.clone().unwrap_or_else(|| {
        if cfg.output_root_dir.trim().is_empty() {
            PathBuf::new()
        } else {
            PathBuf::from(cfg.output_root_dir.trim())
        }
    });
    let out_opt = (!out_dir_buf.as_os_str().is_empty()).then_some(out_dir_buf.as_path());
    let ex_buf = if cfg.extras_dir.trim().is_empty() {
        PathBuf::new()
    } else {
        PathBuf::from(cfg.extras_dir.trim())
    };
    let ex_opt = (!ex_buf.as_os_str().is_empty()).then_some(ex_buf.as_path());

    let transfer_mode = opts.transfer_mode.unwrap_or(cfg.transfer_mode);
    let custom_rules = cfg.effective_custom_rules();
    let quarantine_cfg = opts
        .quarantine_dir
        .as_deref()
        .unwrap_or(cfg.review_quarantine_dir.as_str());

    let mut effective_extra_dirs = cfg.custom_extra_dirs.clone();
    let q_trim = quarantine_cfg.trim();
    if !q_trim.is_empty() {
        let q_path = Path::new(q_trim);
        if !q_path.is_absolute() {
            if let Some(first_seg) = q_path.components().next() {
                let seg = first_seg.as_os_str().to_string_lossy().trim().to_string();
                if !seg.is_empty()
                    && !effective_extra_dirs
                        .iter()
                        .any(|d| d.trim().eq_ignore_ascii_case(&seg))
                {
                    effective_extra_dirs.push(seg);
                }
            }
        }
    }

    let exec_cfg = PlanExecConfig {
        archive_extras: cfg.archive_extras,
        extras_root_dir: ex_opt,
        output_root_dir: out_opt,
        enable_category_routing: cfg.enable_category_routing,
        category_rules: &cfg.category_rules,
        append_ep_title: cfg.append_ep_title,
        append_season_name: cfg.append_season_name,
        custom_extra_dirs: &effective_extra_dirs,
        id_tag_mode: cfg.id_tag_mode,
        keep_version_tag: cfg.keep_version_tag,
        ignore_metadata_files: cfg.ignore_metadata_files,
        enable_media_probe: cfg.enable_media_probe,
        custom_rules: Some(&custom_rules),
    };

    let (mut plans, warnings) = if let Some(entries) = ready_entries {
        run_scan_pipeline_for_entries(client, scan_dir, entries, cfg.media_type, &exec_cfg, |_, _| {})
    } else {
        run_scan_pipeline(client, scan_dir, ScanMode::Auto, cfg.media_type, &exec_cfg, |_, _| {})
    };
    let mut report = AutoBatchReport {
        warnings,
        ..AutoBatchReport::default()
    };

    let log_path = AppConfig::config_path().with_file_name("auto_run.jsonl");
    let history_path = AppConfig::history_path();
    let mut batch_moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut any_transferred = false;

    for fp in &mut plans {
        inspect_target_conflicts(fp);
        if is_plan_auto_approved(fp) {
            if opts.dry_run {
                report.approved_count += 1;
                report.events.push(StructuredPlanEvent {
                    timestamp: unix_now_secs(),
                    folder: fp.folder_name.clone(),
                    tmdb_id: fp.tmdb_id,
                    display_title: fp.display_title.clone(),
                    status: fp.status.to_string(),
                    action: "dry_run_approved".to_string(),
                    items_ok: fp.items.len(),
                    items_err: 0,
                    nfo_written: false,
                    quarantine_path: None,
                });
                continue;
            }

            let moves: Vec<(PathBuf, PathBuf)> = fp
                .items
                .iter()
                .map(|it| (it.src.clone(), it.dst.clone()))
                .collect();
            let results = execute_chained_transfers(
                &moves,
                transfer_mode,
                cfg.hardlink_cross_device_copy,
                |_, _| {},
            );
            let mut ok_cnt = 0usize;
            let mut err_cnt = 0usize;
            for ((src, dst), res) in moves.iter().zip(results.iter()) {
                match res {
                    Ok(true) => {
                        ok_cnt += 1;
                        batch_moves.push((src.clone(), dst.clone()));
                    }
                    Ok(false) => {}
                    Err(_) => err_cnt += 1,
                }
            }
            if ok_cnt > 0 {
                any_transferred = true;
            }
            if transfer_mode == TransferMode::Move && err_cnt == 0 {
                prune_empty_dirs(&fp.src_dirs);
                prune_empty_ancestors_below(&fp.src_dirs, &fp.target_parent_dir);
            }

            let nfo_written = if cfg.write_minimal_nfo && ok_cnt > 0 {
                if let Some(work_root) = resolve_plan_work_root(fp) {
                    let yr = extract_display_year(&fp.display_title, fp.year_hint.as_deref());
                    write_minimal_nfo_if_missing(
                        &work_root,
                        fp.media_type,
                        fp.tmdb_id,
                        &fp.display_title,
                        &yr,
                    )
                    .unwrap_or(false)
                } else {
                    false
                }
            } else {
                false
            };

            if nfo_written {
                report.nfo_written_count += 1;
            }
            if err_cnt == 0 {
                report.approved_count += 1;
            } else {
                report.failed_count += 1;
            }
            let ev = StructuredPlanEvent {
                timestamp: unix_now_secs(),
                folder: fp.folder_name.clone(),
                tmdb_id: fp.tmdb_id,
                display_title: fp.display_title.clone(),
                status: fp.status.to_string(),
                action: if err_cnt == 0 {
                    format!("executed_{}", transfer_mode.as_str())
                } else {
                    format!("partial_error_{}", transfer_mode.as_str())
                },
                items_ok: ok_cnt,
                items_err: err_cnt,
                nfo_written,
                quarantine_path: None,
            };
            append_structured_log(&log_path, &ev);
            report.events.push(ev);
        } else {
            let mut q_dst_str = None;
            if !opts.dry_run && should_quarantine_move(cfg.isolate_needs_review, transfer_mode) {
                match quarantine_needs_review(fp, scan_dir, quarantine_cfg) {
                    Ok(Some(q_dst)) => {
                        q_dst_str = Some(q_dst.to_string_lossy().to_string());
                    }
                    Ok(None) => {}
                    Err(e) => {
                        report
                            .warnings
                            .push(format!("{}: 隔离失败 ({})", fp.folder_name, e));
                    }
                }
            }
            report.isolated_count += 1;
            let ev = StructuredPlanEvent {
                timestamp: unix_now_secs(),
                folder: fp.folder_name.clone(),
                tmdb_id: fp.tmdb_id,
                display_title: fp.display_title.clone(),
                status: fp.status.to_string(),
                action: if q_dst_str.is_some() {
                    "quarantined".to_string()
                } else {
                    "held_in_place".to_string()
                },
                items_ok: 0,
                items_err: 0,
                nfo_written: false,
                quarantine_path: q_dst_str,
            };
            if !opts.dry_run {
                append_structured_log(&log_path, &ev);
            }
            report.events.push(ev);
        }
    }

    if !opts.dry_run && !batch_moves.is_empty() {
        append_transfer_history(&history_path, &batch_moves, transfer_mode);
    }
    if !opts.dry_run && any_transferred {
        if let Err(e) = notify_media_server(cfg) {
            report.warnings.push(e);
        }
    }
    if !opts.dry_run && !report.events.is_empty() && !cfg.webhook_url.trim().is_empty() {
        let payload = serde_json::json!({
            "source": "tmdb_renamer",
            "scan_dir": scan_dir.to_string_lossy(),
            "approved": report.approved_count,
            "isolated": report.isolated_count,
            "failed": report.failed_count,
            "events": report.events,
        });
        if let Err(e) = send_webhook_notification_with_proxy(&cfg.webhook_url, &payload, &cfg.proxy) {
            report.warnings.push(e);
        }
    }

    report
}

pub fn run_cli(action: CliAction) -> i32 {
    match action {
        CliAction::Gui => 0,
        CliAction::Help => {
            println!("{}", cli_help_text());
            0
        }
        CliAction::CheckUpdate => {
            let cfg = AppConfig::load();
            match crate::updater::check_for_update(&cfg.proxy) {
                Ok(Some(rel)) => {
                    println!(
                        "发现新版本 {} ({}) -> {}",
                        rel.tag_name, rel.title, rel.html_url
                    );
                    0
                }
                Ok(None) => {
                    println!("当前已是最新版本 (v{})", env!("CARGO_PKG_VERSION"));
                    0
                }
                Err(e) => {
                    eprintln!("{}", e);
                    1
                }
            }
        }
        CliAction::SelfUpdate => {
            crate::updater::cleanup_old_exe();
            let cfg = AppConfig::load();
            match crate::updater::check_for_update(&cfg.proxy) {
                Ok(Some(rel)) => {
                    println!("发现新版本 {}，正在下载 {}...", rel.tag_name, rel.asset_name);
                    match crate::updater::download_and_install_update(&rel, &cfg.proxy) {
                        Ok(p) => {
                            println!("更新完成：{}，下次启动将运行 {}", p.display(), rel.tag_name);
                            0
                        }
                        Err(e) => {
                            eprintln!("{}", e);
                            1
                        }
                    }
                }
                Ok(None) => {
                    println!("当前已是最新版本 (v{})", env!("CARGO_PKG_VERSION"));
                    0
                }
                Err(e) => {
                    eprintln!("{}", e);
                    1
                }
            }
        }
        CliAction::AutoRun(opts) => {
            let cfg = AppConfig::load();
            let client = match TMDBClient::new(&cfg.api_key, &cfg.proxy)
                .map(|c| c.with_prefer_episode_group_seasons(cfg.prefer_episode_group_seasons))
            {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("TMDB 初始化失败: {}", e);
                    return 2;
                }
            };
            let report = run_auto_batch(&client, &opts.target_dir, &cfg, &opts);
            println!(
                "完成: 放行入库 {} 项，人工核对隔离 {} 项，异常 {} 项",
                report.approved_count, report.isolated_count, report.failed_count
            );
            for w in &report.warnings {
                eprintln!("[WARN] {}", w);
            }
            if report.failed_count > 0 { 1 } else { 0 }
        }
        CliAction::Watch(opts) => {
            let cfg = AppConfig::load();
            let client = match TMDBClient::new(&cfg.api_key, &cfg.proxy)
                .map(|c| c.with_prefer_episode_group_seasons(cfg.prefer_episode_group_seasons))
            {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("TMDB 初始化失败: {}", e);
                    return 2;
                }
            };
            let quarantine_name = opts
                .quarantine_dir
                .as_deref()
                .unwrap_or(cfg.review_quarantine_dir.as_str());
            let mut debouncer = WatchDebouncer::new(Duration::from_secs(opts.stable_secs));
            println!(
                "Watch 模式已启动: {} (稳定防抖 {}s，轮询 {}s)",
                opts.target_dir.display(),
                opts.stable_secs,
                opts.poll_secs
            );
            loop {
                let ready =
                    debouncer.poll_ready(&opts.target_dir, Instant::now(), quarantine_name);
                if !ready.is_empty() {
                    let report =
                        run_auto_batch_for_entries(&client, &opts.target_dir, Some(&ready), &cfg, &opts);
                    println!(
                        "[Watch] 触发批处理: 放行 {}，隔离 {}，异常 {}",
                        report.approved_count, report.isolated_count, report.failed_count
                    );
                }
                thread::sleep(Duration::from_secs(opts.poll_secs));
            }
        }
    }
}
