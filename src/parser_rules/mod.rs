mod episode;
mod fs_ops;
mod query;
mod reconcile;
mod sequel;

pub use episode::{
    detect_season, detect_season_in_text, extract_air_date, extract_episode,
    extract_episode_range, extract_part_tag, extract_sxe_numbers, extract_version_tag,
    fmt_episode, has_explicit_sxe_season, is_child_season_or_special_folder, is_disc_root,
    is_extra_rel, is_extra_rel_with_custom, is_special_folder_name,
};
pub use fs_ops::{
    append_rename_history, append_transfer_history, execute_chained_moves,
    execute_chained_transfers, load_last_rename_batch, load_last_transfer_batch,
    pop_last_rename_batch, prune_empty_ancestors_below, prune_empty_dirs, prune_empty_undo_dirs,
    safe_move, safe_transfer, undo_transferred_target, RenameBatchRecord, TransferBatchRecord,
};
pub use query::{
    apply_custom_text_rules, build_search_query_candidates, clean_file_group_query,
    clean_query_name, dir_looks_like_single_movie, dir_looks_like_tv, extract_explicit_ids,
    extract_explicit_ids_from_target, has_explicit_tv_marker, has_tv_batch_hint,
    is_media_filename, is_plausible_release_year, is_video_filename, norm_path_str, parse_nfo_ids,
    parse_with_anitomy, path_key, sanitize_filename, split_ext_pair, split_media_ext,
    strip_year_suffix, ExplicitMediaIds, METADATA_EXT, SUB_EXT, VIDEO_EXT,
};
pub use reconcile::{
    attach_episode_titles, attach_season_names, detect_target_arc_season, find_collision_map,
    find_item_collisions, reconcile_tv_episodes, reconcile_tv_episodes_with_ctx,
    reconcile_with_episode_group, resolve_air_date_episodes, resolve_air_date_episodes_with_opts,
    validate_all_plans, ReconcileContext,
};
pub use sequel::{
    build_sequel_base_names, build_sequel_search_queries, extract_sequel_num_from_rem,
    score_sequel_candidate, sequel_title_precheck,
};

use crate::config::{MediaType, TmdbIdTagMode};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use episode::extract_movie_part;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemKind {
    Main,
    Extra,
    Metadata,
}

