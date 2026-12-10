use crate::config::{MediaType, MediaTypePref};
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExplicitMediaIds {
    pub tmdb_id: Option<i64>,
    pub tmdb_type_hint: Option<MediaType>,
    pub imdb_id: Option<String>,
}

impl ExplicitMediaIds {
    pub fn merge_missing(&mut self, other: &ExplicitMediaIds) {
        if self.tmdb_id.is_none() {
            self.tmdb_id = other.tmdb_id;
        }
        if self.tmdb_type_hint.is_none() {
            self.tmdb_type_hint = other.tmdb_type_hint;
        }
        if self.imdb_id.is_none() {
            self.imdb_id = other.imdb_id.clone();
        }
    }

    pub fn has_any(&self) -> bool {
        self.tmdb_id.is_some() || self.imdb_id.is_some()
    }
}

/// Extract explicit `tmdbid` (`[tmdbid=123]`, `{tmdb-123}`) and IMDb ID (`tt1234567`) from a name or path.
pub fn extract_explicit_ids(text: &str) -> ExplicitMediaIds {
    static RE_TMDB_ID: OnceLock<Regex> = OnceLock::new();
    static RE_IMDB_ID: OnceLock<Regex> = OnceLock::new();

    let re_t = RE_TMDB_ID.get_or_init(|| {
        Regex::new(r"(?i)(?:[\[\(\{【（]|^|[\s._-])tmdb(?:[\s._-]*id)?\s*[:=\-]\s*(\d{1,10})(?:[\]\)\}】）]|[^0-9]|$)").unwrap()
    });
    let re_i = RE_IMDB_ID.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z0-9])(tt\d{7,9})(?:[^A-Za-z0-9]|$)").unwrap()
    });

    let tmdb_id = re_t
        .captures(text)
        .and_then(|c| c[1].parse::<i64>().ok())
        .filter(|&v| v > 0);
    let imdb_id = re_i.captures(text).map(|c| c[1].to_ascii_lowercase());

    ExplicitMediaIds {
        tmdb_id,
        tmdb_type_hint: None,
        imdb_id,
    }
}

