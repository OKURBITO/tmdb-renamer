use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

use super::query::{path_key, sanitize_filename};
use super::{FolderPlan, ItemKind, RenameItem};

type ParsedEpisodeTuple = (RenameItem, Option<(usize, usize, String, i32, i32)>);

/// Align multi-season episode numbers and drifted seasons using TMDB metadata:
/// - For seasonal TMDB series (seasons starting at E01), subtracts continuous absolute offsets
///   when local Season 2+ continues from Season 1's max episode.
/// - For continuous-numbered TMDB series (e.g. One Piece where S02 starts at 62, S21 starts at 892),
///   keeps continuous episode numbers intact and relocates episodes whose local Season folder drifted
///   into the unique matching TMDB Season.
pub fn reconcile_tv_episodes<FS, FE>(
    items: Vec<RenameItem>,
    mut seasons_fetcher: FS,
    mut season_fetcher: FE,
    tmdb_id: i64,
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

    let (tmdb_seasons, has_tmdb_s0): (Vec<i32>, bool) = match seasons_fetcher(tmdb_id) {
        Ok(map) => {
            let has_s0 = map.contains_key(&0);
            let mut ks: Vec<i32> = map.keys().copied().filter(|&k| k > 0).collect();
            ks.sort_unstable();
            (ks, has_s0)
        }
        Err(_) => {
            let out: Vec<RenameItem> = parsed.into_iter().map(|(it, _)| it).collect();
            let cols = find_item_collisions(&out);
            return (out, cols, None);
        }
    };

    let mut tmdb_ep_maps: HashMap<i32, HashMap<i32, String>> = HashMap::new();
    let mut warnings: Vec<String> = Vec::new();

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

    let mut target_map: HashMap<(i32, i32), (i32, i32)> = HashMap::new();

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
            if *s > 1 && tmdb_ep_maps.contains_key(s) {
                let candidate_off = if prev_tmdb_max > 0 && mn > prev_tmdb_max {
                    Some(prev_tmdb_max)
                } else if prev_local_max > 0 && mn == prev_local_max + 1 {
                    Some(prev_local_max)
                } else {
                    None
                };
                if let (Some(off), Some(m)) = (candidate_off, tmdb_ep_maps.get(s)) {
                    if m.contains_key(&(mn - off)) && !m.contains_key(&mn) {
                        for &ep_int in eps {
                            target_map.insert((*s, ep_int), (*s, (ep_int - off).max(1)));
                        }
                    }
                }
            }
            prev_local_max = mx;
            prev_tmdb_max = if tmdb_max > 0 { prev_tmdb_max + tmdb_max } else { 0 };
        }

        // Split-cour seasons folded into an earlier TMDB season (e.g. S1+S2 -> TMDB S01 1..24)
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
