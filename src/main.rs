#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("This GUI binary targets Windows (x86_64-pc-windows-gnu). Run `cargo test --lib` on Linux.");
}

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    gui::run()
}

#[cfg(windows)]
mod gui {
    use eframe::egui::{self, Color32, Margin, RichText, Rounding, Stroke, Vec2};
    use egui_extras::{Column, TableBuilder};
    use std::collections::{BTreeMap, BTreeSet, HashSet};
    use std::fs;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::thread;

    use tmdb_renamer::config::{AppConfig, MediaTypePref, ScanMode, TmdbIdTagMode};
    use tmdb_renamer::parser_rules::{
        append_rename_history, build_plan_items_with_opts, find_collision_map,
        load_last_rename_batch, norm_path_str, path_key, pop_last_rename_batch,
        prune_empty_ancestors_below, prune_empty_dirs, prune_empty_undo_dirs, safe_move,
        validate_all_plans, BuildPlanOptions, FolderPlan, ItemKind,
    };
    use tmdb_renamer::planner::{
        finalize_tv_plan_items, run_scan_pipeline, FinalizeTvOpts, PlanExecConfig,
    };
    use tmdb_renamer::tmdb_client::{TMDBClient, TMDBMatch};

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
    fn notify_explorer_refresh(updated_dirs: &BTreeSet<PathBuf>, removed_dirs: &[PathBuf]) {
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

    fn open_path_in_explorer(path: &Path) {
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

    fn parse_custom_extra_dirs(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for part in text.split([',', '，', '\n', '\r']) {
            let t = part.trim();
            if !t.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(t)) {
                out.push(t.to_string());
            }
        }
        out
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum SummaryFilter {
        All,
        Issues,
        Unmatched,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum PreviewFilter {
        All,
        MainOnly,
        ExtraOnly,
    }

    #[derive(Clone, PartialEq, Eq)]
    struct ScanConfigSnapshot {
        media_dir_key: String,
        scan_mode: ScanMode,
        media_type: MediaTypePref,
        archive_extras: bool,
        extras_dir_key: String,
        custom_extra_dirs: Vec<String>,
        append_ep_title: bool,
        append_season_name: bool,
        id_tag_mode: TmdbIdTagMode,
        keep_version_tag: bool,
        ignore_metadata_files: bool,
    }

    impl ScanConfigSnapshot {
        fn from_cfg(cfg: &AppConfig) -> Self {
            Self {
                media_dir_key: path_key(&norm_path_str(&cfg.media_dir)),
                scan_mode: cfg.scan_mode,
                media_type: cfg.media_type,
                archive_extras: cfg.archive_extras,
                extras_dir_key: path_key(&norm_path_str(&cfg.extras_dir)),
                custom_extra_dirs: cfg.custom_extra_dirs.clone(),
                append_ep_title: cfg.append_ep_title,
                append_season_name: cfg.append_season_name,
                id_tag_mode: cfg.id_tag_mode,
                keep_version_tag: cfg.keep_version_tag,
                ignore_metadata_files: cfg.ignore_metadata_files,
            }
        }
    }

    const APP_ICON_RGBA: &[u8] = include_bytes!("../assets/app_icon_64.rgba");

    #[derive(Clone, Copy)]
    struct Palette {
        bg_canvas: Color32,
        bg_card: Color32,
        bg_subtle: Color32,
        bg_input: Color32,
        border: Color32,
        text_primary: Color32,
        text_secondary: Color32,
        accent: Color32,
        accent_soft: Color32,
        success: Color32,
        success_soft: Color32,
        danger: Color32,
        danger_soft: Color32,
        warning: Color32,
        warning_soft: Color32,
    }

    impl Palette {
        fn dark() -> Self {
            Self {
                bg_canvas: Color32::from_rgb(13, 17, 23),
                bg_card: Color32::from_rgb(21, 27, 36),
                bg_subtle: Color32::from_rgb(28, 36, 48),
                bg_input: Color32::from_rgb(15, 21, 29),
                border: Color32::from_rgb(42, 53, 70),
                text_primary: Color32::from_rgb(235, 241, 248),
                text_secondary: Color32::from_rgb(142, 158, 179),
                accent: Color32::from_rgb(14, 165, 233),
                accent_soft: Color32::from_rgb(14, 48, 70),
                success: Color32::from_rgb(16, 185, 129),
                success_soft: Color32::from_rgb(12, 54, 44),
                danger: Color32::from_rgb(244, 63, 94),
                danger_soft: Color32::from_rgb(66, 20, 32),
                warning: Color32::from_rgb(245, 158, 11),
                warning_soft: Color32::from_rgb(64, 42, 12),
            }
        }

        fn light() -> Self {
            Self {
                bg_canvas: Color32::from_rgb(243, 246, 250),
                bg_card: Color32::from_rgb(255, 255, 255),
                bg_subtle: Color32::from_rgb(238, 243, 249),
                bg_input: Color32::from_rgb(248, 250, 252),
                border: Color32::from_rgb(216, 224, 235),
                text_primary: Color32::from_rgb(20, 29, 43),
                text_secondary: Color32::from_rgb(100, 116, 139),
                accent: Color32::from_rgb(2, 132, 199),
                accent_soft: Color32::from_rgb(224, 242, 254),
                success: Color32::from_rgb(5, 150, 105),
                success_soft: Color32::from_rgb(209, 250, 229),
                danger: Color32::from_rgb(225, 29, 72),
                danger_soft: Color32::from_rgb(255, 228, 230),
                warning: Color32::from_rgb(217, 119, 6),
                warning_soft: Color32::from_rgb(254, 243, 199),
            }
        }
    }

    fn apply_modern_theme(ctx: &egui::Context, dark: bool) {
        let pal = if dark { Palette::dark() } else { Palette::light() };
        let mut visuals = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };

        visuals.panel_fill = pal.bg_canvas;
        visuals.window_fill = pal.bg_card;
        visuals.extreme_bg_color = pal.bg_input;
        visuals.faint_bg_color = pal.bg_subtle;
        visuals.window_rounding = Rounding::same(12.0);
        visuals.window_stroke = Stroke::new(1.0_f32, pal.border);
        visuals.selection.bg_fill = pal.accent_soft;
        visuals.selection.stroke = Stroke::new(1.0_f32, pal.accent);

        visuals.widgets.noninteractive.bg_fill = pal.bg_card;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        visuals.widgets.noninteractive.rounding = Rounding::same(8.0);

        visuals.widgets.inactive.bg_fill = pal.bg_subtle;
        visuals.widgets.inactive.weak_bg_fill = pal.bg_subtle;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        visuals.widgets.inactive.rounding = Rounding::same(7.0);

        visuals.widgets.hovered.bg_fill = if dark {
            Color32::from_rgb(38, 49, 66)
        } else {
            Color32::from_rgb(226, 234, 244)
        };
        visuals.widgets.hovered.weak_bg_fill = visuals.widgets.hovered.bg_fill;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.accent);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        visuals.widgets.hovered.rounding = Rounding::same(7.0);

        visuals.widgets.active.bg_fill = pal.accent_soft;
        visuals.widgets.active.weak_bg_fill = pal.accent_soft;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.accent);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        visuals.widgets.active.rounding = Rounding::same(7.0);

        ctx.set_visuals(visuals);

        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(8.0, 7.0);
        style.spacing.button_padding = Vec2::new(12.0, 5.5);
        style.spacing.window_margin = Margin::same(14.0);
        style.spacing.interact_size.y = 26.0;
        ctx.set_style(style);
    }

