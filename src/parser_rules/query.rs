use crate::config::MediaTypePref;
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::episode::{detect_season_in_text, extract_episode_range};

pub const VIDEO_EXT: &[&str] = &[".mkv", ".mp4", ".avi", ".ts", ".m2ts", ".mov", ".wmv", ".flv"];
pub const SUB_EXT: &[&str] = &[
    ".ass", ".ssa", ".srt", ".vtt", ".sub", ".idx", ".sup", ".mks", ".mka",
];
pub const METADATA_EXT: &[&str] = &[".nfo", ".jpg", ".jpeg", ".png", ".webp", ".tbn"];

const WIN_RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL",
    "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
    "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const SUB_LANG_TOKENS: &[&str] = &[
    "sc", "tc", "chs", "cht", "zh", "cn", "gb", "big5", "chi", "zho",
    "hans", "hant", "tw", "hk", "sg",
    "en", "eng", "us", "uk",
    "jp", "jpn", "ja", "jap",
    "kr", "kor", "ko",
    "fr", "fre", "fra", "de", "ger", "deu", "es", "spa",
    "ru", "rus", "pt", "por", "it", "ita", "ar", "ara", "th", "tha", "vi", "vie",
    "forced", "default", "sdh", "cc", "hi", "commentary",
    "scjp", "tcjp", "jpsc", "jptc", "chsjp", "chtjp", "bilingual",
    "简", "繁", "简体", "繁体", "简日", "繁日", "中英", "双语", "中字", "内封",
];

pub fn norm_path_str(p: &str) -> PathBuf {
    let trimmed = p.trim();
    if trimmed.is_empty() {
        return PathBuf::new();
    }
    let is_unc = trimmed.starts_with("\\\\") || trimmed.starts_with("//");
    let stripped = trimmed.trim_end_matches(['/', '\\']);
    if stripped.is_empty() {
        return PathBuf::from(trimmed);
    }
    if is_unc {
        let rest = stripped.trim_start_matches(['/', '\\']);
        #[cfg(windows)]
        {
            PathBuf::from(format!("\\\\{}", rest.replace('/', "\\")))
        }
        #[cfg(not(windows))]
        {
            PathBuf::from(format!("//{}", rest.replace('\\', "/")))
        }
    } else {
        #[cfg(windows)]
        {
            let mut s = stripped.replace('/', "\\");
            if s.len() == 2 && s.as_bytes()[1] == b':' {
                s.push('\\');
            }
            PathBuf::from(s)
        }
        #[cfg(not(windows))]
        {
            PathBuf::from(stripped)
        }
    }
}

pub fn path_key(p: &Path) -> String {
    p.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

pub fn sanitize_filename(name: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            ':' => out.push('：'),
            '/' | '\\' | '*' | '|' => out.push(' '),
            '?' => out.push('？'),
            '"' => out.push('\''),
            '<' => out.push('('),
            '>' => out.push(')'),
            _ => out.push(ch),
        }
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cleaned = collapsed.trim_matches([' ', '.']).to_string();
    if cleaned.is_empty() {
        return "_".to_string();
    }
    if WIN_RESERVED.contains(&cleaned.to_uppercase().as_str()) {
        cleaned.push('_');
    }
    if cleaned.chars().count() > max_len {
        cleaned = cleaned
            .chars()
            .take(max_len)
            .collect::<String>()
            .trim_end_matches([' ', '.'])
            .to_string();
    }
    cleaned
}

fn current_year_upper_bound() -> i32 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let approx_year = 1970 + (secs / 31_556_952) as i32;
    approx_year + 2
}

pub fn is_plausible_release_year(y: i32) -> bool {
    (1920..=current_year_upper_bound()).contains(&y)
}

pub fn has_explicit_tv_marker(text: &str) -> bool {
    static RE_TV_MARKER: OnceLock<Regex> = OnceLock::new();
    let re = RE_TV_MARKER.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[\s._\-\[\(])(?:S\d{1,2}E\d{1,4}|Season[\s._-]?\d+|第[一二三四五六七八九十\d]+季)(?:$|[\s._\-\]\)])",
        )
        .unwrap()
    });
    re.is_match(text)
}

