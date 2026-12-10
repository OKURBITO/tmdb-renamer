use eframe::egui;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::thread;

use super::modals::{UndoConfirmModal, UpdateModal};
use super::win_shell::notify_explorer_refresh;
use super::{RenamerApp, SummaryFilter};
use tmdb_renamer::config::{
    AppConfig, MediaType, MediaTypePref, ScanMode, TmdbIdTagMode, TransferMode,
};
use tmdb_renamer::updater::{check_for_update, download_and_install_update, ReleaseInfo};
use tmdb_renamer::parser_rules::{
    append_transfer_history, build_plan_items_with_opts, execute_chained_moves,
    execute_chained_transfers, load_last_rename_batch, load_last_transfer_batch, norm_path_str,
    path_key, pop_last_rename_batch, prune_empty_ancestors_below, prune_empty_dirs,
    prune_empty_undo_dirs, undo_transferred_target, validate_all_plans, BuildPlanOptions,
    FolderPlan, PlanStatus,
};
use tmdb_renamer::planner::{
    finalize_tv_plan_items, resolve_category_subdir, run_scan_pipeline, FinalizeTvOpts,
    PlanExecConfig,
};
use tmdb_renamer::tmdb_client::TMDBMatch;

#[derive(Clone, PartialEq, Eq)]
pub struct ScanConfigSnapshot {
    pub media_dir_key: String,
    pub output_root_dir_key: String,
    pub enable_category_routing: bool,
    pub scan_mode: ScanMode,
    pub media_type: MediaTypePref,
    pub archive_extras: bool,
    pub extras_dir_key: String,
    pub custom_extra_dirs: Vec<String>,
    pub append_ep_title: bool,
    pub append_season_name: bool,
    pub prefer_episode_group_seasons: bool,
    pub enable_media_probe: bool,
    pub id_tag_mode: TmdbIdTagMode,
    pub keep_version_tag: bool,
    pub ignore_metadata_files: bool,
}

impl ScanConfigSnapshot {
    pub fn from_cfg(cfg: &AppConfig) -> Self {
        Self {
            media_dir_key: path_key(&norm_path_str(&cfg.media_dir)),
            output_root_dir_key: path_key(&norm_path_str(&cfg.output_root_dir)),
            enable_category_routing: cfg.enable_category_routing,
            scan_mode: cfg.scan_mode,
            media_type: cfg.media_type,
            archive_extras: cfg.archive_extras,
            extras_dir_key: path_key(&norm_path_str(&cfg.extras_dir)),
            custom_extra_dirs: cfg.custom_extra_dirs.clone(),
            append_ep_title: cfg.append_ep_title,
            append_season_name: cfg.append_season_name,
            prefer_episode_group_seasons: cfg.prefer_episode_group_seasons,
            enable_media_probe: cfg.enable_media_probe,
            id_tag_mode: cfg.id_tag_mode,
            keep_version_tag: cfg.keep_version_tag,
            ignore_metadata_files: cfg.ignore_metadata_files,
        }
    }
}

pub enum WorkerMsg {
    Status(String),
    TestConnDone(Result<bool, String>),
    ScanDone {
        plans: Vec<FolderPlan>,
        warnings: Vec<String>,
        cfg_snapshot: ScanConfigSnapshot,
    },
    ManualSearchDone {
        idx: usize,
        query: String,
        matches: Result<Vec<TMDBMatch>, String>,
    },
    ManualApplyDone {
        idx: usize,
        plan: Box<FolderPlan>,
        warning: Option<String>,
    },
    ExecDone {
        plans: Vec<FolderPlan>,
        moved: usize,
        errors: Vec<String>,
    },
    UndoDone {
        moved: usize,
        errors: Vec<String>,
    },
    UpdateCheckDone {
        manual: bool,
        result: Result<Option<ReleaseInfo>, String>,
    },
    UpdateDownloadDone(Result<PathBuf, String>),
}

