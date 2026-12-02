use crate::config::MediaType;
use crate::tmdb_client::TMDBMatch;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::episode::cn_num_to_i32;

fn to_roman_sequel(n: i32) -> Option<&'static str> {
    match n {
        2 => Some("II"),
        3 => Some("III"),
        4 => Some("IV"),
        5 => Some("V"),
        6 => Some("VI"),
        7 => Some("VII"),
        8 => Some("VIII"),
        9 => Some("IX"),
        10 => Some("X"),
        11 => Some("XI"),
        12 => Some("XII"),
        _ => None,
    }
}

fn num_to_cn_sequel(n: i32) -> Option<&'static str> {
    match n {
        2 => Some("二"),
        3 => Some("三"),
        4 => Some("四"),
        5 => Some("五"),
        6 => Some("六"),
        7 => Some("七"),
        8 => Some("八"),
        9 => Some("九"),
        10 => Some("十"),
        _ => None,
    }
}

/// Normalize candidate series base titles (stripping year parens and leading English articles).
pub fn build_sequel_base_names(raw_candidates: &[&str]) -> Vec<String> {
    static RE_YEAR_END: OnceLock<Regex> = OnceLock::new();
    let re_yr = RE_YEAR_END
        .get_or_init(|| Regex::new(r"\s*[\(\[（【](?:19|20)\d{2}[\)\]）】]\s*$").unwrap());

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_unique = |s: String| {
        let trimmed = s.trim().to_string();
        if !trimmed.is_empty() {
            let key = trimmed.to_lowercase();
            if seen.insert(key) {
                out.push(trimmed);
            }
        }
    };

    for &raw in raw_candidates {
        let cleaned = re_yr.replace(raw.trim(), "").trim().to_string();
        if cleaned.is_empty() {
            continue;
        }
        push_unique(cleaned.clone());
        let lower = cleaned.to_lowercase();
        for art in ["the ", "a ", "an "] {
            if lower.starts_with(art) && cleaned.len() > art.len() {
                push_unique(cleaned[art.len()..].trim().to_string());
            }
        }
    }
    out
}

/// Build prioritized TMDB search queries for a standalone sequel corresponding to local `Season s_num` (`>= 2`).
pub fn build_sequel_search_queries(base_names: &[String], s_num: i32) -> Vec<String> {
    let mut queries = Vec::new();
    let mut seen = HashSet::new();
    let mut push_q = |q: String| {
        let t = q.trim().to_string();
        if !t.is_empty() && seen.insert(t.to_lowercase()) {
            queries.push(t);
        }
    };

    let roman = to_roman_sequel(s_num);
    let cn = num_to_cn_sequel(s_num);

    for b in base_names {
        let has_non_ascii = !b.is_ascii();
        if let Some(r) = roman {
            push_q(format!("{} {}", b, r));
        }
        if has_non_ascii {
            push_q(format!("{}{}", b, s_num));
            if let Some(c) = cn {
                push_q(format!("{}第{}季", b, c));
            }
        }
        push_q(format!("{} {}", b, s_num));
    }
    for b in base_names {
        push_q(b.clone());
    }
    queries
}

fn norm_base_char(c: char) -> Option<char> {
    if c.is_ascii_alphanumeric() {
        Some(c.to_ascii_lowercase())
    } else if !c.is_whitespace()
        && !matches!(
            c,
            ':' | '：'
                | '-'
                | '－'
                | '_'
                | '.'
                | '·'
                | '!'
                | '！'
                | '?'
                | '？'
                | ','
                | '，'
                | '、'
                | '\''
                | '"'
        )
    {
        Some(c)
    } else {
        None
    }
}

/// If `title` starts with one of `base_names`, return the trailing remainder after the base title.
fn strip_base_prefix(title: &str, base_names: &[String]) -> Option<String> {
    static RE_YEAR_END: OnceLock<Regex> = OnceLock::new();
    let re_yr = RE_YEAR_END
        .get_or_init(|| Regex::new(r"\s*[\(\[（【](?:19|20)\d{2}[\)\]）】]\s*$").unwrap());
    let cleaned = re_yr.replace(title.trim(), "").trim().to_string();
    if cleaned.is_empty() {
        return None;
    }

    let mut t_norm = String::new();
    let mut t_end_bytes: Vec<usize> = Vec::new();
    for (idx, ch) in cleaned.char_indices() {
        if let Some(nc) = norm_base_char(ch) {
            t_norm.push(nc);
            t_end_bytes.push(idx + ch.len_utf8());
        }
    }
    if t_norm.is_empty() {
        return None;
    }

    let mut bases_sorted: Vec<&String> = base_names.iter().collect();
    bases_sorted.sort_by_key(|b| std::cmp::Reverse(b.chars().count()));

    for base in bases_sorted {
        let b_norm: String = base.chars().filter_map(norm_base_char).collect();
        if b_norm.is_empty() {
            continue;
        }
        if t_norm.starts_with(&b_norm) {
            let b_chars = b_norm.chars().count();
            if let Some(&byte_end) = t_end_bytes.get(b_chars.saturating_sub(1)) {
                return Some(cleaned[byte_end..].to_string());
            }
        }
    }
    None
}