pub fn has_tv_batch_hint(text: &str) -> bool {
    static RE_TV_HINT: OnceLock<Regex> = OnceLock::new();
    let re = RE_TV_HINT.get_or_init(|| {
        Regex::new(
            r"(?i)(?:全\s*\d+\s*[集回期话]|更至\s*\d+\s*集|更新至\s*第?\d+\s*集|全集|全[一二三四五六七八九十\d]+[季部]|第?[一二三四五六七八九十\d]+\s*[-~+、]\s*[一二三四五六七八九十\d]+\s*[季部]|第[一二三四五六七八九十\d]+[季部]|S\d{1,2}\s*\+\s*S\d{1,2}|TV\s*\+|(?:^|[\s._\-\[\(])(?:EP?\d{1,4}(?:[-~]EP?\d{1,4})?|S\d{1,2}(?:[-~]S?\d{1,2})?)(?:$|[\s._\-\]\)]))",
        )
        .unwrap()
    });
    has_explicit_tv_marker(text) || re.is_match(text)
}

fn unwrap_or_strip_leading_groups(input: &str) -> String {
    static RE_ONE_LEAD: OnceLock<Regex> = OnceLock::new();
    static RE_ALL_BRACKETS: OnceLock<Regex> = OnceLock::new();
    let re_one = RE_ONE_LEAD.get_or_init(|| Regex::new(r"^[\[【]([^\]】]+)[\]】]\s*").unwrap());
    let re_all = RE_ALL_BRACKETS.get_or_init(|| Regex::new(r"[\[【]([^\]】]+)[\]】]").unwrap());
    let mut s = input.trim().to_string();

    // Strip at most 1 leading [ReleaseGroup]/[Category] bracket when followed by remaining content
    if let Some(c) = re_one.captures(&s) {
        let full = c.get(0).unwrap();
        let inner = c[1].trim().to_string();
        let rest = s[full.end()..].trim().to_string();
        if rest.is_empty() {
            s = inner;
        } else {
            s = rest;
        }
    }

    // If what remains is a sequence of bracketed titles like "[命运石之门][Steins;Gate]" or "[TitleA / TitleB]",
    // unwrap and join them with " / " so multi-alias splitting picks up all titles cleanly.
    let outside = re_all.replace_all(&s, " ");
    if outside.trim().is_empty() {
        let parts: Vec<String> = re_all
            .captures_iter(&s)
            .map(|c| c[1].trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        if !parts.is_empty() {
            s = parts.join(" / ");
        }
    }
    s
}

pub fn clean_query_name(folder_name: &str) -> (String, Option<String>, MediaTypePref) {
    static RE_MOVIE_WORD: OnceLock<Regex> = OnceLock::new();
    static RE_BRACKET_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_PLAIN_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_BANNER: OnceLock<Regex> = OnceLock::new();
    static RE_BRACKET_TECH: OnceLock<Regex> = OnceLock::new();
    static RE_PAREN_COUR: OnceLock<Regex> = OnceLock::new();
    static RE_SEASON_CUT: OnceLock<Regex> = OnceLock::new();
    static RE_TECH_CUT: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL_GROUP: OnceLock<Regex> = OnceLock::new();

    let orig = folder_name.trim();
    let orig_lower = orig.to_lowercase();
    let re_movie = RE_MOVIE_WORD
        .get_or_init(|| Regex::new(r"(?i)(?:^|[^A-Za-z])movie(?:[^A-Za-z]|$)").unwrap());
    let is_tv_bundle = has_tv_batch_hint(orig);
    let guessed = if !is_tv_bundle
        && (orig.contains("剧场版")
            || orig.contains("电影版")
            || orig.contains("The Movie")
            || orig_lower.contains("gekijouban")
            || re_movie.is_match(orig))
    {
        MediaTypePref::Movie
    } else {
        MediaTypePref::Auto
    };

    let re_byr = RE_BRACKET_YEAR
        .get_or_init(|| Regex::new(r"[\(\[（【]((?:19|20)\d{2})[\)\]）】]").unwrap());
    let re_pyr = RE_PLAIN_YEAR
        .get_or_init(|| Regex::new(r"[\s._-]((?:19|20)\d{2})(?:[\s._-]|$)").unwrap());

    let bracket_yr = re_byr
        .captures(orig)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .filter(|s| s.parse::<i32>().map(is_plausible_release_year).unwrap_or(false));

    let mut plain_yr: Option<String> = None;
    let mut pyr_pos = 0usize;
    while pyr_pos < orig.len() {
        let Some(caps) = re_pyr.captures_at(orig, pyr_pos) else {
            break;
        };
        let Some(m) = caps.get(1) else {
            break;
        };
        if m.as_str().parse::<i32>().map(is_plausible_release_year).unwrap_or(false) {
            plain_yr = Some(m.as_str().to_string());
        }
        pyr_pos = m.end();
    }

    let year = bracket_yr.clone().or(plain_yr);

    static RE_BRACKET_TECH_ROUND: OnceLock<Regex> = OnceLock::new();
    static RE_BRACKET_TECH_CURLY: OnceLock<Regex> = OnceLock::new();
    static RE_LEAD_INDEX: OnceLock<Regex> = OnceLock::new();

    let re_banner = RE_BANNER.get_or_init(|| Regex::new(r"[★☆🔥💥🎬🌟][^★☆🔥💥🎬🌟]{1,30}[★☆🔥💥🎬🌟]").unwrap());
    let tech_inner = concat!(
        r"(?:",
        r"1080p?|2160p?|720p?|480p?|4K|1920[xX]1080|3840[xX]2160|1280[xX]720|BDRip|BDMV|BluRay|Blu-?Ray|WEB-?DL|WEBRip|HDTV|",
        r"HEVC|x\.?265|x\.?264|H\.?265|H\.?264|AV1|AVC|FLAC|Opus|AAC|DTS|DDP\d?|DD-?AC3|AC3|CRF\d+|",
        r"字幕|全\d+[集回期话]|简日双语|简繁日?内封|简繁外挂|简繁内嵌|简繁|简体内嵌|繁体内嵌|内封|招募|Ma10p|Hi10p|(?:10|8)-?bit|\d{2,3}fps|\d{2,3}帧|",
        r"夸克网盘|阿里云盘|百度网盘|UC网盘|最新热播|高码|修复版|纯净版|杜比视界|臻彩|更多资源|防失联|公众号|\d{1,2}月新番|",
        r"tmdbid\s*=|tmdb\s*-|",
        r"\bCHS\b|\bCHT\b|\bJPSC\b|\bJPTC\b|\bCHSJP\b|\bCHTJP\b|\bSC\b|\bTC\b|\bJAP\b|\bJPN\b|\bENG\b|\bBIG5\b|\bGB(?:_MP4)?\b|\bBaha\b|\bMP4\b|\bMKV\b|\bBatch\b|\bFin\b|\bReseed\b|\bYTS(?:\.MX)?\b|",
        r"Dual[- ]?Audio|Multi[- ]?Subs?|Eng[- ]?Subs?|Complete(?:\s+(?:Movie\s+)?Series)?|VOSTFR|SUBFRENCH",
        r")"
    );
    static RE_BRACKET_EXACT: OnceLock<Regex> = OnceLock::new();
    let re_btech_sq = RE_BRACKET_TECH.get_or_init(|| {
        Regex::new(&format!(r"(?i)[\[【][^\]】]*?{}[^\]】]*?[\]】]", tech_inner)).unwrap()
    });
    let re_btech_rd = RE_BRACKET_TECH_ROUND.get_or_init(|| {
        Regex::new(&format!(r"(?i)[\(（][^\)）]*?{}[^\)）]*?[\)）]", tech_inner)).unwrap()
    });
    let re_btech_cu = RE_BRACKET_TECH_CURLY.get_or_init(|| {
        Regex::new(&format!(r"(?i)\{{[^\}}]*?{}[^\}}]*?\}}", tech_inner)).unwrap()
    });
    let re_bexact = RE_BRACKET_EXACT.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)[\[\(【（]\s*(?:",
            r"(?:简体|繁体|中字|国语|粤语|日语|韩语)|",
            r"\d{1,3}\s*[-~]\s*\d{1,3}(?:\s*\+\s*(?:OVA|OAD|SP\d*|Movie))?(?:\s*合集)?|",
            r"(?:S\d+(?:\s*\+\s*S\d+)*(?:\s*\+\s*Movie)?\s*)?(?:MOVIE|OVA|OAD|WEB)?\s*(?:Reseed\s*)?(?:V\d+\s*)?(?:Fin|Batch)|",
            r"[0-9A-Fa-f]{8}",
            r")\s*[\]\)】）]"
        ))
        .unwrap()
    });
    let re_pcour = RE_PAREN_COUR
        .get_or_init(|| Regex::new(r"(?i)[\(\[（](?:Cour|Part)\s*\d+[\)\]）]").unwrap());
    let re_lidx = RE_LEAD_INDEX.get_or_init(|| Regex::new(r"^\d{1,2}\.\s+").unwrap());

    let mut s = re_banner.replace_all(orig, " ").to_string();
    s = re_btech_sq.replace_all(&s, " ").to_string();
    s = re_btech_rd.replace_all(&s, " ").to_string();
    s = re_btech_cu.replace_all(&s, " ").to_string();
    s = re_bexact.replace_all(&s, " ").to_string();
    s = re_pcour.replace_all(&s, " ").to_string();
    s = unwrap_or_strip_leading_groups(&s);
    s = re_lidx.replace(&s, "").to_string();
    s = re_byr
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let valid_release_yr = caps
                .get(1)
                .and_then(|m| m.as_str().parse::<i32>().ok())
                .map(is_plausible_release_year)
                .unwrap_or(false);
            if valid_release_yr {
                " ".to_string()
            } else {
                caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string()
            }
        })
        .to_string();

    s = s.replace('_', " ");
    let chars: Vec<char> = s.chars().collect();
    let mut dot_cleaned = String::with_capacity(s.len());
    for i in 0..chars.len() {
        if chars[i] == '.' {
            let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
            let next_digit = i + 1 < chars.len() && chars[i + 1].is_ascii_digit();
            let prev_multi_digit = i >= 2 && chars[i - 2].is_ascii_digit();
            let next_multi_digit = i + 2 < chars.len() && chars[i + 2].is_ascii_digit();
            if prev_digit && next_digit && !prev_multi_digit && !next_multi_digit {
                dot_cleaned.push('.');
            } else {
                dot_cleaned.push(' ');
            }
        } else {
            dot_cleaned.push(chars[i]);
        }
    }
    s = dot_cleaned;

    static RE_CJK_ATTACH_CUT: OnceLock<Regex> = OnceLock::new();
    let re_scut = RE_SEASON_CUT.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)\s+(?:",
            r"S\d{1,2}(?:[-~]S?\d{1,2})?(?:E\d{1,4})?|",
            r"(?:EP|Episode)\.?\s*\d{1,4}(?:\s*[-~]\s*(?:EP?)?\d{1,4})?|E\d{1,4}(?:\s*[-~]\s*E?\d{1,4})?|",
            r"Season\s*\d{1,2}(?:\b|[^0-9A-Za-z]|$)|\d{1,2}(?:st|nd|rd|th)\s+Season\b|",
            r"第[一二三四五六七八九十\d]+(?:[-~+、\s]*(?:第?[一二三四五六七八九十\d]+))?[季期部]|",
            r"\d{1,2}\s*[-~]\s*\d{1,2}\s*[季期部]|",
            r"全[一二三四五六七八九十\d]+[季期部]|",
            r"TV\s*\+",
            r").*$"
        ))
        .unwrap()
    });
    let re_tcut = RE_TECH_CUT.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)(?:^|\s)(?:",
            r"(?:2160p|1080p|720p|480p|4K|UHD|IMAX)(?:[^A-Za-z0-9]|$)|",
            r"(?:BDRip|BDMV|BluRay|Blu-Ray|WEB-DL|WEBRip|HDRip|DVDRip|Remux|BD|",
            r"HEVC|x265|x264|H265|H264|AV1|AVC|(?:10|8)-?bit|Ma10p|Hi10p|HDR|HDR10|DV|DoVi|",
            r"FLAC|Opus[\s._-]*\d+(?:\.\d)?|AAC|DTS|DTS-HD|TrueHD|AC3|DDP\d?|LPCM|CRF\d+|TVA|\d{2,3}fps|",
            r"KOREAN|JAPANESE|GERMAN|FRENCH|SPANISH|ITALIAN|CANTONESE|MANDARIN|CHINESE|MULTi|",
            r"REPACK|PROPER|REMASTERED|EXTENDED|UNRATED|THEATRICAL|DIRECTORS?[\s.]?CUT|CRITERION|CC|",
            r"Black\s+and\s+Chrome\s+Edition|",
            r"Episodes?\s+\d+(?:\s*[-~]\s*\d+)?|Ep\.?\s*\d+\s*[-~]\s*\d+|",
            r"Complete|Batch|Fin|Reseed|V2|VOSTFR|SUBFRENCH|Dual[\s-]?Audio|Multi[\s-]?Subs?|Eng[\s-]?Subs?)\b|",
            r"HD(?:国语|粤语|中字|高清)|",
            r"\d{2,3}帧|臻彩(?:MAX)?|杜比视界|高码(?:率|版)?|蓝光(?:原盘|修复|未删减版?)?|修复版|未删减版|高清修复|纯净版|央视(?:超清|纯净版)|腾讯纯净版|",
            r"(?:国语|国英|国粤|韩语|日语|中英|中文字幕|内封).*$|",
            r"全\s*\d+\s*[集回期话]|更至\s*\d+\s*集|更新至\s*第?\d+\s*集|全集",
            r").*$"
        ))
        .unwrap()
    });
    let re_cjk_cut = RE_CJK_ATTACH_CUT.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)([\p{Han}])(?:",
            r"第[一二三四五六七八九十\d]+[季期部]|",
            r"4K|2160p|1080p|720p|480p|UHD|IMAX|BD|HDR|HD(?:国语|粤语|中字|高清|修复版?)|",
            r"杜比视界|臻彩(?:MAX)?|高码(?:率|版)?|蓝光(?:原盘|修复|未删减版?)?|修复版|未删减版|纯净版|高清修复|全\s*\d+\s*[集回期话]|全集",
            r").*$"
        ))
        .unwrap()
    });
    let re_tyr = RE_TRAIL_YEAR.get_or_init(|| Regex::new(r"(?:\s+|-)((?:19|20)\d{2})\s*$").unwrap());
    let re_tgrp = RE_TRAIL_GROUP.get_or_init(|| Regex::new(r"\s+-[A-Za-z0-9_]+$").unwrap());

    s = re_scut.replace(&s, "").to_string();
    s = re_tcut.replace(&s, "").to_string();
    s = re_cjk_cut.replace(&s, "$1").to_string();
    if let Some(c) = re_tyr.captures(&s) {
        let yr_num = c[1].parse::<i32>().unwrap_or(0);
        let prefix_len = c.get(0).map(|m| s[..m.start()].trim().chars().count()).unwrap_or(0);
        let matches_detected_year = bracket_yr
            .as_deref()
            .map(|by| by == &c[1])
            .unwrap_or_else(|| year.as_deref() == Some(&c[1]) || year.is_none());
        if prefix_len >= 4 && is_plausible_release_year(yr_num) && matches_detected_year {
            s = re_tyr.replace(&s, "").to_string();
        }
    }
    s = re_tgrp.replace(&s, "").to_string();

    let final_q = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c| matches!(c, ' ' | '-' | '_' | '.' | '/'))
        .to_string();

    (
        if final_q.is_empty() {
            orig.to_string()
        } else {
            final_q
        },
        year,
        guessed,
    )
}

