use crate::config::{MediaType, MediaTypePref, ScanMode, TmdbIdTagMode};
use crate::parser_rules::{
    attach_episode_titles, attach_season_names, build_plan_items_with_opts,
    build_search_query_candidates, build_sequel_base_names, build_sequel_search_queries,
    clean_file_group_query, clean_query_name, dir_looks_like_single_movie, dir_looks_like_tv,
    extract_sxe_numbers, find_item_collisions, has_explicit_tv_marker, has_tv_batch_hint,
    infer_merged_folder_seasons, is_child_season_or_special_folder, is_extra_rel_with_custom,
    is_media_filename, path_key, reconcile_tv_episodes, score_sequel_candidate,
    sequel_title_precheck, sync_episode_metadata_names, validate_all_plans, BuildPlanOptions,
    FolderPlan, ItemKind, PlanStatus, RenameItem,
};
use crate::tmdb_client::{
    score_and_rank_matches, MatchConfidence, TMDBClient, TMDBMatch,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct PlanExecConfig<'a> {
    pub archive_extras: bool,
    pub extras_root_dir: Option<&'a Path>,
    pub append_ep_title: bool,
    pub append_season_name: bool,
    pub custom_extra_dirs: &'a [String],
    pub id_tag_mode: TmdbIdTagMode,
    pub keep_version_tag: bool,
    pub ignore_metadata_files: bool,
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
}