/// Extract an explicit sequel ordinal (`2`, `3`, ...) from the suffix after the base title.
pub fn extract_sequel_num_from_rem(rem: &str) -> Option<i32> {
    static RE_CN_SEQ: OnceLock<Regex> = OnceLock::new();
    static RE_EN_SEQ: OnceLock<Regex> = OnceLock::new();
    static RE_ARABIC_SEQ: OnceLock<Regex> = OnceLock::new();

    let s = rem.trim();
    if s.is_empty() {
        return None;
    }

    let re_cn =
        RE_CN_SEQ.get_or_init(|| Regex::new(r"第([一二三四五六七八九十\d]+)[季部辑篇]").unwrap());
    if let Some(c) = re_cn.captures(s) {
        if let Some(n) = cn_num_to_i32(&c[1]) {
            if (1..=20).contains(&n) {
                return Some(n);
            }
        }
    }

    let re_en = RE_EN_SEQ
        .get_or_init(|| Regex::new(r"(?i)(?:Season|Series|Part|Vol\.?)\s*(\d{1,2})(?:\b|$)").unwrap());
    if let Some(c) = re_en.captures(s) {
        if let Ok(n) = c[1].parse::<i32>() {
            if (1..=20).contains(&n) {
                return Some(n);
            }
        }
    }

    const ROMAN_PAIRS: &[(&str, i32)] = &[
        ("XII", 12),
        ("XI", 11),
        ("IX", 9),
        ("VIII", 8),
        ("VII", 7),
        ("VI", 6),
        ("IV", 4),
        ("III", 3),
        ("II", 2),
        ("X", 10),
        ("V", 5),
        ("I", 1),
    ];
    let bytes = s.as_bytes();
    for &(tok, val) in ROMAN_PAIRS {
        for (pos, _) in s.match_indices(tok) {
            let before_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
            let end = pos + tok.len();
            let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if before_ok && after_ok {
                return Some(val);
            }
        }
    }

    let re_ar = RE_ARABIC_SEQ
        .get_or_init(|| Regex::new(r"(?:^|[^0-9A-Za-z])([1-9]\d?)(?:[^0-9A-Za-z]|$)").unwrap());
    if let Some(c) = re_ar.captures(s) {
        if let Ok(n) = c[1].parse::<i32>() {
            if (1..=19).contains(&n) {
                return Some(n);
            }
        }
    }
    None
}

/// Fast precheck before fetching `/season/1` episodes: verifies base title overlap, sequel ordinal, and year >= `min_year`.
pub fn sequel_title_precheck(
    cand: &TMDBMatch,
    base_names: &[String],
    target_s: i32,
    min_year: Option<i32>,
) -> Option<(bool, i32)> {
    if cand.media_type != MediaType::Tv {
        return None;
    }

    let title_rem = strip_base_prefix(&cand.title, base_names);
    let orig_rem = strip_base_prefix(&cand.original_title, base_names);
    if title_rem.is_none() && orig_rem.is_none() {
        return None;
    }

    let seq_t = title_rem.as_deref().and_then(extract_sequel_num_from_rem);
    let seq_o = orig_rem.as_deref().and_then(extract_sequel_num_from_rem);
    if seq_t.is_some() && seq_t != Some(target_s) {
        return None;
    }
    if seq_o.is_some() && seq_o != Some(target_s) {
        return None;
    }
    let seq_matched = seq_t == Some(target_s) || seq_o == Some(target_s);

    let cand_yr = cand.year.trim().parse::<i32>().ok();
    let mut year_bonus = 0i32;
    if let (Some(my), Some(cy)) = (min_year, cand_yr) {
        if cy < my {
            return None;
        }
        if cy > my {
            year_bonus = 20;
        }
    }
    Some((seq_matched, year_bonus))
}

/// Score whether `cand` is a valid standalone TMDB sequel TV entry matching local `Season target_s` (`>= 2`).
/// Allows >= 85% episode match (or at most 1 extra uncatalogued recap/E00 episode) instead of requiring rigid 100%.
pub fn score_sequel_candidate(
    cand: &TMDBMatch,
    cand_s1_eps: &HashMap<i32, String>,
    base_names: &[String],
    target_s: i32,
    local_eps: &[i32],
    min_year: Option<i32>,
) -> Option<i32> {
    if cand_s1_eps.is_empty() || local_eps.is_empty() {
        return None;
    }
    let (seq_matched, year_bonus) = sequel_title_precheck(cand, base_names, target_s, min_year)?;

    let fit_cnt = local_eps.iter().filter(|e| cand_s1_eps.contains_key(e)).count();
    if fit_cnt == 0 {
        return None;
    }
    let high_hit = fit_cnt * 100 >= local_eps.len() * 85
        || (local_eps.len() >= 4 && fit_cnt + 1 >= local_eps.len() && fit_cnt == cand_s1_eps.len());
    if !high_hit {
        return None;
    }

    let fit_base = if fit_cnt == local_eps.len() { 50 } else { 35 };
    let exact_count_bonus = if cand_s1_eps.len() == fit_cnt { 40 } else { 10 };
    let seq_bonus = if seq_matched { 80 } else { 0 };
    let total = fit_base + exact_count_bonus + year_bonus + seq_bonus;

    if total >= 100 {
        Some(total)
    } else {
        None
    }
}
