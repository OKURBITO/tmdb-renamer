use crate::config::{CategoryRule, CustomRules, MediaType, MediaTypePref, ScanMode, TmdbIdTagMode};
use crate::parser_rules::{
    apply_custom_text_rules, attach_episode_titles, attach_season_names, build_plan_items_with_opts,
    build_search_query_candidates, build_sequel_base_names, build_sequel_search_queries,
    clean_file_group_query, clean_query_name, detect_target_arc_season,
    dir_looks_like_single_movie, dir_looks_like_tv, extract_explicit_ids_from_target,
    extract_sxe_numbers, find_item_collisions, has_explicit_tv_marker, has_tv_batch_hint,
    infer_merged_folder_seasons, is_child_season_or_special_folder, is_extra_rel_with_custom,
    is_media_filename, is_video_filename, path_key, reconcile_tv_episodes_with_ctx,
    reconcile_with_episode_group, resolve_air_date_episodes_with_opts, score_sequel_candidate,
    sequel_title_precheck, sync_episode_metadata_names, validate_all_plans, BuildPlanOptions,
    FolderPlan, ItemKind, PlanStatus, ReconcileContext, RenameItem,
};
use crate::media_probe::probe_target_media;
use crate::tmdb_client::{
    score_and_rank_matches_with_aliases_and_hints, score_and_rank_matches_with_hints,
    MatchConfidence, TMDBClient, TMDBMatch,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Default)]
pub struct PlanExecConfig<'a> {
    pub archive_extras: bool,
    pub extras_root_dir: Option<&'a Path>,
    pub output_root_dir: Option<&'a Path>,
    pub enable_category_routing: bool,
    pub category_rules: &'a [CategoryRule],
    pub append_ep_title: bool,
    pub append_season_name: bool,
    pub custom_extra_dirs: &'a [String],
    pub id_tag_mode: TmdbIdTagMode,
    pub keep_version_tag: bool,
    pub ignore_metadata_files: bool,
    pub enable_media_probe: bool,
    pub custom_rules: Option<&'a CustomRules>,
}

pub fn resolve_category_subdir<'a>(m: &TMDBMatch, rules: &'a [CategoryRule]) -> Option<&'a str> {
    for r in rules {
        if r.subdir.trim().is_empty() {
            continue;
        }
        if !r.media_type.trim().is_empty()
            && !r.media_type.eq_ignore_ascii_case(m.media_type.as_str())
        {
            continue;
        }
        if !r.exclude_genres.is_empty()
            && r.exclude_genres.iter().any(|g| m.genre_ids.contains(g))
        {
            continue;
        }
        if !r.any_genres.is_empty() && !r.any_genres.iter().any(|g| m.genre_ids.contains(g)) {
            continue;
        }
        if !r.any_countries.is_empty() {
            let country_hit = r.any_countries.iter().any(|rc| {
                let ru = rc.trim().to_ascii_uppercase();
                m.origin_country.iter().any(|oc| oc.eq_ignore_ascii_case(&ru))
                    || match ru.as_str() {
                        "CN" | "TW" | "HK" => {
                            matches!(m.original_language.as_str(), "zh" | "cn" | "yue")
                        }
                        "JP" => m.original_language == "ja",
                        "KR" => m.original_language == "ko",
                        "US" | "GB" | "CA" | "AU" => m.original_language == "en",
                        "FR" => m.original_language == "fr",
                        "DE" => m.original_language == "de",
                        "ES" => m.original_language == "es",
                        _ => false,
                    }
            });
            if !country_hit {
                continue;
            }
        }
        return Some(r.subdir.trim());
    }
    None
}

impl<'a> PlanExecConfig<'a> {
    pub fn build_opts(&self, apply_continuous_offset: bool) -> BuildPlanOptions<'a> {
        BuildPlanOptions {
            archive_extras: self.archive_extras,
            extras_root_dir: self.extras_root_dir,
            apply_continuous_offset,
            custom_extra_dirs: self.custom_extra_dirs,
            id_tag_mode: self.id_tag_mode,
            keep_version_tag: self.keep_version_tag,
            ignore_metadata_files: self.ignore_metadata_files,
        }
    }

    pub fn resolve_target_parent(&self, default_parent: &Path, m: Option<&TMDBMatch>) -> PathBuf {
        let Some(out_root) = self.output_root_dir else {
            return default_parent.to_path_buf();
        };
        if out_root.as_os_str().is_empty() {
            return default_parent.to_path_buf();
        }
        if self.enable_category_routing {
            if let Some(mat) = m {
                if let Some(sub) = resolve_category_subdir(mat, self.category_rules) {
                    let mut p = out_root.to_path_buf();
                    for seg in sub.split(['/', '\\']) {
                        let t = seg.trim();
                        if !t.is_empty() {
                            p = p.join(t);
                        }
                    }
                    return p;
                }
            }
        }
        out_root.to_path_buf()
    }
}