#[derive(Debug, Clone)]
pub struct FinalizeTvOpts {
    pub tmdb_id: i64,
    pub season_override: Option<i32>,
    pub has_folder_overrides: bool,
    pub append_ep_title: bool,
    pub append_season_name: bool,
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
    if opts.season_override.is_none()
        && !opts.has_folder_overrides
        && (opts.append_ep_title || should_reconcile_tv(items))
    {
        let old_items = std::mem::take(items);
        let (new_items, new_cols, w) = reconcile_tv_episodes(
            old_items,
            |tid| client.get_seasons_names(tid),
            |tid, s| client.get_season_episodes(tid, s),
            opts.tmdb_id,
        );
        *items = new_items;
        *collisions = new_cols;
        if let Some(msg) = w {
            warns.push(msg);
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

    if mp.season_override.is_none()
        && mp.folder_season_overrides.is_empty()
        && (cfg.append_ep_title || should_reconcile_tv(&mp.items))
    {
        let old_items = std::mem::take(&mut mp.items);
        let (new_items, new_cols, w) = reconcile_tv_episodes(
            old_items,
            |tid| client.get_seasons_names(tid),
            |tid, s| client.get_season_episodes(tid, s),
            mp.tmdb_id,
        );
        mp.items = new_items;
        mp.collisions = new_cols;
        if let Some(msg) = w {
            warnings.push(format!("{}: {}", mp.display_title, msg));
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
    let mut targets: Vec<ScanTarget> = Vec::new();
    let mut auto_single_loose_candidate = false;

    match mode {
        ScanMode::Single => {
            let fname = media_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let (query, year_hint, raw_type) = clean_query_name(&fname);
            let guessed_type = resolve_dir_guessed_type(media_dir, raw_type);
            let strict_tv = guessed_type == MediaTypePref::Tv && has_explicit_tv_marker(&fname);
            let parent_dir = media_dir.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
            targets.push(make_scan_target(
                media_dir.to_path_buf(),
                vec![media_dir.to_path_buf()],
                Vec::new(),
                parent_dir,
                fname.clone(),
                &fname,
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
                let (query, year_hint, raw_type) = clean_query_name(&fname);
                let guessed_type = resolve_dir_guessed_type(&d, raw_type);
                let strict_tv = guessed_type == MediaTypePref::Tv && has_explicit_tv_marker(&fname);
                targets.push(make_scan_target(
                    d.clone(),
                    vec![d],
                    Vec::new(),
                    media_dir.to_path_buf(),
                    fname.clone(),
                    &fname,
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
                let (query, year_hint, raw_type) = clean_query_name(&fname);
                let guessed_type = resolve_dir_guessed_type(media_dir, raw_type);
                let strict_tv = guessed_type == MediaTypePref::Tv && has_explicit_tv_marker(&fname);
                let parent_dir = media_dir.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
                targets.push(make_scan_target(
                    media_dir.to_path_buf(),
                    vec![media_dir.to_path_buf()],
                    Vec::new(),
                    parent_dir,
                    fname.clone(),
                    &fname,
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
                    let (query, year_hint, raw_type) = clean_query_name(&fname);
                    let guessed_type = resolve_dir_guessed_type(d, raw_type);
                    let strict_tv = guessed_type == MediaTypePref::Tv && has_explicit_tv_marker(&fname);
                    targets.push(make_scan_target(
                        d.clone(),
                        vec![d.clone()],
                        Vec::new(),
                        media_dir.to_path_buf(),
                        fname.clone(),
                        &fname,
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
                    let (query, year_hint, raw_type) = clean_query_name(&fname);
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
                        &fname,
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
                        let (q, yr, g) = clean_file_group_query(fn_s);
                        let is_strict = g == MediaTypePref::Tv && has_explicit_tv_marker(fn_s);
                        let gk = format!("{}|{}", q.to_lowercase(), yr.as_deref().unwrap_or(""));
                        let entry = loose_groups.entry(gk).or_insert_with(|| LooseGroup {
                            query: q,
                            year: yr,
                            guessed_type: g,
                            strict_tv: is_strict,
                            rep_fn: fn_s.to_string(),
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
        let grp = tv_groups.remove(&tid).unwrap_or_default();
        if grp.len() == 1 {
            merged_plans.push(grp.into_iter().next().unwrap());
            continue;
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
            let lifted_parent = media_dir
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf();
            only.target_parent_dir = lifted_parent;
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

fn process_scan_target(
    client: &TMDBClient,
    tgt: ScanTarget,
    mtype_pref: MediaTypePref,
    cfg: &PlanExecConfig<'_>,
) -> FolderPlan {
    let qtype = if mtype_pref == MediaTypePref::Auto {
        tgt.guessed_type
    } else {
        mtype_pref
    };
    let preferred_type = match qtype {
        MediaTypePref::Tv => Some(MediaType::Tv),
        MediaTypePref::Movie => Some(MediaType::Movie),
        MediaTypePref::Auto => None,
    };

    let cands: &[String] = if tgt.query_candidates.is_empty() {
        std::slice::from_ref(&tgt.query)
    } else {
        &tgt.query_candidates
    };

    let search_res = (|| -> Result<(Vec<TMDBMatch>, MatchConfidence), String> {
        let strict_tv = mtype_pref == MediaTypePref::Tv
            || (mtype_pref == MediaTypePref::Auto && tgt.strict_tv);

        // Pass 1: try all query candidates with preferred type and year_hint
        for cq in cands {
            let mut m = client.search(cq, qtype, tgt.year_hint.as_deref())?;
            if !m.is_empty() {
                let conf = score_and_rank_matches(
                    &mut m,
                    cands,
                    tgt.year_hint.as_deref(),
                    preferred_type,
                );
                return Ok((m, conf));
            }
        }
        // Pass 2: if year_hint was set and Pass 1 missed, retry all candidates without year restriction
        if tgt.year_hint.is_some() {
            for cq in cands {
                let mut m = client.search(cq, qtype, None)?;
                if !m.is_empty() {
                    let conf = score_and_rank_matches(
                        &mut m,
                        cands,
                        tgt.year_hint.as_deref(),
                        preferred_type,
                    );
                    return Ok((m, conf));
                }
            }
        }
        // Pass 3: fall back to Auto (multi) only when not locked to strict TV
        if qtype != MediaTypePref::Auto && !strict_tv {
            for cq in cands {
                let mut m = client.search(cq, MediaTypePref::Auto, tgt.year_hint.as_deref())?;
                if m.is_empty() && tgt.year_hint.is_some() {
                    m = client.search(cq, MediaTypePref::Auto, None)?;
                }
                if !m.is_empty() {
                    let conf = score_and_rank_matches(
                        &mut m,
                        cands,
                        tgt.year_hint.as_deref(),
                        preferred_type,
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
            let mut fp = FolderPlan {
                src_dir: tgt.src_dir,
                src_dirs: tgt.src_dirs,
                src_files: tgt.src_files,
                target_parent_dir: tgt.target_parent_dir,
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

pub fn run_scan_pipeline<F>(
    client: &TMDBClient,
    media_dir: &Path,
    mode: ScanMode,
    mtype_pref: MediaTypePref,
    cfg: &PlanExecConfig<'_>,
    mut on_progress: F,
) -> (Vec<FolderPlan>, Vec<String>)
where
    F: FnMut(usize, usize) + Send,
{
    let (targets, auto_single_loose_candidate) =
        collect_scan_targets(media_dir, mode, cfg.custom_extra_dirs);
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
            append_ep_title: false,
            append_season_name: false,
            custom_extra_dirs: &[],
            id_tag_mode: TmdbIdTagMode::None,
            keep_version_tag: false,
            ignore_metadata_files: false,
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
                original_title: String::new(),
                year: "1995".into(),
                overview: String::new(),
            },
            TMDBMatch {
                tmdb_id: 2,
                media_type: MediaType::Tv,
                title: "Show 2024".into(),
                original_title: String::new(),
                year: "2024".into(),
                overview: String::new(),
            },
            TMDBMatch {
                tmdb_id: 3,
                media_type: MediaType::Tv,
                title: "Show 2023".into(),
                original_title: String::new(),
                year: "2023".into(),
                overview: String::new(),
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