fn push_unique_cand(out: &mut Vec<String>, s: &str) {
    let t = s.trim();
    if t.chars().count() < 2 {
        return;
    }
    if !out.iter().any(|x| x.eq_ignore_ascii_case(t)) {
        out.push(t.to_string());
    }
}

/// Build an ordered list of cleaned TMDB search candidates from multi-language aliases (`/`, `|`, `   `),
/// trailing alt-title parentheses, movie numbering (`Movie 43 - Subtitle`), and comma-delimited clauses.
pub fn build_search_query_candidates(raw_name: &str, primary_query: &str) -> Vec<String> {
    static RE_MULTI_SPACE: OnceLock<Regex> = OnceLock::new();
    static RE_MOVIE_NUM: OnceLock<Regex> = OnceLock::new();
    static RE_PAREN_GROUP: OnceLock<Regex> = OnceLock::new();
    static RE_TECH_SEG: OnceLock<Regex> = OnceLock::new();
    static RE_STRIP_PARENS: OnceLock<Regex> = OnceLock::new();

    let mut cands: Vec<String> = Vec::new();
    let p_trimmed = primary_query.trim();

    // 1. If raw_name or primary_query has explicit multi-alias separators ('/', '|', or 3+ spaces from sanitized '/'),
    // test clean individual segments first so concatenated multilingual titles don't produce 0 TMDB hits.
    let raw_pre = unwrap_or_strip_leading_groups(raw_name.trim());
    let re_ms = RE_MULTI_SPACE.get_or_init(|| Regex::new(r"\s{3,}").unwrap());
    let mut split_aliases: Vec<String> = Vec::new();
    for source in [p_trimmed, raw_pre.as_str()] {
        if source.contains(" / ") || source.contains(" | ") || re_ms.is_match(source) {
            let normalized = re_ms.replace_all(source, " | ");
            for seg in normalized.split(['/', '|']) {
                let (cq, _, _) = clean_query_name(seg);
                let ct = cq.trim();
                if ct.chars().count() >= 2 && !ct.eq_ignore_ascii_case(p_trimmed) {
                    push_unique_cand(&mut split_aliases, ct);
                }
            }
        }
    }

    if !split_aliases.is_empty() {
        for a in &split_aliases {
            push_unique_cand(&mut cands, a);
        }
        push_unique_cand(&mut cands, p_trimmed);
    } else {
        push_unique_cand(&mut cands, p_trimmed);
    }

    // 2. Strip trailing parenthesized alt titles e.g. "Kore wa Zombie Desuka (Is this a Zombie)"
    let re_strip_p = RE_STRIP_PARENS.get_or_init(|| Regex::new(r"\s*[\(（][^\)）]+[\)）]\s*").unwrap());
    let without_p = re_strip_p.replace_all(p_trimmed, " ");
    let without_p_clean = without_p.split_whitespace().collect::<Vec<_>>().join(" ");
    if !without_p_clean.is_empty() {
        push_unique_cand(&mut cands, &without_p_clean);
    }

    // 3. Franchise Movie numbering & subtitle split (e.g. "Doraemon Movie 43 - Nobita's Earth Symphony")
    let re_mnum = RE_MOVIE_NUM
        .get_or_init(|| Regex::new(r"(?i)\b(?:Movie|Film|Vol\.?|Chapter)\s*\d+\b").unwrap());
    let base_list = cands.clone();
    for b in &base_list {
        if re_mnum.is_match(b) {
            let stripped = re_mnum.replace_all(b, " ");
            let norm: String = stripped
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .replace(" - ", " ");
            push_unique_cand(&mut cands, &norm);
        }
        if let Some((_, rhs)) = b.split_once(" - ") {
            if rhs.trim().chars().count() >= 4 {
                push_unique_cand(&mut cands, rhs.trim());
            }
        }
        if let Some((_, rhs)) = b.split_once('：') {
            if rhs.trim().chars().count() >= 4 {
                push_unique_cand(&mut cands, rhs.trim());
            }
        }
        // Comma clause prefix fallback for long light-novel Chinese titles
        if let Some((lhs, _)) = b.split_once('，') {
            if lhs.trim().chars().count() >= 4 {
                push_unique_cand(&mut cands, lhs.trim());
            }
        }
        if let Some(stem) = b.strip_suffix("the Animation").or_else(|| b.strip_suffix("The Animation")) {
            push_unique_cand(&mut cands, stem.trim_matches(|c| matches!(c, ' ' | '-' | ':')));
        }
    }

    // 3b. Split mixed leading-CJK + trailing-Latin bilingual string (e.g. "繁花 Blossoms Shanghai", "盗梦空间 Inception")
    static RE_CJK_LATIN: OnceLock<Regex> = OnceLock::new();
    let re_cl = RE_CJK_LATIN.get_or_init(|| {
        Regex::new(r"^([\p{Han}][\p{Han}\p{Hiragana}\p{Katakana}0-9：·\-]{1,30})\s+([A-Za-z][A-Za-z0-9\s:'\-]{2,50})$").unwrap()
    });
    let cur_list = cands.clone();
    for b in &cur_list {
        if let Some(caps) = re_cl.captures(b) {
            push_unique_cand(&mut cands, &caps[1]);
            push_unique_cand(&mut cands, &caps[2]);
        }
    }

    // 4. Extract alternate titles listed inside trailing (...) (e.g. "(VOSTFR, Sora wa Akai Kawa no Hotori, Anatolia Story)")
    // CRITICAL: skip pure years "(2024)", year ranges "(2019-2024)", and TMDB/IMDB ID tags!
    let re_pg = RE_PAREN_GROUP.get_or_init(|| Regex::new(r"\(([^()]{3,160})\)").unwrap());
    let re_tseg = RE_TECH_SEG.get_or_init(|| {
        Regex::new(r"(?i)^(?:\d{4}(?:-\d{4})?|tmdb(?:id)?[-=]?\d+|VOSTFR|Multi[- ]?Subs?|Eng[- ]?Subs?|Dual[- ]?Audio|BDRip|WEB-?DL|WEBRip|\d+p|Season\s*\d+|\d+(?:st|nd|rd|th)\s+Season|Complete(?:\s+(?:Movie\s+)?Series)?|Batch)$").unwrap()
    });
    for caps in re_pg.captures_iter(raw_name) {
        let inside = &caps[1];
        for seg in inside.split([',', ';']) {
            let st = seg.trim();
            if st.chars().count() < 3 || re_tseg.is_match(st) {
                continue;
            }
            let (cq, _, _) = clean_query_name(st);
            if !re_tseg.is_match(&cq) {
                push_unique_cand(&mut cands, &cq);
            }
        }
    }

    cands
}