#[derive(Debug, Clone, Default)]
pub struct FinalizeTvOpts {
    pub tmdb_id: i64,
    pub season_override: Option<i32>,
    pub has_folder_overrides: bool,
    pub append_ep_title: bool,
    pub append_season_name: bool,
    pub keep_version_tag: bool,
    pub query: String,
    pub folder_name: String,
    pub year_hint: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ScanTarget {
    pub src_dir: PathBuf,
    pub src_dirs: Vec<PathBuf>,
    pub src_files: Vec<PathBuf>,
    pub target_parent_dir: PathBuf,
    pub folder_name: String,
    pub query: String,
    pub query_candidates: Vec<String>,
    pub year_hint: Option<String>,
    pub guessed_type: MediaTypePref,
    pub strict_tv: bool,
}

pub fn should_reconcile_tv(items: &[RenameItem]) -> bool {
    let mut seasons = HashSet::new();
    let mut main_count = 0usize;
    for it in items {
        if it.kind == ItemKind::Main {
            main_count += 1;
            if let Some(bn) = it.dst.file_name().and_then(|s| s.to_str()) {
                if let Some((_, ep_num)) = extract_sxe_numbers(bn) {
                    if ep_num > 12 {
                        return true;
                    }
                }
            }
            if let Some(sf) = it
                .dst
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
            {
                if sf.starts_with("Season ") && sf != "Season 00" {
                    if sf != "Season 01" {
                        return true;
                    }
                    seasons.insert(sf.to_string());
                    if seasons.len() > 1 {
                        return true;
                    }
                }
            }
        }
    }
    main_count > 12
}

pub fn resolve_dir_guessed_type(dir: &Path, guessed_type: MediaTypePref) -> MediaTypePref {
    if guessed_type != MediaTypePref::Auto {
        return guessed_type;
    }
    let fname = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if dir_looks_like_tv(dir) || has_tv_batch_hint(fname) {
        MediaTypePref::Tv
    } else if dir_looks_like_single_movie(dir, fname) {
        MediaTypePref::Movie
    } else {
        guessed_type
    }
}

fn apply_tv_title_and_season_labels(
    client: &TMDBClient,
    items: &mut Vec<RenameItem>,
    collisions: &mut Vec<String>,
    tmdb_id: i64,
    append_ep_title: bool,
    append_season_name: bool,
    warns: &mut Vec<String>,
) {
    if append_ep_title {
        let old_items = std::mem::take(items);
        let (new_items, new_cols, w) = attach_episode_titles(
            old_items,
            |tid, s| client.get_season_episodes(tid, s),
            tmdb_id,
        );
        *items = new_items;
        *collisions = new_cols;
        if let Some(msg) = w {
            warns.push(msg);
        }
    }
    if append_season_name {
        let old_items = std::mem::take(items);
        let (new_items, new_cols, w) = attach_season_names(
            old_items,
            |tid| client.get_seasons_names(tid),
            tmdb_id,
        );
        *items = new_items;
        *collisions = new_cols;
        if let Some(msg) = w {
            warns.push(msg);
        }
    }
    if sync_episode_metadata_names(items) {
        *collisions = find_item_collisions(items);
    }
}

fn collect_plan_seasons_and_ep_count(items: &[RenameItem]) -> (BTreeSet<i32>, usize) {
    let mut seasons = BTreeSet::new();
    let mut ep_keys = HashSet::new();
    for it in items {
        if it.kind != ItemKind::Main {
            continue;
        }
        let Some(fname) = it.dst.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some((s_num, ep_num)) = extract_sxe_numbers(fname) {
            if s_num >= 1 {
                seasons.insert(s_num);
                if is_video_filename(fname) {
                    ep_keys.insert((s_num, ep_num));
                }
            }
        }
    }
    if ep_keys.is_empty() {
        for it in items {
            if it.kind == ItemKind::Main {
                if let Some(fname) = it.dst.file_name().and_then(|s| s.to_str()) {
                    if let Some((s_num, ep_num)) = extract_sxe_numbers(fname) {
                        if s_num >= 1 {
                            ep_keys.insert((s_num, ep_num));
                        }
                    }
                }
            }
        }
    }
    (seasons, ep_keys.len())
}

fn resolve_plan_air_dates(
    client: &TMDBClient,
    tmdb_id: i64,
    show_title: &str,
    items: &mut Vec<RenameItem>,
    tv_meta: Option<&crate::tmdb_client::TvMeta>,
    keep_version_tag: bool,
) {
    let mut seasons: Vec<i32> = tv_meta
        .map(|m| m.seasons.keys().copied().filter(|&s| s >= 0).collect())
        .unwrap_or_default();
    seasons.sort_unstable();
    seasons.reverse();
    if seasons.is_empty() {
        seasons.push(1);
    }
    let old_items = std::mem::take(items);
    let resolved = resolve_air_date_episodes_with_opts(
        old_items,
        show_title,
        &seasons,
        keep_version_tag,
        |s| client.get_season_episode_details(tmdb_id, s),
    );
    *items = resolved;
}

fn try_reconcile_with_episode_groups(
    client: &TMDBClient,
    tmdb_id: i64,
    items: &[RenameItem],
    tv_meta: Option<&crate::tmdb_client::TvMeta>,
) -> Option<Vec<RenameItem>> {
    let meta = tv_meta?;
    let mut out_of_range = 0usize;
    let mut total_s = 0usize;
    for it in items {
        if it.kind != ItemKind::Main {
            continue;
        }
        let bn = it.dst.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if let Some((s, ep)) = extract_sxe_numbers(bn) {
            if s >= 1 {
                total_s += 1;
                let max_ep = meta
                    .season_details
                    .get(&s)
                    .map(|d| d.episode_count as i32)
                    .unwrap_or(0);
                if !meta.seasons.contains_key(&s) || (max_ep > 0 && ep > max_ep) {
                    out_of_range += 1;
                }
            }
        }
    }
    if total_s == 0 || out_of_range == 0 {
        return None;
    }

    let mut groups = client.get_tv_episode_groups(tmdb_id).ok()?;
    if groups.is_empty() {
        return None;
    }
    // Prefer DVD (3), Absolute (2), TV (7), Digital (4), Story Arc (5)
    let prio = |t: i32| -> i32 {
        match t {
            3 => 0,
            2 => 1,
            7 => 2,
            4 => 3,
            5 => 4,
            _ => 5,
        }
    };
    groups.sort_by_key(|g| prio(g.group_type));

    for g in groups.into_iter().take(4) {
        if let Ok(entries) = client.get_episode_group_entries(&g.id) {
            if let Some(rewritten) = reconcile_with_episode_group(items, &entries) {
                return Some(rewritten);
            }
        }
    }
    None
}

pub fn finalize_tv_plan_items(
    client: &TMDBClient,
    items: &mut Vec<RenameItem>,
    collisions: &mut Vec<String>,
    opts: &FinalizeTvOpts,
) -> Option<String> {
    if opts.tmdb_id == 0 || items.is_empty() {
        return None;
    }
    let mut warns: Vec<String> = Vec::new();
    let tv_meta = client.get_tv_meta(opts.tmdb_id).ok();
    let show_base = tv_meta
        .as_ref()
        .map(|m| {
            let t = if !m.title.is_empty() {
                &m.title
            } else {
                &m.original_title
            };
            if m.year.is_empty() {
                t.to_string()
            } else {
                format!("{} ({})", t, m.year)
            }
        })
        .unwrap_or_else(|| opts.query.clone());
    resolve_plan_air_dates(
        client,
        opts.tmdb_id,
        &show_base,
        items,
        tv_meta.as_ref(),
        opts.keep_version_tag,
    );

    let (local_seasons, local_eps_cnt) = collect_plan_seasons_and_ep_count(items);
    let r_ctx = ReconcileContext {
        query: &opts.query,
        folder_name: &opts.folder_name,
        year_hint: opts.year_hint.as_deref(),
        tv_meta: tv_meta.as_ref(),
    };
    let arc_hit = tv_meta
        .as_ref()
        .and_then(|m| detect_target_arc_season(&r_ctx, &m.seasons, &local_seasons, local_eps_cnt))
        .is_some();

    if opts.season_override.is_none()
        && !opts.has_folder_overrides
        && (opts.append_ep_title || arc_hit || should_reconcile_tv(items))
    {
        let old_items = std::mem::take(items);
        let (new_items, new_cols, w) = reconcile_tv_episodes_with_ctx(
            old_items,
            |tid| client.get_seasons_names(tid),
            |tid, s| client.get_season_episodes(tid, s),
            opts.tmdb_id,
            &r_ctx,
        );
        *items = new_items;
        *collisions = new_cols;
        if let Some(msg) = w {
            warns.push(msg);
        }
    }
    if opts.season_override.is_none() && !opts.has_folder_overrides && !arc_hit {
        if let Some(grouped) =
            try_reconcile_with_episode_groups(client, opts.tmdb_id, items, tv_meta.as_ref())
        {
            *collisions = find_item_collisions(&grouped);
            *items = grouped;
        }
    }
    apply_tv_title_and_season_labels(
        client,
        items,
        collisions,
        opts.tmdb_id,
        opts.append_ep_title,
        opts.append_season_name,
        &mut warns,
    );
    if warns.is_empty() {
        None
    } else {
        Some(warns.join("；"))
    }
}

pub fn split_and_finalize_tv_plan(
    client: &TMDBClient,
    mut mp: FolderPlan,
    cfg: &PlanExecConfig<'_>,
    warnings: &mut Vec<String>,
) -> Vec<FolderPlan> {
    if mp.tmdb_id == 0 || mp.media_type != MediaType::Tv || mp.items.is_empty() {
        return vec![mp];
    }

    let tv_meta = client.get_tv_meta(mp.tmdb_id).ok();
    resolve_plan_air_dates(
        client,
        mp.tmdb_id,
        &mp.display_title,
        &mut mp.items,
        tv_meta.as_ref(),
        cfg.keep_version_tag,
    );
    let (local_seasons, local_eps_cnt) = collect_plan_seasons_and_ep_count(&mp.items);
    let r_ctx = ReconcileContext {
        query: &mp.query,
        folder_name: &mp.folder_name,
        year_hint: mp.year_hint.as_deref(),
        tv_meta: tv_meta.as_ref(),
    };
    let arc_season = tv_meta
        .as_ref()
        .and_then(|m| detect_target_arc_season(&r_ctx, &m.seasons, &local_seasons, local_eps_cnt));

    if arc_season.is_some() && mp.status.is_doubtful() {
        mp.status = PlanStatus::Ready;
    }

    if mp.season_override.is_none()
        && mp.folder_season_overrides.is_empty()
        && (cfg.append_ep_title || arc_season.is_some() || should_reconcile_tv(&mp.items))
    {
        let old_items = std::mem::take(&mut mp.items);
        let (new_items, new_cols, w) = reconcile_tv_episodes_with_ctx(
            old_items,
            |tid| client.get_seasons_names(tid),
            |tid, s| client.get_season_episodes(tid, s),
            mp.tmdb_id,
            &r_ctx,
        );
        mp.items = new_items;
        mp.collisions = new_cols;
        if let Some(msg) = w {
            warnings.push(format!("{}: {}", mp.display_title, msg));
        }
    }
    if mp.season_override.is_none() && mp.folder_season_overrides.is_empty() && arc_season.is_none()
    {
        if let Some(grouped) =
            try_reconcile_with_episode_groups(client, mp.tmdb_id, &mp.items, tv_meta.as_ref())
        {
            mp.collisions = find_item_collisions(&grouped);
            mp.items = grouped;
        }
    }

    let mut out_splits: Vec<FolderPlan> = Vec::new();

    // Detect remaining local Season >= 2 absent on primary TMDB show (standalone sequel TMDB entries)
    if mp.season_override.is_none() && mp.folder_season_overrides.is_empty() {
        if let Ok(meta) = client.get_tv_meta(mp.tmdb_id) {
            let tmdb_seasons: HashSet<i32> = meta.seasons.keys().copied().filter(|&k| k > 0).collect();
            if !tmdb_seasons.is_empty() {
                let mut item_season: Vec<Option<i32>> = vec![None; mp.items.len()];
                let mut unmatched: BTreeMap<i32, Vec<(usize, i32)>> = BTreeMap::new();

                for (idx, it) in mp.items.iter().enumerate() {
                    if it.kind == ItemKind::Main {
                        if let Some(bn) = it.dst.file_name().and_then(|s| s.to_str()) {
                            if let Some((sn, epn)) = extract_sxe_numbers(bn) {
                                item_season[idx] = Some(sn);
                                if sn >= 2 && !tmdb_seasons.contains(&sn) {
                                    unmatched.entry(sn).or_default().push((idx, epn));
                                }
                            }
                        }
                    }
                }

                if !unmatched.is_empty() {
                    let base_names = build_sequel_base_names(&[
                        mp.query.as_str(),
                        mp.display_title.as_str(),
                        meta.title.as_str(),
                        meta.original_title.as_str(),
                    ]);
                    let mut used_ids: HashSet<i64> = HashSet::from([mp.tmdb_id]);
                    let mut min_year: Option<i32> = meta.year.trim().parse::<i32>().ok();
                    let mut won_splits: Vec<(i32, TMDBMatch, Vec<usize>)> = Vec::new();

                    for (s_num, pairs) in unmatched {
                        let mut ep_set = BTreeSet::new();
                        let mut idxs = Vec::new();
                        for (i, e) in pairs {
                            idxs.push(i);
                            if e > 0 {
                                ep_set.insert(e);
                            }
                        }
                        let local_eps: Vec<i32> = ep_set.into_iter().collect();
                        if local_eps.is_empty() {
                            continue;
                        }

                        let queries = build_sequel_search_queries(&base_names, s_num);
                        let mut best_cand: Option<(i32, TMDBMatch)> = None;
                        let mut checked_ids: HashSet<i64> = HashSet::new();

                        for q in queries {
                            let Ok(results) = client.search(&q, MediaTypePref::Tv, None) else {
                                continue;
                            };

                            for cand in results {
                                if used_ids.contains(&cand.tmdb_id)
                                    || !checked_ids.insert(cand.tmdb_id)
                                {
                                    continue;
                                }
                                if sequel_title_precheck(&cand, &base_names, s_num, min_year).is_none()
                                {
                                    continue;
                                }
                                if let Ok(s1_eps) = client.get_season_episodes(cand.tmdb_id, 1) {
                                    if let Some(sc) = score_sequel_candidate(
                                        &cand,
                                        &s1_eps,
                                        &base_names,
                                        s_num,
                                        &local_eps,
                                        min_year,
                                    ) {
                                        if best_cand.as_ref().map(|(bs, _)| sc > *bs).unwrap_or(true) {
                                            best_cand = Some((sc, cand));
                                        }
                                    }
                                }
                            }
                            if best_cand.as_ref().map(|(bs, _)| *bs >= 170).unwrap_or(false) {
                                break;
                            }
                        }

                        if let Some((_, win)) = best_cand {
                            used_ids.insert(win.tmdb_id);
                            if let Ok(cy) = win.year.trim().parse::<i32>() {
                                min_year = Some(cy);
                            }
                            won_splits.push((s_num, win, idxs));
                        }
                    }

                    if !won_splits.is_empty() {
                        let mut removed_src_keys: HashSet<String> = HashSet::new();
                        let mut split_sub_keys: HashSet<String> = HashSet::new();
                        let mut all_used_subdirs = mp.src_files.is_empty();

                        let candidate_subdirs: Vec<PathBuf> = if mp.src_dirs.len() > 1 {
                            mp.src_dirs.clone()
                        } else {
                            fs::read_dir(&mp.src_dir)
                                .ok()
                                .into_iter()
                                .flatten()
                                .flatten()
                                .map(|e| e.path())
                                .filter(|p| {
                                    p.is_dir()
                                        && !p
                                            .file_name()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("")
                                            .starts_with('.')
                                })
                                .collect()
                        };

                        let build_opts = cfg.build_opts(false);
                        for (s_num, win, idxs) in won_splits {
                            let s_srcs: Vec<PathBuf> =
                                idxs.iter().map(|&i| mp.items[i].src.clone()).collect();
                            let dedicated_sub = candidate_subdirs.iter().find(|sd| {
                                s_srcs.iter().all(|p| p.starts_with(sd))
                                    && mp.items.iter().enumerate().all(|(j, it)| {
                                        !it.src.starts_with(sd)
                                            || item_season[j].map(|sn| sn == s_num).unwrap_or(true)
                                    })
                            });

                            let mut seq_plan = if let Some(sd) = dedicated_sub {
                                let sd_key = path_key(sd);
                                split_sub_keys.insert(sd_key);
                                for it in &mp.items {
                                    if it.src.starts_with(sd) {
                                        removed_src_keys.insert(path_key(&it.src));
                                    }
                                }
                                let sd_name = sd.file_name().and_then(|s| s.to_str()).unwrap_or("");
                                FolderPlan {
                                    src_dir: sd.clone(),
                                    src_dirs: vec![sd.clone()],
                                    src_files: Vec::new(),
                                    target_parent_dir: mp.target_parent_dir.clone(),
                                    folder_name: format!("{} / {}", mp.folder_name, sd_name),
                                    query: win.title.clone(),
                                    year_hint: if win.year.is_empty() {
                                        None
                                    } else {
                                        Some(win.year.clone())
                                    },
                                    media_type: MediaType::Tv,
                                    display_title: win.display_name(),
                                    tmdb_id: win.tmdb_id,
                                    season_override: Some(1),
                                    folder_season_overrides: BTreeMap::new(),
                                    items: Vec::new(),
                                    collisions: Vec::new(),
                                    status: PlanStatus::default(),
                                    executed: false,
                                }
                            } else {
                                all_used_subdirs = false;
                                for p in &s_srcs {
                                    removed_src_keys.insert(path_key(p));
                                }
                                FolderPlan {
                                    src_dir: mp.src_dir.clone(),
                                    src_dirs: Vec::new(),
                                    src_files: s_srcs,
                                    target_parent_dir: mp.target_parent_dir.clone(),
                                    folder_name: format!("{} [S{:02}]", mp.folder_name, s_num),
                                    query: win.title.clone(),
                                    year_hint: if win.year.is_empty() {
                                        None
                                    } else {
                                        Some(win.year.clone())
                                    },
                                    media_type: MediaType::Tv,
                                    display_title: win.display_name(),
                                    tmdb_id: win.tmdb_id,
                                    season_override: Some(1),
                                    folder_season_overrides: BTreeMap::new(),
                                    items: Vec::new(),
                                    collisions: Vec::new(),
                                    status: PlanStatus::default(),
                                    executed: false,
                                }
                            };

                            let (mut si, mut scols) =
                                build_plan_items_with_opts(&seq_plan, &build_opts);
                            let fin_opts = FinalizeTvOpts {
                                tmdb_id: seq_plan.tmdb_id,
                                season_override: seq_plan.season_override,
                                has_folder_overrides: false,
                                append_ep_title: cfg.append_ep_title,
                                append_season_name: cfg.append_season_name,
                                keep_version_tag: cfg.keep_version_tag,
                                query: seq_plan.query.clone(),
                                folder_name: seq_plan.folder_name.clone(),
                                year_hint: seq_plan.year_hint.clone(),
                            };
                            if let Some(w) =
                                finalize_tv_plan_items(client, &mut si, &mut scols, &fin_opts)
                            {
                                warnings.push(format!("{}: {}", seq_plan.display_title, w));
                            }
                            seq_plan.status = PlanStatus::from_counts(
                                scols.len(),
                                si.is_empty(),
                                PlanStatus::ReadyIndependentSequel,
                            );
                            seq_plan.items = si;
                            seq_plan.collisions = scols;
                            out_splits.push(seq_plan);
                        }

                        mp.items
                            .retain(|it| !removed_src_keys.contains(&path_key(&it.src)));
                        mp.collisions = find_item_collisions(&mp.items);

                        let has_loose_root_media = fs::read_dir(&mp.src_dir)
                            .ok()
                            .into_iter()
                            .flatten()
                            .flatten()
                            .any(|e| {
                                let p = e.path();
                                let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                                p.is_file() && !n.starts_with('.') && is_media_filename(n)
                            });

                        if all_used_subdirs && !has_loose_root_media {
                            if mp.src_dirs.len() > 1 {
                                mp.src_dirs
                                    .retain(|d| !split_sub_keys.contains(&path_key(d)));
                                if let Some(first) = mp.src_dirs.first() {
                                    mp.src_dir = first.clone();
                                }
                            } else {
                                let rem_dirs: Vec<PathBuf> = candidate_subdirs
                                    .into_iter()
                                    .filter(|d| !split_sub_keys.contains(&path_key(d)))
                                    .collect();
                                if !rem_dirs.is_empty() {
                                    mp.src_dirs = rem_dirs;
                                }
                            }
                        } else {
                            mp.src_dirs.clear();
                            mp.src_files = mp.items.iter().map(|it| it.src.clone()).collect();
                        }
                    }
                }
            }
        }
    }

    if !mp.items.is_empty() {
        let mut label_warns = Vec::new();
        apply_tv_title_and_season_labels(
            client,
            &mut mp.items,
            &mut mp.collisions,
            mp.tmdb_id,
            cfg.append_ep_title,
            cfg.append_season_name,
            &mut label_warns,
        );
        for msg in label_warns {
            warnings.push(format!("{}: {}", mp.display_title, msg));
        }
        if !mp.collisions.is_empty() {
            mp.status = PlanStatus::Collision(mp.collisions.len());
        } else if mp.status.is_no_media_files() {
            mp.status = PlanStatus::Ready;
        }
    }

    let mut res = Vec::new();
    if !mp.items.is_empty() || out_splits.is_empty() {
        res.push(mp);
    }
    res.extend(out_splits);
    res
}

#[allow(clippy::too_many_arguments)]
fn make_scan_target(
    src_dir: PathBuf,
    src_dirs: Vec<PathBuf>,
    src_files: Vec<PathBuf>,
    target_parent_dir: PathBuf,
    folder_name: String,
    raw_for_candidates: &str,
    query: String,
    year_hint: Option<String>,
    guessed_type: MediaTypePref,
    strict_tv: bool,
) -> ScanTarget {
    let query_candidates = build_search_query_candidates(raw_for_candidates, &query);
    ScanTarget {
        src_dir,
        src_dirs,
        src_files,
        target_parent_dir,
        folder_name,
        query,
        query_candidates,
        year_hint,
        guessed_type,
        strict_tv,
    }
}

pub fn collect_scan_targets(
    media_dir: &Path,
    mode: ScanMode,
    custom_extra_dirs: &[String],
) -> (Vec<ScanTarget>, bool) {
    collect_scan_targets_with_rules(media_dir, mode, custom_extra_dirs, &CustomRules::default())
}

pub fn collect_scan_targets_with_rules(
    media_dir: &Path,
    mode: ScanMode,
    custom_extra_dirs: &[String],
    custom_rules: &CustomRules,
) -> (Vec<ScanTarget>, bool) {
    let mut targets: Vec<ScanTarget> = Vec::new();
    let mut auto_single_loose_candidate = false;

    match mode {
        ScanMode::Single => {
            let fname = media_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let pre = apply_custom_text_rules(&fname, custom_rules);
            let (query, year_hint, raw_type) = clean_query_name(&pre);
            let guessed_type = resolve_dir_guessed_type(media_dir, raw_type);
            let strict_tv = guessed_type == MediaTypePref::Tv && has_explicit_tv_marker(&fname);
            let parent_dir = media_dir.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
            targets.push(make_scan_target(
                media_dir.to_path_buf(),
                vec![media_dir.to_path_buf()],
                Vec::new(),
                parent_dir,
                fname.clone(),
                &pre,
                query,
                year_hint,
                guessed_type,
                strict_tv,
            ));
        }
        ScanMode::Batch => {
            let mut dirs = Vec::new();
            if let Ok(rd) = fs::read_dir(media_dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        dirs.push(p);
                    }
                }
            }
            dirs.sort();
            for d in dirs {
                let fname = d
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if fname.starts_with('.') {
                    continue;
                }
                let pre = apply_custom_text_rules(&fname, custom_rules);
                let (query, year_hint, raw_type) = clean_query_name(&pre);
                let guessed_type = resolve_dir_guessed_type(&d, raw_type);
                let strict_tv = guessed_type == MediaTypePref::Tv && has_explicit_tv_marker(&fname);
                targets.push(make_scan_target(
                    d.clone(),
                    vec![d],
                    Vec::new(),
                    media_dir.to_path_buf(),
                    fname.clone(),
                    &pre,
                    query,
                    year_hint,
                    guessed_type,
                    strict_tv,
                ));
            }
        }
        ScanMode::Auto => {
            let mut raw_dirs = Vec::new();
            let mut loose_media: Vec<PathBuf> = Vec::new();
            if let Ok(rd) = fs::read_dir(media_dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if name.starts_with('.') {
                        continue;
                    }
                    if p.is_dir() {
                        if !is_extra_rel_with_custom(
                            &[name.to_string(), "x".to_string()],
                            custom_extra_dirs,
                        ) {
                            raw_dirs.push(p);
                        }
                    } else if p.is_file() && is_media_filename(name) {
                        loose_media.push(p);
                    }
                }
            }
            raw_dirs.sort();
            loose_media.sort();

