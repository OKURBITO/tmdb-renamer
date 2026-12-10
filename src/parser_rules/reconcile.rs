use crate::tmdb_client::{title_similarity, TvMeta};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

use super::query::{clean_query_name, path_key, sanitize_filename};
use super::{FolderPlan, ItemKind, RenameItem};

type ParsedEpisodeTuple = (RenameItem, Option<(usize, usize, String, i32, i32)>);

#[derive(Debug, Clone, Default)]
pub struct ReconcileContext<'a> {
    pub query: &'a str,
    pub folder_name: &'a str,
    pub year_hint: Option<&'a str>,
    pub tv_meta: Option<&'a TvMeta>,
}

fn compact_norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub(crate) fn is_generic_season_name(name: &str) -> bool {
    static RE_GEN_SEASON: OnceLock<Regex> = OnceLock::new();
    let t = name.trim();
    if t.is_empty() {
        return true;
    }
    let re = RE_GEN_SEASON
        .get_or_init(|| Regex::new(r"(?i)^(?:Season\s*\d+|第\s*\d+\s*季|Specials|特别篇|OVA)$").unwrap());
    re.is_match(t)
}

pub(crate) fn extract_arc_phrases(
    query: &str,
    folder_name: &str,
    show_title: Option<&str>,
    show_orig: Option<&str>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        let t = raw.trim();
        if t.chars().count() >= 2 && !out.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
        }
    };

    let (folder_q, _, _) = clean_query_name(folder_name);
    for src in [query.trim(), folder_q.trim()] {
        if src.is_empty() {
            continue;
        }
        for sep in ["：", ": ", " - ", "——"] {
            if let Some((_, rhs)) = src.split_once(sep) {
                push(rhs);
            }
        }
        if let Some((_, rhs)) = src.rsplit_once(' ') {
            let rt = rhs.trim();
            if rt.ends_with('篇') || rt.ends_with('章') || rt.ends_with("Arc") {
                push(rt);
            }
        }
        for base in [show_title, show_orig].into_iter().flatten() {
            let bt = base.trim();
            if !bt.is_empty() && src.len() > bt.len() {
                if let Some(rest) = src.strip_prefix(bt) {
                    let cleaned = rest.trim_start_matches(['：', ':', '-', ' ', '　', '—']);
                    push(cleaned);
                }
            }
        }
        let matches_base = [show_title, show_orig]
            .into_iter()
            .flatten()
            .any(|b| compact_norm(b) == compact_norm(src));
        if !matches_base {
            push(src);
        }
    }
    out
}

/// Identify when a folder organized from local `Season 01` actually corresponds to a specific
/// TMDB `Season >= 2` arc/sub-series (e.g. `死神：千年血战篇 (2022)` -> TMDB `死神 (2004)` Season 02).
pub fn detect_target_arc_season(
    ctx: &ReconcileContext<'_>,
    season_names: &HashMap<i32, String>,
    local_seasons: &BTreeSet<i32>,
    local_total_eps: usize,
) -> Option<i32> {
    if !local_seasons.contains(&1) {
        return None;
    }

    let show_title = ctx.tv_meta.map(|m| m.title.as_str());
    let show_orig = ctx.tv_meta.map(|m| m.original_title.as_str());
    let arc_phrases = extract_arc_phrases(ctx.query, ctx.folder_name, show_title, show_orig);
    let hint_yr = ctx.year_hint.and_then(|s| s.trim().parse::<i32>().ok());
    let show_yr = ctx
        .tv_meta
        .and_then(|m| m.year.trim().parse::<i32>().ok())
        .or_else(|| {
            ctx.tv_meta
                .and_then(|m| m.season_details.get(&1))
                .and_then(|d| d.year.trim().parse::<i32>().ok())
        });
    let year_shift_from_s1 = matches!((hint_yr, show_yr), (Some(hy), Some(sy)) if (hy - sy).abs() >= 2);

    if arc_phrases.is_empty() && !year_shift_from_s1 {
        return None;
    }

    let mut candidate_seasons: BTreeSet<i32> = season_names.keys().copied().filter(|&k| k >= 2).collect();
    if let Some(meta) = ctx.tv_meta {
        candidate_seasons.extend(meta.season_details.keys().copied().filter(|&k| k >= 2));
    }

    let mut best: Option<(i32, f32, bool)> = None;
    for s_num in candidate_seasons {
        let s_name = ctx
            .tv_meta
            .and_then(|m| m.season_details.get(&s_num))
            .map(|d| d.name.as_str())
            .filter(|n| !n.is_empty())
            .or_else(|| season_names.get(&s_num).map(|n| n.as_str()))
            .unwrap_or("");
        let s_yr = ctx
            .tv_meta
            .and_then(|m| m.season_details.get(&s_num))
            .and_then(|d| d.year.trim().parse::<i32>().ok());
        let s_ep_count = ctx
            .tv_meta
            .and_then(|m| m.season_details.get(&s_num))
            .map(|d| d.episode_count)
            .unwrap_or(0);

        if s_ep_count > 0 && local_total_eps > s_ep_count + 4 {
            continue;
        }

        let mut name_sim = 0.0_f32;
        if !is_generic_season_name(s_name) {
            let s_comp = compact_norm(s_name);
            for phrase in &arc_phrases {
                let mut sim = title_similarity(phrase, s_name);
                let p_comp = compact_norm(phrase);
                if p_comp.chars().count() >= 2
                    && s_comp.chars().count() >= 2
                    && (p_comp.contains(&s_comp) || s_comp.contains(&p_comp))
                {
                    let ratio = (p_comp.chars().count().min(s_comp.chars().count()) as f32)
                        / (p_comp.chars().count().max(s_comp.chars().count()) as f32);
                    sim = sim.max(0.60 + 0.35 * ratio);
                }
                if sim > name_sim {
                    name_sim = sim;
                }
            }
        }

        let year_matches_s = matches!((hint_yr, s_yr), (Some(hy), Some(sy)) if (hy - sy).abs() <= 1);
        let year_clashes_s = matches!((hint_yr, s_yr), (Some(hy), Some(sy)) if (hy - sy).abs() >= 3);

        let strong_name = name_sim >= 0.70 && !year_clashes_s;
        let strong_year = year_shift_from_s1 && year_matches_s && (!arc_phrases.is_empty() || s_ep_count == 0 || local_total_eps <= s_ep_count);
        if !strong_name && !strong_year {
            continue;
        }

        let score = name_sim
            + if year_matches_s { 0.35 } else { 0.0 }
            + if s_ep_count > 0 && local_total_eps <= s_ep_count { 0.05 } else { 0.0 };
        if best.map(|(_, bs, _)| score > bs).unwrap_or(true) {
            best = Some((s_num, score, strong_name || year_matches_s));
        }
    }

    best.map(|(s, _, _)| s)
}