/// Extract a normalized work query from an individual loose filename by stripping episode/part/subtitle markers.
pub fn clean_file_group_query(fname: &str) -> (String, Option<String>, MediaTypePref) {
    static RE_STRIP_DASH_EP: OnceLock<Regex> = OnceLock::new();
    static RE_STRIP_EP_TAG: OnceLock<Regex> = OnceLock::new();
    static RE_STRIP_BR_EP: OnceLock<Regex> = OnceLock::new();
    static RE_STRIP_PART: OnceLock<Regex> = OnceLock::new();

    let (mut stem, _) = split_media_ext(fname);
    let tv_marked = has_tv_batch_hint(&stem);
    let has_ep_num = extract_episode_range(fname).0.is_some();
    let re_dash = RE_STRIP_DASH_EP.get_or_init(|| {
        Regex::new(r"(?i)\s-\s\d{1,4}(?:\.\d)?(?:-?E?\d{1,4})?(?:v\d+)?(?:\s*[\[\(].*)?$").unwrap()
    });
    let re_ep = RE_STRIP_EP_TAG.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)(?:^|[\s._-])(?:",
            r"S\d{1,2}[\s._-]?E\d{1,4}(?:\.\d)?(?:-?E?\d{1,4})?|",
            r"\d{1,2}x\d{2,4}(?:\.\d)?(?:-?\d{2,4})?|",
            r"(?:(?:EP|Episode)\.?\s*|E)\d{1,4}(?:\.\d)?|",
            r"第(?:[〇零一二三四五六七八九十百]+|\d{1,4}(?:\.\d)?)[话話集回]|",
            r"(?:SP|OVA|OAD|OAV)[\s._-]*\d{1,3}",
            r")(?:v\d+)?(?:[\s._\-\[\(].*)?$",
        ))
        .unwrap()
    });
    let re_br = RE_STRIP_BR_EP.get_or_init(|| {
        Regex::new(r"(?i)[\[【](?:\d{1,4}(?:\.\d)?(?:v\d+)?|OVA|SP\d*|OAD)[\]】]").unwrap()
    });
    let re_part = RE_STRIP_PART.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._-])(?:cd|disc|disk|part|pt)[\s._-]*\d{1,2}(?:[^A-Za-z0-9]|$)").unwrap()
    });

    stem = re_dash.replace(&stem, "").to_string();
    stem = re_ep.replace(&stem, "").to_string();
    stem = re_br.replace_all(&stem, " ").to_string();
    stem = re_part.replace_all(&stem, " ").to_string();
    let (q, yr, mut guessed) = clean_query_name(&stem);
    if guessed == MediaTypePref::Auto {
        if tv_marked || has_ep_num {
            guessed = MediaTypePref::Tv;
        } else {
            guessed = MediaTypePref::Movie;
        }
    }
    (q, yr, guessed)
}