    fn card_frame(pal: Palette) -> egui::Frame {
        egui::Frame::none()
            .fill(pal.bg_card)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::symmetric(14.0, 11.0))
    }

    fn pill_badge(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
        egui::Frame::none()
            .fill(bg)
            .rounding(Rounding::same(99.0))
            .inner_margin(Margin::symmetric(8.0, 2.0))
            .show(ui, |ui| {
                ui.label(RichText::new(text).color(fg).size(12.0).strong());
            });
    }

    fn segment_btn_resp(ui: &mut egui::Ui, selected: bool, label: &str, pal: Palette) -> egui::Response {
        let (fill, text_col, stroke) = if selected {
            (pal.accent_soft, pal.accent, Stroke::new(1.0_f32, pal.accent))
        } else {
            (pal.bg_input, pal.text_secondary, Stroke::new(1.0_f32, pal.border))
        };
        let btn = egui::Button::new(RichText::new(label).color(text_col).size(12.5))
            .fill(fill)
            .stroke(stroke)
            .rounding(Rounding::same(6.0));
        ui.add(btn)
    }

    fn segment_btn(ui: &mut egui::Ui, selected: bool, label: &str, pal: Palette) -> bool {
        segment_btn_resp(ui, selected, label, pal).clicked()
    }

    fn toggle_pill(ui: &mut egui::Ui, value: &mut bool, label: &str, pal: Palette) -> egui::Response {
        let (fill, text_col, stroke, prefix) = if *value {
            (pal.accent_soft, pal.accent, Stroke::new(1.0_f32, pal.accent), "● ")
        } else {
            (pal.bg_input, pal.text_secondary, Stroke::new(1.0_f32, pal.border), "○ ")
        };
        let btn = egui::Button::new(RichText::new(format!("{}{}", prefix, label)).color(text_col).size(12.5))
            .fill(fill)
            .stroke(stroke)
            .rounding(Rounding::same(99.0));
        let resp = ui.add(btn);
        if resp.clicked() {
            *value = !*value;
        }
        resp
    }

    fn primary_btn(ui: &mut egui::Ui, enabled: bool, label: &str, bg: Color32) -> bool {
        let fill = if enabled {
            bg
        } else {
            Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 80)
        };
        let btn = egui::Button::new(RichText::new(label).color(Color32::WHITE).strong().size(13.0))
            .fill(fill)
            .stroke(Stroke::NONE)
            .rounding(Rounding::same(8.0))
            .min_size(Vec2::new(0.0, 30.0));
        ui.add_enabled(enabled, btn).clicked()
    }

    enum WorkerMsg {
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
    }

    struct UndoConfirmModal {
        timestamp: u64,
        moves: Vec<(PathBuf, PathBuf)>,
    }

    struct ManualModal {
        idx: usize,
        query: String,
        season_override: Option<i32>,
        season_input: i32,
        subfolders: Vec<(String, String)>, // (display_name, path_key)
        folder_season_overrides: BTreeMap<String, Option<i32>>,
        folder_season_inputs: BTreeMap<String, i32>,
        current_match: Option<TMDBMatch>,
        searching: bool,
        matches: Vec<TMDBMatch>,
        error: Option<String>,
    }

    struct ConflictModal {
        title: String,
        content: String,
        copied_tip: bool,
    }

    struct RenamerApp {
        cfg: AppConfig,
        show_api_key: bool,
        show_settings: bool,
        custom_extra_dirs_text: String,
        plans: Vec<FolderPlan>,
        plan_checked: Vec<bool>,
        selected_idx: Option<usize>,
        summary_filter: SummaryFilter,
        preview_filter: PreviewFilter,
        preview_rows: Vec<(usize, bool)>,
        last_scan_cfg: Option<ScanConfigSnapshot>,
        top_pane_ratio: Option<f32>,
        status: String,
        busy: bool,
        tx: Sender<WorkerMsg>,
        rx: Receiver<WorkerMsg>,
        manual_modal: Option<ManualModal>,
        conflict_modal: Option<ConflictModal>,
        undo_confirm: Option<UndoConfirmModal>,
        has_undo_history: bool,
        confirm_exec: bool,
        popup_title: Option<String>,
        popup_body: String,
        logo_tex: Option<egui::TextureHandle>,
        cached_client: Option<(String, String, TMDBClient)>,
    }

    fn install_cjk_fonts(ctx: &egui::Context) {
        let mut fonts = egui::FontDefinitions::default();
        let candidates = [
            r"C:\Windows\Fonts\msyh.ttc",
            r"C:\Windows\Fonts\msyh.ttf",
            r"C:\Windows\Fonts\msyhl.ttc",
            r"C:\Windows\Fonts\simhei.ttf",
            r"C:\Windows\Fonts\simsun.ttc",
        ];
        for path in candidates {
            if let Ok(bytes) = fs::read(path) {
                fonts
                    .font_data
                    .insert("win_cjk".to_owned(), egui::FontData::from_owned(bytes));
                fonts
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(0, "win_cjk".to_owned());
                fonts
                    .families
                    .entry(egui::FontFamily::Monospace)
                    .or_default()
                    .push("win_cjk".to_owned());
                break;
            }
        }
        ctx.set_fonts(fonts);
    }

    pub fn run() -> eframe::Result<()> {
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
            Self {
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
                has_undo_history: load_last_rename_batch(&AppConfig::history_path())
                    .ok()
                    .flatten()
                    .is_some(),
                confirm_exec: false,
                popup_title: None,
                popup_body: String::new(),
                logo_tex,
                cached_client: None,
            }
        }

        fn apply_picked_media_dir(&mut self, raw: &Path) {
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

        fn rebuild_preview_cache(&mut self) {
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
            let allow_extra = matches!(self.preview_filter, PreviewFilter::All | PreviewFilter::ExtraOnly);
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

        fn get_or_create_client(&mut self) -> Result<TMDBClient, String> {
            let key = self.cfg.api_key.trim().to_string();
            let proxy = self.cfg.proxy.trim().to_string();
            if let Some((ck, cp, client)) = &self.cached_client {
                if *ck == key && *cp == proxy {
                    return Ok(client.clone());
                }
            }
            let client = TMDBClient::new(&key, &proxy)?;
            self.cached_client = Some((key, proxy, client.clone()));
            Ok(client)
        }

        fn show_popup(&mut self, title: &str, body: String) {
            self.popup_title = Some(title.to_string());
            self.popup_body = body;
        }

        fn checked_ready_count(&self) -> usize {
            self.plans
                .iter()
                .enumerate()
                .filter(|(i, p)| p.is_ready() && self.plan_checked.get(*i).copied().unwrap_or(false))
                .count()
        }

        fn checked_ready_file_count(&self) -> usize {
            self.plans
                .iter()
                .enumerate()
                .filter(|(i, p)| p.is_ready() && self.plan_checked.get(*i).copied().unwrap_or(false))
                .map(|(_, p)| p.items.len())
                .sum()
        }

        fn is_preview_stale(&self) -> bool {
            let has_pending = self.plans.iter().any(|p| !p.executed);
            has_pending
                && self
                    .last_scan_cfg
                    .as_ref()
                    .is_some_and(|snap| snap != &ScanConfigSnapshot::from_cfg(&self.cfg))
        }

        fn unmatched_plan_count(&self) -> usize {
            self.plans
                .iter()
                .filter(|p| !p.executed && (p.tmdb_id == 0 || p.status.starts_with("未匹配")))
                .count()
        }

        fn issue_plan_count(&self) -> usize {
            self.plans
                .iter()
                .filter(|p| {
                    !p.collisions.is_empty()
                        || p.status.starts_with('⚠')
                        || p.status.starts_with("未匹配")
                        || p.status.contains("失败")
                })
                .count()
        }

        fn conflict_plan_count(&self) -> usize {
            self.plans.iter().filter(|p| !p.collisions.is_empty()).count()
        }

        fn open_conflict_modal(&mut self, idx: usize) {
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

        fn start_test_conn(&mut self, ctx: egui::Context) {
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

        fn start_scan(&mut self, ctx: egui::Context) {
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
                let cfg = PlanExecConfig {
                    archive_extras,
                    extras_root_dir: ex_opt,
                    append_ep_title,
                    append_season_name,
                    custom_extra_dirs: &custom_extra_dirs,
                    id_tag_mode,
                    keep_version_tag,
                    ignore_metadata_files,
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

        fn open_manual_modal(&mut self, idx: usize) {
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
                        media_type: p.media_type.clone(),
                        title: p.display_title.clone(),
                        original_title: String::new(),
                        year: String::new(),
                        overview: String::new(),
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

        fn start_manual_search(&mut self, ctx: egui::Context) {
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
                let res = client.search(&query, mtype.as_str(), None);
                let _ = tx.send(WorkerMsg::ManualSearchDone {
                    idx,
                    query,
                    matches: res,
                });
                ctx.request_repaint();
            });
        }

        fn apply_manual_choice(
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

            let eff_season = if choice.media_type == "movie" {
                None
            } else {
                season_override
            };
            let eff_folder_seasons = if choice.media_type == "movie" {
                BTreeMap::new()
            } else {
                folder_season_overrides
            };

            let archive_extras = self.cfg.archive_extras;
            let append_ep_title = self.cfg.append_ep_title;
            let append_season_name = self.cfg.append_season_name;
            let extras_dir = norm_path_str(&self.cfg.extras_dir);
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
                plan.query = query;
                plan.media_type = choice.media_type.clone();
                plan.display_title = choice.display_name();
                plan.tmdb_id = choice.tmdb_id;
                plan.season_override = eff_season;
                plan.folder_season_overrides = eff_folder_seasons;

                let opts = BuildPlanOptions {
                    archive_extras,
                    extras_root_dir: ex_opt,
                    apply_continuous_offset: choice.media_type != "tv" || choice.tmdb_id == 0,
                    custom_extra_dirs: &custom_extra_dirs,
                    id_tag_mode,
                    keep_version_tag,
                    ignore_metadata_files,
                };
                let (mut items, mut cols) = build_plan_items_with_opts(&plan, &opts);
                let mut warns: Vec<String> = Vec::new();
                if choice.media_type == "tv" && !items.is_empty() {
                    let fin_opts = FinalizeTvOpts {
                        tmdb_id: choice.tmdb_id,
                        season_override: eff_season,
                        has_folder_overrides: !plan.folder_season_overrides.is_empty(),
                        append_ep_title,
                        append_season_name,
                    };
                    if let Some(msg) =
                        finalize_tv_plan_items(&client, &mut items, &mut cols, &fin_opts)
                    {
                        warns.push(msg);
                    }
                }
                plan.items = items;
                plan.collisions = cols;
                plan.status = if !plan.collisions.is_empty() {
                    format!("⚠ 命名冲突 ({})", plan.collisions.len())
                } else if plan.items.is_empty() {
                    "⚠ 未识别到媒体文件".to_string()
                } else if !plan.folder_season_overrides.is_empty() {
                    "就绪 (已按子目录指定季)".to_string()
                } else if let Some(fs) = eff_season {
                    format!("就绪 (指定 S{:02})", fs)
                } else {
                    "就绪".to_string()
                };

                let _ = tx.send(WorkerMsg::ManualApplyDone {
                    idx,
                    plan: Box::new(plan),
                    warning: if warns.is_empty() { None } else { Some(warns.join("；")) },
                });
                ctx.request_repaint();
            });
        }

        fn start_execute(&mut self, ctx: egui::Context) {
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
            self.status = format!("正在执行重命名: 0/{}...", total_files);
            let tx = self.tx.clone();

            thread::spawn(move || {
                let mut moved = 0usize;
                let mut processed = 0usize;
                let mut moved_records: Vec<(PathBuf, PathBuf)> = Vec::new();
                let mut errors: Vec<String> = Vec::new();
                let mut touched_dirs: BTreeSet<PathBuf> = BTreeSet::new();
                let mut removed_dirs: Vec<PathBuf> = Vec::new();

                for (i, p) in plans_snapshot.iter_mut().enumerate() {
                    if !p.is_ready() || !checked_snapshot.get(i).copied().unwrap_or(false) {
                        continue;
                    }
                    touched_dirs.insert(p.target_parent_dir.clone());
                    for sd in &p.src_dirs {
                        touched_dirs.insert(sd.clone());
                        if let Some(sp) = sd.parent() {
                            touched_dirs.insert(sp.to_path_buf());
                        }
                    }
                    let mut plan_errs = 0usize;
                    for it in &p.items {
                        processed += 1;
                        if let Some(sp) = it.src.parent() {
                            touched_dirs.insert(sp.to_path_buf());
                        }
                        if let Some(dp) = it.dst.parent() {
                            touched_dirs.insert(dp.to_path_buf());
                            if let Some(show_dir) = dp.parent() {
                                touched_dirs.insert(show_dir.to_path_buf());
                            }
                        }
                        match safe_move(&it.src, &it.dst) {
                            Ok(true) => {
                                moved += 1;
                                moved_records.push((it.src.clone(), it.dst.clone()));
                            }
                            Ok(false) => {}
                            Err(e) => {
                                plan_errs += 1;
                                errors.push(format!("{} -> {}", it.src.display(), e));
                            }
                        }
                        #[allow(clippy::manual_is_multiple_of)]
                        if processed % 5 == 0 || processed == total_files {
                            let _ = tx.send(WorkerMsg::Status(format!(
                                "正在执行重命名: {}/{}...",
                                processed, total_files
                            )));
                            ctx.request_repaint();
                        }
                    }
                    let pruned = prune_empty_dirs(&p.src_dirs);
                    removed_dirs.extend(pruned);
                    removed_dirs.extend(prune_empty_ancestors_below(&p.src_dirs, &p.target_parent_dir));
                    p.executed = true;
                    p.status = if plan_errs == 0 {
                        "已完成".to_string()
                    } else {
                        format!("⚠ 部分失败 ({})", plan_errs)
                    };
                }

                if !moved_records.is_empty() {
                    append_rename_history(&AppConfig::history_path(), &moved_records);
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

        fn prepare_undo(&mut self) {
            match load_last_rename_batch(&AppConfig::history_path()) {
                Ok(Some((timestamp, moves))) => {
                    self.undo_confirm = Some(UndoConfirmModal { timestamp, moves });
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

        fn start_undo(&mut self, moves: Vec<(PathBuf, PathBuf)>, ctx: egui::Context) {
            if moves.is_empty() {
                return;
            }
            self.busy = true;
            let total = moves.len();
            self.status = format!("正在撤销上次重命名: 0/{}...", total);
            let cur_media_dir = PathBuf::from(self.cfg.media_dir.trim());
            let cur_extras_dir = PathBuf::from(self.cfg.extras_dir.trim());
            let tx = self.tx.clone();

            thread::spawn(move || {
                let mut moved = 0usize;
                let mut processed = 0usize;
                let mut errors: Vec<String> = Vec::new();
                let mut touched_dirs: BTreeSet<PathBuf> = BTreeSet::new();

                for (orig_src, cur_dst) in moves.iter().rev() {
                    processed += 1;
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
                        continue;
                    }
                    if !cur_dst.exists() {
                        errors.push(format!("找不到当前文件: {}", cur_dst.display()));
                        continue;
                    }
                    match safe_move(cur_dst, orig_src) {
                        Ok(true) => moved += 1,
                        Ok(false) => {}
                        Err(e) => errors.push(format!("{} -> {}", cur_dst.display(), e)),
                    }
                    #[allow(clippy::manual_is_multiple_of)]
                    if processed % 5 == 0 || processed == total {
                        let _ = tx.send(WorkerMsg::Status(format!(
                            "正在撤销重命名: {}/{}...",
                            processed, total
                        )));
                        ctx.request_repaint();
                    }
                }

                // Prune all empty ancestor folders created during rename (seasons, show/movie roots, nested extras)
                let stop_refs: Vec<&Path> = [cur_media_dir.as_path(), cur_extras_dir.as_path()]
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

        fn poll_messages(&mut self) {
            while let Ok(msg) = self.rx.try_recv() {
                match msg {
                    WorkerMsg::Status(s) => self.status = s,
                    WorkerMsg::TestConnDone(res) => {
                        self.busy = false;
                        match res {
                            Ok(true) => {
                                self.status = "TMDB 连接成功".to_string();
                                self.show_popup("连接成功", "TMDB API 连接正常！".to_string());
                            }
                            Ok(false) => {
                                self.status = "TMDB 连接失败".to_string();
                                self.show_popup("连接失败", "TMDB 返回了异常响应，请检查 API Key。".to_string());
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
                        self.plan_checked = plans.iter().map(|p| p.is_ready()).collect();
                        self.plans = plans;
                        self.summary_filter = SummaryFilter::All;
                        self.selected_idx = if self.plans.is_empty() { None } else { Some(0) };
                        self.rebuild_preview_cache();
                        let ready = self.checked_ready_count();
                        self.status = format!("扫描完成 · 共 {} 个条目，{} 个就绪", self.plans.len(), ready);
                        if !warnings.is_empty() {
                            self.show_popup("部分季名/集名获取失败", warnings.into_iter().take(6).collect::<Vec<_>>().join("\n"));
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
                }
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
                let dropped_path = ctx.input(|i| {
                    i.raw
                        .dropped_files
                        .iter()
                        .find_map(|f| f.path.clone())
                });
                if let Some(raw_path) = dropped_path {
                    self.apply_picked_media_dir(&raw_path);
                    if self.cfg.auto_scan_on_drop && !self.cfg.api_key.trim().is_empty() {
                        self.start_scan(ctx.clone());
                    } else {
                        self.status = format!("已载入目录：{} · 点击「扫描」开始匹配", self.cfg.media_dir);
                    }
                }
            }

            // Modern Top Header Bar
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

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let theme_lbl = if self.cfg.dark_mode { "☀ 浅色" } else { "🌙 深色" };
                            if ui.button(theme_lbl).clicked() {
                                self.cfg.dark_mode = !self.cfg.dark_mode;
                                apply_modern_theme(ctx, self.cfg.dark_mode);
                                self.cfg.save();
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

            // Central Modern Workspace
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(pal.bg_canvas).inner_margin(Margin::same(12.0)))
                .show(ctx, |ui| {
                    // Compact High-Frequency Bar: Directory + Mode/Type + Active Rule Summary
                    card_frame(pal).show(ui, |ui| {
                        // Row 1: Source Directory (with Drag & Drop support)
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

                        // Row 2: Mode, Type & Active Settings Summary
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
                            SummaryFilter::Issues => {
                                !p.collisions.is_empty()
                                    || p.status.starts_with('⚠')
                                    || p.status.starts_with("未匹配")
                                    || p.status.contains("失败")
                            }
                            SummaryFilter::Unmatched => {
                                !p.executed && (p.tmdb_id == 0 || p.status.starts_with("未匹配"))
                            }
                        })
                        .map(|(i, _)| i)
                        .collect();

                    // Dynamic Top/Bottom Split Height + Draggable Splitter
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
                                            let row_fg = if is_conf { pal.danger } else { pal.text_primary };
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
                                                        let tip = if ready {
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
                                                    let lbl = if p.media_type == "movie" {
                                                        "电影"
                                                    } else {
                                                        "剧集"
                                                    };
                                                    pill_badge(ui, lbl, pal.accent, pal.accent_soft);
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
                                                    let (fg, bg) = if is_conf
                                                        || p.status.starts_with("请求")
                                                        || p.status.contains("失败")
                                                    {
                                                        (pal.danger, pal.danger_soft)
                                                    } else if p.status.starts_with("未匹配")
                                                        || p.status.starts_with('⚠')
                                                    {
                                                        (pal.warning, pal.warning_soft)
                                                    } else {
                                                        (pal.success, pal.success_soft)
                                                    };
                                                    pill_badge(ui, &p.status, fg, bg);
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

                        // Track selection change cleanly without borrow conflict inside closure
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
                        Stroke::new(if sep_resp.hovered() || sep_resp.dragged() { 2.0_f32 } else { 1.0_f32 }, sep_col),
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
                                                    ui.label(RichText::new(h).strong().size(12.0).color(pal.text_secondary));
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

            // Settings Modal
            if self.show_settings {
                let mut close_settings = false;
                let mut test_conn_clicked = false;
                egui::Window::new("⚙ 全局设置")
                    .collapsible(false)
                    .resizable(false)
                    .default_width(640.0)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.label(RichText::new("TMDB 鉴权与网络").strong().size(13.0).color(pal.text_primary));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("TMDB Key").color(pal.text_secondary).size(12.5));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.cfg.api_key)
                                    .password(!self.show_api_key)
                                    .hint_text("输入 API Key (v3) 或 Read Access Token (Bearer v4)")
                                    .desired_width(340.0),
                            );
                            let eye = if self.show_api_key { "隐藏" } else { "显示" };
                            if ui.button(eye).clicked() {
                                self.show_api_key = !self.show_api_key;
                            }
                            if ui.add_enabled(!self.busy, egui::Button::new("测试连接")).clicked() {
                                test_conn_clicked = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("网络代理").color(pal.text_secondary).size(12.5));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.cfg.proxy)
                                    .hint_text("可选，如 http://127.0.0.1:7890 或 socks5://127.0.0.1:1080")
                                    .desired_width(ui.available_width().max(260.0)),
                            );
                        });

                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);

                        ui.label(RichText::new("特典归档与自定义目录").strong().size(13.0).color(pal.text_primary));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            toggle_pill(ui, &mut self.cfg.archive_extras, "归档非正片特典", pal);
                            ui.add_enabled(
                                self.cfg.archive_extras,
                                egui::TextEdit::singleline(&mut self.cfg.extras_dir)
                                    .hint_text("CDs / PV / NCOP / Scans 归档路径")
                                    .desired_width((ui.available_width() - 88.0).max(200.0)),
                            );
                            if ui
                                .add_enabled(!self.busy && self.cfg.archive_extras, egui::Button::new("选择..."))
                                .clicked()
                            {
                                if let Some(p) = rfd::FileDialog::new().set_title("选择特典归档目录").pick_folder() {
                                    self.cfg.extras_dir =
                                        norm_path_str(&p.to_string_lossy()).to_string_lossy().to_string();
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("自定义特典目录名").color(pal.text_secondary).size(12.5))
                                .on_hover_text("逗号或换行分隔，识别为非正片特典文件夹（例如：SPs, Menus, 映像特典）");
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.custom_extra_dirs_text)
                                        .hint_text("逗号分隔额外特典文件夹名，如: SPs, 映像特典, Menus")
                                        .desired_width(ui.available_width().max(260.0)),
                                )
                                .changed()
                            {
                                self.cfg.custom_extra_dirs = parse_custom_extra_dirs(&self.custom_extra_dirs_text);
                            }
                        });

                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);

                        ui.label(RichText::new("命名规范与元数据规则").strong().size(13.0).color(pal.text_primary));
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            toggle_pill(ui, &mut self.cfg.append_season_name, "Season 后追加季名", pal)
                                .on_hover_text(
                                    "提示：飞牛影视 / Kodi / Emby 兼容良好；Plex 及部分版本 Jellyfin 严格依赖纯 Season 01 目录名，开启前请按媒体库类型权衡。",
                                );
                            toggle_pill(ui, &mut self.cfg.append_ep_title, "SxxExx 后追加单集标题", pal);
                            toggle_pill(ui, &mut self.cfg.keep_version_tag, "保留多版本后缀", pal)
                                .on_hover_text(
                                    "同一集或同一部电影存在 2 个及以上视频版本（如 1080p 与 2160p HDR）时保留「 - 版本标签」共存；单版本作品会自动省略后缀，确保无版本外挂字幕正常匹配。",
                                );
                            toggle_pill(ui, &mut self.cfg.ignore_metadata_files, "保留已有元数据 (.nfo/海报)", pal)
                                .on_hover_text(
                                    "开启后保留 .nfo / 本地海报图片（如 poster.jpg、tvshow.nfo），不会被当作非正片特典移走；目录原地不动时跳过，跨目录改名时随作品迁入新主目录（Scans/CDs 内图集仍归入特典）。",
                                );
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("目录 ID 标签").color(pal.text_secondary).size(12.5));
                            for (val, lbl, tip) in [
                                (TmdbIdTagMode::None, "无", "主目录名仅保留「剧名 (年份)」"),
                                (TmdbIdTagMode::Emby, "[tmdbid=]", "主目录追加 [tmdbid=12345]（Emby / Jellyfin / 飞牛推荐，防止二次误刮削）"),
                                (TmdbIdTagMode::Plex, "{tmdb-}", "主目录追加 {tmdb-12345}（Plex 官方精确匹配语法）"),
                            ] {
                                if segment_btn_resp(ui, self.cfg.id_tag_mode == val, lbl, pal)
                                    .on_hover_text(tip)
                                    .clicked()
                                {
                                    self.cfg.id_tag_mode = val;
                                }
                            }
                        });

                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            toggle_pill(ui, &mut self.cfg.auto_scan_on_drop, "拖入文件夹后自动开始扫描", pal)
                                .on_hover_text("开启后，将文件夹拖进窗口时自动开始扫描并匹配 TMDB（需已配置 TMDB Key）");
                        });

                        ui.add_space(10.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_btn(ui, true, "保存并关闭", pal.accent) {
                                close_settings = true;
                            }
                        });
                    });
                if test_conn_clicked {
                    self.cfg.custom_extra_dirs = parse_custom_extra_dirs(&self.custom_extra_dirs_text);
                    self.start_test_conn(ctx.clone());
                }
                if close_settings {
                    self.cfg.custom_extra_dirs = parse_custom_extra_dirs(&self.custom_extra_dirs_text);
                    self.cfg.save();
                    self.show_settings = false;
                }
            }

            // Conflict Detail Modal
            let mut close_conflict = false;
            if let Some(cm) = &mut self.conflict_modal {
                egui::Window::new(&cm.title)
                    .collapsible(false)
                    .resizable(true)
                    .default_size([840.0, 500.0])
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        egui::ScrollArea::both().max_height(400.0).show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut cm.content.as_str())
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY),
                            );
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if primary_btn(ui, true, "复制全部冲突详情", pal.accent) {
                                ctx.copy_text(cm.content.clone());
                                cm.copied_tip = true;
                            }
                            if cm.copied_tip {
                                pill_badge(ui, "已复制到剪贴板", pal.success, pal.success_soft);
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button("关闭").clicked() {
                                    close_conflict = true;
                                }
                            });
                        });
                    });
            }
            if close_conflict {
                self.conflict_modal = None;
            }

            // Manual TMDB Search Modal
            let mut trigger_search = false;
            let mut chosen = None;
            let mut close_modal = false;

            if let Some(modal) = &mut self.manual_modal {
                egui::Window::new("手动修正匹配 / 指定 Season")
                    .collapsible(false)
                    .resizable(true)
                    .default_width(660.0)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        // Season override controls (for series folded under another season on TMDB)
                        egui::Frame::none()
                            .fill(pal.bg_subtle)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new("目标 Season").strong().size(12.5).color(pal.text_primary));
                                    if segment_btn(ui, modal.season_override.is_none(), "自动识别", pal) {
                                        modal.season_override = None;
                                    }
                                    if segment_btn(ui, modal.season_override.is_some(), "手动指定", pal) {
                                        modal.season_override = Some(modal.season_input.clamp(0, 99));
                                    }
                                    for s in 0..=5 {
                                        if segment_btn(ui, modal.season_override == Some(s), &format!("S{:02}", s), pal) {
                                            modal.season_input = s;
                                            modal.season_override = Some(s);
                                        }
                                    }
                                    let dv = ui.add(
                                        egui::DragValue::new(&mut modal.season_input)
                                            .range(0..=99)
                                            .prefix("Season "),
                                    );
                                    if dv.changed() {
                                        modal.season_input = modal.season_input.clamp(0, 99);
                                        modal.season_override = Some(modal.season_input);
                                    }
                                });
                                if modal.subfolders.len() > 1 {
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new("合并条目包含多个子目录（可分别指定 Season）：")
                                            .size(12.0)
                                            .color(pal.text_secondary),
                                    );
                                    egui::ScrollArea::vertical().max_height(110.0).show(ui, |ui| {
                                        for (d_name, fk) in &modal.subfolders {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(RichText::new(d_name).size(12.0).color(pal.text_primary));
                                                let cur_ov = modal.folder_season_overrides.get(fk).and_then(|o| *o);
                                                if segment_btn(ui, cur_ov.is_none(), "自动", pal) {
                                                    modal.folder_season_overrides.remove(fk);
                                                }
                                                for s in 0..=4 {
                                                    if segment_btn(ui, cur_ov == Some(s), &format!("S{:02}", s), pal) {
                                                        modal.folder_season_overrides.insert(fk.clone(), Some(s));
                                                        modal.folder_season_inputs.insert(fk.clone(), s);
                                                    }
                                                }
                                                let val = modal.folder_season_inputs.entry(fk.clone()).or_insert(1);
                                                let fdv = ui.add(egui::DragValue::new(val).range(0..=99).prefix("S"));
                                                if fdv.changed() {
                                                    *val = (*val).clamp(0, 99);
                                                    modal.folder_season_overrides.insert(fk.clone(), Some(*val));
                                                }
                                            });
                                        }
                                    });
                                }
                                if let Some(cur) = &modal.current_match {
                                    if cur.media_type == "tv" {
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            let lbl = if !modal.folder_season_overrides.is_empty() {
                                                format!("按各子目录 Season 重新生成预览（{}）", cur.title)
                                            } else {
                                                match modal.season_override {
                                                    Some(s) => format!("直接应用 Season {:02} 到当前条目（{}）", s, cur.title),
                                                    None => format!("恢复自动识别季号并刷新（{}）", cur.title),
                                                }
                                            };
                                            if primary_btn(ui, true, &lbl, pal.success) {
                                                chosen = Some((
                                                    modal.idx,
                                                    modal.query.clone(),
                                                    cur.clone(),
                                                    modal.season_override,
                                                    modal.folder_season_overrides.clone(),
                                                ));
                                            }
                                        });
                                    }
                                }
                            });
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut modal.query)
                                    .hint_text("输入中文名、英文名或原名...")
                                    .desired_width(510.0),
                            );
                            if (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                || primary_btn(ui, !modal.searching, "搜索", pal.accent)
                            {
                                trigger_search = true;
                            }
                        });

                        if modal.searching {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("正在查询 TMDB...").color(pal.text_secondary));
                            });
                        }
                        if let Some(err) = &modal.error {
                            ui.add_space(6.0);
                            pill_badge(ui, err, pal.danger, pal.danger_soft);
                        }

                        if !modal.matches.is_empty() {
                            ui.add_space(8.0);
                            ui.label(RichText::new("点击选择要应用的 TMDB 条目（将同时应用上方 Season 设置）：").color(pal.text_secondary).size(12.0));
                            ui.add_space(4.0);
                            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                                for m in modal.matches.iter().take(10) {
                                    egui::Frame::none()
                                        .fill(pal.bg_subtle)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .rounding(Rounding::same(8.0))
                                        .inner_margin(Margin::symmetric(10.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let lbl = if m.media_type == "movie" { "电影" } else { "剧集" };
                                                pill_badge(ui, lbl, pal.accent, pal.accent_soft);
                                                ui.label(RichText::new(m.display_name()).strong().color(pal.text_primary));
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    if primary_btn(ui, true, "选择", pal.success) {
                                                        chosen = Some((
                                                            modal.idx,
                                                            modal.query.clone(),
                                                            m.clone(),
                                                            modal.season_override,
                                                            modal.folder_season_overrides.clone(),
                                                        ));
                                                    }
                                                    ui.label(
                                                        RichText::new(format!("ID: {}", m.tmdb_id))
                                                            .size(11.5)
                                                            .color(pal.text_secondary),
                                                    );
                                                });
                                            });
                                            if !m.overview.is_empty() {
                                                ui.add_space(2.0);
                                                ui.label(RichText::new(&m.overview).size(11.5).color(pal.text_secondary));
                                            }
                                        });
                                    ui.add_space(5.0);
                                }
                            });
                        }

                        ui.add_space(6.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("取消").clicked() {
                                close_modal = true;
                            }
                        });
                    });
            }

            if trigger_search {
                self.start_manual_search(ctx.clone());
            }
            if let Some((idx, q, c, s_ov, f_ov)) = chosen {
                self.apply_manual_choice(idx, q, c, s_ov, f_ov, ctx.clone());
            }
            if close_modal {
                self.manual_modal = None;
            }

            // Confirm Execution Modal
            if self.confirm_exec {
                let ready_plans = self.checked_ready_count();
                let total_files = self.checked_ready_file_count();
                let mut do_exec = false;
                let mut cancel = false;
                egui::Window::new("确认执行重命名")
                    .collapsible(false)
                    .resizable(false)
                    .default_width(400.0)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.label(format!(
                            "即将整理 {} 个条目（共 {} 个文件），当前冲突数为 0。\n\n确定要开始执行吗？",
                            ready_plans, total_files
                        ));
                        ui.add_space(10.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_btn(ui, true, "确定执行", pal.success) {
                                do_exec = true;
                            }
                            if ui.button("取消").clicked() {
                                cancel = true;
                            }
                        });
                    });
                if do_exec {
                    self.confirm_exec = false;
                    self.start_execute(ctx.clone());
                } else if cancel {
                    self.confirm_exec = false;
                }
            }

            // Confirm Undo Last Rename Modal
            if let Some((ts, move_count, preview_lines)) = self.undo_confirm.as_ref().map(|u| {
                let sample: Vec<String> = u
                    .moves
                    .iter()
                    .take(4)
                    .map(|(s, d)| format!("• {} → {}", d.file_name().and_then(|n| n.to_str()).unwrap_or(""), s.file_name().and_then(|n| n.to_str()).unwrap_or("")))
                    .collect();
                (u.timestamp, u.moves.len(), sample)
            }) {
                let mut do_undo = false;
                let mut cancel_undo = false;
                egui::Window::new("确认撤销上次重命名")
                    .collapsible(false)
                    .resizable(false)
                    .default_width(480.0)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        let when_text = if ts == 0 {
                            "最近一次".to_string()
                        } else {
                            let now_secs = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            let diff = now_secs.saturating_sub(ts);
                            if diff < 60 {
                                "刚刚执行".to_string()
                            } else if diff < 3600 {
                                format!("{} 分钟前执行", diff / 60)
                            } else if diff < 86400 {
                                format!("{} 小时前执行", diff / 3600)
                            } else {
                                format!("{} 天前执行", diff / 86400)
                            }
                        };
                        ui.label(format!(
                            "即将把最近一次重命名批次（{} · 共 {} 个文件）按原路径逆序还原：",
                            when_text, move_count
                        ));
                        ui.add_space(6.0);
                        for line in &preview_lines {
                            ui.label(RichText::new(line).size(12.0).color(pal.text_secondary));
                        }
                        if move_count > preview_lines.len() {
                            ui.label(
                                RichText::new(format!("... 其余 {} 个文件", move_count - preview_lines.len()))
                                    .size(12.0)
                                    .color(pal.text_secondary),
                            );
                        }
                        ui.add_space(10.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_btn(ui, true, "确认撤销", pal.warning) {
                                do_undo = true;
                            }
                            if ui.button("取消").clicked() {
                                cancel_undo = true;
                            }
                        });
                    });
                if do_undo {
                    if let Some(u) = self.undo_confirm.take() {
                        self.start_undo(u.moves, ctx.clone());
                    }
                } else if cancel_undo {
                    self.undo_confirm = None;
                }
            }

            // Info / Error Modal
            if let Some(title) = self.popup_title.clone() {
                let mut close = false;
                egui::Window::new(title)
                    .collapsible(false)
                    .resizable(false)
                    .default_width(420.0)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.label(&self.popup_body);
                        ui.add_space(10.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_btn(ui, true, "确定", pal.accent) {
                                close = true;
                            }
                        });
                    });
                if close {
                    self.popup_title = None;
                }
            }
        }
    }
}