            let parent_name = media_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let mut season_dirs = Vec::new();
            let mut work_dirs = Vec::new();
            for d in raw_dirs {
                let d_name = d.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if is_child_season_or_special_folder(d_name, parent_name) {
                    season_dirs.push(d);
                } else {
                    work_dirs.push(d);
                }
            }

            if work_dirs.is_empty() && loose_media.is_empty() {
                let fname = media_dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let pre = apply_custom_text_rules(&fname, custom_rules);
                let (query, year_hint, raw_type) = clean_query_name(&pre);
                let guessed_type = resolve_dir_guessed_type(media_dir, raw_type);
                let strict_tv = guessed_type == MediaTypePref::Tv && has_explicit_tv_marker(&fname);
                let parent_dir = media_dir.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
                targets.push(make_scan_target(
                    media_dir.to_path_buf(),
                    vec![media_dir.to_path_buf()],
                    Vec::new(),
                    parent_dir,
                    fname.clone(),
                    &pre,
                    query,
                    year_hint,
                    guessed_type,
                    strict_tv,
                ));
            } else {
                for d in &work_dirs {
                    let fname = d
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    let pre = apply_custom_text_rules(&fname, custom_rules);
                    let (query, year_hint, raw_type) = clean_query_name(&pre);
                    let guessed_type = resolve_dir_guessed_type(d, raw_type);
                    let strict_tv = guessed_type == MediaTypePref::Tv && has_explicit_tv_marker(&fname);
                    targets.push(make_scan_target(
                        d.clone(),
                        vec![d.clone()],
                        Vec::new(),
                        media_dir.to_path_buf(),
                        fname.clone(),
                        &pre,
                        query,
                        year_hint,
                        guessed_type,
                        strict_tv,
                    ));
                }
                let has_season_dirs = !season_dirs.is_empty();
                if has_season_dirs {
                    let fname = media_dir
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    let pre = apply_custom_text_rules(&fname, custom_rules);
                    let (query, year_hint, raw_type) = clean_query_name(&pre);
                    let guessed_type = if raw_type == MediaTypePref::Auto {
                        MediaTypePref::Tv
                    } else {
                        raw_type
                    };
                    targets.push(make_scan_target(
                        media_dir.to_path_buf(),
                        season_dirs,
                        Vec::new(),
                        media_dir.to_path_buf(),
                        fname.clone(),
                        &pre,
                        query,
                        year_hint,
                        guessed_type,
                        true,
                    ));
                }
                if !loose_media.is_empty() {
                    struct LooseGroup {
                        query: String,
                        year: Option<String>,
                        guessed_type: MediaTypePref,
                        strict_tv: bool,
                        rep_fn: String,
                        files: Vec<PathBuf>,
                    }
                    let mut loose_groups: BTreeMap<String, LooseGroup> = BTreeMap::new();
                    for fp in loose_media {
                        let fn_s = fp.file_name().and_then(|s| s.to_str()).unwrap_or("");
                        let pre_fn = apply_custom_text_rules(fn_s, custom_rules);
                        let (q, yr, g) = clean_file_group_query(&pre_fn);
                        let is_strict = g == MediaTypePref::Tv && has_explicit_tv_marker(fn_s);
                        let gk = format!("{}|{}", q.to_lowercase(), yr.as_deref().unwrap_or(""));
                        let entry = loose_groups.entry(gk).or_insert_with(|| LooseGroup {
                            query: q,
                            year: yr,
                            guessed_type: g,
                            strict_tv: is_strict,
                            rep_fn: pre_fn,
                            files: Vec::new(),
                        });
                        if entry.guessed_type == MediaTypePref::Auto && g != MediaTypePref::Auto {
                            entry.guessed_type = g;
                        }
                        if is_strict {
                            entry.strict_tv = true;
                        }
                        entry.files.push(fp);
                    }
                    if work_dirs.is_empty() && !has_season_dirs && loose_groups.len() == 1 {
                        auto_single_loose_candidate = true;
                    }
                    for (_k, lg) in loose_groups {
                        targets.push(make_scan_target(
                            media_dir.to_path_buf(),
                            Vec::new(),
                            lg.files,
                            media_dir.to_path_buf(),
                            lg.query.clone(),
                            &lg.rep_fn,
                            lg.query,
                            lg.year,
                            lg.guessed_type,
                            lg.strict_tv,
                        ));
                    }
                }
            }
        }
    }

    (targets, auto_single_loose_candidate)
}