/// Extract `<tmdbid>`, `<imdbid>`, and `<uniqueid type="tmdb|imdb">` from Kodi/Emby/Jellyfin `.nfo` XML.
pub fn parse_nfo_ids(nfo_text: &str) -> ExplicitMediaIds {
    static RE_ROOT_TV: OnceLock<Regex> = OnceLock::new();
    static RE_ROOT_MOVIE: OnceLock<Regex> = OnceLock::new();
    static RE_TAG_TMDB: OnceLock<Regex> = OnceLock::new();
    static RE_TAG_IMDB: OnceLock<Regex> = OnceLock::new();
    static RE_UID_TMDB: OnceLock<Regex> = OnceLock::new();
    static RE_UID_IMDB: OnceLock<Regex> = OnceLock::new();

    let tmdb_type_hint = if RE_ROOT_TV
        .get_or_init(|| Regex::new(r"(?i)<\s*tvshow\b").unwrap())
        .is_match(nfo_text)
    {
        Some(MediaType::Tv)
    } else if RE_ROOT_MOVIE
        .get_or_init(|| Regex::new(r"(?i)<\s*movie\b").unwrap())
        .is_match(nfo_text)
    {
        Some(MediaType::Movie)
    } else {
        None
    };

    let tmdb_id = RE_UID_TMDB
        .get_or_init(|| {
            Regex::new(r#"(?is)<\s*uniqueid\b[^>]*type\s*=\s*["']tmdb["'][^>]*>\s*(\d{1,10})\s*</\s*uniqueid\s*>"#).unwrap()
        })
        .captures(nfo_text)
        .and_then(|c| c[1].parse::<i64>().ok())
        .or_else(|| {
            RE_TAG_TMDB
                .get_or_init(|| Regex::new(r"(?is)<\s*tmdbid\s*>\s*(\d{1,10})\s*</\s*tmdbid\s*>").unwrap())
                .captures(nfo_text)
                .and_then(|c| c[1].parse::<i64>().ok())
        })
        .filter(|&v| v > 0);

    let imdb_id = RE_UID_IMDB
        .get_or_init(|| {
            Regex::new(r#"(?is)<\s*uniqueid\b[^>]*type\s*=\s*["']imdb["'][^>]*>\s*(tt\d{7,9})\s*</\s*uniqueid\s*>"#).unwrap()
        })
        .captures(nfo_text)
        .map(|c| c[1].to_ascii_lowercase())
        .or_else(|| {
            RE_TAG_IMDB
                .get_or_init(|| Regex::new(r"(?is)<\s*(?:imdbid|imdb_id)\s*>\s*(tt\d{7,9})\s*</\s*(?:imdbid|imdb_id)\s*>").unwrap())
                .captures(nfo_text)
                .map(|c| c[1].to_ascii_lowercase())
        });

    ExplicitMediaIds {
        tmdb_id,
        tmdb_type_hint,
        imdb_id,
    }
}

/// Inspect folder/file names and top-level `.nfo` files (`tvshow.nfo`, `movie.nfo`, `<stem>.nfo`) for explicit IDs.
pub fn extract_explicit_ids_from_target(
    src_dirs: &[PathBuf],
    src_files: &[PathBuf],
    raw_hint: &str,
) -> ExplicitMediaIds {
    let mut ids = extract_explicit_ids(raw_hint);
    for fp in src_files.iter().take(4) {
        if let Some(name) = fp.file_name().and_then(|s| s.to_str()) {
            ids.merge_missing(&extract_explicit_ids(name));
        }
        let stem_nfo = fp.with_extension("nfo");
        if stem_nfo.is_file() {
            if let Ok(text) = fs::read_to_string(&stem_nfo) {
                ids.merge_missing(&parse_nfo_ids(&text));
            }
        }
        if ids.tmdb_id.is_some() && ids.imdb_id.is_some() {
            return ids;
        }
    }

    for sd in src_dirs.iter().take(4) {
        if let Some(name) = sd.file_name().and_then(|s| s.to_str()) {
            ids.merge_missing(&extract_explicit_ids(name));
        }
        for fixed_nfo in ["tvshow.nfo", "movie.nfo"] {
            let p = sd.join(fixed_nfo);
            if p.is_file() {
                if let Ok(text) = fs::read_to_string(&p) {
                    ids.merge_missing(&parse_nfo_ids(&text));
                }
            }
        }
        if !ids.has_any() {
            if let Ok(rd) = fs::read_dir(sd) {
                for entry in rd.flatten().take(24) {
                    let p = entry.path();
                    if p.is_file()
                        && p.extension()
                            .and_then(|s| s.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("nfo"))
                    {
                        if let Ok(text) = fs::read_to_string(&p) {
                            ids.merge_missing(&parse_nfo_ids(&text));
                            if ids.has_any() {
                                break;
                            }
                        }
                    }
                }
            }
        }
        if ids.tmdb_id.is_some() && ids.imdb_id.is_some() {
            break;
        }
    }
    ids
}

use super::episode::{detect_season_in_text, is_disc_root};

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
            r"(?i)(?:全\s*\d+\s*[集回期话]|更至\s*\d+\s*集|更新至\s*第?\d+\s*集|全集|全[一二三四五六七八九十\d]+(?:季|部(?:$|[^曲：:]))|第?[一二三四五六七八九十\d]+\s*[-~+、]\s*[一二三四五六七八九十\d]+(?:季|部(?:$|[^曲：:]))|第[一二三四五六七八九十\d]+(?:季|部(?:$|[^曲：:]))|S\d{1,2}\s*\+\s*S\d{1,2}|TV\s*\+|(?:^|[\s._\-\[\(])(?:EP?\d{1,4}(?:[-~]EP?\d{1,4})?|S\d{1,2}(?:[-~]S?\d{1,2})?)(?:$|[\s._\-\]\)]))",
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnitomyHint {
    pub title: Option<String>,
    pub season: Option<i32>,
    pub episode: Option<String>,
    pub episode_end: Option<i32>,
    pub year: Option<String>,
    pub release_group: Option<String>,
}

/// Parse complex multi-bracket anime filenames/folder names using `anitomy-ng`.
pub fn parse_with_anitomy(input: &str) -> AnitomyHint {
    let elements = anitomy_ng::parse(input, anitomy_ng::Options::default());
    let mut hint = AnitomyHint::default();
    let mut eps: Vec<String> = Vec::new();
    for el in elements {
        let val = el.value.trim();
        if val.is_empty() {
            continue;
        }
        match el.kind {
            anitomy_ng::ElementKind::Title if hint.title.is_none() => {
                hint.title = Some(val.to_string());
            }
            anitomy_ng::ElementKind::Season if hint.season.is_none() => {
                if let Ok(s) = val.parse::<i32>() {
                    hint.season = Some(s);
                }
            }
            anitomy_ng::ElementKind::Episode => {
                eps.push(val.to_string());
            }
            anitomy_ng::ElementKind::Year if hint.year.is_none() => {
                if let Ok(y) = val.parse::<i32>() {
                    if is_plausible_release_year(y) {
                        hint.year = Some(val.to_string());
                    }
                }
            }
            anitomy_ng::ElementKind::ReleaseGroup if hint.release_group.is_none() => {
                hint.release_group = Some(val.to_string());
            }
            _ => {}
        }
    }
    if let Some(first) = eps.first() {
        let stripped = first
            .split(['v', 'V'])
            .next()
            .unwrap_or(first)
            .trim()
            .to_string();
        if let Some((a, b)) = stripped.split_once('-').or_else(|| stripped.split_once('~')) {
            hint.episode = Some(a.trim().to_string());
            hint.episode_end = b.trim().parse::<i32>().ok();
        } else {
            hint.episode = Some(stripped);
            if eps.len() >= 2 {
                hint.episode_end = eps[1]
                    .split(['v', 'V'])
                    .next()
                    .and_then(|s| s.trim().parse::<i32>().ok());
            }
        }
    }
    hint
}

/// Apply configured `ignore_patterns` and `replace_rules` to raw names before query cleaning.
pub fn apply_custom_text_rules(raw: &str, rules: &crate::config::CustomRules) -> String {
    let mut s = raw.to_string();
    for pat in &rules.ignore_patterns {
        let p = pat.trim();
        if p.is_empty() {
            continue;
        }
        let explicit_re = p
            .strip_prefix("regex:")
            .or_else(|| p.strip_prefix("re:"))
            .map(|r| r.trim());
        let auto_re = p.contains('\\')
            || p.starts_with('^')
            || p.ends_with('$')
            || p.contains(".*")
            || p.contains(".+");
        if let Some(re_str) = explicit_re {
            if let Ok(re) = Regex::new(re_str) {
                s = re.replace_all(&s, " ").to_string();
            }
        } else if auto_re {
            if let Ok(re) = Regex::new(p) {
                s = re.replace_all(&s, " ").to_string();
            }
        } else if let Ok(re) = Regex::new(&format!("(?i){}", regex::escape(p))) {
            s = re.replace_all(&s, " ").to_string();
        }
    }
    for (from, to) in &rules.replace_rules {
        let f = from.trim();
        if f.is_empty() {
            continue;
        }
        if s.contains(f) {
            s = s.replace(f, to);
        } else if let Ok(re) = Regex::new(&format!("(?i){}", regex::escape(f))) {
            s = re.replace_all(&s, to.as_str()).to_string();
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn clean_query_name(folder_name: &str) -> (String, Option<String>, MediaTypePref) {
    clean_query_name_inner(folder_name, true)
}

fn clean_query_name_inner(
    folder_name: &str,
    allow_anitomy: bool,
) -> (String, Option<String>, MediaTypePref) {
    static RE_MOVIE_WORD: OnceLock<Regex> = OnceLock::new();
    static RE_CAT_PREFIX: OnceLock<Regex> = OnceLock::new();
    static RE_BRACKET_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_PLAIN_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_BANNER: OnceLock<Regex> = OnceLock::new();
    static RE_BRACKET_TECH: OnceLock<Regex> = OnceLock::new();
    static RE_PAREN_COUR: OnceLock<Regex> = OnceLock::new();
    static RE_SEASON_CUT: OnceLock<Regex> = OnceLock::new();
    static RE_TECH_CUT: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL_YEAR: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL_GROUP: OnceLock<Regex> = OnceLock::new();

    let stripped_zw: String = folder_name
        .chars()
        .filter(|&c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{feff}'))
        .collect();
    let trimmed_raw = stripped_zw.trim();
    let (without_ext, ext_found) = split_media_ext(trimmed_raw);
    let orig_owned = if !ext_found.is_empty() && is_media_filename(trimmed_raw) {
        without_ext
    } else {
        trimmed_raw.to_string()
    };
    let orig_no_cat = RE_CAT_PREFIX
        .get_or_init(|| {
            Regex::new(
                r"^(?:国漫|日漫|美剧|韩剧|日剧|英剧|港剧|台剧|国产剧|电视剧|电影|动画|动漫|纪录片|综艺)[：:]\s*",
            )
            .unwrap()
        })
        .replace(&orig_owned, "")
        .trim()
        .to_string();
    let orig = orig_no_cat.as_str();
    let orig_lower = orig.to_lowercase();
    let re_movie = RE_MOVIE_WORD
        .get_or_init(|| Regex::new(r"(?i)(?:^|[^A-Za-z])movie(?:[^A-Za-z]|$)").unwrap());
    let is_tv_bundle = has_tv_batch_hint(orig) || orig.contains(" + ");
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
        r"1080p?|2160p?|720p?|480p?|HD1080|HD720|4K|1920[xX]1080|3840[xX]2160|1280[xX]720|BDRip|BDMV|BluRay|Blu-?Ray|WEB-?DL|WEBRip|HDTV|",
        r"HEVC|x\.?265|x\.?264|H\.?265|H\.?264|AV1|AVC|FLAC|Opus|AAC|DTS|DDP(?:\d|[\s._-]*[257]\.\d)?|DD[\s._-]*[257]\.\d|DD-?AC3|AC3|CRF\d+|",
        r"字幕|全?\d+[集回期话]全?|附全系列|简日双语|简繁日?内封|简繁外挂|简繁内嵌|简繁|简体内嵌|繁体内嵌|内封|招募|Ma10p|Hi10p|(?:10|8)-?bit|\d{2,3}fps|\d{2,3}帧|",
        r"夸克网盘|阿里云盘|百度网盘|UC网盘|最新热播|高码|修复版|纯净版|杜比视界|臻彩|环绕声|次世代|音轨|更多资源|防失联|公众号|\d{1,2}月新番|",
        r"tmdbid\s*=|tmdb\s*-|",
        r"\bCHS\b|\bCHT\b|\bJPSC\b|\bJPTC\b|\bCHSJP\b|\bCHTJP\b|\bSC\b|\bTC\b|\bJAP\b|\bJPN\b|\bENG\b|\bBIG5\b|\bGB(?:_MP4)?\b|\bBaha\b|\bAMZN\b|\bDSNP\b|\bABEMA\b|\bWETV\b|\bDisney\+|\bMP4\b|\bMKV\b|\bBatch\b|\bFin\b|\bReseed\b|\bYTS(?:\.MX)?\b|",
        r"Dual[- ]?Audio|Multi[- ]?Subs?|Eng[- ]?Subs?|Complete(?:\s+(?:Movie\s+)?Series)?|(?:Mini|Limited)[- ]?Series|VOSTFR|SUBFRENCH",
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
            r"(?:简体|繁体|中字|国语|粤语|日语|韩语|CR|NF)|",
            r"\d+(?:\.\d+)?\s*[GMKT]B?|",
            r"\d{1,3}\s*[-~]\s*\d{1,3}(?:\s*\+\s*(?:OVA|OAD|SP\d*|Movie))?(?:\s*合集)?|",
            r"(?:S\d+(?:\s*\+\s*S\d+)*(?:\s*\+\s*Movie)?\s*)?(?:MOVIE|OVA|OAD|WEB)?\s*(?:Reseed\s*)?(?:V\d+\s*)?(?:Fin|Batch)|",
            r"[0-9A-Fa-f]{8}",
            r")\s*[\]\)】）]"
        ))
        .unwrap()
    });
    let re_pcour = RE_PAREN_COUR
        .get_or_init(|| Regex::new(r"(?i)[\(\[（](?:Cour|Part)\s*\d+[\)\]）]").unwrap());
    static RE_LEAD_CJK_INDEX: OnceLock<Regex> = OnceLock::new();
    let re_lidx = RE_LEAD_INDEX.get_or_init(|| Regex::new(r"^\d{1,2}\.\s+").unwrap());
    let re_lidx_cjk = RE_LEAD_CJK_INDEX
        .get_or_init(|| Regex::new(r"^\d{1,2}[.、]\s*([\p{Han}])").unwrap());

    let mut s = re_banner.replace_all(orig, " ").to_string();
    s = re_btech_sq.replace_all(&s, " ").to_string();
    s = re_btech_rd.replace_all(&s, " ").to_string();
    s = re_btech_cu.replace_all(&s, " ").to_string();
    s = re_bexact.replace_all(&s, " ").to_string();
    s = re_pcour.replace_all(&s, " ").to_string();
    s = unwrap_or_strip_leading_groups(&s);
    s = re_lidx.replace(&s, "").to_string();
    s = re_lidx_cjk.replace(&s, "$1").to_string();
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
    static RE_GENRE_TAIL: OnceLock<Regex> = OnceLock::new();
    let re_scut = RE_SEASON_CUT.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)\s+(?:",
            r"-\s+\d{1,4}(?:\.\d)?(?:v\d+)?(?:\s|$)|",
            r"S\d{1,2}(?:[-~]S?\d{1,2})?(?:E\d{1,4})?|",
            r"(?:EP|Episode)\.?\s*\d{1,4}(?:\s*[-~]\s*(?:EP?)?\d{1,4})?|E\d{1,4}(?:\s*[-~]\s*E?\d{1,4})?|",
            r"Season\s*\d{1,2}(?:\b|[^0-9A-Za-z]|$)|\d{1,2}(?:st|nd|rd|th)\s+Season\b|",
            r"第[一二三四五六七八九十\d]+(?:[-~+、\s]*(?:第?[一二三四五六七八九十\d]+))?(?:[季期]|部(?:$|[^曲：:]))|",
            r"第[〇零一二三四五六七八九十百\d]+[集话話回]|",
            r"(?:The[\s._-]+)?Final[\s._-]?Season\b|完结[季篇]|最终[季篇]|年番\d*|",
            r"\d{1,2}\s*[-~]\s*\d{1,2}\s*(?:[季部]|合集)|",
            r"全[一二三四五六七八九十\d]+[季部]|",
            r"(?:[一二三四五六七八九十两\d]+部)?(?:典藏版|完整版|精校版)?合集(?:典藏版)?|",
            r"系列(?:[一二三四五六七八九十两\d]+部)?(?:合集)?|",
            r"TV\s*\+",
            r").*$"
        ))
        .unwrap()
    });
    let re_tcut = RE_TECH_CUT.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)(?:^|\s)(?:",
            r"(?:2160p|1080p|720p|480p|HD1080|HD720|HD480|4K(?:HQ|HDR|DV|UHD|[0-9]*FPS)?|UHD|IMAX)(?:[^A-Za-z0-9]|$)|",
            r"(?:BDRip|BDMV|BluRay|Blu-Ray|WEB-DL|WEBRip|HDRip|DVDRip|Remux|BD|",
            r"HEVC|x265|x264|H265|H264|AV1|AVC|(?:10|8)-?bit|Ma10p|Hi10p|HDR|HDR10|DV|DoVi|",
            r"FLAC|Opus[\s._-]*\d+(?:\.\d)?|AAC|DTS|DTS-HD|TrueHD|AC3|(?:DDP(?:\d|[\s._-]*[257]\.\d)?|DD\+?(?:[\s._-]*[257]\.\d|\d))|Atmos|LPCM|CRF\d+|TVA|\d{2,3}fps|",
            r"KOREAN|JAPANESE|GERMAN|FRENCH|SPANISH|ITALIAN|CANTONESE|MANDARIN|CHINESE|MULTi|",
            r"REPACK|PROPER|REMASTERED|EXTENDED|UNRATED|THEATRICAL|DIRECTORS?[\s.]?CUT|CRITERION|CC|",
            r"Black\s+and\s+Chrome\s+Edition|",
            r"Episodes?\s+\d+(?:\s*[-~]\s*\d+)?|Ep\.?\s*\d+\s*[-~]\s*\d+|",
            r"Complete|Batch|Fin|(?:Mini|Limited)[\s-]?Series|Reseed|V2|VOSTFR|SUBFRENCH|Dual[\s-]?Audio|Multi[\s-]?Subs?|Eng[\s-]?Subs?|and\s+CMs)\b|",
            r"HD(?:国语|粤语|中字|高清)|",
            r"\d{2,3}帧|臻彩(?:MAX)?|杜比视界|杜比音效|高码(?:率|版)?|蓝光(?:原盘|修复|未删减版?)?|修复版|台版(?:未删减)?|未删减(?:版)?|迷你剧|高清修复|纯净版|央视(?:超清|纯净版)|腾讯纯净版|",
            r"(?:国语|粤语|国英|国粤|韩语|日语|中英|中文字幕|内封).*$|",
            r"全?\s*\d+\s*[集回期话](?:完整)?|更至\s*\d+\s*集|更新至\s*第?\d+\s*[集期话]|全集",
            r").*$"
        ))
        .unwrap()
    });
    let re_cjk_cut = RE_CJK_ATTACH_CUT.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)([\p{Han}])(?:",
            r"第[一二三四五六七八九十\d]+(?:[季期]|部(?:$|[^曲：:]))|",
            r"\d{1,2}\s*[-~]\s*\d{1,2}\s*(?:季(?:合集)?|部(?:曲|合集)?)|",
            r"系列(?:[一二三四五六七八九十两\d]+部)?(?:合集)?|两部合集|(?:[一二三四五六七八九十两\d]+部)合集|完结[季篇]|最终[季篇]|年番\d*|",
            r"4K(?:HQ|HDR|DV|UHD|[0-9]*FPS)?|2160p|1080p|720p|480p|UHD|IMAX|BD|HDR|HD(?:国语|粤语|中字|高清|修复版?)|",
            r"杜比视界|臻彩(?:MAX)?|高码(?:率|版)?|蓝光(?:原盘|修复|未删减版?)?|修复版|未删减版|纯净版|高清修复|全\s*\d+\s*[集回期话]|全集",
            r").*$"
        ))
        .unwrap()
    });
    let re_genre_tail = RE_GENRE_TAIL.get_or_init(|| {
        Regex::new(
            r"\s+(?:剧情|喜剧|动作|科幻|动画|悬疑|惊悚|恐怖|犯罪|爱情|奇幻|冒险|古装|家庭|历史|战争|武侠|传记)(?:\s+(?:剧情|喜剧|动作|科幻|动画|悬疑|惊悚|恐怖|犯罪|爱情|奇幻|冒险|古装|家庭|历史|战争|武侠|传记))+.*$",
        )
        .unwrap()
    });

    s = re_scut.replace(&s, "").to_string();
    s = re_tcut.replace(&s, "").to_string();
    s = re_cjk_cut.replace(&s, "$1").to_string();
    if bracket_yr.is_some() {
        s = re_genre_tail.replace(&s, "").to_string();
    }
    let re_tyr = RE_TRAIL_YEAR.get_or_init(|| Regex::new(r"(?:\s+|-)((?:19|20)\d{2})\s*$").unwrap());
    let re_tgrp = RE_TRAIL_GROUP.get_or_init(|| Regex::new(r"\s+-[A-Za-z0-9_]+$").unwrap());
    static RE_TRAIL_SECTION: OnceLock<Regex> = OnceLock::new();
    let re_tsec = RE_TRAIL_SECTION.get_or_init(|| {
        Regex::new(
            r"(?i)\s+-\s+(?:Extras?|Specials?|Bonus(?:\s+(?:Features?|Disc|Video))?|Openings?\s*(?:&|and)\s*Endings?|NCOP(?:\s*(?:&|and)\s*NCED)?|NCED|OVAs?|OADs?|SPs?|Movies?|特典|映像特典|番外(?:篇)?)\s*$",
        )
        .unwrap()
    });
    if let Some(m) = re_tsec.find(&s) {
        if s[..m.start()].trim().chars().count() >= 2 {
            s = s[..m.start()].to_string();
        }
    }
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

    let mut final_q = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c| matches!(c, ' ' | '-' | '_' | '.' | '/'))
        .to_string();
    let mut eff_year = year;

    let bracket_pairs = orig.matches('[').count() + orig.matches('【').count();
    let looks_broken = final_q.is_empty()
        || final_q.starts_with('[')
        || final_q.starts_with('【')
        || final_q.chars().count() < 2;
    if allow_anitomy && (bracket_pairs >= 2 || looks_broken) {
        let ani = parse_with_anitomy(orig);
        if eff_year.is_none() {
            eff_year = ani.year.clone();
        }
        if let Some(ref atitle) = ani.title {
            let (cleaned_ani, _, _) = clean_query_name_inner(atitle, false);
            let at = cleaned_ani.trim();
            let same_as_group = ani
                .release_group
                .as_deref()
                .is_some_and(|g| g.trim().eq_ignore_ascii_case(at));
            let ani_ok = at.chars().count() >= 2
                && !at.starts_with('[')
                && !at.starts_with('【')
                && !same_as_group;
            if ani_ok && (looks_broken || (bracket_pairs >= 2 && final_q == orig)) {
                final_q = at.to_string();
            }
        }
    }

    (
        if final_q.is_empty() {
            orig.to_string()
        } else {
            final_q
        },
        eff_year,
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

fn is_generic_section_suffix(s: &str) -> bool {
    static RE_GENERIC_SECTION: OnceLock<Regex> = OnceLock::new();
    let re = RE_GENERIC_SECTION.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:Extras?|Specials?|Bonus(?:\s+(?:Features?|Disc|Video))?|Openings?\s*(?:&|and)\s*Endings?|NCOP(?:\s*(?:&|and)\s*NCED)?|NCED|OVAs?|OADs?|SPs?|Movies?|特典|映像特典|番外(?:篇)?)$",
        )
        .unwrap()
    });
    re.is_match(s.trim())
}