impl ItemKind {
    pub fn sort_rank(&self) -> u8 {
        match self {
            ItemKind::Main => 0,
            ItemKind::Metadata => 1,
            ItemKind::Extra => 2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RenameItem {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub kind: ItemKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PlanStatus {
    #[default]
    Ready,
    ReadySeason(i32),
    ReadySubdirSeasons,
    ReadyMergedSeasons,
    ReadyIndependentSequel,
    DoubtfulMatch,
    NoMediaFiles,
    Unmatched,
    Collision(usize),
    TargetExists(usize),
    RequestError(String),
    PartialFailure(usize),
    Completed,
}

impl PlanStatus {
    pub fn from_counts(cols_len: usize, items_empty: bool, default_ready: Self) -> Self {
        if cols_len > 0 {
            Self::Collision(cols_len)
        } else if items_empty {
            Self::NoMediaFiles
        } else {
            default_ready
        }
    }

    pub fn is_doubtful(&self) -> bool {
        matches!(self, Self::DoubtfulMatch)
    }

    pub fn is_unmatched(&self) -> bool {
        matches!(self, Self::Unmatched)
    }

    pub fn is_no_media_files(&self) -> bool {
        matches!(self, Self::NoMediaFiles)
    }

    pub fn is_danger(&self) -> bool {
        matches!(
            self,
            Self::Collision(_) | Self::TargetExists(_) | Self::RequestError(_) | Self::PartialFailure(_)
        )
    }

    pub fn is_warning(&self) -> bool {
        matches!(self, Self::DoubtfulMatch | Self::NoMediaFiles | Self::Unmatched)
    }

    pub fn is_issue(&self) -> bool {
        self.is_danger() || self.is_warning()
    }
}

impl std::fmt::Display for PlanStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready => f.write_str("就绪"),
            Self::ReadySeason(s) => write!(f, "就绪 (指定 S{:02})", s),
            Self::ReadySubdirSeasons => f.write_str("就绪 (已按子目录指定季)"),
            Self::ReadyMergedSeasons => f.write_str("就绪 (已合并多季)"),
            Self::ReadyIndependentSequel => f.write_str("就绪 (独立续作)"),
            Self::DoubtfulMatch => f.write_str("⚠ 匹配存疑 (请核对)"),
            Self::NoMediaFiles => f.write_str("⚠ 未识别到媒体文件"),
            Self::Unmatched => f.write_str("未匹配（双击手搜）"),
            Self::Collision(n) => write!(f, "⚠ 命名冲突 ({})", n),
            Self::TargetExists(n) => write!(f, "⚠ 目标已存在 ({})", n),
            Self::RequestError(e) => write!(f, "请求出错: {}", e),
            Self::PartialFailure(n) => write!(f, "⚠ 部分失败 ({})", n),
            Self::Completed => f.write_str("已完成"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FolderPlan {
    pub src_dir: PathBuf,
    pub src_dirs: Vec<PathBuf>,
    pub src_files: Vec<PathBuf>,
    pub target_parent_dir: PathBuf,
    pub folder_name: String,
    pub query: String,
    pub year_hint: Option<String>,
    pub media_type: MediaType,
    pub display_title: String,
    pub tmdb_id: i64,
    pub season_override: Option<i32>,
    pub folder_season_overrides: BTreeMap<String, Option<i32>>,
    pub items: Vec<RenameItem>,
    pub collisions: Vec<String>,
    pub status: PlanStatus,
    pub executed: bool,
}

impl FolderPlan {
    pub fn seasons_display(&self) -> String {
        let mut seasons = BTreeSet::new();
        for it in &self.items {
            if it.kind == ItemKind::Main {
                if let Some(parent_name) =
                    it.dst.parent().and_then(|p| p.file_name()).and_then(|s| s.to_str())
                {
                    if parent_name.starts_with("Season ") {
                        seasons.insert(parent_name.to_string());
                    }
                }
            }
        }
        if seasons.is_empty() {
            "-".to_string()
        } else {
            seasons.into_iter().collect::<Vec<_>>().join(", ")
        }
    }

    pub fn counts(&self) -> (usize, usize) {
        let m = self.items.iter().filter(|x| x.kind == ItemKind::Main).count();
        let e = self.items.len() - m;
        (m, e)
    }

    pub fn is_ready(&self) -> bool {
        !self.items.is_empty() && self.collisions.is_empty() && !self.executed
    }
}

#[derive(Debug, Clone, Default)]
pub struct BuildPlanOptions<'a> {
    pub archive_extras: bool,
    pub extras_root_dir: Option<&'a Path>,
    pub apply_continuous_offset: bool,
    pub custom_extra_dirs: &'a [String],
    pub id_tag_mode: TmdbIdTagMode,
    pub keep_version_tag: bool,
    pub ignore_metadata_files: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn build_multi_folder_items(
    src_dirs: &[PathBuf],
    target_parent_dir: &Path,
    target_folder_name: &str,
    media_type: MediaType,
    archive_extras: bool,
    extras_root_dir: Option<&Path>,
    season_override: Option<i32>,
    apply_continuous_offset: bool,
    custom_extra_dirs: &[String],
) -> (Vec<RenameItem>, Vec<String>) {
    build_items_core(
        src_dirs,
        &[],
        target_parent_dir,
        target_folder_name,
        media_type,
        0,
        season_override,
        &BTreeMap::new(),
        &BuildPlanOptions {
            archive_extras,
            extras_root_dir,
            apply_continuous_offset,
            custom_extra_dirs,
            id_tag_mode: TmdbIdTagMode::None,
            keep_version_tag: false,
            ignore_metadata_files: false,
        },
    )
}

pub fn build_plan_items_with_opts(
    plan: &FolderPlan,
    opts: &BuildPlanOptions<'_>,
) -> (Vec<RenameItem>, Vec<String>) {
    let target_name = if plan.tmdb_id != 0 {
        plan.display_title.as_str()
    } else {
        plan.folder_name.as_str()
    };
    build_items_core(
        &plan.src_dirs,
        &plan.src_files,
        &plan.target_parent_dir,
        target_name,
        plan.media_type,
        plan.tmdb_id,
        plan.season_override,
        &plan.folder_season_overrides,
        opts,
    )
}

pub fn build_plan_items(
    plan: &FolderPlan,
    archive_extras: bool,
    extras_root_dir: Option<&Path>,
    apply_continuous_offset: bool,
    custom_extra_dirs: &[String],
) -> (Vec<RenameItem>, Vec<String>) {
    build_plan_items_with_opts(
        plan,
        &BuildPlanOptions {
            archive_extras,
            extras_root_dir,
            apply_continuous_offset,
            custom_extra_dirs,
            id_tag_mode: TmdbIdTagMode::None,
            keep_version_tag: false,
            ignore_metadata_files: false,
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn resolve_metadata_dst(
    base_dst_root: &Path,
    rel: &Path,
    parts: &[String],
    fname: &str,
    media_type: MediaType,
    multi_src: bool,
    src_folder_name: &str,
    folder_override: Option<i32>,
) -> PathBuf {
    if fname.eq_ignore_ascii_case("tvshow.nfo") || media_type == MediaType::Movie {
        return base_dst_root.join(rel);
    }
    if parts.len() > 1 {
        let p0 = &parts[0];
        if detect_season_in_text(p0).is_some() || is_special_folder_name(p0) {
            let s = folder_override
                .unwrap_or_else(|| detect_season(&parts[..parts.len() - 1], "", src_folder_name));
            let mut dst = base_dst_root.join(format!("Season {:02}", s));
            for seg in &parts[1..] {
                dst = dst.join(seg);
            }
            return dst;
        }
    } else if multi_src
        && (folder_override.is_some()
            || detect_season_in_text(src_folder_name).is_some()
            || is_special_folder_name(src_folder_name))
    {
        let s = folder_override.unwrap_or_else(|| detect_season(&[], "", src_folder_name));
        return base_dst_root.join(format!("Season {:02}", s)).join(rel);
    }
    base_dst_root.join(rel)
}

struct RawMovieItem {
    src_path: PathBuf,
    part_suffix: String,
    ver_suffix: String,
    full_ext: String,
    is_sub: bool,
}

struct RawTvItem {
    src_path: PathBuf,
    s: i32,
    ep: String,
    ep_end: Option<i32>,
    air_date: Option<String>,
    part_tag: String,
    ver_suffix: String,
    full_ext: String,
    is_sub: bool,
}

/// Only keep version tags when a slot actually has >= 2 video files; otherwise strip them so single-version
/// videos and un-tagged subtitles share identical stems. When a slot has >= 2 versions, allow an un-tagged
/// subtitle to inherit the unique sibling video version tag in its same source directory if unambiguous.
fn resolve_slot_versions<K: Eq + std::hash::Hash + Clone>(
    slots: &[(K, &Path, &str, bool)],
) -> Vec<String> {
    let mut vid_counts: HashMap<K, usize> = HashMap::new();
    let mut dir_versions: HashMap<(K, String), Vec<String>> = HashMap::new();

    for (key, src_path, ver, is_sub) in slots {
        if !is_sub {
            *vid_counts.entry(key.clone()).or_insert(0) += 1;
            if !ver.is_empty() {
                let dkey = src_path.parent().map(path_key).unwrap_or_default();
                let list = dir_versions.entry((key.clone(), dkey)).or_default();
                if !list.iter().any(|v| v == ver) {
                    list.push((*ver).to_string());
                }
            }
        }
    }

    slots
        .iter()
        .map(|(key, src_path, ver, is_sub)| {
            let cnt = vid_counts.get(key).copied().unwrap_or(0);
            if cnt <= 1 {
                String::new()
            } else if !*is_sub || !ver.is_empty() {
                (*ver).to_string()
            } else {
                let dkey = src_path.parent().map(path_key).unwrap_or_default();
                match dir_versions.get(&(key.clone(), dkey)) {
                    Some(v) if v.len() == 1 => v[0].clone(),
                    _ => String::new(),
                }
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn build_items_core(
    src_dirs: &[PathBuf],
    src_files: &[PathBuf],
    target_parent_dir: &Path,
    target_folder_name: &str,
    media_type: MediaType,
    tmdb_id: i64,
    season_override: Option<i32>,
    folder_season_overrides: &BTreeMap<String, Option<i32>>,
    opts: &BuildPlanOptions<'_>,
) -> (Vec<RenameItem>, Vec<String>) {
    let safe_base_folder = sanitize_filename(target_folder_name, 160);
    let base_title = strip_year_suffix(&safe_base_folder);

    let safe_folder = if tmdb_id != 0 {
        match opts.id_tag_mode {
            TmdbIdTagMode::None => safe_base_folder.clone(),
            TmdbIdTagMode::Emby => sanitize_filename(&format!("{} [tmdbid={}]", safe_base_folder, tmdb_id), 185),
            TmdbIdTagMode::Plex => sanitize_filename(&format!("{} {{tmdb-{}}}", safe_base_folder, tmdb_id), 185),
        }
    } else {
        safe_base_folder.clone()
    };

    let multi_src = src_dirs.len() > 1 || (!src_dirs.is_empty() && !src_files.is_empty());

    // Iterate BOTH explicit `src_files` AND owned `src_dirs` (deduplicated) so mixed sources never drop either half.
    // Protect BDMV / VIDEO_TS disc roots as indivisible directory items without recursing into .m2ts / .vob streams.
    let mut entries: Vec<(String, String, PathBuf, PathBuf)> = Vec::new();
    let mut disc_entries: Vec<(String, String, PathBuf, PathBuf)> = Vec::new();
    let mut seen_src_keys: HashSet<String> = HashSet::new();

    if !src_files.is_empty() {
        let mut sorted = src_files.to_vec();
        sorted.sort();
        for src_path in sorted {
            let fname = match src_path.file_name().and_then(|s| s.to_str()) {
                Some(n) if !n.starts_with('.') => n,
                _ => continue,
            };
            if !seen_src_keys.insert(path_key(&src_path)) {
                continue;
            }
            let parent = src_path.parent().unwrap_or_else(|| Path::new("."));
            let p_name = parent
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            entries.push((path_key(parent), p_name, src_path.clone(), PathBuf::from(fname)));
        }
    }

    for src_dir in src_dirs {
        let src_dir_key = path_key(src_dir);
        let src_folder_name = src_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let mut files: Vec<PathBuf> = Vec::new();
        let mut discs: Vec<PathBuf> = Vec::new();
        let mut walker = WalkDir::new(src_dir).into_iter();
        while let Some(Ok(entry)) = walker.next() {
            if entry.file_type().is_dir() {
                if is_disc_root(entry.path()) {
                    discs.push(entry.into_path());
                    walker.skip_current_dir();
                }
                continue;
            }
            if entry.file_type().is_file() {
                files.push(entry.into_path());
            }
        }
        discs.sort();
        files.sort();
        for disc_path in discs {
            if !seen_src_keys.insert(path_key(&disc_path)) {
                continue;
            }
            let rel = match disc_path.strip_prefix(src_dir) {
                Ok(r) => r.to_path_buf(),
                Err(_) => continue,
            };
            disc_entries.push((src_dir_key.clone(), src_folder_name.clone(), disc_path, rel));
        }
        for src_path in files {
            if !seen_src_keys.insert(path_key(&src_path)) {
                continue;
            }
            let rel = match src_path.strip_prefix(src_dir) {
                Ok(r) => r.to_path_buf(),
                Err(_) => continue,
            };
            entries.push((src_dir_key.clone(), src_folder_name.clone(), src_path, rel));
        }
    }

    let mut items: Vec<RenameItem> = Vec::new();
    let mut raw_movies: Vec<RawMovieItem> = Vec::new();
    let mut raw_tv: Vec<RawTvItem> = Vec::new();

    let disc_count = disc_entries.len();
    for (idx, (src_dir_key, src_folder_name, disc_path, rel)) in disc_entries.into_iter().enumerate() {
        let rel_parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        let raw_disc_name = disc_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let disc_label = if rel_parts.is_empty() {
            if disc_count > 1 {
                format!("Disc {}", idx + 1)
            } else {
                raw_disc_name.to_string()
            }
        } else {
            rel_parts.last().cloned().unwrap_or_else(|| format!("Disc {}", idx + 1))
        };

        let dst_path = if media_type == MediaType::Movie {
            if disc_count == 1 && (entries.is_empty() || rel_parts.is_empty()) {
                target_parent_dir.join(&safe_folder)
            } else if rel_parts.is_empty() {
                target_parent_dir
                    .join(&safe_folder)
                    .join(sanitize_filename(&disc_label, 80))
            } else {
                let mut d = target_parent_dir.join(&safe_folder);
                for seg in &rel_parts {
                    d = d.join(sanitize_filename(seg, 80));
                }
                d
            }
        } else {
            let eff_override = folder_season_overrides
                .get(&src_dir_key)
                .and_then(|o| *o)
                .or(season_override);
            let s = eff_override.unwrap_or_else(|| {
                let mut fake_parts = rel_parts.clone();
                fake_parts.push("disc".to_string());
                detect_season(&fake_parts, &disc_label, &src_folder_name)
            });
            let fallback_disc = format!("Disc {}", idx + 1);
            let safe_disc = sanitize_filename(
                if rel_parts.is_empty() {
                    &fallback_disc
                } else {
                    &disc_label
                },
                80,
            );
            target_parent_dir
                .join(&safe_folder)
                .join(format!("Season {:02}", s))
                .join(safe_disc)
        };
        items.push(RenameItem {
            src: disc_path,
            dst: dst_path,
            kind: ItemKind::Main,
        });
    }

    for (src_dir_key, src_folder_name, src_path, rel) in entries {
        let fname = match src_path.file_name().and_then(|s| s.to_str()) {
            Some(n) if !n.starts_with('.') => n.to_string(),
            _ => continue,
        };
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();

        let (_, ext_only) = split_ext_pair(&fname);
        let ext_l = ext_only.to_lowercase();
        let (stem, full_ext) = split_media_ext(&fname);

        let extra_rel = if multi_src {
            PathBuf::from(&src_folder_name).join(&rel)
        } else {
            rel.clone()
        };

        let is_video = VIDEO_EXT.contains(&ext_l.as_str());
        let is_sub = SUB_EXT.contains(&ext_l.as_str());
        let is_media = is_video || is_sub;
        let is_explicit_extra = is_extra_rel_with_custom(&parts, opts.custom_extra_dirs)
            || (multi_src
                && !src_folder_name.is_empty()
                && is_extra_rel_with_custom(
                    &[src_folder_name.clone(), "x".to_string()],
                    opts.custom_extra_dirs,
                ));
        if is_explicit_extra || !is_media {
            if !is_explicit_extra && opts.ignore_metadata_files && METADATA_EXT.contains(&ext_l.as_str()) {
                let eff_override = folder_season_overrides
                    .get(&src_dir_key)
                    .and_then(|o| *o)
                    .or(season_override);
                let meta_dst = resolve_metadata_dst(
                    &target_parent_dir.join(&safe_folder),
                    &rel,
                    &parts,
                    &fname,
                    media_type,
                    multi_src,
                    &src_folder_name,
                    eff_override,
                );
                // Keep all non-extra metadata temporarily so episode-level sidecars (.nfo / -thumb)
                // can still be paired and renamed when a video changes stem inside the same folder.
                items.push(RenameItem {
                    src: src_path,
                    dst: meta_dst,
                    kind: ItemKind::Metadata,
                });
                continue;
            }
            if opts.archive_extras {
                if let Some(ex_root) = opts.extras_root_dir {
                    if !ex_root.as_os_str().is_empty() {
                        items.push(RenameItem {
                            src: src_path,
                            dst: ex_root.join(&safe_base_folder).join(&extra_rel),
                            kind: ItemKind::Extra,
                        });
                    }
                }
            }
            continue;
        }

        let ver_suffix = if opts.keep_version_tag {
            extract_version_tag(&stem)
        } else {
            String::new()
        };

        if media_type == MediaType::Movie {
            let part_suffix = extract_movie_part(&stem);
            raw_movies.push(RawMovieItem {
                src_path,
                part_suffix,
                ver_suffix,
                full_ext,
                is_sub,
            });
        } else {
            let (ep, ep_end, air_date) = match extract_episode_range(&fname) {
                (Some(e), e2) => (e, e2, None),
                (None, _) => {
                    if let Some(ad) = extract_air_date(&fname) {
                        (String::new(), None, Some(ad))
                    } else {
                        if opts.archive_extras {
                            if let Some(ex_root) = opts.extras_root_dir {
                                if !ex_root.as_os_str().is_empty() {
                                    items.push(RenameItem {
                                        src: src_path,
                                        dst: ex_root.join(&safe_base_folder).join(&extra_rel),
                                        kind: ItemKind::Extra,
                                    });
                                }
                            }
                        }
                        continue;
                    }
                }
            };
            let eff_override = folder_season_overrides
                .get(&src_dir_key)
                .and_then(|o| *o)
                .or(season_override);
            let s = if let Some(forced_s) = eff_override {
                forced_s
            } else {
                let mut detected = detect_season(&parts, &fname, &src_folder_name);
                if ep.contains('.') && !has_explicit_sxe_season(&fname) {
                    detected = 0;
                }
                detected
            };
            let part_tag = extract_part_tag(&fname);
            raw_tv.push(RawTvItem {
                src_path,
                s,
                ep,
                ep_end,
                air_date,
                part_tag,
                ver_suffix,
                full_ext,
                is_sub,
            });
        }
    }

    if !raw_movies.is_empty() {
        let distinct_parts: HashSet<String> = raw_movies
            .iter()
            .filter(|m| !m.is_sub && !m.part_suffix.is_empty())
            .map(|m| m.part_suffix.clone())
            .collect();
        if distinct_parts.len() < 2 {
            for m in &mut raw_movies {
                m.part_suffix.clear();
            }
        }
        let movie_slots: Vec<(String, &Path, &str, bool)> = raw_movies
            .iter()
            .map(|m| (m.part_suffix.clone(), m.src_path.as_path(), m.ver_suffix.as_str(), m.is_sub))
            .collect();
        let resolved_vers = resolve_slot_versions(&movie_slots);
        for (m, eff_ver) in raw_movies.into_iter().zip(resolved_vers) {
            let dst_name = format!("{}{}{}{}", safe_base_folder, m.part_suffix, eff_ver, m.full_ext);
            items.push(RenameItem {
                src: m.src_path,
                dst: target_parent_dir.join(&safe_folder).join(dst_name),
                kind: ItemKind::Main,
            });
        }
    }

    if !raw_tv.is_empty() {
        let mut season_eps: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
        for item in &raw_tv {
            if item.s >= 1 && !item.ep.contains('.') {
                if let Ok(n) = item.ep.parse::<i32>() {
                    season_eps.entry(item.s).or_default().push(n);
                }
            }
        }
        let mut offsets: HashMap<i32, i32> = HashMap::new();
        if opts.apply_continuous_offset {
            let mut prev_max = 0;
            for (s, eps) in &season_eps {
                let mn = *eps.iter().min().unwrap_or(&0);
                let mx = *eps.iter().max().unwrap_or(&0);
                if *s > 1 && prev_max > 0 && mn == prev_max + 1 {
                    offsets.insert(*s, prev_max);
                }
                prev_max = mx;
            }
        }

        let resolved_eps: Vec<(String, String)> = raw_tv
            .iter()
            .map(|item| {
                if let Some(ref ad) = item.air_date {
                    return (ad.clone(), String::new());
                }
                if let Some(&off) = offsets.get(&item.s) {
                    if !item.ep.contains('.') {
                        let n = item.ep.parse::<i32>().unwrap_or(0) - off;
                        let end_s = item
                            .ep_end
                            .map(|e2| format!("-E{:02}", (e2 - off).max(1)))
                            .unwrap_or_default();
                        (format!("{:02}", n), end_s)
                    } else {
                        (fmt_episode(&item.ep), String::new())
                    }
                } else {
                    let end_s = item.ep_end.map(|e2| format!("-E{:02}", e2)).unwrap_or_default();
                    (fmt_episode(&item.ep), end_s)
                }
            })
            .collect();

        let tv_slots: Vec<_> = raw_tv
            .iter()
            .zip(resolved_eps.iter())
            .map(|(item, (ep_fmt, end_suffix))| {
                (
                    (
                        item.s,
                        ep_fmt.clone(),
                        end_suffix.clone(),
                        item.part_tag.clone(),
                    ),
                    item.src_path.as_path(),
                    item.ver_suffix.as_str(),
                    item.is_sub,
                )
            })
            .collect();
        let resolved_vers = resolve_slot_versions(&tv_slots);

        for ((item, (ep_fmt, end_suffix)), eff_ver) in
            raw_tv.into_iter().zip(resolved_eps).zip(resolved_vers)
        {
            let dst_name = if let Some(ref ad) = item.air_date {
                format!(
                    "{} {}{}{}{}",
                    base_title, ad, item.part_tag, eff_ver, item.full_ext
                )
            } else {
                format!(
                    "{} S{:02}E{}{}{}{}{}",
                    base_title, item.s, ep_fmt, end_suffix, item.part_tag, eff_ver, item.full_ext
                )
            };
            let dst_path = target_parent_dir
                .join(&safe_folder)
                .join(format!("Season {:02}", item.s))
                .join(dst_name);
            items.push(RenameItem {
                src: item.src_path,
                dst: dst_path,
                kind: ItemKind::Main,
            });
        }
    }

    sync_episode_metadata_names(&mut items);
    items.retain(|it| it.kind != ItemKind::Metadata || path_key(&it.src) != path_key(&it.dst));

    items.sort_by(|a, b| {
        (a.kind.sort_rank(), a.dst.to_string_lossy().to_string())
            .cmp(&(b.kind.sort_rank(), b.dst.to_string_lossy().to_string()))
    });

    let cols = find_item_collisions(&items);
    (items, cols)
}

/// Sync per-episode metadata sidecars (`.nfo`, `-thumb.*`, `<video_stem>.*`) to match their
/// paired `Main` video's destination directory and renamed stem. Returns true if any item changed.
pub fn sync_episode_metadata_names(items: &mut [RenameItem]) -> bool {
    let mut video_map: HashMap<(String, String), (PathBuf, String)> = HashMap::new();
    for it in items.iter() {
        if it.kind != ItemKind::Main {
            continue;
        }
        let src_fname = match it.src.file_name().and_then(|s| s.to_str()) {
            Some(s) if is_video_filename(s) => s,
            _ => continue,
        };
        let src_dir_k = it.src.parent().map(path_key).unwrap_or_default();
        let (src_stem, _) = split_ext_pair(src_fname);
        let dst_dir = match it.dst.parent() {
            Some(p) => p.to_path_buf(),
            None => continue,
        };
        let dst_fname = match it.dst.file_name().and_then(|s| s.to_str()) {
            Some(s) => s,
            None => continue,
        };
        let (dst_stem, _) = split_ext_pair(dst_fname);
        if !src_stem.is_empty() && !dst_stem.is_empty() {
            video_map
                .entry((src_dir_k, src_stem.to_lowercase()))
                .or_insert_with(|| (dst_dir, dst_stem.to_string()));
        }
    }
    if video_map.is_empty() {
        return false;
    }

    let mut changed = false;
    for it in items.iter_mut() {
        if it.kind != ItemKind::Metadata {
            continue;
        }
        let meta_fname = match it.src.file_name().and_then(|s| s.to_str()) {
            Some(s) => s,
            None => continue,
        };
        let src_dir_k = it.src.parent().map(path_key).unwrap_or_default();
        let (meta_stem, meta_ext) = split_ext_pair(meta_fname);
        if meta_ext.is_empty() {
            continue;
        }
        let meta_stem_lower = meta_stem.to_lowercase();
        let matched = if let Some(target) = video_map.get(&(src_dir_k.clone(), meta_stem_lower.clone())) {
            Some((target, ""))
        } else if meta_stem.len() > 6 && meta_stem_lower.ends_with("-thumb") {
            let base = &meta_stem_lower[..meta_stem_lower.len() - 6];
            let orig_suffix = &meta_stem[meta_stem.len() - 6..];
            video_map
                .get(&(src_dir_k, base.to_string()))
                .map(|target| (target, orig_suffix))
        } else {
            None
        };

        if let Some(((dst_dir, dst_video_stem), suffix)) = matched {
            let new_dst = dst_dir.join(format!("{}{}{}", dst_video_stem, suffix, meta_ext));
            if path_key(&it.dst) != path_key(&new_dst) {
                it.dst = new_dst;
                changed = true;
            }
        }
    }
    changed
}

/// Infer unique season assignments when merged folders share `Season 01` with distinct TMDB season episode counts.
pub fn infer_merged_folder_seasons(
    src_dirs: &[PathBuf],
    tmdb_season_counts: &BTreeMap<i32, usize>,
    custom_extra_dirs: &[String],
) -> Option<BTreeMap<String, Option<i32>>> {
    if src_dirs.len() < 2 || tmdb_season_counts.is_empty() {
        return None;
    }

    let mut folder_counts: Vec<(String, usize)> = Vec::with_capacity(src_dirs.len());
    let mut distinct_counts: HashSet<usize> = HashSet::new();

    for sd in src_dirs {
        let mut vid_eps: HashSet<String> = HashSet::new();
        for entry in WalkDir::new(sd)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
        {
            let p = entry.path();
            let fname = match p.file_name().and_then(|s| s.to_str()) {
                Some(n) if !n.starts_with('.') => n,
                _ => continue,
            };
            let (_, ext_only) = split_ext_pair(fname);
            if !VIDEO_EXT.contains(&ext_only.to_lowercase().as_str()) {
                continue;
            }
            let rel = match p.strip_prefix(sd) {
                Ok(r) => r,
                Err(_) => continue,
            };
            let parts: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect();
            if is_extra_rel_with_custom(&parts, custom_extra_dirs) {
                continue;
            }
            if let Some(ep) = extract_episode(fname) {
                if !ep.contains('.') {
                    vid_eps.insert(format!("{}{}", ep, extract_part_tag(fname)));
                }
            }
        }
        let cnt = vid_eps.len();
        if cnt == 0 || !distinct_counts.insert(cnt) {
            return None;
        }
        folder_counts.push((path_key(sd), cnt));
    }

    let mut out = BTreeMap::new();
    let mut used_seasons = HashSet::new();
    for (fk, cnt) in folder_counts {
        let matches: Vec<i32> = tmdb_season_counts
            .iter()
            .filter_map(|(&s, &c)| if s > 0 && c == cnt { Some(s) } else { None })
            .collect();
        if matches.len() != 1 || !used_seasons.insert(matches[0]) {
            return None;
        }
        out.insert(fk, Some(matches[0]));
    }
    Some(out)
}

#[cfg(test)]
mod tests;