impl RenamerApp {
    pub fn start_test_conn(&mut self, ctx: egui::Context) {
        self.cfg.save();
        let client = match self.get_or_create_client() {
            Ok(c) => c,
            Err(e) => {
                self.show_popup("提示", e);
                return;
            }
        };
        self.busy = true;
        self.status = "正在测试 TMDB 连接...".to_string();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let res = client.test_connection();
            let _ = tx.send(WorkerMsg::TestConnDone(res));
            ctx.request_repaint();
        });
    }

    pub fn start_scan(&mut self, ctx: egui::Context) {
        self.cfg.save();
        let media_dir = norm_path_str(&self.cfg.media_dir);
        if media_dir.as_os_str().is_empty() || !media_dir.is_dir() {
            self.show_popup("提示", "请选择有效的待整理文件夹。".to_string());
            return;
        }
        let client = match self.get_or_create_client() {
            Ok(c) => c,
            Err(e) => {
                self.show_settings = true;
                self.show_popup("请先配置 TMDB Key", e);
                return;
            }
        };

        self.busy = true;
        self.plans.clear();
        self.plan_checked.clear();
        self.selected_idx = None;
        self.preview_rows.clear();
        self.status = "正在扫描目录并查询 TMDB...".to_string();
        let cfg_snapshot = ScanConfigSnapshot::from_cfg(&self.cfg);

        let mode = self.cfg.scan_mode;
        let mtype_pref = self.cfg.media_type;
        let archive_extras = self.cfg.archive_extras;
        let append_ep_title = self.cfg.append_ep_title;
        let append_season_name = self.cfg.append_season_name;
        let extras_dir = norm_path_str(&self.cfg.extras_dir);
        let output_root_dir = norm_path_str(&self.cfg.output_root_dir);
        let enable_category_routing = self.cfg.enable_category_routing;
        let category_rules = self.cfg.category_rules.clone();
        let custom_extra_dirs = self.cfg.custom_extra_dirs.clone();
        let id_tag_mode = self.cfg.id_tag_mode;
        let keep_version_tag = self.cfg.keep_version_tag;
        let ignore_metadata_files = self.cfg.ignore_metadata_files;
        let enable_media_probe = self.cfg.enable_media_probe;
        let custom_rules = self.cfg.effective_custom_rules();
        let tx = self.tx.clone();

        thread::spawn(move || {
            let ex_opt = if extras_dir.as_os_str().is_empty() {
                None
            } else {
                Some(extras_dir.as_path())
            };
            let out_opt = if output_root_dir.as_os_str().is_empty() {
                None
            } else {
                Some(output_root_dir.as_path())
            };
            let cfg = PlanExecConfig {
                archive_extras,
                extras_root_dir: ex_opt,
                output_root_dir: out_opt,
                enable_category_routing,
                category_rules: &category_rules,
                append_ep_title,
                append_season_name,
                custom_extra_dirs: &custom_extra_dirs,
                id_tag_mode,
                keep_version_tag,
                ignore_metadata_files,
                enable_media_probe,
                custom_rules: Some(&custom_rules),
            };
            let (plans, warnings) =
                run_scan_pipeline(&client, &media_dir, mode, mtype_pref, &cfg, |done, total| {
                    let _ = tx.send(WorkerMsg::Status(format!(
                        "正在匹配 TMDB: {}/{}...",
                        done, total
                    )));
                    ctx.request_repaint();
                });

            let _ = tx.send(WorkerMsg::ScanDone {
                plans,
                warnings,
                cfg_snapshot,
            });
            ctx.request_repaint();
        });
    }

    pub fn start_manual_search(&mut self, ctx: egui::Context) {
        let (idx, query) = match &mut self.manual_modal {
            Some(m) => {
                let q = m.query.trim().to_string();
                if q.is_empty() {
                    return;
                }
                m.searching = true;
                m.error = None;
                m.matches.clear();
                (m.idx, q)
            }
            None => return,
        };
        let client = match self.get_or_create_client() {
            Ok(c) => c,
            Err(e) => {
                if let Some(m) = &mut self.manual_modal {
                    m.searching = false;
                    m.error = Some(e);
                }
                return;
            }
        };
        let mtype = self.cfg.media_type;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let res = client.search(&query, mtype, None);
            let _ = tx.send(WorkerMsg::ManualSearchDone {
                idx,
                query,
                matches: res,
            });
            ctx.request_repaint();
        });
    }

    pub fn apply_manual_choice(
        &mut self,
        idx: usize,
        query: String,
        choice: TMDBMatch,
        season_override: Option<i32>,
        folder_season_overrides: BTreeMap<String, Option<i32>>,
        ctx: egui::Context,
    ) {
        let mut plan = match self.plans.get(idx) {
            Some(p) => p.clone(),
            None => return,
        };
        let client = match self.get_or_create_client() {
            Ok(c) => c,
            Err(e) => {
                self.show_popup("提示", e);
                return;
            }
        };
        self.manual_modal = None;
        self.busy = true;
        self.status = format!("正在生成预览: {}...", choice.display_name());

        let eff_season = if choice.media_type == MediaType::Movie {
            None
        } else {
            season_override
        };
        let eff_folder_seasons = if choice.media_type == MediaType::Movie {
            BTreeMap::new()
        } else {
            folder_season_overrides
        };

        let archive_extras = self.cfg.archive_extras;
        let append_ep_title = self.cfg.append_ep_title;
        let append_season_name = self.cfg.append_season_name;
        let extras_dir = norm_path_str(&self.cfg.extras_dir);
        let output_root_dir = norm_path_str(&self.cfg.output_root_dir);
        let enable_category_routing = self.cfg.enable_category_routing;
        let category_rules = self.cfg.category_rules.clone();
        let custom_extra_dirs = self.cfg.custom_extra_dirs.clone();
        let id_tag_mode = self.cfg.id_tag_mode;
        let keep_version_tag = self.cfg.keep_version_tag;
        let ignore_metadata_files = self.cfg.ignore_metadata_files;
        let tx = self.tx.clone();

        thread::spawn(move || {
            let ex_opt = if extras_dir.as_os_str().is_empty() {
                None
            } else {
                Some(extras_dir.as_path())
            };
            if !output_root_dir.as_os_str().is_empty() {
                let mut routed = output_root_dir.clone();
                if enable_category_routing {
                    if let Some(sub) = resolve_category_subdir(&choice, &category_rules) {
                        for seg in sub.split(['/', '\\']) {
                            let t = seg.trim();
                            if !t.is_empty() {
                                routed = routed.join(t);
                            }
                        }
                    }
                }
                plan.target_parent_dir = routed;
            }
            plan.query = query;
            plan.media_type = choice.media_type;
            plan.display_title = choice.display_name();
            plan.tmdb_id = choice.tmdb_id;
            plan.season_override = eff_season;
            plan.folder_season_overrides = eff_folder_seasons;

            let opts = BuildPlanOptions {
                archive_extras,
                extras_root_dir: ex_opt,
                apply_continuous_offset: choice.media_type != MediaType::Tv || choice.tmdb_id == 0,
                custom_extra_dirs: &custom_extra_dirs,
                id_tag_mode,
                keep_version_tag,
                ignore_metadata_files,
            };
            let (mut items, mut cols) = build_plan_items_with_opts(&plan, &opts);
            let mut warns: Vec<String> = Vec::new();
            if choice.media_type == MediaType::Tv && !items.is_empty() {
                let fin_opts = FinalizeTvOpts {
                    tmdb_id: choice.tmdb_id,
                    season_override: eff_season,
                    has_folder_overrides: !plan.folder_season_overrides.is_empty(),
                    append_ep_title,
                    append_season_name,
                    keep_version_tag,
                    query: plan.query.clone(),
                    folder_name: plan.folder_name.clone(),
                    year_hint: plan.year_hint.clone(),
                };
                if let Some(msg) = finalize_tv_plan_items(&client, &mut items, &mut cols, &fin_opts)
                {
                    warns.push(msg);
                }
            }
            plan.items = items;
            plan.collisions = cols;
            let default_ready = if !plan.folder_season_overrides.is_empty() {
                PlanStatus::ReadySubdirSeasons
            } else if let Some(fs) = eff_season {
                PlanStatus::ReadySeason(fs)
            } else {
                PlanStatus::Ready
            };
            plan.status = PlanStatus::from_counts(
                plan.collisions.len(),
                plan.items.is_empty(),
                default_ready,
            );

            let _ = tx.send(WorkerMsg::ManualApplyDone {
                idx,
                plan: Box::new(plan),
                warning: if warns.is_empty() {
                    None
                } else {
                    Some(warns.join("；"))
                },
            });
            ctx.request_repaint();
        });
    }

    pub fn start_execute(&mut self, ctx: egui::Context) {
        let mut plans_snapshot = self.plans.clone();
        let checked_snapshot = self.plan_checked.clone();
        let total_files: usize = plans_snapshot
            .iter()
            .enumerate()
            .filter(|(i, p)| p.is_ready() && checked_snapshot.get(*i).copied().unwrap_or(false))
            .map(|(_, p)| p.items.len())
            .sum();
        if total_files == 0 {
            return;
        }
        self.busy = true;
        let transfer_mode = self.cfg.transfer_mode;
        let cross_device_copy = self.cfg.hardlink_cross_device_copy;
        let cfg_post = self.cfg.clone();
        self.status = format!("正在执行{}: 0/{}...", transfer_mode.zh_label(), total_files);
        let tx = self.tx.clone();

        thread::spawn(move || {
            let mut moved = 0usize;
            let mut moved_records: Vec<(PathBuf, PathBuf)> = Vec::new();
            let mut errors: Vec<String> = Vec::new();
            let mut touched_dirs: BTreeSet<PathBuf> = BTreeSet::new();
            let mut removed_dirs: Vec<PathBuf> = Vec::new();

            let mut flat_moves: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(total_files);
            let mut flat_plan_idxs: Vec<usize> = Vec::with_capacity(total_files);
            let mut selected_plans: Vec<usize> = Vec::new();
            let mut plan_errs: Vec<usize> = vec![0; plans_snapshot.len()];

            for (i, p) in plans_snapshot.iter().enumerate() {
                if !p.is_ready() || !checked_snapshot.get(i).copied().unwrap_or(false) {
                    continue;
                }
                selected_plans.push(i);
                touched_dirs.insert(p.target_parent_dir.clone());
                for sd in &p.src_dirs {
                    touched_dirs.insert(sd.clone());
                    if let Some(sp) = sd.parent() {
                        touched_dirs.insert(sp.to_path_buf());
                    }
                }
                for it in &p.items {
                    if let Some(sp) = it.src.parent() {
                        touched_dirs.insert(sp.to_path_buf());
                    }
                    if let Some(dp) = it.dst.parent() {
                        touched_dirs.insert(dp.to_path_buf());
                        if let Some(show_dir) = dp.parent() {
                            touched_dirs.insert(show_dir.to_path_buf());
                        }
                    }
                    flat_moves.push((it.src.clone(), it.dst.clone()));
                    flat_plan_idxs.push(i);
                }
            }

            let results = execute_chained_transfers(
                &flat_moves,
                transfer_mode,
                cross_device_copy,
                |processed, _| {
                    #[allow(clippy::manual_is_multiple_of)]
                    if processed % 5 == 0 || processed == total_files {
                        let _ = tx.send(WorkerMsg::Status(format!(
                            "正在执行{}: {}/{}...",
                            transfer_mode.zh_label(),
                            processed,
                            total_files
                        )));
                        ctx.request_repaint();
                    }
                },
            );

            for ((src, dst), (plan_idx, res)) in
                flat_moves.into_iter().zip(flat_plan_idxs.into_iter().zip(results))
            {
                match res {
                    Ok(true) => {
                        moved += 1;
                        moved_records.push((src, dst));
                    }
                    Ok(false) => {}
                    Err(e) => {
                        plan_errs[plan_idx] += 1;
                        errors.push(format!("{} -> {}", src.display(), e));
                    }
                }
            }

            for i in selected_plans {
                let p = &mut plans_snapshot[i];
                if transfer_mode == TransferMode::Move {
                    let pruned = prune_empty_dirs(&p.src_dirs);
                    removed_dirs.extend(pruned);
                    removed_dirs.extend(prune_empty_ancestors_below(&p.src_dirs, &p.target_parent_dir));
                }
                if cfg_post.write_minimal_nfo && p.tmdb_id != 0 {
                    if let Some(work_root) = tmdb_renamer::headless::resolve_plan_work_root(p) {
                        let yr = tmdb_renamer::headless::extract_display_year(
                            &p.display_title,
                            p.year_hint.as_deref(),
                        );
                        if let Err(e) = tmdb_renamer::headless::write_minimal_nfo_if_missing(
                            &work_root,
                            p.media_type,
                            p.tmdb_id,
                            &p.display_title,
                            &yr,
                        ) {
                            errors.push(format!("{} (写入 NFO): {}", p.display_title, e));
                        }
                    }
                }
                p.executed = true;
                p.status = if plan_errs[i] == 0 {
                    PlanStatus::Completed
                } else {
                    PlanStatus::PartialFailure(plan_errs[i])
                };
            }

            if !moved_records.is_empty() {
                append_transfer_history(&AppConfig::history_path(), &moved_records, transfer_mode);
            }
            if moved > 0 {
                if let Err(e) = tmdb_renamer::headless::notify_media_server(&cfg_post) {
                    errors.push(e);
                }
            }
            if moved > 0 || !removed_dirs.is_empty() {
                notify_explorer_refresh(&touched_dirs, &removed_dirs);
            }

            let _ = tx.send(WorkerMsg::ExecDone {
                plans: plans_snapshot,
                moved,
                errors,
            });
            ctx.request_repaint();
        });
    }

    pub fn prepare_undo(&mut self) {
        match load_last_transfer_batch(&AppConfig::history_path()) {
            Ok(Some((timestamp, mode, moves))) => {
                self.undo_confirm = Some(UndoConfirmModal {
                    timestamp,
                    mode,
                    moves,
                });
            }
            Ok(None) => {
                self.has_undo_history = false;
                self.show_popup("提示", "暂无可撤销的重命名历史记录。".to_string());
            }
            Err(e) => {
                self.show_popup("提示", e);
            }
        }
    }

    pub fn start_undo(
        &mut self,
        mode: TransferMode,
        moves: Vec<(PathBuf, PathBuf)>,
        ctx: egui::Context,
    ) {
        if moves.is_empty() {
            return;
        }
        self.busy = true;
        let total = moves.len();
        self.status = format!("正在撤销上次操作: 0/{}...", total);
        let cur_media_dir = PathBuf::from(self.cfg.media_dir.trim());
        let cur_extras_dir = PathBuf::from(self.cfg.extras_dir.trim());
        let cur_output_dir = PathBuf::from(self.cfg.output_root_dir.trim());
        let tx = self.tx.clone();

        thread::spawn(move || {
            let mut moved = 0usize;
            let mut pre_checked = 0usize;
            let mut errors: Vec<String> = Vec::new();
            let mut touched_dirs: BTreeSet<PathBuf> = BTreeSet::new();

            if mode == TransferMode::Move {
                let mut undo_moves: Vec<(PathBuf, PathBuf)> = Vec::new();
                for (orig_src, cur_dst) in moves.iter().rev() {
                    if let Some(p) = orig_src.parent() {
                        touched_dirs.insert(p.to_path_buf());
                    }
                    if let Some(p) = cur_dst.parent() {
                        touched_dirs.insert(p.to_path_buf());
                        if let Some(pp) = p.parent() {
                            touched_dirs.insert(pp.to_path_buf());
                        }
                    }

                    // Idempotent rollback: skip files already restored cleanly on a prior retry
                    if !cur_dst.exists() && orig_src.exists() {
                        pre_checked += 1;
                        continue;
                    }
                    if !cur_dst.exists() {
                        pre_checked += 1;
                        errors.push(format!("找不到当前文件: {}", cur_dst.display()));
                        continue;
                    }
                    undo_moves.push((cur_dst.clone(), orig_src.clone()));
                }

                let results = execute_chained_moves(&undo_moves, |step, _| {
                    let processed = pre_checked + step;
                    #[allow(clippy::manual_is_multiple_of)]
                    if processed % 5 == 0 || processed == total {
                        let _ = tx.send(WorkerMsg::Status(format!(
                            "正在撤销重命名: {}/{}...",
                            processed, total
                        )));
                        ctx.request_repaint();
                    }
                });

                for ((cur_dst, _orig_src), res) in undo_moves.into_iter().zip(results) {
                    match res {
                        Ok(true) => moved += 1,
                        Ok(false) => {}
                        Err(e) => errors.push(format!("{} -> {}", cur_dst.display(), e)),
                    }
                }
            } else {
                for (idx, (orig_src, cur_dst)) in moves.iter().rev().enumerate() {
                    if let Some(p) = cur_dst.parent() {
                        touched_dirs.insert(p.to_path_buf());
                    }
                    match undo_transferred_target(orig_src, cur_dst) {
                        Ok(true) => moved += 1,
                        Ok(false) => {}
                        Err(e) => errors.push(e),
                    }
                    let processed = idx + 1;
                    #[allow(clippy::manual_is_multiple_of)]
                    if processed % 5 == 0 || processed == total {
                        let _ = tx.send(WorkerMsg::Status(format!(
                            "正在移除副本/硬链接: {}/{}...",
                            processed, total
                        )));
                        ctx.request_repaint();
                    }
                }
            }

            let stop_refs: Vec<&Path> = [
                cur_media_dir.as_path(),
                cur_extras_dir.as_path(),
                cur_output_dir.as_path(),
            ]
            .into_iter()
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
            let removed_dirs = prune_empty_undo_dirs(&moves, &stop_refs);
            for dp in &removed_dirs {
                if let Some(pp) = dp.parent() {
                    touched_dirs.insert(pp.to_path_buf());
                }
            }

            if errors.is_empty() {
                let _ = pop_last_rename_batch(&AppConfig::history_path());
            }
            if moved > 0 || !removed_dirs.is_empty() {
                notify_explorer_refresh(&touched_dirs, &removed_dirs);
            }

            let _ = tx.send(WorkerMsg::UndoDone { moved, errors });
            ctx.request_repaint();
        });
    }

    pub fn start_check_update(&mut self, manual: bool, ctx: egui::Context) {
        if self.checking_update {
            return;
        }
        self.checking_update = true;
        if manual {
            self.status = "正在检查 GitHub 最新版本...".to_string();
        }
        let proxy = self.cfg.proxy.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = check_for_update(&proxy);
            let _ = tx.send(WorkerMsg::UpdateCheckDone { manual, result });
            ctx.request_repaint();
        });
    }

    pub fn start_download_update(&mut self, release: ReleaseInfo, ctx: egui::Context) {
        if let Some(um) = &mut self.update_modal {
            um.downloading = true;
            um.error = None;
        }
        let proxy = self.cfg.proxy.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let res = download_and_install_update(&release, &proxy);
            let _ = tx.send(WorkerMsg::UpdateDownloadDone(res));
            ctx.request_repaint();
        });
    }

    pub fn poll_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::Status(s) => self.status = s,
                WorkerMsg::TestConnDone(res) => {
                    self.busy = false;
                    match res {
                        Ok(true) => {
                            self.status = "TMDB 连接成功".to_string();
                            self.show_popup("连接成功", "TMDB 接口连通正常，Key/Token 有效！".to_string());
                        }
                        Ok(false) => {
                            self.status = "TMDB 连接失败".to_string();
                            self.show_popup("连接异常", "接口响应格式异常，请检查网络或代理设置。".to_string());
                        }
                        Err(e) => {
                            self.status = "TMDB 连接失败".to_string();
                            self.show_popup(
                                "连接失败",
                                format!("无法连接 TMDB：\n{}\n\n如在国内网络环境，可填写本地 HTTP 代理后重试。", e),
                            );
                        }
                    }
                }
                WorkerMsg::ScanDone {
                    plans,
                    warnings,
                    cfg_snapshot,
                } => {
                    self.busy = false;
                    self.last_scan_cfg = Some(cfg_snapshot);
                    // Uncheck low-confidence ("⚠ 匹配存疑") plans by default so the user verifies them first
                    self.plan_checked = plans
                        .iter()
                        .map(|p| p.is_ready() && !p.status.is_doubtful())
                        .collect();
                    self.plans = plans;
                    self.summary_filter = SummaryFilter::All;
                    self.selected_idx = if self.plans.is_empty() { None } else { Some(0) };
                    self.rebuild_preview_cache();
                    let ready = self.checked_ready_count();
                    let doubtful = self.plans.iter().filter(|p| p.status.is_doubtful()).count();
                    self.status = if doubtful > 0 {
                        format!(
                            "扫描完成 · 共 {} 个条目，{} 个就绪，{} 个匹配存疑",
                            self.plans.len(),
                            ready,
                            doubtful
                        )
                    } else {
                        format!("扫描完成 · 共 {} 个条目，{} 个就绪", self.plans.len(), ready)
                    };
                    if !warnings.is_empty() {
                        self.show_popup(
                            "部分季名/集名获取失败",
                            warnings.into_iter().take(6).collect::<Vec<_>>().join("\n"),
                        );
                    }
                }
                WorkerMsg::ManualSearchDone { idx, query, matches } => {
                    if let Some(m) = &mut self.manual_modal {
                        if m.idx == idx {
                            m.searching = false;
                            m.query = query;
                            match matches {
                                Ok(list) => {
                                    if list.is_empty() {
                                        m.error = Some("TMDB 未找到匹配结果，请尝试精简关键词。".to_string());
                                    } else {
                                        m.matches = list;
                                    }
                                }
                                Err(e) => m.error = Some(format!("搜索失败：{}", e)),
                            }
                        }
                    }
                }
                WorkerMsg::ManualApplyDone { idx, plan, warning } => {
                    self.busy = false;
                    if idx < self.plans.len() {
                        let title = plan.display_title.clone();
                        self.plans[idx] = *plan;
                        validate_all_plans(&mut self.plans, true);
                        for (i, p) in self.plans.iter().enumerate() {
                            if i < self.plan_checked.len() {
                                if !p.is_ready() {
                                    self.plan_checked[i] = false;
                                } else if i == idx {
                                    self.plan_checked[i] = true;
                                }
                            }
                        }
                        self.rebuild_preview_cache();
                        let ready = self.checked_ready_count();
                        self.status = format!("已更新匹配：{} · 当前 {} 个就绪", title, ready);
                    }
                    if let Some(w) = warning {
                        self.show_popup("季名/集名提示", w);
                    }
                }
                WorkerMsg::ExecDone { plans, moved, errors } => {
                    self.busy = false;
                    self.plans = plans;
                    for (i, p) in self.plans.iter().enumerate() {
                        if i < self.plan_checked.len() && p.executed {
                            self.plan_checked[i] = false;
                        }
                    }
                    self.rebuild_preview_cache();
                    self.has_undo_history = load_last_rename_batch(&AppConfig::history_path())
                        .ok()
                        .flatten()
                        .is_some();
                    if errors.is_empty() {
                        self.status = format!("全部完成 · 共整理 {} 个文件", moved);
                        self.show_popup("全部完成", format!("重命名完成！共整理 {} 个文件。", moved));
                    } else {
                        self.status = format!("执行结束 · 成功 {} 个，失败 {} 个", moved, errors.len());
                        let preview = errors.iter().take(8).cloned().collect::<Vec<_>>().join("\n");
                        self.show_popup(
                            "部分完成",
                            format!("成功移动 {} 个文件，发生 {} 个错误：\n{}", moved, errors.len(), preview),
                        );
                    }
                }
                WorkerMsg::UndoDone { moved, errors } => {
                    self.busy = false;
                    self.plans.clear();
                    self.plan_checked.clear();
                    self.last_scan_cfg = None;
                    self.selected_idx = None;
                    self.preview_rows.clear();
                    self.has_undo_history = load_last_rename_batch(&AppConfig::history_path())
                        .ok()
                        .flatten()
                        .is_some();
                    if errors.is_empty() {
                        self.status = format!("撤销完成 · 已还原 {} 个文件", moved);
                        self.show_popup(
                            "撤销完成",
                            format!("已成功按历史日志原路还原 {} 个文件，可重新扫描预览。", moved),
                        );
                    } else {
                        self.status = format!("撤销部分失败 · 还原 {} 个，失败 {} 个", moved, errors.len());
                        let preview = errors.iter().take(8).cloned().collect::<Vec<_>>().join("\n");
                        self.show_popup(
                            "撤销部分失败",
                            format!(
                                "已还原 {} 个文件，另有 {} 个文件还原失败（解决占用后可再次点击撤销）：\n{}",
                                moved,
                                errors.len(),
                                preview
                            ),
                        );
                    }
                }
                WorkerMsg::UpdateCheckDone { manual, result } => {
                    self.checking_update = false;
                    match result {
                        Ok(Some(rel)) => {
                            let tag = rel.tag_name.clone();
                            self.available_update = Some(rel.clone());
                            if manual {
                                self.status = format!("发现新版本 {}", tag);
                                self.update_modal = Some(UpdateModal {
                                    release: rel,
                                    downloading: false,
                                    error: None,
                                    installed_exe: None,
                                });
                            }
                        }
                        Ok(None) => {
                            self.available_update = None;
                            if manual {
                                self.status = concat!("已是最新版本 v", env!("CARGO_PKG_VERSION")).to_string();
                                self.show_popup(
                                    "检查更新",
                                    format!(
                                        "当前 v{} 已是 GitHub 上的最新 Release！",
                                        env!("CARGO_PKG_VERSION")
                                    ),
                                );
                            }
                        }
                        Err(e) => {
                            if manual {
                                self.status = "检查更新失败".to_string();
                                self.show_popup("检查更新失败", e);
                            }
                        }
                    }
                }
                WorkerMsg::UpdateDownloadDone(res) => {
                    if let Some(um) = &mut self.update_modal {
                        um.downloading = false;
                        match res {
                            Ok(exe_path) => {
                                um.installed_exe = Some(exe_path);
                                um.error = None;
                                self.status = format!("新版本 {} 已就绪 · 请重启生效", um.release.tag_name);
                            }
                            Err(e) => {
                                um.error = Some(e);
                            }
                        }
                    }
                }
            }
        }
    }
}