/// Remove trailing release year tag ` (YYYY)` from a sanitized folder title.
pub fn strip_year_suffix(s: &str) -> String {
    static RE_YEAR_SUFFIX: OnceLock<Regex> = OnceLock::new();
    let re = RE_YEAR_SUFFIX.get_or_init(|| Regex::new(r"\s*\(\d{4}\)$").unwrap());
    re.replace(s, "").trim().to_string()
}

pub fn is_video_filename(fname: &str) -> bool {
    let (_, ext_only) = split_ext_pair(fname);
    VIDEO_EXT.contains(&ext_only.to_lowercase().as_str())
}

pub fn dir_looks_like_single_movie(dir: &Path, folder_name: &str) -> bool {
    if has_tv_batch_hint(folder_name) || dir_looks_like_tv(dir) {
        return false;
    }
    let rd = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return false,
    };
    let mut vid_count = 0usize;
    for entry in rd.flatten() {
        let p = entry.path();
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.starts_with('.') {
            continue;
        }
        if p.is_file() && is_video_filename(name) {
            if extract_episode_range(name).0.is_some() || has_tv_batch_hint(name) {
                return false;
            }
            vid_count += 1;
            if vid_count > 1 {
                return false;
            }
        }
    }
    vid_count == 1
}

pub fn is_media_filename(fname: &str) -> bool {
    let (_, ext_only) = split_ext_pair(fname);
    let el = ext_only.to_lowercase();
    VIDEO_EXT.contains(&el.as_str()) || SUB_EXT.contains(&el.as_str())
}

