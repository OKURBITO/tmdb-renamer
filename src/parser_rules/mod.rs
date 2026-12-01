mod episode;
mod fs_ops;
mod query;
mod reconcile;
mod sequel;

pub use episode::{
    detect_season, detect_season_in_text, extract_episode, extract_episode_range, extract_part_tag,
    extract_version_tag, fmt_episode, has_explicit_sxe_season, is_extra_rel,
    is_extra_rel_with_custom, is_special_folder_name,
};
pub use fs_ops::{
    append_rename_history, prune_empty_ancestors_below, prune_empty_dirs, safe_move,
};
pub use query::{
    clean_file_group_query, clean_query_name, dir_looks_like_tv, is_media_filename,
    is_plausible_release_year, norm_path_str, path_key, sanitize_filename, split_ext_pair,
    split_media_ext, SUB_EXT, VIDEO_EXT,
};
pub use reconcile::{
    attach_episode_titles, attach_season_names, find_collision_map, find_item_collisions,
    reconcile_tv_episodes, validate_all_plans,
};
pub use sequel::{
    build_sequel_base_names, build_sequel_search_queries, extract_sequel_num_from_rem,
    score_sequel_candidate, sequel_title_precheck,
};

use crate::config::TmdbIdTagMode;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use walkdir::WalkDir;

use episode::extract_movie_part;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemKind {
    Main,
    Extra,
}

#[derive(Debug, Clone)]
pub struct RenameItem {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub kind: ItemKind,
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
    pub media_type: String, // "tv" or "movie"
    pub display_title: String,
    pub tmdb_id: i64,
    pub season_override: Option<i32>,
    pub folder_season_overrides: BTreeMap<String, Option<i32>>,
    pub items: Vec<RenameItem>,
    pub collisions: Vec<String>,
    pub status: String,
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
}

#[allow(clippy::too_many_arguments)]
pub fn build_multi_folder_items(
    src_dirs: &[PathBuf],
    target_parent_dir: &Path,
    target_folder_name: &str,
    media_type: &str,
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
        &plan.media_type,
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
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn build_items_core(
    src_dirs: &[PathBuf],
    src_files: &[PathBuf],
    target_parent_dir: &Path,
    target_folder_name: &str,
    media_type: &str,
    tmdb_id: i64,
    season_override: Option<i32>,
    folder_season_overrides: &BTreeMap<String, Option<i32>>,
    opts: &BuildPlanOptions<'_>,
) -> (Vec<RenameItem>, Vec<String>) {
    static RE_YEAR_SUFFIX: OnceLock<Regex> = OnceLock::new();
    let safe_base_folder = sanitize_filename(target_folder_name, 160);
    let re_yr = RE_YEAR_SUFFIX.get_or_init(|| Regex::new(r"\s*\(\d{4}\)$").unwrap());
    let base_title = re_yr.replace(&safe_base_folder, "").trim().to_string();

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
    let mut entries: Vec<(String, String, PathBuf, PathBuf)> = Vec::new();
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
        let mut files: Vec<PathBuf> = WalkDir::new(src_dir)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.into_path())
            .collect();
        files.sort();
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
    let mut raw_tv: Vec<(PathBuf, i32, String, Option<i32>, String, String, String)> = Vec::new();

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

        let is_media = VIDEO_EXT.contains(&ext_l.as_str()) || SUB_EXT.contains(&ext_l.as_str());
        if is_extra_rel_with_custom(&parts, opts.custom_extra_dirs) || !is_media {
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

        if media_type == "movie" {
            let part_suffix = extract_movie_part(&stem);
            let dst_name = format!("{}{}{}{}", safe_base_folder, part_suffix, ver_suffix, full_ext);
            items.push(RenameItem {
                src: src_path,
                dst: target_parent_dir.join(&safe_folder).join(dst_name),
                kind: ItemKind::Main,
            });
        } else {
            let (ep, ep_end) = match extract_episode_range(&fname) {
                (Some(e), e2) => (e, e2),
                (None, _) => {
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
            raw_tv.push((src_path, s, ep, ep_end, part_tag, ver_suffix, full_ext));
        }
    }

    if !raw_tv.is_empty() {
        let mut season_eps: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
        for (_, s, ep, _, _, _, _) in &raw_tv {
            if *s >= 1 && !ep.contains('.') {
                if let Ok(n) = ep.parse::<i32>() {
                    season_eps.entry(*s).or_default().push(n);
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

        for (src_path, s, ep, ep_end, part_tag, ver_suffix, full_ext) in raw_tv {
            let (ep_fmt, end_suffix) = if let Some(&off) = offsets.get(&s) {
                if !ep.contains('.') {
                    let n = ep.parse::<i32>().unwrap_or(0) - off;
                    let end_s = ep_end
                        .map(|e2| format!("-E{:02}", (e2 - off).max(1)))
                        .unwrap_or_default();
                    (format!("{:02}", n), end_s)
                } else {
                    (fmt_episode(&ep), String::new())
                }
            } else {
                let end_s = ep_end.map(|e2| format!("-E{:02}", e2)).unwrap_or_default();
                (fmt_episode(&ep), end_s)
            };

            let dst_name = format!(
                "{} S{:02}E{}{}{}{}{}",
                base_title, s, ep_fmt, end_suffix, part_tag, ver_suffix, full_ext
            );
            let dst_path = target_parent_dir
                .join(&safe_folder)
                .join(format!("Season {:02}", s))
                .join(dst_name);
            items.push(RenameItem {
                src: src_path,
                dst: dst_path,
                kind: ItemKind::Main,
            });
        }
    }

    items.sort_by(|a, b| {
        let ka = if a.kind == ItemKind::Main { 0 } else { 1 };
        let kb = if b.kind == ItemKind::Main { 0 } else { 1 };
        (ka, a.dst.to_string_lossy().to_string()).cmp(&(kb, b.dst.to_string_lossy().to_string()))
    });

    let cols = find_item_collisions(&items);
    (items, cols)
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