#[allow(clippy::too_many_arguments)]
pub fn merge_and_lift_tv_plans<FS, FE>(
    plans: Vec<FolderPlan>,
    media_dir: &Path,
    mode: ScanMode,
    total_targets: usize,
    auto_single_loose_candidate: bool,
    cfg: &PlanExecConfig<'_>,
    mut seasons_fetcher: FS,
    mut season_fetcher: FE,
) -> Vec<FolderPlan>
where
    FS: FnMut(i64) -> Result<HashMap<i32, String>, String>,
    FE: FnMut(i64, i32) -> Result<HashMap<i32, String>, String>,
{
    let mut merged_plans: Vec<FolderPlan> = Vec::new();
    let mut tv_groups: HashMap<i64, Vec<FolderPlan>> = HashMap::new();
    let mut tv_order: Vec<i64> = Vec::new();
    for fp in plans {
        if fp.tmdb_id != 0 && fp.media_type == MediaType::Tv {
            if !tv_groups.contains_key(&fp.tmdb_id) {
                tv_order.push(fp.tmdb_id);
            }
            tv_groups.entry(fp.tmdb_id).or_default().push(fp);
        } else {
            merged_plans.push(fp);
        }
    }

    let build_opts_tv = cfg.build_opts(false);

    for tid in tv_order {
        let mut grp = tv_groups.remove(&tid).unwrap_or_default();
        if grp.len() == 1 {
            merged_plans.push(grp.into_iter().next().unwrap());
            continue;
        }
        if let Ok(s_names) = seasons_fetcher(tid) {
            let mut keep_for_merge = Vec::new();
            for p in grp {
                let (ls, lc) = collect_plan_seasons_and_ep_count(&p.items);
                let r_ctx = ReconcileContext {
                    query: &p.query,
                    folder_name: &p.folder_name,
                    year_hint: p.year_hint.as_deref(),
                    tv_meta: None,
                };
                if detect_target_arc_season(&r_ctx, &s_names, &ls, lc).is_some() {
                    merged_plans.push(p);
                } else {
                    keep_for_merge.push(p);
                }
            }
            grp = keep_for_merge;
            if grp.is_empty() {
                continue;
            }
            if grp.len() == 1 {
                merged_plans.push(grp.into_iter().next().unwrap());
                continue;
            }
        }
        let first = &grp[0];
        let mut grp_src_dirs: Vec<PathBuf> = Vec::new();
        let mut grp_src_files: Vec<PathBuf> = Vec::new();
        for g in &grp {
            if !g.src_files.is_empty() {
                grp_src_files.extend(g.src_files.iter().cloned());
            }
            for sd in &g.src_dirs {
                if !grp_src_dirs.contains(sd) {
                    grp_src_dirs.push(sd.clone());
                }
            }
        }
        let primary_src = grp_src_dirs
            .first()
            .cloned()
            .unwrap_or_else(|| first.src_dir.clone());
        let parent_dir = first.target_parent_dir.clone();
        let joined_name = grp
            .iter()
            .map(|g| g.folder_name.as_str())
            .collect::<Vec<_>>()
            .join(" + ");
        let mut merged = FolderPlan {
            src_dir: primary_src,
            src_dirs: grp_src_dirs,
            src_files: grp_src_files,
            target_parent_dir: parent_dir,
            folder_name: joined_name,
            query: first.query.clone(),
            year_hint: first.year_hint.clone(),
            media_type: MediaType::Tv,
            display_title: first.display_title.clone(),
            tmdb_id: tid,
            season_override: None,
            folder_season_overrides: BTreeMap::new(),
            items: Vec::new(),
            collisions: Vec::new(),
            status: PlanStatus::default(),
            executed: false,
        };
        let (mut items, mut cols) = build_plan_items_with_opts(&merged, &build_opts_tv);

        // Auto-resolve Season numbers when distinct-episode-count subfolders collide in Season 01
        if !cols.is_empty() && merged.src_files.is_empty() && merged.src_dirs.len() >= 2 {
            if let Ok(s_names) = seasons_fetcher(tid) {
                let mut s_counts = BTreeMap::new();
                for &ts in s_names.keys() {
                    if ts > 0 {
                        if let Ok(ep_m) = season_fetcher(tid, ts) {
                            s_counts.insert(ts, ep_m.len());
                        }
                    }
                }
                if let Some(inferred) =
                    infer_merged_folder_seasons(&merged.src_dirs, &s_counts, cfg.custom_extra_dirs)
                {
                    merged.folder_season_overrides = inferred;
                    let (ni, nc) = build_plan_items_with_opts(&merged, &build_opts_tv);
                    items = ni;
                    cols = nc;
                }
            }
        }

        merged.status = PlanStatus::from_counts(
            cols.len(),
            items.is_empty(),
            PlanStatus::ReadyMergedSeasons,
        );
        merged.items = items;
        merged.collisions = cols;
        merged_plans.push(merged);
    }

    if ((mode == ScanMode::Batch && total_targets > 1)
        || (mode == ScanMode::Auto && (total_targets > 1 || auto_single_loose_candidate)))
        && merged_plans.len() == 1
        && merged_plans[0].tmdb_id != 0
        && (merged_plans[0].src_dir != media_dir || auto_single_loose_candidate)
    {
        let only = &mut merged_plans[0];
        let all_subfolders_covered =
            only.src_files.is_empty() && only.src_dirs.len() == total_targets;
        if all_subfolders_covered || auto_single_loose_candidate {
            if cfg.output_root_dir.is_none_or(|p| p.as_os_str().is_empty()) {
                let lifted_parent = media_dir
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();
                only.target_parent_dir = lifted_parent;
            }
            only.folder_name = media_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();

            // Preserve per-subfolder `folder_season_overrides` when lifting merged distinct-season folders!
            if only.folder_season_overrides.is_empty() {
                only.src_dir = media_dir.to_path_buf();
                only.src_dirs = vec![media_dir.to_path_buf()];
                only.src_files.clear();
            } else if let Ok(rd) = fs::read_dir(media_dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                        if !name.starts_with('.')
                            && is_extra_rel_with_custom(
                                &[name.to_string(), "x".to_string()],
                                cfg.custom_extra_dirs,
                            )
                            && !only.src_dirs.contains(&p)
                        {
                            only.src_dirs.push(p);
                        }
                    }
                }
            }

            let build_opts_lift = cfg.build_opts(only.media_type != MediaType::Tv);
            let (lifted_items, lifted_cols) =
                build_plan_items_with_opts(only, &build_opts_lift);
            only.items = lifted_items;
            only.collisions = lifted_cols;
            only.status = PlanStatus::from_counts(
                only.collisions.len(),
                only.items.is_empty(),
                if all_subfolders_covered {
                    PlanStatus::ReadyMergedSeasons
                } else {
                    PlanStatus::Ready
                },
            );
        }
    }

    merged_plans
}

