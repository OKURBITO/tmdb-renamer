mod modals;
mod theme;
mod win_shell;
mod worker;

use eframe::egui::{self, Color32, Margin, RichText, Rounding, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};

use modals::{render_all_modals, ConflictModal, ManualModal, UndoConfirmModal, UpdateModal};
use theme::{
    apply_modern_theme, card_frame, install_cjk_fonts, pill_badge, primary_btn, segment_btn,
    Palette, APP_ICON_RGBA,
};
use win_shell::open_path_in_explorer;
use worker::{ScanConfigSnapshot, WorkerMsg};

use tmdb_renamer::config::{AppConfig, MediaTypePref, ScanMode, TmdbIdTagMode, TransferMode};
use tmdb_renamer::parser_rules::{
    find_collision_map, load_last_rename_batch, norm_path_str, path_key, FolderPlan, ItemKind,
};
use tmdb_renamer::tmdb_client::{TMDBClient, TMDBMatch};
use tmdb_renamer::updater::{cleanup_old_exe, ReleaseInfo};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SummaryFilter {
    All,
    Issues,
    Unmatched,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PreviewFilter {
    All,
    MainOnly,
    ExtraOnly,
}

pub struct RenamerApp {
    pub cfg: AppConfig,
    pub show_api_key: bool,
    pub show_settings: bool,
    pub custom_extra_dirs_text: String,
    pub plans: Vec<FolderPlan>,
    pub plan_checked: Vec<bool>,
    pub selected_idx: Option<usize>,
    pub summary_filter: SummaryFilter,
    pub preview_filter: PreviewFilter,
    pub preview_rows: Vec<(usize, bool)>,
    pub last_scan_cfg: Option<ScanConfigSnapshot>,
    pub top_pane_ratio: Option<f32>,
    pub status: String,
    pub busy: bool,
    pub tx: Sender<WorkerMsg>,
    pub rx: Receiver<WorkerMsg>,
    pub manual_modal: Option<ManualModal>,
    pub conflict_modal: Option<ConflictModal>,
    pub undo_confirm: Option<UndoConfirmModal>,
    pub update_modal: Option<UpdateModal>,
    pub available_update: Option<ReleaseInfo>,
    pub checking_update: bool,
    pub has_undo_history: bool,
    pub confirm_exec: bool,
    pub popup_title: Option<String>,
    pub popup_body: String,
    pub logo_tex: Option<egui::TextureHandle>,
    pub cached_client: Option<(String, String, bool, TMDBClient)>,
}

pub fn run() -> eframe::Result<()> {
    cleanup_old_exe();
    let icon = egui::IconData {
        rgba: APP_ICON_RGBA.to_vec(),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([960.0, 640.0])
            .with_title("TMDB 影视媒体库智能重命名工具")
            .with_icon(std::sync::Arc::new(icon)),
        ..Default::default()
    };

    eframe::run_native(
        "TMDB Media Renamer",
        options,
        Box::new(|cc| {
            install_cjk_fonts(&cc.egui_ctx);
            let app = RenamerApp::new(&cc.egui_ctx);
            apply_modern_theme(&cc.egui_ctx, app.cfg.dark_mode);
            Ok(Box::new(app))
        }),
    )
}

impl RenamerApp {
    fn new(ctx: &egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let img = egui::ColorImage::from_rgba_unmultiplied([64, 64], APP_ICON_RGBA);
        let logo_tex = Some(ctx.load_texture("app_logo", img, egui::TextureOptions::LINEAR));
        let cfg = AppConfig::load();
        let custom_extra_dirs_text = cfg.custom_extra_dirs.join(", ");
        let mut app = Self {
            cfg,
            show_api_key: false,
            show_settings: false,
            custom_extra_dirs_text,
            plans: Vec::new(),
            plan_checked: Vec::new(),
            selected_idx: None,
            summary_filter: SummaryFilter::All,
            preview_filter: PreviewFilter::All,
            preview_rows: Vec::new(),
            last_scan_cfg: None,
            top_pane_ratio: None,
            status: "就绪 · 支持拖入文件夹或选择目录后开始扫描".to_string(),
            busy: false,
            tx,
            rx,
            manual_modal: None,
            conflict_modal: None,
            undo_confirm: None,
            update_modal: None,
            available_update: None,
            checking_update: false,
            has_undo_history: load_last_rename_batch(&AppConfig::history_path())
                .ok()
                .flatten()
                .is_some(),
            confirm_exec: false,
            popup_title: None,
            popup_body: String::new(),
            logo_tex,
            cached_client: None,
        };
        if app.cfg.auto_check_updates {
            app.start_check_update(false, ctx.clone());
        }
        app
    }

    pub fn apply_picked_media_dir(&mut self, raw: &Path) {
        let target = if raw.is_file() {
            raw.parent().unwrap_or(raw)
        } else {
            raw
        };
        let s = norm_path_str(&target.to_string_lossy());
        self.cfg.media_dir = s.to_string_lossy().to_string();
        if self.cfg.extras_dir.trim().is_empty() {
            if let Some(parent) = s.parent() {
                self.cfg.extras_dir = parent.join("特典归档").to_string_lossy().to_string();
            }
        }
        self.cfg.save();
    }

    pub fn rebuild_preview_cache(&mut self) {
        self.preview_rows.clear();
        let idx = match self.selected_idx {
            Some(i) => i,
            None => return,
        };
        let p = match self.plans.get(idx) {
            Some(p) => p,
            None => return,
        };
        let col_keys: HashSet<String> = p.collisions.iter().cloned().collect();
        let allow_main = matches!(self.preview_filter, PreviewFilter::All | PreviewFilter::MainOnly);
        let allow_extra =
            matches!(self.preview_filter, PreviewFilter::All | PreviewFilter::ExtraOnly);
        for (i, it) in p.items.iter().enumerate() {
            if col_keys.contains(&path_key(&it.dst))
                && ((it.kind != ItemKind::Extra && allow_main)
                    || (it.kind == ItemKind::Extra && allow_extra))
            {
                self.preview_rows.push((i, true));
            }
        }
        if allow_main {
            for (i, it) in p.items.iter().enumerate() {
                if it.kind == ItemKind::Main && !col_keys.contains(&path_key(&it.dst)) {
                    self.preview_rows.push((i, false));
                }
            }
            for (i, it) in p.items.iter().enumerate() {
                if it.kind == ItemKind::Metadata && !col_keys.contains(&path_key(&it.dst)) {
                    self.preview_rows.push((i, false));
                }
            }
        }
        if allow_extra {
            let mut extra_cnt = 0usize;
            for (i, it) in p.items.iter().enumerate() {
                if it.kind == ItemKind::Extra && !col_keys.contains(&path_key(&it.dst)) {
                    self.preview_rows.push((i, false));
                    extra_cnt += 1;
                    if extra_cnt >= 200 {
                        break;
                    }
                }
            }
        }
    }

    pub fn get_or_create_client(&mut self) -> Result<TMDBClient, String> {
        let key = self.cfg.api_key.trim().to_string();
        let proxy = self.cfg.proxy.trim().to_string();
        let prefer_eg = self.cfg.prefer_episode_group_seasons;
        if let Some((ck, cp, ceg, client)) = &self.cached_client {
            if *ck == key && *cp == proxy && *ceg == prefer_eg {
                return Ok(client.clone());
            }
        }
        let client = TMDBClient::new(&key, &proxy)?.with_prefer_episode_group_seasons(prefer_eg);
        self.cached_client = Some((key, proxy, prefer_eg, client.clone()));
        Ok(client)
    }

    pub fn show_popup(&mut self, title: &str, body: String) {
        self.popup_title = Some(title.to_string());
        self.popup_body = body;
    }

    pub fn checked_ready_count(&self) -> usize {
        self.plans
            .iter()
            .enumerate()
            .filter(|(i, p)| p.is_ready() && self.plan_checked.get(*i).copied().unwrap_or(false))
            .count()
    }

    pub fn checked_ready_file_count(&self) -> usize {
        self.plans
            .iter()
            .enumerate()
            .filter(|(i, p)| p.is_ready() && self.plan_checked.get(*i).copied().unwrap_or(false))
            .map(|(_, p)| p.items.len())
            .sum()
    }

    pub fn is_preview_stale(&self) -> bool {
        let has_pending = self.plans.iter().any(|p| !p.executed);
        has_pending
            && self
                .last_scan_cfg
                .as_ref()
                .is_some_and(|snap| snap != &ScanConfigSnapshot::from_cfg(&self.cfg))
    }

    pub fn unmatched_plan_count(&self) -> usize {
        self.plans
            .iter()
            .filter(|p| !p.executed && (p.tmdb_id == 0 || p.status.is_unmatched()))
            .count()
    }

    pub fn issue_plan_count(&self) -> usize {
        self.plans
            .iter()
            .filter(|p| !p.collisions.is_empty() || p.status.is_issue())
            .count()
    }

    pub fn conflict_plan_count(&self) -> usize {
        self.plans.iter().filter(|p| !p.collisions.is_empty()).count()
    }

    pub fn open_conflict_modal(&mut self, idx: usize) {
        let p = match self.plans.get(idx) {
            Some(p) => p,
            None => return,
        };
        if p.collisions.is_empty() {
            self.show_popup("冲突详情", "当前选中作品没有命名冲突。".to_string());
            return;
        }

        let base_dir = &p.target_parent_dir;
        let rel_disp = |path: &Path| -> String {
            path.strip_prefix(base_dir)
                .map(|r| r.to_string_lossy().to_string())
                .unwrap_or_else(|_| path.to_string_lossy().to_string())
        };

        let dup_map = find_collision_map(&p.items);
        let dup_keys: HashSet<String> = dup_map.keys().map(|k| path_key(k)).collect();
        let col_keys: HashSet<String> = p.collisions.iter().cloned().collect();

        let mut lines = vec![
            format!("作品目录：{}", p.src_dir.display()),
            format!("冲突目标数：{}", p.collisions.len()),
            "=".repeat(72),
            String::new(),
        ];

        let mut seq = 0usize;
        for (dst_path, srcs) in &dup_map {
            seq += 1;
            lines.push(format!("[冲突 #{}] 目标路径相同：{}", seq, rel_disp(dst_path)));
            for (j, sp) in srcs.iter().enumerate() {
                lines.push(format!("  来源 {}: {}", j + 1, rel_disp(sp)));
            }
            lines.push(String::new());
        }

        let mut seen_extra = HashSet::new();
        for it in &p.items {
            let dk = path_key(&it.dst);
            if col_keys.contains(&dk) && !dup_keys.contains(&dk) && seen_extra.insert(dk) {
                seq += 1;
                let reason = if it.dst.exists() {
                    "磁盘上目标文件已存在"
                } else {
                    "与其他待整理条目目标路径冲突"
                };
                lines.push(format!("[冲突 #{}] {}：{}", seq, reason, rel_disp(&it.dst)));
                lines.push(format!("  来源: {}", rel_disp(&it.src)));
                lines.push(String::new());
            }
        }

        self.conflict_modal = Some(ConflictModal {
            title: format!("命名冲突详情 · {}（{} 处）", p.display_title, p.collisions.len()),
            content: lines.join("\n"),
            copied_tip: false,
        });
    }

    pub fn open_manual_modal(&mut self, idx: usize) {
        if self.busy {
            return;
        }
        if let Some(p) = self.plans.get(idx) {
            if p.executed {
                self.show_popup("提示", "该条目已执行重命名，如需继续整理请重新扫描。".to_string());
                return;
            }
            let current_match = if p.tmdb_id != 0 {
                Some(TMDBMatch {
                    tmdb_id: p.tmdb_id,
                    media_type: p.media_type,
                    title: p.display_title.clone(),
                    ..TMDBMatch::default()
                })
            } else {
                None
            };
            let mut subfolders = Vec::new();
            let mut folder_season_inputs = BTreeMap::new();
            if p.src_files.is_empty() && p.src_dirs.len() > 1 {
                for sd in &p.src_dirs {
                    let fk = path_key(sd);
                    let name = sd
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    let cur_v = p.folder_season_overrides.get(&fk).and_then(|o| *o).unwrap_or(1);
                    folder_season_inputs.insert(fk.clone(), cur_v);
                    subfolders.push((name, fk));
                }
            }
            self.manual_modal = Some(ManualModal {
                idx,
                query: p.query.clone(),
                season_override: p.season_override,
                season_input: p.season_override.unwrap_or(2),
                subfolders,
                folder_season_overrides: p.folder_season_overrides.clone(),
                folder_season_inputs,
                current_match,
                searching: false,
                matches: Vec::new(),
                error: None,
            });
        }
    }
}

impl eframe::App for RenamerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_messages();
        let pal = if self.cfg.dark_mode {
            Palette::dark()
        } else {
            Palette::light()
        };

        // Drag & Drop Folder into Window
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if !self.busy {
            let dropped_path = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
            if let Some(raw_path) = dropped_path {
                self.apply_picked_media_dir(&raw_path);
                if self.cfg.auto_scan_on_drop && !self.cfg.api_key.trim().is_empty() {
                    self.start_scan(ctx.clone());
                } else {
                    self.status = format!("已载入目录：{} · 点击「扫描」开始匹配", self.cfg.media_dir);
                }
            }
        }

        // Top Header Bar
        egui::TopBottomPanel::top("modern_header")
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_card)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(Margin::symmetric(16.0, 9.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.logo_tex {
                        ui.image((tex.id(), Vec2::new(26.0, 26.0)));
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("TMDB 影视媒体库智能重命名")
                            .size(16.0)
                            .strong()
                            .color(pal.text_primary),
                    );
                    pill_badge(ui, concat!("v", env!("CARGO_PKG_VERSION")), pal.accent, pal.accent_soft);
                    if let Some(rel) = self.available_update.clone() {
                        let up_btn = egui::Button::new(
                            RichText::new(format!("⬆ 发现新版 {}", rel.tag_name))
                                .color(pal.success)
                                .strong(),
                        )
                        .fill(pal.success_soft)
                        .stroke(Stroke::new(1.0_f32, pal.success));
                        if ui
                            .add(up_btn)
                            .on_hover_text("点击查看 GitHub Release 更新日志并下载替换")
                            .clicked()
                        {
                            self.update_modal = Some(UpdateModal {
                                release: rel,
                                downloading: false,
                                error: None,
                                installed_exe: None,
                            });
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let theme_lbl = if self.cfg.dark_mode { "☀ 浅色" } else { "🌙 深色" };
                        if ui.button(theme_lbl).clicked() {
                            self.cfg.dark_mode = !self.cfg.dark_mode;
                            apply_modern_theme(ctx, self.cfg.dark_mode);
                            self.cfg.save();
                        }
                        if ui
                            .add_enabled(!self.checking_update, egui::Button::new("🔄 检查更新"))
                            .on_hover_text("查询 GitHub 最新 Release，若有新版本可一键下载替换")
                            .clicked()
                        {
                            self.start_check_update(true, ctx.clone());
                        }
                        let key_missing = self.cfg.api_key.trim().is_empty();
                        let settings_btn = egui::Button::new(RichText::new("⚙ 设置").color(
                            if key_missing { pal.warning } else { pal.text_primary },
                        ))
                        .fill(if key_missing { pal.warning_soft } else { pal.bg_subtle })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if key_missing { pal.warning } else { pal.border },
                        ));
                        if ui
                            .add(settings_btn)
                            .on_hover_text("配置 TMDB API Key、代理、特典归档规则、自定义特典目录与命名后缀")
                            .clicked()
                        {
                            self.custom_extra_dirs_text = self.cfg.custom_extra_dirs.join(", ");
                            self.show_settings = true;
                        }
                        ui.add_space(6.0);
                        if self.busy {
                            ui.spinner();
                        }
                        pill_badge(ui, &self.status, pal.accent, pal.accent_soft);
                    });
                });
            });

        // Central Workspace
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(pal.bg_canvas).inner_margin(Margin::same(12.0)))
            .show(ctx, |ui| {
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("待整理目录").color(pal.text_secondary).size(12.5));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.cfg.media_dir)
                                .hint_text("拖入文件夹到窗口，或输入本地 / NAS UNC 路径（如 \\\\NAS\\媒体\\anime）")
                                .desired_width((ui.available_width() - 110.0).max(220.0)),
                        );
                        if ui.add_enabled(!self.busy, egui::Button::new("选择目录...")).clicked() {
                            if let Some(p) = rfd::FileDialog::new().set_title("选择待整理文件夹").pick_folder() {
                                self.apply_picked_media_dir(&p);
                            }
                        }
                    });

                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("模式").color(pal.text_secondary).size(12.5));
                        if segment_btn(ui, self.cfg.scan_mode == ScanMode::Auto, "智能自动", pal) {
                            self.cfg.scan_mode = ScanMode::Auto;
                        }
                        if segment_btn(ui, self.cfg.scan_mode == ScanMode::Batch, "批量目录", pal) {
                            self.cfg.scan_mode = ScanMode::Batch;
                        }
                        if segment_btn(ui, self.cfg.scan_mode == ScanMode::Single, "单部作品", pal) {
                            self.cfg.scan_mode = ScanMode::Single;
                        }

                        ui.add_space(10.0);
                        ui.label(RichText::new("类型").color(pal.text_secondary).size(12.5));
                        for (val, lbl) in [
                            (MediaTypePref::Auto, "自动"),
                            (MediaTypePref::Tv, "剧集"),
                            (MediaTypePref::Movie, "电影"),
                        ] {
                            if segment_btn(ui, self.cfg.media_type == val, lbl, pal) {
                                self.cfg.media_type = val;
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut rule_tags: Vec<&str> = Vec::new();
                            match self.cfg.transfer_mode {
                                TransferMode::Hardlink => rule_tags.push("硬链接"),
                                TransferMode::Copy => rule_tags.push("复制"),
                                TransferMode::Move => {}
                            }
                            if !self.cfg.output_root_dir.trim().is_empty() {
                                if self.cfg.enable_category_routing {
                                    rule_tags.push("二级分类");
                                } else {
                                    rule_tags.push("指定输出库");
                                }
                            }
                            match self.cfg.id_tag_mode {
                                TmdbIdTagMode::Emby => rule_tags.push("[tmdbid=]"),
                                TmdbIdTagMode::Plex => rule_tags.push("{tmdb-}"),
                                TmdbIdTagMode::None => {}
                            }
                            if self.cfg.append_season_name {
                                rule_tags.push("季名");
                            }
                            if self.cfg.append_ep_title {
                                rule_tags.push("单集标题");
                            }
                            if self.cfg.keep_version_tag {
                                rule_tags.push("多版本");
                            }
                            if self.cfg.ignore_metadata_files {
                                rule_tags.push("保留元数据");
                            }
                            if self.cfg.archive_extras {
                                rule_tags.push("归档特典");
                            }
                            let summary = if rule_tags.is_empty() {
                                "当前规则：标准命名（点击「⚙ 设置」调整）".to_string()
                            } else {
                                format!("规则：{}", rule_tags.join(" · "))
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(summary).size(11.5).color(pal.text_secondary),
                                    )
                                    .fill(pal.bg_subtle)
                                    .stroke(Stroke::new(1.0_f32, pal.border))
                                    .rounding(Rounding::same(99.0)),
                                )
                                .on_hover_text("点击打开「⚙ 设置」配置 API Key、代理、特典目录与命名规则")
                                .clicked()
                            {
                                self.custom_extra_dirs_text = self.cfg.custom_extra_dirs.join(", ");
                                self.show_settings = true;
                            }
                        });
                    });
                });

                ui.add_space(6.0);
                let preview_stale = self.is_preview_stale();

                // Action Toolbar + KPI Summary
                ui.horizontal(|ui| {
                    let scan_lbl = if preview_stale {
                        "⚠ 配置已更改 · 重新生成预览"
                    } else {
                        "扫描并匹配 TMDB（预览）"
                    };
                    let scan_bg = if preview_stale { pal.warning } else { pal.accent };
                    if primary_btn(ui, !self.busy, scan_lbl, scan_bg) {
                        self.start_scan(ctx.clone());
                    }
                    let can_edit = !self.busy && self.selected_idx.is_some();
                    if ui
                        .add_enabled(
                            can_edit,
                            egui::Button::new("手动修正匹配").min_size(Vec2::new(0.0, 30.0)),
                        )
                        .clicked()
                    {
                        if let Some(idx) = self.selected_idx {
                            self.open_manual_modal(idx);
                        }
                    }

                    let has_conflicts = self
                        .selected_idx
                        .and_then(|i| self.plans.get(i))
                        .map(|p| !p.collisions.is_empty())
                        .unwrap_or(false);
                    let conf_btn = egui::Button::new(
                        RichText::new("查看冲突详情").color(if has_conflicts {
                            pal.danger
                        } else {
                            pal.text_secondary
                        }),
                    )
                    .fill(if has_conflicts { pal.danger_soft } else { pal.bg_subtle })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if has_conflicts { pal.danger } else { pal.border },
                    ))
                    .min_size(Vec2::new(0.0, 30.0));
                    if ui.add_enabled(has_conflicts, conf_btn).clicked() {
                        if let Some(idx) = self.selected_idx {
                            self.open_conflict_modal(idx);
                        }
                    }

                    if !self.plans.is_empty() {
                        ui.add_space(6.0);
                        let checked_ready = self.checked_ready_count();
                        let conf_cnt = self.conflict_plan_count();
                        let total_files: usize = self.plans.iter().map(|p| p.items.len()).sum();
                        pill_badge(
                            ui,
                            &format!("共 {} 部 · {} 文件", self.plans.len(), total_files),
                            pal.text_secondary,
                            pal.bg_subtle,
                        );
                        pill_badge(
                            ui,
                            &format!("已选就绪 {}", checked_ready),
                            pal.success,
                            pal.success_soft,
                        );
                        if conf_cnt > 0 {
                            pill_badge(ui, &format!("冲突 {}", conf_cnt), pal.danger, pal.danger_soft);
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let checked_ready = self.checked_ready_count();
                        let exec_lbl = if checked_ready > 0 {
                            format!("执行重命名 ({})", checked_ready)
                        } else {
                            "执行重命名".to_string()
                        };
                        let exec_enabled = !self.busy && checked_ready > 0 && !preview_stale;
                        let fill = if exec_enabled {
                            pal.success
                        } else {
                            Color32::from_rgba_unmultiplied(pal.success.r(), pal.success.g(), pal.success.b(), 80)
                        };
                        let exec_btn = egui::Button::new(
                            RichText::new(&exec_lbl).color(Color32::WHITE).strong().size(13.0),
                        )
                        .fill(fill)
                        .stroke(Stroke::NONE)
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(0.0, 30.0));
                        let mut exec_resp = ui.add_enabled(exec_enabled, exec_btn);
                        if preview_stale {
                            exec_resp = exec_resp.on_hover_text(
                                "目录或命名配置已修改，请先点击左侧「重新生成预览」确认最新路径后再执行。",
                            );
                        }
                        if exec_resp.clicked() {
                            self.confirm_exec = true;
                        }
                        if ui
                            .add_enabled(
                                !self.busy && self.has_undo_history,
                                egui::Button::new("↩ 撤销上次").min_size(Vec2::new(0.0, 30.0)),
                            )
                            .on_hover_text("读取 rename_history.jsonl 最近一次成功记录，将文件按原路径逆序恢复")
                            .clicked()
                        {
                            self.prepare_undo();
                        }
                    });
                });

                ui.add_space(6.0);

                // Filtered Summary Indices
                let vis_indices: Vec<usize> = self
                    .plans
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| match self.summary_filter {
                        SummaryFilter::All => true,
                        SummaryFilter::Issues => !p.collisions.is_empty() || p.status.is_issue(),
                        SummaryFilter::Unmatched => {
                            !p.executed && (p.tmdb_id == 0 || p.status.is_unmatched())
                        }
                    })
                    .map(|(i, _)| i)
                    .collect();

                let avail_h = ui.available_height();
                let auto_top_h = if vis_indices.is_empty() || self.plans.is_empty() {
                    120.0_f32
                } else {
                    (28.0 * (vis_indices.len() as f32) + 84.0)
                        .clamp(120.0, (avail_h * 0.48).max(165.0))
                };
                let top_h = self
                    .top_pane_ratio
                    .map(|r| (avail_h * r).clamp(115.0, (avail_h - 170.0).max(125.0)))
                    .unwrap_or(auto_top_h);

                // Top Card: Folder Matches
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("识别结果汇总").strong().size(13.5).color(pal.text_primary));
                        ui.label(
                            RichText::new("双击手动修正 · 右键打开目录")
                                .size(12.0)
                                .color(pal.text_secondary),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let unm_cnt = self.unmatched_plan_count();
                            let iss_cnt = self.issue_plan_count();
                            if segment_btn(
                                ui,
                                self.summary_filter == SummaryFilter::Unmatched,
                                &format!("未匹配 ({})", unm_cnt),
                                pal,
                            ) {
                                self.summary_filter = SummaryFilter::Unmatched;
                            }
                            if segment_btn(
                                ui,
                                self.summary_filter == SummaryFilter::Issues,
                                &format!("仅异常与冲突 ({})", iss_cnt),
                                pal,
                            ) {
                                self.summary_filter = SummaryFilter::Issues;
                            }
                            if segment_btn(
                                ui,
                                self.summary_filter == SummaryFilter::All,
                                &format!("全部 ({})", self.plans.len()),
                                pal,
                            ) {
                                self.summary_filter = SummaryFilter::All;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    let prev_selected = self.selected_idx;
                    let mut double_clicked: Option<usize> = None;

                    ui.allocate_ui(Vec2::new(ui.available_width(), (top_h - 46.0).max(60.0)), |ui| {
                        ui.push_id("folders_table", |ui| {
                            TableBuilder::new(ui)
                                .striped(true)
                                .resizable(true)
                                .max_scroll_height((top_h - 50.0).max(56.0))
                                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                                .column(Column::exact(28.0))
                                .column(Column::initial(200.0).at_least(110.0))
                                .column(Column::initial(210.0).at_least(110.0))
                                .column(Column::initial(155.0).at_least(90.0))
                                .column(Column::initial(54.0))
                                .column(Column::initial(84.0))
                                .column(Column::initial(88.0))
                                .column(Column::remainder().at_least(130.0))
                                .sense(egui::Sense::click())
                                .header(26.0, |mut header| {
                                    header.col(|ui| {
                                        let all_ready = self.plans.iter().filter(|p| p.is_ready()).count();
                                        let chk_ready = self.checked_ready_count();
                                        let mut all_chk = all_ready > 0 && chk_ready == all_ready;
                                        if ui
                                            .add_enabled(
                                                all_ready > 0,
                                                egui::Checkbox::without_text(&mut all_chk),
                                            )
                                            .on_hover_text("全选 / 取消勾选所有就绪条目")
                                            .changed()
                                        {
                                            for (i, p) in self.plans.iter().enumerate() {
                                                if i < self.plan_checked.len() {
                                                    self.plan_checked[i] = p.is_ready() && all_chk;
                                                }
                                            }
                                        }
                                    });
                                    for h in [
                                        "原文件夹名",
                                        "重命名后主目录",
                                        "内部季目录",
                                        "类型",
                                        "TMDB ID",
                                        "正片 / 特典",
                                        "状态",
                                    ] {
                                        header.col(|ui| {
                                            ui.label(
                                                RichText::new(h).strong().size(12.0).color(pal.text_secondary),
                                            );
                                        });
                                    }
                                })
                                .body(|mut body| {
                                    for &idx in &vis_indices {
                                        let p = &self.plans[idx];
                                        let is_sel = self.selected_idx == Some(idx);
                                        let is_conf = !p.collisions.is_empty();
                                        let ready = p.is_ready();
                                        let (m_cnt, e_cnt) = p.counts();
                                        let seasons = p.seasons_display();
                                        let row_fg = if is_conf {
                                            pal.danger
                                        } else if p.status.is_doubtful() {
                                            pal.warning
                                        } else {
                                            pal.text_primary
                                        };
                                        let src_full = p.src_dir.to_string_lossy().to_string();
                                        let dst_full = p
                                            .target_parent_dir
                                            .join(&p.display_title)
                                            .to_string_lossy()
                                            .to_string();

                                        body.row(28.0, |mut row| {
                                            row.set_selected(is_sel);
                                            row.col(|ui| {
                                                if idx < self.plan_checked.len() {
                                                    let mut chk = self.plan_checked[idx] && ready;
                                                    let tip = if p.status.is_doubtful() {
                                                        "匹配相似度或年份差异较大，默认未勾选；核对无误后可勾选或双击修改"
                                                    } else if ready {
                                                        "取消勾选可在本次执行时暂时跳过此条目"
                                                    } else {
                                                        "需先解决冲突或完成匹配后才可执行"
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            ready,
                                                            egui::Checkbox::without_text(&mut chk),
                                                        )
                                                        .on_hover_text(tip)
                                                        .changed()
                                                    {
                                                        self.plan_checked[idx] = chk;
                                                    }
                                                }
                                            });
                                            row.col(|ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&p.folder_name).color(row_fg),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&src_full);
                                            });
                                            row.col(|ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&p.display_title).color(row_fg),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&dst_full);
                                            });
                                            row.col(|ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&seasons).color(pal.text_secondary),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&seasons);
                                            });
                                            row.col(|ui| {
                                                pill_badge(
                                                    ui,
                                                    p.media_type.zh_label(),
                                                    pal.accent,
                                                    pal.accent_soft,
                                                );
                                            });
                                            row.col(|ui| {
                                                if p.tmdb_id != 0 {
                                                    let url = format!(
                                                        "https://www.themoviedb.org/{}/{}",
                                                        p.media_type, p.tmdb_id
                                                    );
                                                    ui.hyperlink_to(
                                                        RichText::new(p.tmdb_id.to_string()).color(pal.accent),
                                                        url,
                                                    )
                                                    .on_hover_text("在浏览器中打开 TMDB 页面核对");
                                                } else {
                                                    ui.colored_label(pal.text_secondary, "-");
                                                }
                                            });
                                            row.col(|ui| {
                                                ui.colored_label(row_fg, format!("{} / {}", m_cnt, e_cnt));
                                            });
                                            row.col(|ui| {
                                                let (fg, bg) = if is_conf || p.status.is_danger() {
                                                    (pal.danger, pal.danger_soft)
                                                } else if p.status.is_warning() {
                                                    (pal.warning, pal.warning_soft)
                                                } else {
                                                    (pal.success, pal.success_soft)
                                                };
                                                pill_badge(ui, &p.status.to_string(), fg, bg);
                                            });
                                            let resp = row.response();
                                            if resp.clicked() && self.selected_idx != Some(idx) {
                                                self.selected_idx = Some(idx);
                                            }
                                            if resp.double_clicked() {
                                                self.selected_idx = Some(idx);
                                                double_clicked = Some(idx);
                                            }
                                            let src_dir_clone = p.src_dir.clone();
                                            let target_parent_clone = p.target_parent_dir.clone();
                                            resp.context_menu(|ui| {
                                                if ui.button("手动修正匹配 / 指定 Season").clicked() {
                                                    self.selected_idx = Some(idx);
                                                    double_clicked = Some(idx);
                                                    ui.close_menu();
                                                }
                                                if ui.button("在资源管理器中打开源目录").clicked() {
                                                    open_path_in_explorer(&src_dir_clone);
                                                    ui.close_menu();
                                                }
                                                if ui.button("在资源管理器中打开上级输出目录").clicked() {
                                                    open_path_in_explorer(&target_parent_clone);
                                                    ui.close_menu();
                                                }
                                            });
                                        });
                                    }
                                });
                        });
                    });

                    if let Some(sel) = self.selected_idx {
                        if prev_selected != Some(sel) {
                            self.rebuild_preview_cache();
                        }
                    }
                    if let Some(idx) = double_clicked {
                        self.open_manual_modal(idx);
                    }
                });

                // Draggable Horizontal Splitter Bar
                let (sep_rect, sep_resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 8.0),
                    egui::Sense::click_and_drag(),
                );
                if sep_resp.hovered() || sep_resp.dragged() {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
                let sep_col = if sep_resp.hovered() || sep_resp.dragged() {
                    pal.accent
                } else {
                    pal.border
                };
                let y_mid = sep_rect.center().y;
                ui.painter().line_segment(
                    [
                        egui::pos2(sep_rect.left() + 8.0, y_mid),
                        egui::pos2(sep_rect.right() - 8.0, y_mid),
                    ],
                    Stroke::new(
                        if sep_resp.hovered() || sep_resp.dragged() { 2.0_f32 } else { 1.0_f32 },
                        sep_col,
                    ),
                );
                if sep_resp.dragged() {
                    let new_h = (top_h + sep_resp.drag_delta().y)
                        .clamp(115.0, (avail_h - 170.0).max(125.0));
                    self.top_pane_ratio = Some(new_h / avail_h.max(1.0));
                }
                if sep_resp.double_clicked() {
                    self.top_pane_ratio = None;
                }
                sep_resp.on_hover_text("上下拖拽调整两表高度比例；双击恢复智能高度");

                // Bottom Card: File-Level Preview
                card_frame(pal).show(ui, |ui| {
                    let mut filter_changed = false;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("文件级重命名预览").strong().size(13.5).color(pal.text_primary));
                        ui.label(
                            RichText::new("悬停显示完整路径 · 右键可在资源管理器打开")
                                .size(12.0)
                                .color(pal.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if segment_btn(
                                ui,
                                self.preview_filter == PreviewFilter::ExtraOnly,
                                "仅特典",
                                pal,
                            ) {
                                self.preview_filter = PreviewFilter::ExtraOnly;
                                filter_changed = true;
                            }
                            if segment_btn(
                                ui,
                                self.preview_filter == PreviewFilter::MainOnly,
                                "仅正片",
                                pal,
                            ) {
                                self.preview_filter = PreviewFilter::MainOnly;
                                filter_changed = true;
                            }
                            if segment_btn(
                                ui,
                                self.preview_filter == PreviewFilter::All,
                                "全部",
                                pal,
                            ) {
                                self.preview_filter = PreviewFilter::All;
                                filter_changed = true;
                            }
                        });
                    });
                    if filter_changed {
                        self.rebuild_preview_cache();
                    }
                    ui.add_space(4.0);
                    let rem_h = (ui.available_height() - 6.0).max(120.0);

                    if let Some(idx) = self.selected_idx {
                        if let Some(p) = self.plans.get(idx) {
                            let base_ref = &p.target_parent_dir;

                            ui.push_id("files_table", |ui| {
                                TableBuilder::new(ui)
                                    .striped(true)
                                    .resizable(true)
                                    .max_scroll_height(rem_h)
                                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                                    .column(Column::initial(92.0))
                                    .column(Column::initial(470.0).at_least(180.0))
                                    .column(Column::remainder().at_least(180.0))
                                    .sense(egui::Sense::click())
                                    .header(26.0, |mut header| {
                                        for h in ["分类", "改名前路径", "改名后路径"] {
                                            header.col(|ui| {
                                                ui.label(
                                                    RichText::new(h).strong().size(12.0).color(pal.text_secondary),
                                                );
                                            });
                                        }
                                    })
                                    .body(|body| {
                                        body.rows(25.0, self.preview_rows.len(), |mut row| {
                                            let (item_idx, is_conf) = self.preview_rows[row.index()];
                                            let it = &p.items[item_idx];
                                            let rel_src = it
                                                .src
                                                .strip_prefix(base_ref)
                                                .map(|r| r.to_string_lossy().to_string())
                                                .unwrap_or_else(|_| it.src.to_string_lossy().to_string());
                                            let rel_dst = if matches!(it.kind, ItemKind::Main | ItemKind::Metadata) {
                                                it.dst
                                                    .strip_prefix(base_ref)
                                                    .map(|r| r.to_string_lossy().to_string())
                                                    .unwrap_or_else(|_| it.dst.to_string_lossy().to_string())
                                            } else {
                                                it.dst.to_string_lossy().to_string()
                                            };
                                            let full_src = it.src.to_string_lossy().to_string();
                                            let full_dst = it.dst.to_string_lossy().to_string();
                                            let fg = if is_conf { pal.danger } else { pal.text_primary };
                                            row.col(|ui| {
                                                if is_conf {
                                                    pill_badge(ui, "⚠ 冲突", pal.danger, pal.danger_soft);
                                                } else if it.kind == ItemKind::Main {
                                                    pill_badge(ui, "正片/字幕", pal.accent, pal.accent_soft);
                                                } else if it.kind == ItemKind::Metadata {
                                                    pill_badge(ui, "保留元数据", pal.success, pal.success_soft);
                                                } else {
                                                    pill_badge(ui, "特典归档", pal.text_secondary, pal.bg_subtle);
                                                }
                                            });
                                            row.col(|ui| {
                                                ui.add(
                                                    egui::Label::new(RichText::new(&rel_src).color(fg)).truncate(),
                                                )
                                                .on_hover_text(&full_src);
                                            });
                                            row.col(|ui| {
                                                ui.add(
                                                    egui::Label::new(RichText::new(&rel_dst).color(fg)).truncate(),
                                                )
                                                .on_hover_text(&full_dst);
                                            });
                                            let src_clone = it.src.clone();
                                            let dst_clone = it.dst.clone();
                                            row.response().context_menu(|ui| {
                                                if ui.button("在资源管理器中打开源目录").clicked() {
                                                    open_path_in_explorer(&src_clone);
                                                    ui.close_menu();
                                                }
                                                if ui.button("在资源管理器中打开目标位置").clicked() {
                                                    open_path_in_explorer(&dst_clone);
                                                    ui.close_menu();
                                                }
                                                if ui.button("复制源路径").clicked() {
                                                    ctx.copy_text(full_src.clone());
                                                    ui.close_menu();
                                                }
                                                if ui.button("复制目标路径").clicked() {
                                                    ctx.copy_text(full_dst.clone());
                                                    ui.close_menu();
                                                }
                                            });
                                        });
                                    });
                            });
                        }
                    } else {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("暂无预览内容 · 拖入或选择待整理目录后点击「扫描并匹配 TMDB」")
                                    .size(13.0)
                                    .color(pal.text_secondary),
                            );
                        });
                    }
                });
            });

        // Drag & Drop Overlay Hint
        if hovering_files && !self.busy {
            egui::Area::new(egui::Id::new("dnd_overlay"))
                .fixed_pos(egui::pos2(0.0, 0.0))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    let rect = ctx.screen_rect();
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        Color32::from_rgba_unmultiplied(14, 165, 233, 28),
                    );
                    ui.painter().rect_stroke(
                        rect.shrink(12.0),
                        Rounding::same(14.0),
                        Stroke::new(2.5_f32, pal.accent),
                    );
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
                        ui.centered_and_justified(|ui| {
                            pill_badge(
                                ui,
                                "松开鼠标即可填入待整理目录",
                                Color32::WHITE,
                                pal.accent,
                            );
                        });
                    });
                });
        }

        render_all_modals(self, ctx, pal);
    }
}