pub fn reconcile_tv_episodes<FS, FE>(
    items: Vec<RenameItem>,
    seasons_fetcher: FS,
    season_fetcher: FE,
    tmdb_id: i64,
) -> (Vec<RenameItem>, Vec<String>, Option<String>)
where
    FS: FnMut(i64) -> Result<HashMap<i32, String>, String>,
    FE: FnMut(i64, i32) -> Result<HashMap<i32, String>, String>,
{
    reconcile_tv_episodes_with_ctx(
        items,
        seasons_fetcher,
        season_fetcher,
        tmdb_id,
        &ReconcileContext::default(),
    )
}

/// Align multi-season episode numbers and drifted seasons using TMDB metadata:
/// - For seasonal TMDB series (seasons starting at E01), subtracts continuous absolute offsets
///   when local Season 2+ continues from Season 1's max episode.
/// - For sub-arc folders folded into a later TMDB Season (e.g. `死神：千年血战篇 (2022)` -> `死神` S02),
///   relocates local cours sequentially into the target TMDB Season's episode range.
/// - For continuous-numbered TMDB series (e.g. One Piece where S02 starts at 62, S21 starts at 892),
///   keeps continuous episode numbers intact and relocates episodes whose local Season folder drifted
///   into the unique matching TMDB Season.
pub fn reconcile_tv_episodes_with_ctx<FS, FE>(
    items: Vec<RenameItem>,
    mut seasons_fetcher: FS,
    mut season_fetcher: FE,
    tmdb_id: i64,
    ctx: &ReconcileContext<'_>,
) -> (Vec<RenameItem>, Vec<String>, Option<String>)
where
    FS: FnMut(i64) -> Result<HashMap<i32, String>, String>,
    FE: FnMut(i64, i32) -> Result<HashMap<i32, String>, String>,
{
    if tmdb_id == 0 {
        let cols = find_item_collisions(&items);
        return (items, cols, None);
    }

    static RE_TOK: OnceLock<Regex> = OnceLock::new();
    let re_tok =
        RE_TOK.get_or_init(|| Regex::new(r"S(\d{2})E(\d{2,4})(\.\d)?(?:-E(\d{2,4}))?").unwrap());

    struct ParsedTok {
        start: usize,
        end: usize,
        s_num: i32,
        ep_int: i32,
        dec: String,
        ep_end: Option<i32>,
    }

    let mut local_seasons: BTreeSet<i32> = BTreeSet::new();
    let mut season_eps: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
    let mut parsed: Vec<(RenameItem, Option<ParsedTok>)> = Vec::with_capacity(items.len());

    for it in items {
        let mut hit = None;
        if it.kind == ItemKind::Main {
            if let Some(bn) = it.dst.file_name().and_then(|s| s.to_str()) {
                if let Some(c) = re_tok.captures(bn) {
                    let full = c.get(0).unwrap();
                    if let (Ok(s_num), Ok(ep_int)) = (c[1].parse::<i32>(), c[2].parse::<i32>()) {
                        let dec = c.get(3).map(|m| m.as_str().to_string()).unwrap_or_default();
                        let ep_end = c.get(4).and_then(|m| m.as_str().parse::<i32>().ok());
                        if s_num >= 1 {
                            local_seasons.insert(s_num);
                            if dec.is_empty() {
                                season_eps.entry(s_num).or_default().push(ep_int);
                            }
                        }
                        hit = Some(ParsedTok {
                            start: full.start(),
                            end: full.end(),
                            s_num,
                            ep_int,
                            dec,
                            ep_end,
                        });
                    }
                }
            }
        }
        parsed.push((it, hit));
    }

    if local_seasons.is_empty() {
        let out: Vec<RenameItem> = parsed.into_iter().map(|(it, _)| it).collect();
        let cols = find_item_collisions(&out);
        return (out, cols, None);
    }

    let (season_names_map, tmdb_seasons, has_tmdb_s0): (HashMap<i32, String>, Vec<i32>, bool) =
        match seasons_fetcher(tmdb_id) {
            Ok(map) => {
                let has_s0 = map.contains_key(&0);
                let mut ks: Vec<i32> = map.keys().copied().filter(|&k| k > 0).collect();
                ks.sort_unstable();
                (map, ks, has_s0)
            }
            Err(_) => {
                let out: Vec<RenameItem> = parsed.into_iter().map(|(it, _)| it).collect();
                let cols = find_item_collisions(&out);
                return (out, cols, None);
            }
        };

    let local_total_eps: usize = season_eps
        .values()
        .map(|eps| eps.iter().copied().collect::<HashSet<_>>().len())
        .sum();
    let target_arc_season =
        detect_target_arc_season(ctx, &season_names_map, &local_seasons, local_total_eps);

    let mut tmdb_ep_maps: HashMap<i32, HashMap<i32, String>> = HashMap::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut target_map: HashMap<(i32, i32), (i32, i32)> = HashMap::new();

    if let Some(arc_s) = target_arc_season {
        match season_fetcher(tmdb_id, arc_s) {
            Ok(m_arc) => {
                let mut tmdb_eps: Vec<i32> = m_arc.keys().copied().filter(|&k| k > 0).collect();
                tmdb_eps.sort_unstable();
                if !tmdb_eps.is_empty() {
                    let mut unique_check: HashSet<i32> = HashSet::new();
                    let mut no_cross_cour_dup = true;
                    let mut all_already_present = true;
                    for eps in season_eps.values() {
                        let cour_set: HashSet<i32> = eps.iter().copied().collect();
                        for ep_int in cour_set {
                            if !unique_check.insert(ep_int) {
                                no_cross_cour_dup = false;
                            }
                            if !m_arc.contains_key(&ep_int) {
                                all_already_present = false;
                            }
                        }
                    }

                    if no_cross_cour_dup && all_already_present {
                        for (&s_num, eps) in &season_eps {
                            for &ep_int in eps {
                                target_map.insert((s_num, ep_int), (arc_s, ep_int));
                            }
                        }
                    } else {
                        let mut cum_offset = 0i32;
                        for (cour_idx, (&s_num, eps)) in season_eps.iter().enumerate() {
                            let mut distinct: Vec<i32> = eps.to_vec();
                            distinct.sort_unstable();
                            distinct.dedup();
                            if distinct.is_empty() {
                                continue;
                            }
                            let mn = distinct[0];
                            let mx = *distinct.last().unwrap();
                            let cour_base = if cour_idx == 0 || mn <= cum_offset {
                                let base = cum_offset;
                                cum_offset += mx;
                                base
                            } else {
                                cum_offset = cum_offset.max(mx);
                                0
                            };
                            for ep_int in distinct {
                                let seq_ep = cour_base + ep_int;
                                let mapped = tmdb_eps
                                    .get((seq_ep - 1).max(0) as usize)
                                    .copied()
                                    .unwrap_or_else(|| {
                                        let last = tmdb_eps.last().copied().unwrap_or(0);
                                        last + (seq_ep - tmdb_eps.len() as i32)
                                    });
                                target_map.insert((s_num, ep_int), (arc_s, mapped));
                            }
                        }
                    }
                }
            }
            Err(e) => warnings.push(format!("Season {:02} 集列表获取失败: {}", arc_s, e)),
        }
    } else {
        for &s_num in &local_seasons {
        if tmdb_seasons.contains(&s_num) {
            match season_fetcher(tmdb_id, s_num) {
                Ok(m) => {
                    tmdb_ep_maps.insert(s_num, m);
                }
                Err(e) => warnings.push(format!("Season {:02} 集列表获取失败: {}", s_num, e)),
            }
        }
    }

    // Peek Season 02 if needed to tell continuous long-running shows apart from 1-based seasonal shows.
    if !tmdb_ep_maps.contains_key(&2) && tmdb_seasons.contains(&2) {
        let has_miss_in_s1 = parsed.iter().any(|(_, h)| {
            h.as_ref()
                .map(|p| {
                    p.s_num == 1
                        && !tmdb_ep_maps
                            .get(&1)
                            .map(|m| m.contains_key(&p.ep_int))
                            .unwrap_or(false)
                })
                .unwrap_or(false)
        });
        if has_miss_in_s1 {
            if let Ok(m) = season_fetcher(tmdb_id, 2) {
                tmdb_ep_maps.insert(2, m);
            }
        }
    }

    let tmdb_is_continuous = tmdb_ep_maps
        .iter()
        .any(|(&ts, m)| ts > 1 && m.keys().copied().min().unwrap_or(1) > 1);

    if !tmdb_is_continuous {
        let mut prev_local_max = 0;
        let mut prev_tmdb_max = 0;
        for (s, eps) in &season_eps {
            let mn = *eps.iter().min().unwrap_or(&0);
            let mx = *eps.iter().max().unwrap_or(&0);
            let tmdb_max = tmdb_ep_maps
                .get(s)
                .and_then(|m| m.keys().copied().max())
                .unwrap_or(0);
            if *s > 1 && tmdb_ep_maps.contains_key(s) && !eps.is_empty() {
                let already_fits = tmdb_ep_maps
                    .get(s)
                    .map(|m| m.contains_key(&mn))
                    .unwrap_or(false);
                let mut prior_tmdb_sum = prev_tmdb_max;
                if !already_fits && (prior_tmdb_sum == 0 || mn > tmdb_max) {
                    let mut sum = 0i32;
                    let mut valid_chain = true;
                    for &ts in &tmdb_seasons {
                        if ts < 1 || ts >= *s {
                            continue;
                        }
                        if let std::collections::hash_map::Entry::Vacant(e) =
                            tmdb_ep_maps.entry(ts)
                        {
                            if let Ok(m) = season_fetcher(tmdb_id, ts) {
                                e.insert(m);
                            }
                        }
                        if let Some(m) = tmdb_ep_maps.get(&ts) {
                            let ts_min = m.keys().copied().filter(|&k| k > 0).min().unwrap_or(0);
                            let ts_max = m.keys().copied().filter(|&k| k > 0).max().unwrap_or(0);
                            if ts_max > 0 && ts_min == 1 {
                                sum += ts_max;
                            } else {
                                valid_chain = false;
                                break;
                            }
                        } else {
                            valid_chain = false;
                            break;
                        }
                    }
                    if valid_chain && sum > 0 {
                        prior_tmdb_sum = sum;
                    }
                }
                let candidate_off = if prior_tmdb_sum > 0 && mn > prior_tmdb_sum {
                    Some(prior_tmdb_sum)
                } else if prev_local_max > 0 && mn == prev_local_max + 1 {
                    Some(prev_local_max)
                } else {
                    None
                };
                if let (Some(off), Some(m)) = (candidate_off, tmdb_ep_maps.get(s)) {
                    if !m.contains_key(&mn) && m.contains_key(&(mn - off)) {
                        for &ep_int in eps {
                            target_map.insert((*s, ep_int), (*s, (ep_int - off).max(1)));
                        }
                    }
                }
            }
            prev_local_max = mx;
            prev_tmdb_max = if tmdb_max > 0 { prev_tmdb_max + tmdb_max } else { 0 };
        }

        // Multi-cour / multi-season pack folded into TMDB Season 01
        // (e.g. Black Clover local S1(51)+S2(51)+S3(52)+S4(16)=170 vs TMDB S1(170)+S2(26)).
        let mut folded_into_s1 = false;
        if season_eps.len() >= 2 && season_eps.contains_key(&1) {
            if let Some(s1_map) = tmdb_ep_maps.get(&1) {
                let s1_tmdb_max = s1_map.keys().copied().max().unwrap_or(0);
                let local_s1_max = season_eps
                    .get(&1)
                    .and_then(|v| v.iter().copied().max())
                    .unwrap_or(0);
                let has_orphan_season = season_eps
                    .iter()
                    .any(|(&s, eps)| s > 1 && !eps.is_empty() && !tmdb_seasons.contains(&s));
                let has_strong_overflow = local_s1_max > 0
                    && s1_tmdb_max >= local_s1_max.saturating_mul(2)
                    && season_eps.iter().any(|(&s, eps)| {
                        if s <= 1 || eps.is_empty() {
                            return false;
                        }
                        let local_max = eps.iter().copied().max().unwrap_or(0);
                        let tmdb_s_max = tmdb_ep_maps
                            .get(&s)
                            .and_then(|m| m.keys().copied().max())
                            .unwrap_or(0);
                        tmdb_s_max > 0 && local_max > tmdb_s_max + 2
                    });
                let has_season_mismatch = has_orphan_season || has_strong_overflow;
                if has_season_mismatch {
                    let mut proposed: Vec<((i32, i32), i32)> = Vec::new();
                    let mut used_s1: HashSet<i32> = HashSet::new();
                    let mut cum_max = 0i32;
                    let mut all_fit_s1 = true;

                    for (&s, eps) in &season_eps {
                        let mut distinct: Vec<i32> = eps.to_vec();
                        distinct.sort_unstable();
                        distinct.dedup();
                        if distinct.is_empty() {
                            continue;
                        }
                        let mn = distinct[0];
                        let mx = *distinct.last().unwrap();
                        let shift = if s == 1 {
                            cum_max = mx;
                            0
                        } else if mn <= cum_max {
                            let base = cum_max;
                            cum_max += mx;
                            base
                        } else {
                            cum_max = cum_max.max(mx);
                            0
                        };
                        for ep_int in distinct {
                            let mapped_ep = ep_int + shift;
                            if !s1_map.contains_key(&mapped_ep) || !used_s1.insert(mapped_ep) {
                                all_fit_s1 = false;
                                break;
                            }
                            if s != 1 || mapped_ep != ep_int {
                                proposed.push(((s, ep_int), mapped_ep));
                            }
                        }
                        if !all_fit_s1 {
                            break;
                        }
                    }

                    if all_fit_s1 && !proposed.is_empty() {
                        for ((s, ep_int), mapped_ep) in proposed {
                            target_map.insert((s, ep_int), (1, mapped_ep));
                        }
                        folded_into_s1 = true;
                    }
                }
            }
        }

        // Split-cour seasons folded into an earlier TMDB season (e.g. S1+S2 -> TMDB S01 1..24)
        if !folded_into_s1 {
        for (&s_num, eps) in &season_eps {
            if s_num > 1 && !tmdb_seasons.contains(&s_num) {
                if let Some(&target_s) = tmdb_seasons.iter().filter(|&&ts| ts >= 1 && ts < s_num).max() {
                    if let Some(m) = tmdb_ep_maps.get(&target_s) {
                        let existing_target_eps: HashSet<i32> = season_eps
                            .get(&target_s)
                            .into_iter()
                            .flatten()
                            .copied()
                            .collect();
                        let direct_fit = !eps.is_empty()
                            && eps
                                .iter()
                                .all(|e| m.contains_key(e) && !existing_target_eps.contains(e));
                        if direct_fit {
                            for &ep_int in eps {
                                target_map.insert((s_num, ep_int), (target_s, ep_int));
                            }
                        } else if s_num == 2 && target_s == 1 {
                            let shift = existing_target_eps.iter().copied().max().unwrap_or(0);
                            if shift > 0
                                && !eps.is_empty()
                                && eps.iter().all(|e| m.contains_key(&(e + shift)))
                            {
                                for &ep_int in eps {
                                    target_map.insert((s_num, ep_int), (1, ep_int + shift));
                                }
                            }
                        }
                    }
                }
            }
        }
        }

        // Flat absolute pack (all in Season 01 with max_ep > TMDB S01 max) -> split across TMDB S01..SN
        if local_seasons.len() == 1 && local_seasons.contains(&1) && tmdb_seasons.len() > 1 {
            let local_max = season_eps
                .get(&1)
                .and_then(|v| v.iter().max().copied())
                .unwrap_or(0);
            let s1_max = tmdb_ep_maps
                .get(&1)
                .and_then(|m| m.keys().copied().max())
                .unwrap_or(0);
            if s1_max > 0 && local_max > s1_max {
                for &ts in &tmdb_seasons {
                    if let std::collections::hash_map::Entry::Vacant(e) = tmdb_ep_maps.entry(ts) {
                        if let Ok(m) = season_fetcher(tmdb_id, ts) {
                            e.insert(m);
                        }
                    }
                }
                let mut cum_ranges: Vec<(i32, i32, i32, i32)> = Vec::new();
                let mut cum_off = 0i32;
                let mut valid_chain = true;
                for &ts in &tmdb_seasons {
                    if let Some(m) = tmdb_ep_maps.get(&ts) {
                        let ts_min = m.keys().copied().filter(|&k| k > 0).min().unwrap_or(0);
                        let ts_max = m.keys().copied().filter(|&k| k > 0).max().unwrap_or(0);
                        if ts_max <= 0 || ts_min != 1 {
                            valid_chain = false;
                            break;
                        }
                        cum_ranges.push((ts, cum_off + 1, cum_off + ts_max, cum_off));
                        cum_off += ts_max;
                    } else {
                        valid_chain = false;
                        break;
                    }
                }
                if valid_chain && cum_off >= local_max {
                    for (_, hit) in &parsed {
                        if let Some(p) = hit {
                            if p.s_num == 1 {
                                if let Some(&(ts, _, _, c_off)) = cum_ranges
                                    .iter()
                                    .find(|&&(_, rs, re, _)| (rs..=re).contains(&p.ep_int))
                                {
                                    if ts != 1 || c_off != 0 {
                                        target_map.insert((1, p.ep_int), (ts, (p.ep_int - c_off).max(1)));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // TV/OVA overflow beyond the last TMDB season living in TMDB Season 00
        if has_tmdb_s0 {
            let local_s0_eps: HashSet<i32> = parsed
                .iter()
                .filter_map(|(_, h)| {
                    h.as_ref()
                        .and_then(|p| if p.s_num == 0 { Some(p.ep_int) } else { None })
                })
                .collect();
            for (&s_num, eps) in &season_eps {
                if s_num >= 1 && !tmdb_seasons.contains(&(s_num + 1)) {
                    if let Some(m) = tmdb_ep_maps.get(&s_num) {
                        let tmdb_max = m.keys().copied().max().unwrap_or(0);
                        let overflow: Vec<i32> = eps.iter().copied().filter(|&e| e > tmdb_max).collect();
                        if tmdb_max > 0 && !overflow.is_empty() {
                            if let Ok(s0_map) = season_fetcher(tmdb_id, 0) {
                                let mentions_next = s0_map
                                    .get(&1)
                                    .map(|t| t.contains(&(tmdb_max + 1).to_string()))
                                    .unwrap_or(false);
                                let all_fit = mentions_next
                                    && overflow.iter().all(|&e| {
                                        let rel = e - tmdb_max;
                                        s0_map.contains_key(&rel) && !local_s0_eps.contains(&rel)
                                    });
                                if all_fit {
                                    for e in overflow {
                                        target_map.insert((s_num, e), (0, e - tmdb_max));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        let has_missing = parsed.iter().any(|(_, h)| {
            h.as_ref()
                .map(|p| {
                    p.s_num >= 1
                        && !tmdb_ep_maps
                            .get(&p.s_num)
                            .map(|m| m.contains_key(&p.ep_int))
                            .unwrap_or(false)
                })
                .unwrap_or(false)
        });
        if has_missing {
            for &ts in &tmdb_seasons {
                if let std::collections::hash_map::Entry::Vacant(e) = tmdb_ep_maps.entry(ts) {
                    if let Ok(m) = season_fetcher(tmdb_id, ts) {
                        e.insert(m);
                    }
                }
            }
            let mut ep_to_seasons: HashMap<i32, Vec<i32>> = HashMap::new();
            for (&ts, m) in &tmdb_ep_maps {
                if ts > 0 {
                    for &ep_n in m.keys() {
                        ep_to_seasons.entry(ep_n).or_default().push(ts);
                    }
                }
            }
            for (_, hit) in &parsed {
                if let Some(p) = hit {
                    if p.s_num >= 1 {
                        let ok_in_cur = tmdb_ep_maps
                            .get(&p.s_num)
                            .map(|m| m.contains_key(&p.ep_int))
                            .unwrap_or(false);
                        if !ok_in_cur {
                            if let Some(cands) = ep_to_seasons.get(&p.ep_int) {
                                if cands.len() == 1 {
                                    target_map.insert((p.s_num, p.ep_int), (cands[0], p.ep_int));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    }

    let mut out = Vec::with_capacity(parsed.len());
    for (it, hit) in parsed {
        if let Some(p) = hit {
            let (new_s, new_ep) = target_map
                .get(&(p.s_num, p.ep_int))
                .copied()
                .unwrap_or((p.s_num, p.ep_int));
            let delta = new_ep - p.ep_int;
            let new_ep_end = p.ep_end.map(|e2| (e2 + delta).max(1));

            if new_s != p.s_num || new_ep != p.ep_int {
                let bn = it.dst.file_name().unwrap().to_string_lossy();
                let end_str = new_ep_end.map(|e2| format!("-E{:02}", e2)).unwrap_or_default();
                let new_tok = format!("S{:02}E{:02}{}{}", new_s, new_ep, p.dec, end_str);
                let new_bn = format!("{}{}{}", &bn[..p.start], new_tok, &bn[p.end..]);

                let old_s_folder = format!("Season {:02}", p.s_num);
                let new_s_folder = format!("Season {:02}", new_s);
                let new_dst = match (
                    it.dst.parent(),
                    it.dst.parent().and_then(|d| d.parent()),
                    it.dst.parent().and_then(|d| d.file_name()).and_then(|s| s.to_str()),
                ) {
                    (Some(_), Some(show_root), Some(sf)) if sf == old_s_folder => {
                        show_root.join(new_s_folder).join(&new_bn)
                    }
                    (Some(dir), _, _) => dir.join(&new_bn),
                    _ => PathBuf::from(&new_bn),
                };

                out.push(RenameItem {
                    src: it.src,
                    dst: new_dst,
                    kind: it.kind,
                });
                continue;
            }
        }
        out.push(it);
    }

    out.sort_by(|a, b| {
        (a.kind.sort_rank(), a.dst.to_string_lossy().to_string())
            .cmp(&(b.kind.sort_rank(), b.dst.to_string_lossy().to_string()))
    });

    let cols = find_item_collisions(&out);
    let warn = if warnings.is_empty() {
        None
    } else {
        Some(warnings.join("；"))
    };
    (out, cols, warn)
}

/// Return {display_dst: [src_paths...]} for destinations targeted by >1 sources.
pub fn find_collision_map(items: &[RenameItem]) -> BTreeMap<PathBuf, Vec<PathBuf>> {
    let mut grouped: HashMap<String, (PathBuf, Vec<PathBuf>)> = HashMap::new();
    for it in items {
        let k = path_key(&it.dst);
        grouped
            .entry(k)
            .or_insert_with(|| (it.dst.clone(), Vec::new()))
            .1
            .push(it.src.clone());
    }
    let mut out = BTreeMap::new();
    for (_k, (dst, srcs)) in grouped {
        if srcs.len() > 1 {
            out.insert(dst, srcs);
        }
    }
    out
}

pub fn find_item_collisions(items: &[RenameItem]) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for it in items {
        *counts.entry(path_key(&it.dst)).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .filter_map(|(k, v)| if v > 1 { Some(k) } else { None })
        .collect()
}

pub fn validate_all_plans(plans: &mut [FolderPlan], check_disk: bool) {
    let mut global_dst: HashMap<String, usize> = HashMap::new();
    let mut all_srcs: HashSet<String> = HashSet::new();
    for p in plans.iter() {
        if p.executed {
            continue;
        }
        for it in &p.items {
            *global_dst.entry(path_key(&it.dst)).or_insert(0) += 1;
            all_srcs.insert(path_key(&it.src));
        }
    }

    for p in plans.iter_mut() {
        if p.executed || p.items.is_empty() {
            continue;
        }
        let mut cols: Vec<String> = Vec::new();
        let mut disk_hits = 0usize;
        for it in &p.items {
            let dk = path_key(&it.dst);
            let sk = path_key(&it.src);
            if global_dst.get(&dk).copied().unwrap_or(0) > 1 {
                if !cols.contains(&dk) {
                    cols.push(dk);
                }
            } else if check_disk
                && dk != sk
                && !all_srcs.contains(&dk)
                && it.dst.exists()
                && !cols.contains(&dk)
            {
                cols.push(dk);
                disk_hits += 1;
            }
        }
        p.collisions = cols;
        if !p.collisions.is_empty() {
            if disk_hits == p.collisions.len() {
                p.status = super::PlanStatus::TargetExists(p.collisions.len());
            } else {
                p.status = super::PlanStatus::Collision(p.collisions.len());
            }
        } else if matches!(
            p.status,
            super::PlanStatus::Collision(_) | super::PlanStatus::TargetExists(_)
        ) {
            p.status = super::PlanStatus::Ready;
        }
    }
}

pub fn attach_episode_titles<F>(
    items: Vec<RenameItem>,
    mut season_fetcher: F,
    tmdb_id: i64,
) -> (Vec<RenameItem>, Vec<String>, Option<String>)
where
    F: FnMut(i64, i32) -> Result<HashMap<i32, String>, String>,
{
    if tmdb_id == 0 {
        let cols = find_item_collisions(&items);
        return (items, cols, None);
    }

    static RE_SE: OnceLock<Regex> = OnceLock::new();
    static RE_GENERIC_EP: OnceLock<Regex> = OnceLock::new();
    let re_se = RE_SE.get_or_init(|| {
        Regex::new(r"(S(\d{2})E(\d{2,4})(?:-E\d{2,4})?(?:\s*-\s*Part\d+)?)(?:\s+\[[^\]]+\])?")
            .unwrap()
    });
    let re_gen_ep = RE_GENERIC_EP.get_or_init(|| {
        Regex::new(r"(?i)^(?:第\s*\d+\s*[集话話]|Episode\s*\d+|EP\.?\s*\d+|OVA\s*\d*|SP\s*\d*)$")
            .unwrap()
    });

    let mut seasons_needed = BTreeSet::new();
    let mut parsed: Vec<ParsedEpisodeTuple> = Vec::with_capacity(items.len());

    for it in items {
        let mut hit = None;
        if it.kind == ItemKind::Main {
            if let Some(bn) = it.dst.file_name().and_then(|s| s.to_str()) {
                if let Some(c) = re_se.captures(bn) {
                    let full_m = c.get(0).unwrap();
                    let tok_m = c.get(1).unwrap();
                    let ep_end = c.get(3).unwrap().end();
                    let after_ep = &bn[ep_end..];
                    let is_decimal = after_ep.starts_with('.')
                        && after_ep.as_bytes().get(1).map(|b| b.is_ascii_digit()).unwrap_or(false);
                    if !is_decimal {
                        if let (Ok(s_num), Ok(ep_num)) = (c[2].parse::<i32>(), c[3].parse::<i32>()) {
                            seasons_needed.insert(s_num);
                            hit = Some((
                                full_m.start(),
                                full_m.end(),
                                tok_m.as_str().to_string(),
                                s_num,
                                ep_num,
                            ));
                        }
                    }
                }
            }
        }
        parsed.push((it, hit));
    }

    let mut ep_map: HashMap<(i32, i32), String> = HashMap::new();
    let mut warnings: Vec<String> = Vec::new();
    for s_num in seasons_needed {
        match season_fetcher(tmdb_id, s_num) {
            Ok(map) => {
                for (ep_num, title) in map {
                    ep_map.insert((s_num, ep_num), title);
                }
            }
            Err(e) => warnings.push(format!("Season {:02} 集名获取失败: {}", s_num, e)),
        }
    }

    let mut out = Vec::with_capacity(parsed.len());
    for (it, hit) in parsed {
        if let Some((start, end, se_tok, s_num, ep_num)) = hit {
            if let Some(raw_t) = ep_map.get(&(s_num, ep_num)) {
                let trimmed = raw_t.trim();
                if !trimmed.is_empty() && !re_gen_ep.is_match(trimmed) {
                    let safe_t = sanitize_filename(trimmed, 80);
                    let bn = it.dst.file_name().unwrap().to_string_lossy();
                    let new_bn = format!("{}{} [{}]{}", &bn[..start], se_tok, safe_t, &bn[end..]);
                    let new_dst = it
                        .dst
                        .parent()
                        .map(|p| p.join(&new_bn))
                        .unwrap_or_else(|| PathBuf::from(&new_bn));
                    out.push(RenameItem {
                        src: it.src,
                        dst: new_dst,
                        kind: it.kind,
                    });
                    continue;
                }
            }
        }
        out.push(it);
    }

    let cols = find_item_collisions(&out);
    let warn = if warnings.is_empty() {
        None
    } else {
        Some(warnings.join("；"))
    };
    (out, cols, warn)
}

/// Append '（TMDB Season Name）' to Season XX folder when TMDB has a non-generic season name.
pub fn attach_season_names<F>(
    items: Vec<RenameItem>,
    mut seasons_fetcher: F,
    tmdb_id: i64,
) -> (Vec<RenameItem>, Vec<String>, Option<String>)
where
    F: FnMut(i64) -> Result<HashMap<i32, String>, String>,
{
    if tmdb_id == 0 {
        let cols = find_item_collisions(&items);
        return (items, cols, None);
    }

    let season_names = match seasons_fetcher(tmdb_id) {
        Ok(m) => m,
        Err(e) => {
            let cols = find_item_collisions(&items);
            return (items, cols, Some(format!("季名获取失败: {}", e)));
        }
    };
    if season_names.is_empty() {
        let cols = find_item_collisions(&items);
        return (items, cols, None);
    }

    static RE_SEASON_DIR: OnceLock<Regex> = OnceLock::new();
    static RE_GENERIC_NAME: OnceLock<Regex> = OnceLock::new();
    let re_sdir = RE_SEASON_DIR.get_or_init(|| Regex::new(r"^Season (\d{2})$").unwrap());
    let re_gen =
        RE_GENERIC_NAME.get_or_init(|| Regex::new(r"(?i)^(?:第\s*\d+\s*季|Season\s*\d+)$").unwrap());

    let mut out = Vec::with_capacity(items.len());
    for it in items {
        if matches!(it.kind, ItemKind::Main | ItemKind::Metadata) {
            if let (Some(d_dir), Some(bn)) = (it.dst.parent(), it.dst.file_name()) {
                if let (Some(parent_dir), Some(season_folder)) =
                    (d_dir.parent(), d_dir.file_name().and_then(|s| s.to_str()))
                {
                    if let Some(c) = re_sdir.captures(season_folder) {
                        if let Ok(s_num) = c[1].parse::<i32>() {
                            if let Some(raw_name) = season_names.get(&s_num) {
                                let trimmed = raw_name.trim();
                                if !trimmed.is_empty() && !re_gen.is_match(trimmed) {
                                    let safe_name = sanitize_filename(trimmed, 80);
                                    let new_season_folder = format!("{}（{}）", season_folder, safe_name);
                                    out.push(RenameItem {
                                        src: it.src,
                                        dst: parent_dir.join(new_season_folder).join(bn),
                                        kind: it.kind,
                                    });
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
        }
        out.push(it);
    }

    let cols = find_item_collisions(&out);
    (out, cols, None)
}

/// Resolve date-named TV files (`YYYY-MM-DD` / `YYYYMMDD`) against TMDB episode `air_date` metadata
/// into canonical `Season XX/<Show> SxxExx<ext>` targets (default: `keep_version_tag = false`).
pub fn resolve_air_date_episodes<FD>(
    items: Vec<RenameItem>,
    show_base_title: &str,
    season_nums: &[i32],
    details_fetcher: FD,
) -> Vec<RenameItem>
where
    FD: FnMut(i32) -> Result<Vec<crate::tmdb_client::EpisodeDetail>, String>,
{
    resolve_air_date_episodes_with_opts(items, show_base_title, season_nums, false, details_fetcher)
}

/// Resolve date-named TV files against TMDB episode `air_date` metadata while respecting
/// `keep_version_tag` and multi-version slot rules so videos and untagged sibling subtitles stay aligned.
pub fn resolve_air_date_episodes_with_opts<FD>(
    mut items: Vec<RenameItem>,
    show_base_title: &str,
    season_nums: &[i32],
    keep_version_tag: bool,
    mut details_fetcher: FD,
) -> Vec<RenameItem>
where
    FD: FnMut(i32) -> Result<Vec<crate::tmdb_client::EpisodeDetail>, String>,
{
    static RE_HAS_SXE: OnceLock<Regex> = OnceLock::new();
    let re_sxe = RE_HAS_SXE.get_or_init(|| Regex::new(r"S\d{2}E\d{2,4}").unwrap());

    let mut date_indices: Vec<(usize, String)> = Vec::new();
    for (idx, it) in items.iter().enumerate() {
        if it.kind != ItemKind::Main {
            continue;
        }
        let dst_bn = it.dst.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if re_sxe.is_match(dst_bn) {
            continue;
        }
        let src_bn = it.src.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if let Some(ad) = super::episode::extract_air_date(dst_bn)
            .or_else(|| super::episode::extract_air_date(src_bn))
        {
            date_indices.push((idx, ad));
        }
    }
    if date_indices.is_empty() || season_nums.is_empty() {
        return items;
    }

    let mut air_map: HashMap<String, (i32, i32)> = HashMap::new();
    for &s_num in season_nums {
        if let Ok(eps) = details_fetcher(s_num) {
            for ep in eps {
                if !ep.air_date.is_empty() {
                    air_map
                        .entry(ep.air_date)
                        .or_insert((ep.season_number, ep.episode_number));
                }
            }
        }
    }
    if air_map.is_empty() {
        return items;
    }

    struct ResolvedDateEntry {
        idx: usize,
        s_num: i32,
        ep_num: i32,
        part_tag: String,
        ver_suffix: String,
        use_ext: String,
        is_sub: bool,
    }

    type AirSlotKey = (i32, i32, String);
    type AirDirVerMap = HashMap<(AirSlotKey, String), Vec<String>>;
    let mut entries: Vec<ResolvedDateEntry> = Vec::new();
    let mut vid_counts: HashMap<AirSlotKey, usize> = HashMap::new();
    let mut dir_versions: AirDirVerMap = HashMap::new();

    for (idx, ad) in date_indices {
        let Some(&(s_num, ep_num)) = air_map.get(&ad) else {
            continue;
        };
        let it = &items[idx];
        let src_bn = it.src.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let (_, ext_only) = super::query::split_ext_pair(src_bn);
        let is_sub = super::query::SUB_EXT.contains(&ext_only.to_lowercase().as_str());
        let (stem, full_ext) = super::query::split_media_ext(src_bn);
        let ver_suffix = if keep_version_tag {
            super::episode::extract_version_tag(&stem)
        } else {
            String::new()
        };
        let part_tag = super::episode::extract_part_tag(src_bn);
        let dst_bn = it.dst.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let (_, dst_ext) = super::query::split_media_ext(dst_bn);
        let use_ext = if dst_ext.is_empty() {
            full_ext
        } else {
            dst_ext
        };

        let slot_key = (s_num, ep_num, part_tag.clone());
        if !is_sub {
            *vid_counts.entry(slot_key.clone()).or_insert(0) += 1;
            if !ver_suffix.is_empty() {
                let dkey = it.src.parent().map(path_key).unwrap_or_default();
                let list = dir_versions.entry((slot_key, dkey)).or_default();
                if !list.iter().any(|v| v == &ver_suffix) {
                    list.push(ver_suffix.clone());
                }
            }
        }
        entries.push(ResolvedDateEntry {
            idx,
            s_num,
            ep_num,
            part_tag,
            ver_suffix,
            use_ext,
            is_sub,
        });
    }

    let safe_base = super::query::strip_year_suffix(&sanitize_filename(show_base_title, 160));
    let mut changed = false;
    for e in entries {
        let it = &mut items[e.idx];
        let slot_key = (e.s_num, e.ep_num, e.part_tag.clone());
        let cnt = vid_counts.get(&slot_key).copied().unwrap_or(0);
        let eff_ver = if cnt <= 1 {
            String::new()
        } else if !e.is_sub || !e.ver_suffix.is_empty() {
            e.ver_suffix
        } else {
            let dkey = it.src.parent().map(path_key).unwrap_or_default();
            match dir_versions.get(&(slot_key, dkey)) {
                Some(v) if v.len() == 1 => v[0].clone(),
                _ => String::new(),
            }
        };

        let new_bn = format!(
            "{} S{:02}E{:02}{}{}{}",
            safe_base, e.s_num, e.ep_num, e.part_tag, eff_ver, e.use_ext
        );
        if let Some(d_dir) = it.dst.parent() {
            let show_root = d_dir
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|sf| sf.starts_with("Season "))
                .and_then(|_| d_dir.parent())
                .unwrap_or(d_dir);
            it.dst = show_root.join(format!("Season {:02}", e.s_num)).join(new_bn);
            changed = true;
        }
    }

    if changed {
        super::sync_episode_metadata_names(&mut items);
    }
    items
}

/// Align local `(S, E)` items against a TMDB Episode Group (e.g. DVD order or Absolute order),
/// rewriting matched items to canonical TMDB `(aired_season, aired_episode)` coordinates.
/// Returns `Some(rewritten)` only when at least 70% of local `S>=1` episodes match and zero collisions result.
pub fn reconcile_with_episode_group(
    items: &[RenameItem],
    entries: &[crate::tmdb_client::EpisodeGroupEntry],
) -> Option<Vec<RenameItem>> {
    if entries.is_empty() || items.is_empty() {
        return None;
    }
    static RE_TOK: OnceLock<Regex> = OnceLock::new();
    let re_tok =
        RE_TOK.get_or_init(|| Regex::new(r"S(\d{2})E(\d{2,4})(\.\d)?(?:-E(\d{2,4}))?").unwrap());

    let group_map: HashMap<(i32, i32), &crate::tmdb_client::EpisodeGroupEntry> = entries
        .iter()
        .map(|e| ((e.group_season, e.group_episode), e))
        .collect();

    let single_abs_group = entries.iter().all(|e| e.group_season == 1);
    let mut local_total = 0usize;
    let mut matched = 0usize;
    let mut changed_any = false;

    let mut out = Vec::with_capacity(items.len());
    for it in items {
        if it.kind != ItemKind::Main {
            out.push(it.clone());
            continue;
        }
        let bn = it.dst.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let Some(c) = re_tok.captures(bn) else {
            out.push(it.clone());
            continue;
        };
        let (Ok(s_num), Ok(ep_int)) = (c[1].parse::<i32>(), c[2].parse::<i32>()) else {
            out.push(it.clone());
            continue;
        };
        let dec = c.get(3).map(|m| m.as_str()).unwrap_or("");
        if s_num < 1 || !dec.is_empty() {
            out.push(it.clone());
            continue;
        }
        local_total += 1;
        let hit = group_map
            .get(&(s_num, ep_int))
            .or_else(|| if single_abs_group { group_map.get(&(1, ep_int)) } else { None });
        if let Some(entry) = hit {
            matched += 1;
            let new_s = entry.aired_season;
            let new_ep = entry.aired_episode;
            if new_s != s_num || new_ep != ep_int {
                changed_any = true;
                let full = c.get(0).unwrap();
                let new_tok = format!("S{:02}E{:02}", new_s, new_ep);
                let new_bn = format!("{}{}{}", &bn[..full.start()], new_tok, &bn[full.end()..]);
                let old_s_folder = format!("Season {:02}", s_num);
                let new_s_folder = format!("Season {:02}", new_s);
                let new_dst = match (
                    it.dst.parent(),
                    it.dst.parent().and_then(|d| d.parent()),
                    it.dst.parent().and_then(|d| d.file_name()).and_then(|s| s.to_str()),
                ) {
                    (Some(_), Some(show_root), Some(sf)) if sf == old_s_folder => {
                        show_root.join(new_s_folder).join(&new_bn)
                    }
                    (Some(dir), _, _) => dir.join(&new_bn),
                    _ => PathBuf::from(&new_bn),
                };
                out.push(RenameItem {
                    src: it.src.clone(),
                    dst: new_dst,
                    kind: it.kind.clone(),
                });
                continue;
            }
        }
        out.push(it.clone());
    }

    if local_total == 0 || !changed_any || matched * 10 < local_total * 7 {
        return None;
    }
    super::sync_episode_metadata_names(&mut out);
    if !find_item_collisions(&out).is_empty() {
        return None;
    }
    Some(out)
}