pub fn lookup_forced_tmdb(
    rules: &CustomRules,
    folder_name: &str,
    query: &str,
    cands: &[String],
) -> Option<(MediaType, i64)> {
    if rules.force_tmdb_map.is_empty() {
        return None;
    }
    let folder_l = folder_name.trim().to_ascii_lowercase();
    let query_l = query.trim().to_ascii_lowercase();
    for (pat, target) in &rules.force_tmdb_map {
        let pk = pat.trim().to_ascii_lowercase();
        if pk.is_empty() {
            continue;
        }
        if pk == folder_l || pk == query_l || cands.iter().any(|c| c.trim().eq_ignore_ascii_case(&pk))
        {
            if let Some(hit) = target.resolve() {
                return Some(hit);
            }
        }
    }
    let mut keys: Vec<(&String, &crate::config::ForceTmdbTarget)> =
        rules.force_tmdb_map.iter().collect();
    keys.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    for (pat, target) in keys {
        let pk = pat.trim().to_ascii_lowercase();
        if pk.chars().count() < 2 {
            continue;
        }
        if folder_l.contains(&pk) || query_l.contains(&pk) {
            if let Some(hit) = target.resolve() {
                return Some(hit);
            }
        }
    }
    None
}

fn rank_with_alias_fallback(
    client: &TMDBClient,
    matches: &mut [TMDBMatch],
    cands: &[String],
    year_hint: Option<&str>,
    preferred_type: Option<MediaType>,
    audio_langs: &[String],
) -> MatchConfidence {
    let (conf, need_alias_disambig) =
        score_and_rank_matches_with_hints(matches, cands, year_hint, preferred_type, audio_langs);
    if !need_alias_disambig || matches.is_empty() {
        return conf;
    }
    let mut aliases: HashMap<(MediaType, i64), Vec<String>> = HashMap::new();
    for m in matches.iter().take(3) {
        let fetched = client.fetch_candidate_aliases(m.tmdb_id, m.media_type);
        if !fetched.is_empty() {
            aliases.insert((m.media_type, m.tmdb_id), fetched);
        }
    }
    if aliases.is_empty() {
        return conf;
    }
    score_and_rank_matches_with_aliases_and_hints(
        matches,
        cands,
        year_hint,
        preferred_type,
        &aliases,
        audio_langs,
    )
}