/// Build an ordered list of cleaned TMDB search candidates from multi-language aliases (`/`, `|`, `   `),
/// trailing alt-title parentheses, movie numbering (`Movie 43 - Subtitle`), and comma-delimited clauses.
pub fn build_search_query_candidates(raw_name: &str, primary_query: &str) -> Vec<String> {
    static RE_MULTI_SPACE: OnceLock<Regex> = OnceLock::new();
    static RE_DATE_SLASH: OnceLock<Regex> = OnceLock::new();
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
    let re_dslash = RE_DATE_SLASH.get_or_init(|| Regex::new(r"\d{4}/\d{1,2}").unwrap());
    let mut split_aliases: Vec<String> = Vec::new();
    for source in [p_trimmed, raw_pre.as_str()] {
        let has_slash_alias = source.contains('/')
            && source.split('/').filter(|s| s.trim().chars().count() >= 2).count() >= 2
            && !re_dslash.is_match(source);
        if has_slash_alias || source.contains(" | ") || re_ms.is_match(source) {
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

    // 1b. Supplement with anitomy-ng title when multi-bracket anime tags are present
    if raw_name.matches('[').count() + raw_name.matches('【').count() >= 2 {
        let ani = parse_with_anitomy(raw_name);
        if let Some(ref atitle) = ani.title {
            let (cq, _, _) = clean_query_name_inner(atitle, false);
            if !cq.starts_with('[') && !cq.starts_with('【') {
                push_unique_cand(&mut cands, &cq);
            }
        }
    }

    // 1c. If raw_name has a bracketed release year with trailing noise/cast (e.g. "潜伏（2009）孙红雷 全30集"),
    // or a delimited plain release year followed by uncommon edition tags (e.g. "Deadpool.2.2018.SUPER.DUPER.CUT.2160p"),
    // add the cleaned prefix before the year as a fallback candidate.
    static RE_YEAR_SPLIT: OnceLock<Regex> = OnceLock::new();
    let re_yr_split = RE_YEAR_SPLIT
        .get_or_init(|| Regex::new(r"[\(\[（【]((?:19|20)\d{2})[\)\]）】]").unwrap());
    let mut added_yr_prefix = false;
    if let Some(m) = re_yr_split.captures(&raw_pre) {
        let valid_yr = m
            .get(1)
            .and_then(|g| g.as_str().parse::<i32>().ok())
            .map(is_plausible_release_year)
            .unwrap_or(false);
        if valid_yr {
            let full = m.get(0).unwrap();
            let before_yr = raw_pre[..full.start()].trim();
            if before_yr.chars().count() >= 2 {
                let (before_q, _, _) = clean_query_name_inner(before_yr, false);
                if before_q.chars().count() >= 2 && !before_q.eq_ignore_ascii_case(p_trimmed) {
                    push_unique_cand(&mut cands, &before_q);
                    added_yr_prefix = true;
                }
            }
        }
    }
    if !added_yr_prefix {
        static RE_PLAIN_YR_SPLIT: OnceLock<Regex> = OnceLock::new();
        let re_pyr = RE_PLAIN_YR_SPLIT
            .get_or_init(|| Regex::new(r"[\s._-]((?:19|20)\d{2})(?:[\s._-]|$)").unwrap());
        let mut last_valid_yr: Option<(usize, String)> = None;
        let mut pyr_pos = 0usize;
        while pyr_pos < raw_pre.len() {
            let Some(caps) = re_pyr.captures_at(&raw_pre, pyr_pos) else {
                break;
            };
            let Some(m) = caps.get(1) else {
                break;
            };
            let full = caps.get(0).unwrap();
            if m.as_str()
                .parse::<i32>()
                .map(is_plausible_release_year)
                .unwrap_or(false)
            {
                last_valid_yr = Some((full.start(), m.as_str().to_string()));
            }
            pyr_pos = m.end();
        }
        if let Some((yr_start, yr_str)) = last_valid_yr {
            let before_yr = raw_pre[..yr_start].trim();
            if before_yr.chars().count() >= 2 {
                // Attach the matched release year in brackets so clean_query_name_inner knows the real year
                // and won't strip a year that belongs to the title itself (e.g. "Wonder Woman 1984").
                let synthetic = format!("{} ({})", before_yr, yr_str);
                let (before_q, _, _) = clean_query_name_inner(&synthetic, false);
                if before_q.chars().count() >= 2 && !before_q.eq_ignore_ascii_case(p_trimmed) {
                    push_unique_cand(&mut cands, &before_q);
                }
            }
        }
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
        if let Some((lhs, _)) = b.split_once(" + ") {
            let lt = lhs.trim();
            if lt.chars().count() >= 2 {
                push_unique_cand(&mut cands, lt);
            }
        }
        if let Some((lhs, rhs)) = b.split_once(" - ") {
            let lt = lhs.trim();
            let rt = rhs.trim();
            if is_generic_section_suffix(rt) {
                if lt.chars().count() >= 2 {
                    push_unique_cand(&mut cands, lt);
                }
            } else if rt.chars().count() >= 4 {
                push_unique_cand(&mut cands, rt);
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
    // and equal-length Simplified + Traditional CJK pairs (e.g. "12怪盗 12怪盜", "化骨龙与千年虫 化骨龍與千年蟲"),
    // plus cast/edition suffixes (e.g. "神雕侠侣 古天乐李若彤版") and trailing single-digit Chinese anime season ("沧元图3").
    static RE_CJK_LATIN: OnceLock<Regex> = OnceLock::new();
    static RE_CJK_TRAIL_DIGIT: OnceLock<Regex> = OnceLock::new();
    let re_cl = RE_CJK_LATIN.get_or_init(|| {
        Regex::new(concat!(
            r"^([0-9A-Za-z\p{Han}\p{Hiragana}\p{Katakana}：·\-，、！!？\?]{0,20}",
            r"[\p{Han}\p{Hiragana}\p{Katakana}]",
            r"[0-9A-Za-z\p{Han}\p{Hiragana}\p{Katakana}：·\-，、！!？\?]{0,20})",
            r"\s+([A-Za-z][A-Za-z0-9\s:'\-\.,!&]{2,60})$"
        ))
        .unwrap()
    });
    let re_td = RE_CJK_TRAIL_DIGIT.get_or_init(|| {
        Regex::new(r"^([\p{Han}]{2,20})([2-9])$").unwrap()
    });
    let cur_list = cands.clone();
    for b in &cur_list {
        if let Some(caps) = re_cl.captures(b) {
            push_unique_cand(&mut cands, &caps[1]);
            push_unique_cand(&mut cands, &caps[2]);
        }
        let ws_parts: Vec<&str> = b.split_whitespace().collect();
        if ws_parts.len() == 2 {
            let l_cnt = ws_parts[0].chars().count();
            let r_cnt = ws_parts[1].chars().count();
            let has_cjk = |s: &str| s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c) || ('\u{f900}'..='\u{faff}').contains(&c));
            if l_cnt >= 3 && l_cnt.abs_diff(r_cnt) <= 1 && has_cjk(ws_parts[0]) && has_cjk(ws_parts[1]) {
                push_unique_cand(&mut cands, ws_parts[0]);
                push_unique_cand(&mut cands, ws_parts[1]);
            }
            if ws_parts[1].ends_with('版') && ws_parts[1].chars().count() >= 4 && has_cjk(ws_parts[0]) {
                push_unique_cand(&mut cands, ws_parts[0]);
            }
        }
        if let Some(caps) = re_td.captures(b) {
            push_unique_cand(&mut cands, &caps[1]);
        }
        if let Some((stem, tail)) = b.rsplit_once(' ') {
            if tail.len() <= 2 && tail.chars().all(|c| c.is_ascii_digit()) && stem.trim().chars().count() >= 4 {
                push_unique_cand(&mut cands, stem.trim());
            }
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

    // 5. Extract main-series prefix when an arc/subtitle is attached (e.g. "死神：千年血战篇" -> "死神")
    // so sub-arcs folded under a parent TMDB show still resolve cleanly if full title misses.
    let cur_for_parents = cands.clone();
    for b in &cur_for_parents {
        for sep in ["：", ": ", " - "] {
            if let Some((lhs, rhs)) = b.split_once(sep) {
                let lt = lhs.trim();
                let rt = rhs.trim();
                if lt.chars().count() >= 2 && rt.chars().count() >= 2 {
                    push_unique_cand(&mut cands, lt);
                }
            }
        }
        if let Some((lhs, rhs)) = b.rsplit_once(' ') {
            let lt = lhs.trim();
            let rt = rhs.trim();
            if lt.chars().count() >= 2
                && (rt.ends_with('篇') || rt.ends_with('章') || rt.ends_with("Arc"))
            {
                push_unique_cand(&mut cands, lt);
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
    let air_date = super::episode::extract_air_date(fname);
    let has_ep_num = super::episode::extract_episode_range(fname).0.is_some() || air_date.is_some();
    static RE_STRIP_DATE: OnceLock<Regex> = OnceLock::new();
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
    if let Some(ref d) = air_date {
        let re_dt = RE_STRIP_DATE.get_or_init(|| {
            Regex::new(r"(?i)(?:^|[\s._-])(?:19|20)\d{2}[-._]?(?:0[1-9]|1[0-2])[-._]?(?:0[1-9]|[12]\d|3[01])(?:[\s._-].*)?$").unwrap()
        });
        let _ = d;
        stem = re_dt.replace(&stem, "").to_string();
    }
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
    if is_disc_root(dir) {
        return true;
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
            if super::episode::extract_episode_range(name).0.is_some()
                || super::episode::extract_air_date(name).is_some()
                || has_tv_batch_hint(name)
            {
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
    if is_disc_root(dir) {
        return false;
    }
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
            if !is_disc_root(&p)
                && !name.eq_ignore_ascii_case("BDMV")
                && !name.eq_ignore_ascii_case("VIDEO_TS")
                && !name.eq_ignore_ascii_case("CERTIFICATE")
            {
                subdirs.push(p);
            }
        } else if p.is_file() && is_media_filename(name) {
            checked_files += 1;
            if super::episode::extract_episode_range(name).0.is_some()
                || super::episode::extract_air_date(name).is_some()
            {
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
                if p2.is_file()
                    && is_media_filename(n2)
                    && (super::episode::extract_episode_range(n2).0.is_some()
                        || super::episode::extract_air_date(n2).is_some())
                {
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