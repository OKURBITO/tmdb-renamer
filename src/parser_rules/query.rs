use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::episode::{
    detect_season_in_text, extract_episode_range, is_special_folder_name,
};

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

pub fn clean_query_name(folder_name: &str) -> (String, Option<String>, String) {
    static RE_MOVIE_WORD: OnceLock<Regex> = OnceLock::new();
    static RE_BRACKET_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_PLAIN_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_LEAD_GROUP: OnceLock<Regex> = OnceLock::new();
    static RE_BRACKET_TECH: OnceLock<Regex> = OnceLock::new();
    static RE_SEASON_CUT: OnceLock<Regex> = OnceLock::new();
    static RE_TECH_CUT: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL_GROUP: OnceLock<Regex> = OnceLock::new();

    let orig = folder_name.trim();
    let orig_lower = orig.to_lowercase();
    let re_movie = RE_MOVIE_WORD
        .get_or_init(|| Regex::new(r"(?i)(?:^|[^A-Za-z])movie(?:[^A-Za-z]|$)").unwrap());
    let guessed = if orig.contains("剧场版")
        || orig.contains("电影版")
        || orig.contains("The Movie")
        || orig_lower.contains("gekijouban")
        || re_movie.is_match(orig)
    {
        "movie".to_string()
    } else {
        "auto".to_string()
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

    let plain_yr = re_pyr
        .captures_iter(orig)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
        .find(|s| s.parse::<i32>().map(is_plausible_release_year).unwrap_or(false));

    let year = bracket_yr.clone().or(plain_yr);

    let re_lead = RE_LEAD_GROUP.get_or_init(|| Regex::new(r"^(?:[\[【][^\]】]+[\]】]\s*)+").unwrap());
    let re_btech = RE_BRACKET_TECH.get_or_init(|| {
        Regex::new(r"(?i)[\(（\[【][^\)）\]】]*?(?:1080|2160|720|4K|BDRip|BDMV|BluRay|Blu-Ray|WEB-DL|WEBRip|HEVC|x265|x264|H\.?265|H\.?264|FLAC|Opus|AAC|DTS|字幕|全\d+集|Ma10p|Hi10p|10bit|CHS|CHT|BIG5|GB)[^\)）\]】]*?[\)）\]】]").unwrap()
    });

    let mut s = re_lead.replace(orig, "").to_string();
    s = re_btech.replace_all(&s, " ").to_string();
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

    let re_scut = RE_SEASON_CUT.get_or_init(|| {
        Regex::new(r"(?i)\s+(?:S\d{1,2}(?:E\d{1,4})?|Season\s*\d+|\d+(?:st|nd|rd|th)\s+Season|第[一二三四五六七八九十\d]+季)(?:\b|[\s\W]).*$").unwrap()
    });
    let re_tcut = RE_TECH_CUT.get_or_init(|| {
        Regex::new(r"(?i)(?:^|\s)(?:2160p|1080p|720p|480p|4K|UHD|BDRip|BDMV|BluRay|Blu-Ray|WEB-DL|WEBRip|HDRip|DVDRip|Remux|HEVC|x265|x264|H265|H264|AV1|10bit|8bit|Ma10p|Hi10p|HDR|HDR10|DV|DoVi|FLAC|Opus|AAC|DTS|DTS-HD|TrueHD|AC3|DDP\d?|LPCM|Complete|Batch|Fin|V2|Dual[\s-]?Audio|Multi[\s-]?Sub)\b.*$").unwrap()
    });
    let re_tyr = RE_TRAIL_YEAR.get_or_init(|| Regex::new(r"\s+((?:19|20)\d{2})\s*$").unwrap());
    let re_tgrp = RE_TRAIL_GROUP.get_or_init(|| Regex::new(r"\s+-[A-Za-z0-9_]+$").unwrap());

    s = re_scut.replace(&s, "").to_string();
    s = re_tcut.replace(&s, "").to_string();
    if let Some(c) = re_tyr.captures(&s) {
        let yr_num = c[1].parse::<i32>().unwrap_or(0);
        let prefix_len = c.get(0).map(|m| s[..m.start()].trim().chars().count()).unwrap_or(0);
        if prefix_len >= 4 && is_plausible_release_year(yr_num) {
            s = re_tyr.replace(&s, "").to_string();
        }
    }
    s = re_tgrp.replace(&s, "").to_string();

    let final_q = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c| matches!(c, ' ' | '-' | '_' | '.'))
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

/// Extract a normalized work query from an individual loose filename by stripping episode/part/subtitle markers.
pub fn clean_file_group_query(fname: &str) -> (String, Option<String>, String) {
    static RE_STRIP_DASH_EP: OnceLock<Regex> = OnceLock::new();
    static RE_STRIP_EP_TAG: OnceLock<Regex> = OnceLock::new();
    static RE_STRIP_BR_EP: OnceLock<Regex> = OnceLock::new();
    static RE_STRIP_PART: OnceLock<Regex> = OnceLock::new();

    let (mut stem, _) = split_media_ext(fname);
    let re_dash = RE_STRIP_DASH_EP.get_or_init(|| {
        Regex::new(r"(?i)\s-\s\d{1,4}(?:\.\d)?(?:-?E?\d{1,4})?(?:v\d+)?(?:\s*[\[\(].*)?$").unwrap()
    });
    let re_ep = RE_STRIP_EP_TAG.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._-])(?:S\d{1,2}E\d{1,4}(?:\.\d)?(?:-?E?\d{1,4})?|EP?\.?\s*\d{1,4}(?:\.\d)?|第\d{1,4}(?:\.\d)?[话話集])(?:v\d+)?(?:[\s._\-\[\(].*)?$").unwrap()
    });
    let re_br = RE_STRIP_BR_EP.get_or_init(|| {
        Regex::new(r"(?i)\[(?:\d{1,4}(?:\.\d)?(?:v\d+)?|OVA|SP\d*|OAD)\]").unwrap()
    });
    let re_part = RE_STRIP_PART.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._-])(?:cd|disc|disk|part|pt)[\s._-]*\d{1,2}(?:[^A-Za-z0-9]|$)").unwrap()
    });

    stem = re_dash.replace(&stem, "").to_string();
    stem = re_ep.replace(&stem, "").to_string();
    stem = re_br.replace_all(&stem, " ").to_string();
    stem = re_part.replace_all(&stem, " ").to_string();
    clean_query_name(&stem)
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
            if detect_season_in_text(name).is_some() || is_special_folder_name(name) {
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