fn looks_like_opaque_filename_query(q: &str) -> bool {
    let t = q.trim();
    if t.chars().count() < 2 {
        return true;
    }
    if t.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    // Opaque hex/hash/camera-style stems like "a1b2c3d4e5f6" or "VID_20240101"
    if t.len() >= 8
        && t.chars().all(|c| c.is_ascii_hexdigit())
        && t.chars().any(|c| c.is_ascii_digit())
    {
        return true;
    }
    false
}

fn process_scan_target(
    client: &TMDBClient,
    tgt: ScanTarget,
    mtype_pref: MediaTypePref,
    cfg: &PlanExecConfig<'_>,
) -> FolderPlan {
    let probe = if cfg.enable_media_probe {
        probe_target_media(&tgt.src_dirs, &tgt.src_files, cfg.custom_extra_dirs)
    } else {
        None
    };

    let mut qtype = if mtype_pref == MediaTypePref::Auto {
        tgt.guessed_type
    } else {
        mtype_pref
    };
    // Single-file feature-length video (>= 75 min) with no TV markers -> gently prefer Movie
    if mtype_pref == MediaTypePref::Auto && qtype == MediaTypePref::Auto && !tgt.strict_tv {
        if let Some(ref p) = probe {
            if p.video_file_count == 1 && p.duration_secs.is_some_and(|d| d >= 4500.0) {
                qtype = MediaTypePref::Movie;
            }
        }
    }
    let preferred_type = match qtype {
        MediaTypePref::Tv => Some(MediaType::Tv),
        MediaTypePref::Movie => Some(MediaType::Movie),
        MediaTypePref::Auto => None,
    };

    let mut effective_cands: Vec<String> = if tgt.query_candidates.is_empty() {
        vec![tgt.query.clone()]
    } else {
        tgt.query_candidates.clone()
    };
    if let Some(ref p) = probe {
        if let Some(ref emb_title) = p.title {
            let dup = effective_cands
                .iter()
                .any(|c| c.eq_ignore_ascii_case(emb_title));
            if !dup {
                if looks_like_opaque_filename_query(&tgt.query) {
                    effective_cands.insert(0, emb_title.clone());
                } else {
                    effective_cands.push(emb_title.clone());
                }
            }
        }
    }
    let cands: &[String] = &effective_cands;
    let effective_year_hint: Option<String> = tgt
        .year_hint
        .clone()
        .or_else(|| probe.as_ref().and_then(|p| p.year.clone()));
    let audio_langs: &[String] = probe
        .as_ref()
        .map(|p| p.audio_languages.as_slice())
        .unwrap_or(&[]);

    let search_res = (|| -> Result<(Vec<TMDBMatch>, MatchConfidence), String> {
        let strict_tv = mtype_pref == MediaTypePref::Tv
            || (mtype_pref == MediaTypePref::Auto && tgt.strict_tv);

        // Pass 0a: Custom local force_tmdb_map rules override fuzzy search
        if let Some((fmt, tid)) = cfg
            .custom_rules
            .and_then(|r| lookup_forced_tmdb(r, &tgt.folder_name, &tgt.query, cands))
        {
            let hit = match fmt {
                MediaType::Movie => client.get_movie_by_id(tid)?,
                MediaType::Tv => client.get_tv_by_id(tid)?,
            };
            if let Some(mat) = hit {
                return Ok((vec![mat], MatchConfidence::High));
            }
        }

        // Pass 0b: Strong explicit ID direct lookup ([tmdbid=123], {tmdb-123}, IMDb tt1234567, .nfo, or container tags)
        let mut explicit =
            extract_explicit_ids_from_target(&tgt.src_dirs, &tgt.src_files, &tgt.folder_name);
        if let Some(ref p) = probe {
            if explicit.tmdb_id.is_none() {
                explicit.tmdb_id = p.tmdb_id;
                if explicit.tmdb_type_hint.is_none() {
                    explicit.tmdb_type_hint = p.tmdb_type_hint;
                }
            }
            if explicit.imdb_id.is_none() {
                explicit.imdb_id = p.imdb_id.clone();
            }
        }
        if let Some(tid) = explicit.tmdb_id {
            let try_order: Vec<MediaType> = match preferred_type {
                Some(pt) => {
                    if strict_tv || mtype_pref != MediaTypePref::Auto {
                        vec![pt]
                    } else {
                        vec![
                            pt,
                            if pt == MediaType::Tv {
                                MediaType::Movie
                            } else {
                                MediaType::Tv
                            },
                        ]
                    }
                }
                None => match explicit.tmdb_type_hint {
                    Some(MediaType::Movie) => vec![MediaType::Movie, MediaType::Tv],
                    Some(MediaType::Tv) => vec![MediaType::Tv, MediaType::Movie],
                    None if tgt.guessed_type == MediaTypePref::Movie => {
                        vec![MediaType::Movie, MediaType::Tv]
                    }
                    None => vec![MediaType::Tv, MediaType::Movie],
                },
            };
            for mt in try_order {
                let hit = match mt {
                    MediaType::Movie => client.get_movie_by_id(tid)?,
                    MediaType::Tv => client.get_tv_by_id(tid)?,
                };
                if let Some(mat) = hit {
                    return Ok((vec![mat], MatchConfidence::High));
                }
            }
        }
        if let Some(ref imdb_id) = explicit.imdb_id {
            let mut found = client.find_by_imdb_id(imdb_id)?;
            let pref = preferred_type.or(explicit.tmdb_type_hint);
            if let Some(pt) = pref {
                found.sort_by_key(|m| if m.media_type == pt { 0 } else { 1 });
                if mtype_pref != MediaTypePref::Auto || strict_tv {
                    found.retain(|m| m.media_type == pt);
                }
            }
            if !found.is_empty() {
                return Ok((found, MatchConfidence::High));
            }
        }

        // Pass 1: try all query candidates with preferred type and year_hint
        for cq in cands {
            let mut m = client.search(cq, qtype, effective_year_hint.as_deref())?;
            if !m.is_empty() {
                let conf = rank_with_alias_fallback(
                    client,
                    &mut m,
                    cands,
                    effective_year_hint.as_deref(),
                    preferred_type,
                    audio_langs,
                );
                return Ok((m, conf));
            }
        }
        // Pass 2: if year_hint was set and Pass 1 missed, retry all candidates without year restriction
        if effective_year_hint.is_some() {
            for cq in cands {
                let mut m = client.search(cq, qtype, None)?;
                if !m.is_empty() {
                    let conf = rank_with_alias_fallback(
                        client,
                        &mut m,
                        cands,
                        effective_year_hint.as_deref(),
                        preferred_type,
                        audio_langs,
                    );
                    return Ok((m, conf));
                }
            }
        }
        // Pass 3: fall back to Auto (multi) only when not locked to strict TV
        if qtype != MediaTypePref::Auto && !strict_tv {
            for cq in cands {
                let mut m =
                    client.search(cq, MediaTypePref::Auto, effective_year_hint.as_deref())?;
                if m.is_empty() && effective_year_hint.is_some() {
                    m = client.search(cq, MediaTypePref::Auto, None)?;
                }
                if !m.is_empty() {
                    let conf = rank_with_alias_fallback(
                        client,
                        &mut m,
                        cands,
                        effective_year_hint.as_deref(),
                        preferred_type,
                        audio_langs,
                    );
                    return Ok((m, conf));
                }
            }
        }
        Ok((Vec::new(), MatchConfidence::Low))
    })();

    match search_res {
        Err(ex) => FolderPlan {
            src_dir: tgt.src_dir,
            src_dirs: tgt.src_dirs,
            src_files: tgt.src_files,
            target_parent_dir: tgt.target_parent_dir,
            folder_name: tgt.folder_name.clone(),
            query: tgt.query,
            year_hint: tgt.year_hint,
            media_type: MediaType::Tv,
            display_title: tgt.folder_name,
            tmdb_id: 0,
            season_override: None,
            folder_season_overrides: BTreeMap::new(),
            items: Vec::new(),
            collisions: Vec::new(),
            status: PlanStatus::RequestError(ex),
            executed: false,
        },
        Ok((matches, conf)) if !matches.is_empty() => {
            let best = &matches[0];
            let display = best.display_name();
            let resolved_parent = cfg.resolve_target_parent(&tgt.target_parent_dir, Some(best));
            let mut fp = FolderPlan {
                src_dir: tgt.src_dir,
                src_dirs: tgt.src_dirs,
                src_files: tgt.src_files,
                target_parent_dir: resolved_parent,
                folder_name: tgt.folder_name,
                query: tgt.query,
                year_hint: tgt.year_hint,
                media_type: best.media_type,
                display_title: display,
                tmdb_id: best.tmdb_id,
                season_override: None,
                folder_season_overrides: BTreeMap::new(),
                items: Vec::new(),
                collisions: Vec::new(),
                status: PlanStatus::default(),
                executed: false,
            };
            let build_opts = cfg.build_opts(best.media_type != MediaType::Tv || best.tmdb_id == 0);
            let (items, cols) = build_plan_items_with_opts(&fp, &build_opts);
            let default_ready = if conf == MatchConfidence::Low {
                PlanStatus::DoubtfulMatch
            } else {
                PlanStatus::Ready
            };
            fp.status = PlanStatus::from_counts(cols.len(), items.is_empty(), default_ready);
            fp.items = items;
            fp.collisions = cols;
            fp
        }
        Ok(_) => FolderPlan {
            src_dir: tgt.src_dir,
            src_dirs: tgt.src_dirs,
            src_files: tgt.src_files,
            target_parent_dir: tgt.target_parent_dir,
            folder_name: tgt.folder_name.clone(),
            query: tgt.query,
            year_hint: tgt.year_hint,
            media_type: MediaType::Tv,
            display_title: tgt.folder_name,
            tmdb_id: 0,
            season_override: None,
            folder_season_overrides: BTreeMap::new(),
            items: Vec::new(),
            collisions: Vec::new(),
            status: PlanStatus::Unmatched,
            executed: false,
        },
    }
}

