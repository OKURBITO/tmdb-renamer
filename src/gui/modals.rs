use eframe::egui::{self, Margin, RichText, Rounding, Stroke};
use std::collections::BTreeMap;
use std::path::PathBuf;

use super::theme::{pill_badge, primary_btn, segment_btn, segment_btn_resp, toggle_pill, Palette};
use super::win_shell::parse_custom_extra_dirs;
use super::RenamerApp;
use tmdb_renamer::config::{MediaServerKind, MediaType, TmdbIdTagMode, TransferMode};
use tmdb_renamer::parser_rules::norm_path_str;
use tmdb_renamer::tmdb_client::TMDBMatch;
use tmdb_renamer::updater::{relaunch_exe, ReleaseInfo};

pub struct UpdateModal {
    pub release: ReleaseInfo,
    pub downloading: bool,
    pub error: Option<String>,
    pub installed_exe: Option<PathBuf>,
}

pub struct UndoConfirmModal {
    pub timestamp: u64,
    pub mode: TransferMode,
    pub moves: Vec<(PathBuf, PathBuf)>,
}

pub struct ManualModal {
    pub idx: usize,
    pub query: String,
    pub season_override: Option<i32>,
    pub season_input: i32,
    pub subfolders: Vec<(String, String)>, // (display_name, path_key)
    pub folder_season_overrides: BTreeMap<String, Option<i32>>,
    pub folder_season_inputs: BTreeMap<String, i32>,
    pub current_match: Option<TMDBMatch>,
    pub searching: bool,
    pub matches: Vec<TMDBMatch>,
    pub error: Option<String>,
}

pub struct ConflictModal {
    pub title: String,
    pub content: String,
    pub copied_tip: bool,
}

pub fn render_all_modals(app: &mut RenamerApp, ctx: &egui::Context, pal: Palette) {
    render_settings_modal(app, ctx, pal);
    render_conflict_modal(app, ctx, pal);
    render_manual_modal(app, ctx, pal);
    render_confirm_exec_modal(app, ctx, pal);
    render_undo_confirm_modal(app, ctx, pal);
    render_update_modal(app, ctx, pal);
    render_popup_modal(app, ctx, pal);
}