/// Peek into a folder (up to 1 child level) to detect explicit TV structure (`Season XX` / `SP` or episode tags).
pub fn dir_looks_like_tv(dir: &Path) -> bool {
    let rd = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return false,
    };
    let mut subdirs = Vec::new();
    let mut checked_files = 0usize;
    for entry in rd.flatten() {
        let p = entry.path();
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if detect_season_in_text(name).is_some() {
                return true;
            }
            subdirs.push(p);
        } else if p.is_file() && is_media_filename(name) {
            checked_files += 1;
            if extract_episode_range(name).0.is_some() {
                return true;
            }
            if checked_files >= 16 {
                break;
            }
        }
    }
    for sd in subdirs.into_iter().take(4) {
        if let Ok(rd2) = fs::read_dir(&sd) {
            for e2 in rd2.flatten().take(16) {
                let p2 = e2.path();
                let n2 = p2.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if p2.is_file() && is_media_filename(n2) && extract_episode_range(n2).0.is_some() {
                    return true;
                }
            }
        }
    }
    false
}

fn is_sub_lang_segment(seg: &str) -> bool {
    if seg.is_empty() || seg.len() > 24 {
        return false;
    }
    let parts: Vec<String> = seg
        .split(['-', '_', '&', '+'])
        .filter(|p| !p.is_empty())
        .map(|p| p.to_lowercase())
        .collect();
    !parts.is_empty() && parts.iter().all(|p| SUB_LANG_TOKENS.contains(&p.as_str()))
}

pub fn split_ext_pair(name: &str) -> (&str, &str) {
    if let Some(pos) = name.rfind('.') {
        if pos > 0 {
            return (&name[..pos], &name[pos..]);
        }
    }
    (name, "")
}

pub fn split_media_ext(fname: &str) -> (String, String) {
    let (base, ext) = split_ext_pair(fname);
    let el = ext.to_lowercase();
    if SUB_EXT.contains(&el.as_str()) {
        let mut cur = base;
        let mut lang_suffix = String::new();
        for _ in 0..2 {
            let (b2, tag) = split_ext_pair(cur);
            if tag.len() > 1 && is_sub_lang_segment(&tag[1..]) {
                lang_suffix = format!("{}{}", tag, lang_suffix);
                cur = b2;
            } else {
                break;
            }
        }
        return (cur.to_string(), format!("{}{}", lang_suffix, el));
    }
    (base.to_string(), el)
}