/// Collect scan targets strictly for an explicit subset of top-level paths inside `root_dir`
/// (used by Watch mode so only stabilized ready entries are scanned without touching sibling downloads).
pub fn collect_scan_targets_for_paths(
    root_dir: &Path,
    entries: &[PathBuf],
    custom_extra_dirs: &[String],
    custom_rules: &CustomRules,
) -> Vec<ScanTarget> {
    let mut targets: Vec<ScanTarget> = Vec::new();
    let mut work_dirs: Vec<PathBuf> = Vec::new();
    let mut loose_media: Vec<PathBuf> = Vec::new();

    for p in entries {
        if !p.exists() {
            continue;
        }
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if !is_extra_rel_with_custom(&[name.to_string(), "x".to_string()], custom_extra_dirs) {
                work_dirs.push(p.clone());
            }
        } else if p.is_file() && is_media_filename(name) {
            loose_media.push(p.clone());
        }
    }
    work_dirs.sort();
    loose_media.sort();

    for d in &work_dirs {
        let fname = d
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let pre = apply_custom_text_rules(&fname, custom_rules);
        let (query, year_hint, raw_type) = clean_query_name(&pre);
        let guessed_type = resolve_dir_guessed_type(d, raw_type);
        let strict_tv = guessed_type == MediaTypePref::Tv && has_explicit_tv_marker(&fname);
        targets.push(make_scan_target(
            d.clone(),
            vec![d.clone()],
            Vec::new(),
            root_dir.to_path_buf(),
            fname.clone(),
            &pre,
            query,
            year_hint,
            guessed_type,
            strict_tv,
        ));
    }

    if !loose_media.is_empty() {
        struct LooseGroup {
            query: String,
            year: Option<String>,
            guessed_type: MediaTypePref,
            strict_tv: bool,
            rep_fn: String,
            files: Vec<PathBuf>,
        }
        let mut loose_groups: BTreeMap<String, LooseGroup> = BTreeMap::new();
        for fp in loose_media {
            let fn_s = fp.file_name().and_then(|s| s.to_str()).unwrap_or("");
            let pre_fn = apply_custom_text_rules(fn_s, custom_rules);
            let (q, yr, g) = clean_file_group_query(&pre_fn);
            let is_strict = g == MediaTypePref::Tv && has_explicit_tv_marker(fn_s);
            let gk = format!("{}|{}", q.to_lowercase(), yr.as_deref().unwrap_or(""));
            let entry = loose_groups.entry(gk).or_insert_with(|| LooseGroup {
                query: q,
                year: yr,
                guessed_type: g,
                strict_tv: is_strict,
                rep_fn: pre_fn,
                files: Vec::new(),
            });
            if entry.guessed_type == MediaTypePref::Auto && g != MediaTypePref::Auto {
                entry.guessed_type = g;
            }
            if is_strict {
                entry.strict_tv = true;
            }
            entry.files.push(fp);
        }
        for (_k, lg) in loose_groups {
            targets.push(make_scan_target(
                root_dir.to_path_buf(),
                Vec::new(),
                lg.files,
                root_dir.to_path_buf(),
                lg.query.clone(),
                &lg.rep_fn,
                lg.query,
                lg.year,
                lg.guessed_type,
                lg.strict_tv,
            ));
        }
    }

    targets
}

pub fn run_scan_pipeline_for_entries<F>(
    client: &TMDBClient,
    root_dir: &Path,
    entries: &[PathBuf],
    mtype_pref: MediaTypePref,
    cfg: &PlanExecConfig<'_>,
    on_progress: F,
) -> (Vec<FolderPlan>, Vec<String>)
where
    F: FnMut(usize, usize) + Send,
{
    let custom_rules = cfg.custom_rules.cloned().unwrap_or_default();
    let targets =
        collect_scan_targets_for_paths(root_dir, entries, cfg.custom_extra_dirs, &custom_rules);
    run_scan_targets_pipeline(
        client,
        root_dir,
        ScanMode::Single,
        targets,
        false,
        mtype_pref,
        cfg,
        on_progress,
    )
}