fn render_settings_modal(app: &mut RenamerApp, ctx: &egui::Context, pal: Palette) {
    if !app.show_settings {
        return;
    }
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
                    egui::TextEdit::singleline(&mut app.cfg.api_key)
                        .password(!app.show_api_key)
                        .hint_text("输入 API Key (v3) 或 Read Access Token (Bearer v4)")
                        .desired_width(340.0),
                );
                let eye = if app.show_api_key { "隐藏" } else { "显示" };
                if ui.button(eye).clicked() {
                    app.show_api_key = !app.show_api_key;
                }
                if ui.add_enabled(!app.busy, egui::Button::new("测试连接")).clicked() {
                    test_conn_clicked = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("网络代理").color(pal.text_secondary).size(12.5));
                ui.add(
                    egui::TextEdit::singleline(&mut app.cfg.proxy)
                        .hint_text("可选，如 http://127.0.0.1:7890 或 socks5://127.0.0.1:1080")
                        .desired_width(ui.available_width().max(260.0)),
                );
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(RichText::new("目标媒体库、二级分类与处理方式").strong().size(13.0).color(pal.text_primary));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("输出根目录").color(pal.text_secondary).size(12.5))
                    .on_hover_text("留空表示在原目录原地重命名；设置路径后可将整理结果输出到统一媒体库目录");
                ui.add(
                    egui::TextEdit::singleline(&mut app.cfg.output_root_dir)
                        .hint_text("留空 = 原地整理；设置后可开启二级分类输出（如 \\\\NAS\\媒体库）")
                        .desired_width((ui.available_width() - 88.0).max(200.0)),
                );
                if ui.add_enabled(!app.busy, egui::Button::new("选择...")).clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title("选择目标媒体库根目录").pick_folder() {
                        app.cfg.output_root_dir =
                            norm_path_str(&p.to_string_lossy()).to_string_lossy().to_string();
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                toggle_pill(
                    ui,
                    &mut app.cfg.enable_category_routing,
                    "自动二级分类（电影/剧集/动漫/纪录片）",
                    pal,
                )
                .on_hover_text("设置「输出根目录」后生效，按 TMDB 类型与制片地区分流（规则可在 config.json 中自定义 category_rules）");
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("入库方式").color(pal.text_secondary).size(12.5));
                for (val, lbl, tip) in [
                    (TransferMode::Move, "移动重命名", "将文件移动并重命名到目标路径，适合普通整理"),
                    (TransferMode::Hardlink, "硬链接（保种）", "同盘秒级创建硬链接，不占双倍空间且不影响 BT/PT 做种"),
                    (TransferMode::Copy, "仅复制", "保留原文件，复制一份重命名到目标位置"),
                ] {
                    if segment_btn_resp(ui, app.cfg.transfer_mode == val, lbl, pal)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        app.cfg.transfer_mode = val;
                    }
                }
                if app.cfg.transfer_mode == TransferMode::Hardlink {
                    toggle_pill(ui, &mut app.cfg.hardlink_cross_device_copy, "跨盘回退复制", pal)
                        .on_hover_text("开启后跨分区无法硬链接时自动回退为复制；关闭则报错提醒避免意外占用双倍空间");
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(RichText::new("特典归档与自定义目录").strong().size(13.0).color(pal.text_primary));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                toggle_pill(ui, &mut app.cfg.archive_extras, "归档非正片特典", pal);
                ui.add_enabled(
                    app.cfg.archive_extras,
                    egui::TextEdit::singleline(&mut app.cfg.extras_dir)
                        .hint_text("CDs / PV / NCOP / Scans 归档路径")
                        .desired_width((ui.available_width() - 88.0).max(200.0)),
                );
                if ui
                    .add_enabled(!app.busy && app.cfg.archive_extras, egui::Button::new("选择..."))
                    .clicked()
                {
                    if let Some(p) = rfd::FileDialog::new().set_title("选择特典归档目录").pick_folder() {
                        app.cfg.extras_dir =
                            norm_path_str(&p.to_string_lossy()).to_string_lossy().to_string();
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("自定义特典目录名").color(pal.text_secondary).size(12.5))
                    .on_hover_text("逗号或换行分隔，识别为非正片特典文件夹（例如：SPs, Menus, 映像特典）");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.custom_extra_dirs_text)
                            .hint_text("逗号分隔额外特典文件夹名，如: SPs, 映像特典, Menus")
                            .desired_width(ui.available_width().max(260.0)),
                    )
                    .changed()
                {
                    app.cfg.custom_extra_dirs = parse_custom_extra_dirs(&app.custom_extra_dirs_text);
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(RichText::new("命名规范与元数据规则").strong().size(13.0).color(pal.text_primary));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                toggle_pill(ui, &mut app.cfg.append_season_name, "Season 后追加季名", pal)
                    .on_hover_text(
                        "提示：飞牛影视 / Kodi / Emby 兼容良好；Plex 及部分版本 Jellyfin 严格依赖纯 Season 01 目录名，开启前请按媒体库类型权衡。",
                    );
                toggle_pill(
                    ui,
                    &mut app.cfg.prefer_episode_group_seasons,
                    "优先 TMDB 分季剧集组 (Seasons)",
                    pal,
                )
                .on_hover_text(
                    "开启后：如《咒术回战》《间谍过家家》等在 TMDB 原生 API 合并为 Season 1 但存在官方 Seasons 剧集组的番剧，自动按剧集组拆分为 Season 01/02/03（需在 Emby / Plex 中将该剧集排序改为 Production / Absolute 剧集组）。\n关闭（默认）：严格遵循 TMDB 默认播出顺序（Aired Order），兼容 Emby / Jellyfin / Plex 开箱默认刮削。",
                );
                toggle_pill(ui, &mut app.cfg.append_ep_title, "SxxExx 后追加单集标题", pal);
                toggle_pill(ui, &mut app.cfg.keep_version_tag, "保留多版本后缀", pal)
                    .on_hover_text(
                        "同一集或同一部电影存在 2 个及以上视频版本（如 1080p 与 2160p HDR）时保留「 - 版本标签」共存；单版本作品会自动省略后缀，确保无版本外挂字幕正常匹配。",
                    );
                toggle_pill(ui, &mut app.cfg.ignore_metadata_files, "保留已有元数据 (.nfo/海报)", pal)
                    .on_hover_text(
                        "开启后保留 .nfo / 本地海报图片（如 poster.jpg、tvshow.nfo），单集 .nfo 与 -thumb 缩略图会同步跟随剧集重命名；Scans/CDs 内图集仍归入特典。",
                    );
                toggle_pill(ui, &mut app.cfg.write_minimal_nfo, "缺失时写入最小化 NFO", pal)
                    .on_hover_text(
                        "当目标目录无 .nfo 文件时自动写入含 <tmdbid> 的 movie.nfo / tvshow.nfo，锁定 Emby/Jellyfin/Plex 刮削结果。",
                    );
                toggle_pill(ui, &mut app.cfg.enable_media_probe, "读取视频封装元数据辅助识别", pal)
                    .on_hover_text(
                        "仅读取 MKV/MP4 文件头（跳过正片数据，SMB/NAS 下毫秒级）：提取内嵌标题/年份/IMDb/TMDB 标签兜底乱码文件名，并结合单文件时长与音轨原声语言辅助消歧同名影视。",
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
                    if segment_btn_resp(ui, app.cfg.id_tag_mode == val, lbl, pal)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        app.cfg.id_tag_mode = val;
                    }
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(RichText::new("媒体服务器刷新通知（可选）").strong().size(13.0).color(pal.text_primary));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for kind in [
                    MediaServerKind::None,
                    MediaServerKind::Emby,
                    MediaServerKind::Jellyfin,
                    MediaServerKind::Plex,
                ] {
                    if segment_btn(ui, app.cfg.media_server_kind == kind, kind.zh_label(), pal) {
                        app.cfg.media_server_kind = kind;
                    }
                }
            });
            if app.cfg.media_server_kind != MediaServerKind::None {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("服务地址").color(pal.text_secondary).size(12.5));
                    ui.add(
                        egui::TextEdit::singleline(&mut app.cfg.media_server_url)
                            .hint_text("http://127.0.0.1:8096 或 :32400")
                            .desired_width(220.0),
                    );
                    ui.label(RichText::new("Token").color(pal.text_secondary).size(12.5));
                    ui.add(
                        egui::TextEdit::singleline(&mut app.cfg.media_server_token)
                            .password(true)
                            .hint_text("API Key / X-Plex-Token")
                            .desired_width(180.0),
                    );
                });
            }

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                toggle_pill(ui, &mut app.cfg.auto_scan_on_drop, "拖入文件夹后自动开始扫描", pal)
                    .on_hover_text("开启后，将文件夹拖进窗口时自动开始扫描并匹配 TMDB（需已配置 TMDB Key）");
                toggle_pill(ui, &mut app.cfg.auto_check_updates, "启动时自动检查 GitHub 更新", pal)
                    .on_hover_text("开启后，每次启动静默查询一次 GitHub 最新 Release");
                if ui
                    .add_enabled(!app.checking_update, egui::Button::new("🔄 立即检查更新"))
                    .clicked()
                {
                    app.start_check_update(true, ctx.clone());
                }
            });

            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if primary_btn(ui, true, "保存并关闭", pal.accent) {
                    close_settings = true;
                }
            });
        });
    if test_conn_clicked {
        app.cfg.custom_extra_dirs = parse_custom_extra_dirs(&app.custom_extra_dirs_text);
        app.start_test_conn(ctx.clone());
    }
    if close_settings {
        app.cfg.custom_extra_dirs = parse_custom_extra_dirs(&app.custom_extra_dirs_text);
        app.cfg.save();
        app.show_settings = false;
    }
}