pub fn run_scan_pipeline<F>(
    client: &TMDBClient,
    media_dir: &Path,
    mode: ScanMode,
    mtype_pref: MediaTypePref,
    cfg: &PlanExecConfig<'_>,
    on_progress: F,
) -> (Vec<FolderPlan>, Vec<String>)
where
    F: FnMut(usize, usize) + Send,
{
    let custom_rules = cfg.custom_rules.cloned().unwrap_or_default();
    let (targets, auto_single_loose_candidate) =
        collect_scan_targets_with_rules(media_dir, mode, cfg.custom_extra_dirs, &custom_rules);
    run_scan_targets_pipeline(
        client,
        media_dir,
        mode,
        targets,
        auto_single_loose_candidate,
        mtype_pref,
        cfg,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_scan_targets_pipeline<F>(
    client: &TMDBClient,
    media_dir: &Path,
    mode: ScanMode,
    targets: Vec<ScanTarget>,
    auto_single_loose_candidate: bool,
    mtype_pref: MediaTypePref,
    cfg: &PlanExecConfig<'_>,
    mut on_progress: F,
) -> (Vec<FolderPlan>, Vec<String>)
where
    F: FnMut(usize, usize) + Send,
{
    let total = targets.len();
    let mut warnings: Vec<String> = Vec::new();

    let plans: Vec<FolderPlan> = if total <= 1 {
        let mut out = Vec::with_capacity(total);
        for (idx, tgt) in targets.into_iter().enumerate() {
            out.push(process_scan_target(client, tgt, mtype_pref, cfg));
            on_progress(idx + 1, total);
        }
        out
    } else {
        const SCAN_WORKERS: usize = 4;
        let worker_count = SCAN_WORKERS.min(total);
        let target_slots: Vec<Mutex<Option<ScanTarget>>> =
            targets.into_iter().map(|t| Mutex::new(Some(t))).collect();
        let result_slots: Vec<Mutex<Option<FolderPlan>>> =
            (0..total).map(|_| Mutex::new(None)).collect();
        let next_idx = AtomicUsize::new(0);
        let done_count = AtomicUsize::new(0);
        let progress_lock = Mutex::new(&mut on_progress);

        std::thread::scope(|s| {
            for _ in 0..worker_count {
                s.spawn(|| loop {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= total {
                        break;
                    }
                    let Some(tgt) = target_slots[i].lock().ok().and_then(|mut g| g.take()) else {
                        continue;
                    };
                    let fp = process_scan_target(client, tgt, mtype_pref, cfg);
                    if let Ok(mut g) = result_slots[i].lock() {
                        *g = Some(fp);
                    }
                    let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Ok(mut cb) = progress_lock.lock() {
                        (*cb)(done, total);
                    }
                });
            }
        });

        result_slots
            .into_iter()
            .filter_map(|slot| slot.into_inner().ok().flatten())
            .collect()
    };

    let merged_plans = merge_and_lift_tv_plans(
        plans,
        media_dir,
        mode,
        total,
        auto_single_loose_candidate,
        cfg,
        |tid| client.get_seasons_names(tid),
        |tid, s| client.get_season_episodes(tid, s),
    );

    let mut finalized_plans: Vec<FolderPlan> = Vec::with_capacity(merged_plans.len());
    for mp in merged_plans {
        if mp.tmdb_id != 0 && mp.media_type == MediaType::Tv && !mp.items.is_empty() {
            finalized_plans.extend(split_and_finalize_tv_plan(
                client,
                mp,
                cfg,
                &mut warnings,
            ));
        } else {
            finalized_plans.push(mp);
        }
    }

    validate_all_plans(&mut finalized_plans, true);
    (finalized_plans, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmdb_client::sort_matches_by_year_hint;

    #[test]
    fn test_merge_and_lift_preserves_folder_season_overrides() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("tmdb_renamer_lift_saki_{}", stamp));
        let media_dir = root.join("SeriesCollection");
        let d1 = media_dir.join("Saki");
        let d2 = media_dir.join("Saki Zenkoku Hen");
        fs::create_dir_all(&d1).unwrap();
        fs::create_dir_all(&d2).unwrap();
        for i in 1..=25 {
            fs::write(d1.join(format!("Saki [{:02}].mkv", i)), b"").unwrap();
        }
        for i in 1..=13 {
            fs::write(d2.join(format!("Zenkoku [{:02}].mkv", i)), b"").unwrap();
        }

        let fp1 = FolderPlan {
            src_dir: d1.clone(),
            src_dirs: vec![d1.clone()],
            src_files: Vec::new(),
            target_parent_dir: media_dir.clone(),
            folder_name: "Saki".into(),
            query: "Saki".into(),
            year_hint: None,
            media_type: MediaType::Tv,
            display_title: "天才麻将少女 (2009)".into(),
            tmdb_id: 29884,
            season_override: None,
            folder_season_overrides: BTreeMap::new(),
            items: Vec::new(),
            collisions: Vec::new(),
            status: PlanStatus::default(),
            executed: false,
        };
        let fp2 = FolderPlan {
            src_dir: d2.clone(),
            src_dirs: vec![d2.clone()],
            src_files: Vec::new(),
            target_parent_dir: media_dir.clone(),
            folder_name: "Saki Zenkoku Hen".into(),
            query: "Saki Zenkoku Hen".into(),
            year_hint: None,
            media_type: MediaType::Tv,
            display_title: "天才麻将少女 (2009)".into(),
            tmdb_id: 29884,
            season_override: None,
            folder_season_overrides: BTreeMap::new(),
            items: Vec::new(),
            collisions: Vec::new(),
            status: PlanStatus::default(),
            executed: false,
        };

        let cfg = PlanExecConfig {
            archive_extras: false,
            extras_root_dir: None,
            output_root_dir: None,
            enable_category_routing: false,
            category_rules: &[],
            append_ep_title: false,
            append_season_name: false,
            custom_extra_dirs: &[],
            id_tag_mode: TmdbIdTagMode::None,
            keep_version_tag: false,
            ignore_metadata_files: false,
            enable_media_probe: false,
            custom_rules: None,
        };
        let out = merge_and_lift_tv_plans(
            vec![fp1, fp2],
            &media_dir,
            ScanMode::Auto,
            2,
            false,
            &cfg,
            |_| Ok(HashMap::from([(1, "第 1 季".into()), (2, "第 2 季".into())])),
            |_, s| {
                let cnt = if s == 1 { 25 } else { 13 };
                Ok((1..=cnt).map(|i| (i, format!("Ep{}", i))).collect())
            },
        );
        assert_eq!(out.len(), 1);
        assert!(out[0].collisions.is_empty(), "collisions: {:?}", out[0].collisions);
        assert_eq!(out[0].target_parent_dir, root);
        assert!(!out[0].folder_season_overrides.is_empty());
        assert!(out[0]
            .items
            .iter()
            .any(|it| it.dst.to_string_lossy().replace('\\', "/").contains("Season 02/天才麻将少女 S02E13.mkv")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_year_proximity_sort() {
        let mut list = vec![
            TMDBMatch {
                tmdb_id: 1,
                media_type: MediaType::Tv,
                title: "Show 1995".into(),
                year: "1995".into(),
                ..TMDBMatch::default()
            },
            TMDBMatch {
                tmdb_id: 2,
                media_type: MediaType::Tv,
                title: "Show 2024".into(),
                year: "2024".into(),
                ..TMDBMatch::default()
            },
            TMDBMatch {
                tmdb_id: 3,
                media_type: MediaType::Tv,
                title: "Show 2023".into(),
                year: "2023".into(),
                ..TMDBMatch::default()
            },
        ];
        sort_matches_by_year_hint(&mut list, Some("2023"));
        assert_eq!(list.iter().map(|m| m.tmdb_id).collect::<Vec<_>>(), vec![3, 2, 1]);
    }

    #[test]
    fn test_auto_mode_routes_container_work_folders_vs_season_subfolders() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("tmdb_renamer_auto_route_{}", stamp));

        // 1. Generic container folder ("临时") holding a work whose title contains "特别篇"
        let temp_dir = root.join("临时");
        let sp_work = temp_dir.join("孤独的美食家 2025除夕特别篇：续添饭菜，五郎亲自端上桌！");
        fs::create_dir_all(&sp_work).unwrap();
        fs::write(sp_work.join("孤独的美食家.2025除夕SP.2025.1080p官方中字.mp4"), b"").unwrap();

        let (targets, is_single_loose) = collect_scan_targets(&temp_dir, ScanMode::Auto, &[]);
        assert!(!is_single_loose);
        assert_eq!(targets.len(), 1);
        assert_eq!(
            targets[0].folder_name,
            "孤独的美食家 2025除夕特别篇：续添饭菜，五郎亲自端上桌！"
        );
        assert_eq!(targets[0].src_dirs, vec![sp_work]);

        // 2. Single series folder with pure Season / SP / annotated Season subfolders
        let series_dir = root.join("SomeShow (2022)");
        fs::create_dir_all(series_dir.join("Season 01（第一篇章）")).unwrap();
        fs::create_dir_all(series_dir.join("SPs")).unwrap();
        let (targets2, _) = collect_scan_targets(&series_dir, ScanMode::Auto, &[]);
        assert_eq!(targets2.len(), 1);
        assert_eq!(targets2[0].folder_name, "SomeShow (2022)");
        assert_eq!(targets2[0].src_dirs, vec![series_dir.clone()]);

        // 3. Single series folder with "[Group] Show [S1]" / "[Group] Show [S2]" subfolders sharing parent title
        let split_root = root.join("[Sub] MyShow");
        fs::create_dir_all(split_root.join("[Sub] MyShow [S1]")).unwrap();
        fs::create_dir_all(split_root.join("[Sub] MyShow [S2]")).unwrap();
        let (targets3, _) = collect_scan_targets(&split_root, ScanMode::Auto, &[]);
        assert_eq!(targets3.len(), 1);
        assert_eq!(targets3[0].folder_name, "[Sub] MyShow");

        let _ = fs::remove_dir_all(&root);
    }
}