fn render_conflict_modal(app: &mut RenamerApp, ctx: &egui::Context, pal: Palette) {
    let mut close_conflict = false;
    if let Some(cm) = &mut app.conflict_modal {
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
        app.conflict_modal = None;
    }
}

fn render_manual_modal(app: &mut RenamerApp, ctx: &egui::Context, pal: Palette) {
    let mut trigger_search = false;
    let mut chosen = None;
    let mut close_modal = false;

    if let Some(modal) = &mut app.manual_modal {
        egui::Window::new("手动修正匹配 / 指定 Season")
            .collapsible(false)
            .resizable(true)
            .default_width(660.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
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
                            if cur.media_type == MediaType::Tv {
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
                                        pill_badge(ui, m.media_type.zh_label(), pal.accent, pal.accent_soft);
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
        app.start_manual_search(ctx.clone());
    }
    if let Some((idx, q, c, s_ov, f_ov)) = chosen {
        app.apply_manual_choice(idx, q, c, s_ov, f_ov, ctx.clone());
    }
    if close_modal {
        app.manual_modal = None;
    }
}

fn render_confirm_exec_modal(app: &mut RenamerApp, ctx: &egui::Context, pal: Palette) {
    if !app.confirm_exec {
        return;
    }
    let ready_plans = app.checked_ready_count();
    let total_files = app.checked_ready_file_count();
    let mode_lbl = app.cfg.transfer_mode.zh_label();
    let mut do_exec = false;
    let mut cancel = false;
    egui::Window::new(format!("确认执行{}", mode_lbl))
        .collapsible(false)
        .resizable(false)
        .default_width(400.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(format!(
                "即将以「{}」方式处理 {} 个条目（共 {} 个文件/目录），当前冲突数为 0。\n\n确定要开始执行吗？",
                mode_lbl, ready_plans, total_files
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
        app.confirm_exec = false;
        app.start_execute(ctx.clone());
    } else if cancel {
        app.confirm_exec = false;
    }
}

fn render_undo_confirm_modal(app: &mut RenamerApp, ctx: &egui::Context, pal: Palette) {
    let Some((ts, mode, move_count, preview_lines)) = app.undo_confirm.as_ref().map(|u| {
        let sample: Vec<String> = u
            .moves
            .iter()
            .take(4)
            .map(|(s, d)| {
                format!(
                    "• {} → {}",
                    d.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                    s.file_name().and_then(|n| n.to_str()).unwrap_or("")
                )
            })
            .collect();
        (u.timestamp, u.mode, u.moves.len(), sample)
    }) else {
        return;
    };

    let mut do_undo = false;
    let mut cancel_undo = false;
    egui::Window::new("确认撤销上次操作")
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
            let action_desc = if mode == TransferMode::Move {
                format!(
                    "即将把最近一次移动批次（{} · 共 {} 个条目）按原路径逆序还原：",
                    when_text, move_count
                )
            } else {
                format!(
                    "即将移除最近一次「{}」生成的目标副本（{} · 共 {} 个条目），做种/原始源文件保持完整不动：",
                    mode.zh_label(),
                    when_text,
                    move_count
                )
            };
            ui.label(action_desc);
            ui.add_space(6.0);
            for line in &preview_lines {
                ui.label(RichText::new(line).size(12.0).color(pal.text_secondary));
            }
            if move_count > preview_lines.len() {
                ui.label(
                    RichText::new(format!("... 其余 {} 个条目", move_count - preview_lines.len()))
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
        if let Some(u) = app.undo_confirm.take() {
            app.start_undo(u.mode, u.moves, ctx.clone());
        }
    } else if cancel_undo {
        app.undo_confirm = None;
    }
}

fn render_popup_modal(app: &mut RenamerApp, ctx: &egui::Context, pal: Palette) {
    if let Some(title) = app.popup_title.clone() {
        let mut close = false;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(&app.popup_body);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_btn(ui, true, "确定", pal.accent) {
                        close = true;
                    }
                });
            });
        if close {
            app.popup_title = None;
        }
    }
}

fn render_update_modal(app: &mut RenamerApp, ctx: &egui::Context, pal: Palette) {
    let mut start_download = None;
    let mut do_restart = None;
    let mut relaunch_err: Option<String> = None;
    let mut close_modal = false;

    if let Some(um) = &app.update_modal {
        egui::Window::new("发现新版本 Release")
            .collapsible(false)
            .resizable(true)
            .default_width(540.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    pill_badge(
                        ui,
                        concat!("当前 v", env!("CARGO_PKG_VERSION")),
                        pal.text_secondary,
                        pal.bg_subtle,
                    );
                    ui.label("->");
                    pill_badge(ui, &format!("最新 {}", um.release.tag_name), pal.success, pal.success_soft);
                    if um.release.asset_size > 0 {
                        let mb = (um.release.asset_size as f64) / (1024.0 * 1024.0);
                        ui.label(
                            RichText::new(format!("{:.2} MB", mb))
                                .size(12.0)
                                .color(pal.text_secondary),
                        );
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(&um.release.title)
                        .strong()
                        .size(14.0)
                        .color(pal.text_primary),
                );
                ui.add_space(6.0);

                if !um.release.notes.is_empty() {
                    egui::Frame::none()
                        .fill(pal.bg_subtle)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(Margin::same(8.0))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                                ui.label(
                                    RichText::new(&um.release.notes)
                                        .size(12.5)
                                        .color(pal.text_secondary),
                                );
                            });
                        });
                    ui.add_space(8.0);
                }

                if um.downloading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new("正在从 GitHub 下载并校验新版本，请稍候...")
                                .color(pal.accent),
                        );
                    });
                    ui.add_space(6.0);
                } else if let Some(ref exe_path) = um.installed_exe {
                    pill_badge(
                        ui,
                        "新版本下载并替换完成！点击「立即重启生效」即可运行新版本。",
                        pal.success,
                        pal.success_soft,
                    );
                    ui.add_space(6.0);
                    do_restart = Some(exe_path.clone());
                }
                if let Some(ref err) = um.error {
                    ui.label(RichText::new(err).color(pal.danger).size(12.5));
                    ui.add_space(6.0);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(ref exe_path) = do_restart.clone() {
                        if primary_btn(ui, true, "立即重启生效", pal.success) {
                            match relaunch_exe(exe_path) {
                                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                                Err(e) => relaunch_err = Some(format!("{}，请关闭程序后手动重新打开。", e)),
                            }
                        }
                    } else if um.installed_exe.is_none() {
                        let can_dl = !um.downloading && !um.release.download_url.is_empty();
                        if primary_btn(ui, can_dl, "立即下载并更新", pal.accent) {
                            start_download = Some(um.release.clone());
                        }
                    }
                    if !um.release.html_url.is_empty() && ui.button("打开 Release 页面").clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(&um.release.html_url));
                    }
                    if ui.add_enabled(!um.downloading, egui::Button::new("关闭")).clicked() {
                        close_modal = true;
                    }
                });
            });
    }

    if let Some(err) = relaunch_err {
        if let Some(um) = &mut app.update_modal {
            um.error = Some(err);
        }
    } else if let Some(rel) = start_download {
        app.start_download_update(rel, ctx.clone());
    } else if close_modal {
        app.update_modal = None;
    }
}
