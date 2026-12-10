use regex::Regex;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use super::query::split_media_ext;

/// Return true if `dir` is a Blu-ray (`BDMV`) or DVD (`VIDEO_TS`) disc root that must remain intact.
pub fn is_disc_root(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.eq_ignore_ascii_case("BDMV") {
                if let Ok(rd2) = fs::read_dir(&p) {
                    if rd2.flatten().any(|e| {
                        e.path().is_file()
                            && e.file_name()
                                .to_str()
                                .is_some_and(|n| {
                                    n.eq_ignore_ascii_case("index.bdmv")
                                        || n.eq_ignore_ascii_case("MovieObject.bdmv")
                                })
                    }) {
                        return true;
                    }
                }
            } else if name.eq_ignore_ascii_case("VIDEO_TS") {
                if let Ok(rd2) = fs::read_dir(&p) {
                    if rd2.flatten().any(|e| {
                        e.path().is_file()
                            && e.file_name()
                                .to_str()
                                .is_some_and(|n| n.eq_ignore_ascii_case("VIDEO_TS.IFO"))
                    }) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

const EXTRA_DIRS: &[&str] = &[
    "cds", "scans", "fonts", "ncop&nced", "ncop", "nced", "pv", "pvs",
    "menu", "menus", "previews", "preview", "music", "ost", "图集",
    "sps", "sp", "extras", "extra",
    "特典映像", "特典", "总集篇", "广播剧", "特别动画",
    "sample", "samples", "trailers", "trailer", "featurettes",
];

const EXTRA_FILE_TAGS: &[&str] = &[
    "[spmv]", "[mmr]", "[mystery camp]", "[tabisuru shima rin]", "nced", "ncop",
];

const COMMON_RESOLUTIONS: &[i32] = &[480, 576, 720, 1080, 1440, 2160, 4320];

fn cn_digit(c: char) -> Option<i32> {
    match c {
        '零' | '〇' => Some(0),
        '一' => Some(1),
        '二' => Some(2),
        '三' => Some(3),
        '四' => Some(4),
        '五' => Some(5),
        '六' => Some(6),
        '七' => Some(7),
        '八' => Some(8),
        '九' => Some(9),
        _ => None,
    }
}

pub(crate) fn cn_num_to_i32(s: &str) -> Option<i32> {
    if let Ok(v) = s.parse::<i32>() {
        return Some(v);
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return None;
    }
    if chars.len() == 1 {
        return match chars[0] {
            '十' => Some(10),
            c => cn_digit(c).filter(|&v| v > 0),
        };
    }
    if let Some((left, right)) = s.split_once('百') {
        let mut lchars = left.chars();
        let hundreds = match (lchars.next(), lchars.next()) {
            (Some(c), None) => cn_digit(c).filter(|&v| v > 0)?,
            _ => return None,
        };
        if right.is_empty() {
            return Some(hundreds * 100);
        }
        let rest_str = right.strip_prefix('零').or_else(|| right.strip_prefix('〇')).unwrap_or(right);
        let rest = if let Some(rc) = rest_str.chars().next().filter(|_| rest_str.chars().count() == 1 && right.starts_with(['零', '〇'])) {
            cn_digit(rc)?
        } else {
            cn_num_to_i32(rest_str)?
        };
        return Some(hundreds * 100 + rest);
    }
    if let Some((left, right)) = s.split_once('十') {
        let tens = if left.is_empty() {
            1
        } else {
            let mut lchars = left.chars();
            match (lchars.next(), lchars.next()) {
                (Some(c), None) => cn_digit(c).filter(|&v| v > 0)?,
                _ => return None,
            }
        };
        let ones = if right.is_empty() {
            0
        } else {
            let mut rchars = right.chars();
            match (rchars.next(), rchars.next()) {
                (Some(c), None) => cn_digit(c)?,
                _ => return None,
            }
        };
        return Some(tens * 10 + ones);
    }
    None
}

pub fn detect_season_in_text(text: &str) -> Option<i32> {
    static RE_SEASON: OnceLock<Regex> = OnceLock::new();
    static RE_SHORT_S: OnceLock<Regex> = OnceLock::new();
    static RE_ORD_S: OnceLock<Regex> = OnceLock::new();
    static RE_ORD_WORD_S: OnceLock<Regex> = OnceLock::new();
    static RE_CN_S: OnceLock<Regex> = OnceLock::new();
    static RE_CN_KI: OnceLock<Regex> = OnceLock::new();

    let re_ord = RE_ORD_S
        .get_or_init(|| Regex::new(r"(?i)\b(\d{1,2})(?:st|nd|rd|th)[\s._-]*Season\b").unwrap());
    if let Some(c) = re_ord.captures(text) {
        return c[1].parse().ok();
    }
    let re_ord_word = RE_ORD_WORD_S.get_or_init(|| {
        Regex::new(r"(?i)\b(First|Second|Third|Fourth|Fifth|Sixth|Seventh|Eighth|Ninth|Tenth)[\s._-]+Season\b").unwrap()
    });
    if let Some(c) = re_ord_word.captures(text) {
        return match c[1].to_ascii_lowercase().as_str() {
            "first" => Some(1),
            "second" => Some(2),
            "third" => Some(3),
            "fourth" => Some(4),
            "fifth" => Some(5),
            "sixth" => Some(6),
            "seventh" => Some(7),
            "eighth" => Some(8),
            "ninth" => Some(9),
            "tenth" => Some(10),
            _ => None,
        };
    }
    let re_s = RE_SEASON.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z])Season(?:[\s._]*|-)0*(\d{1,2})(?:[^A-Za-z0-9]|$)").unwrap()
    });
    if let Some(c) = re_s.captures(text) {
        return c[1].parse().ok();
    }
    let re_short = RE_SHORT_S.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z0-9])S0*(\d{1,2})(?:[\s._\-\[\]()（）]|$)").unwrap()
    });
    if let Some(c) = re_short.captures(text) {
        return c[1].parse().ok();
    }
    let re_cn = RE_CN_S.get_or_init(|| Regex::new(r"第([一二三四五六七八九十\d]+)[季期]").unwrap());
    if let Some(c) = re_cn.captures(text) {
        return cn_num_to_i32(&c[1]).filter(|&v| (1..=99).contains(&v));
    }
    let re_ki = RE_CN_KI.get_or_init(|| {
        Regex::new(r"(?:^|[\s._\-\[\]()（）])([一二三四五六七八九十]+|\d{1,2})期(?:[\s._\-\[\]()（）]|$)").unwrap()
    });
    if let Some(c) = re_ki.captures(text) {
        return cn_num_to_i32(&c[1]).filter(|&v| (1..=99).contains(&v));
    }
    if text.matches('[').count() + text.matches('【').count() >= 2 {
        let hint = super::query::parse_with_anitomy(text);
        if let Some(s) = hint.season {
            if (1..=99).contains(&s) {
                return Some(s);
            }
        }
    }
    None
}

pub fn is_special_folder_name(text: &str) -> bool {
    static RE_SP: OnceLock<Regex> = OnceLock::new();
    let re_sp = RE_SP.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z])(?:ova|oad|sp|sps|special|specials)(?:[^A-Za-z]|$)").unwrap()
    });
    re_sp.is_match(text) || text.contains("特别篇") || text.contains("番外")
}

/// Return true only when `folder_name` is a pure season/special subfolder label (e.g. `Season 01`, `Season 01（篇名）`, `S02`, `OVA`, `SP`, `特别篇`)
/// OR shares the parent folder's cleaned series title (e.g. `[Group] Show [S1]` under `[Group] Show`).
/// Prevents standalone works whose own title contains `特别篇`/`OVA`/`S02` inside a generic container folder (e.g. `临时`) from being misclassified as a child season of the container.
pub fn is_child_season_or_special_folder(folder_name: &str, parent_name: &str) -> bool {
    static RE_OUTER_BRACKETS: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL_ANNOTATION: OnceLock<Regex> = OnceLock::new();
    static RE_PURE_SEASON: OnceLock<Regex> = OnceLock::new();
    static RE_PURE_SPECIAL: OnceLock<Regex> = OnceLock::new();

    let trimmed = folder_name.trim();
    if trimmed.is_empty() {
        return false;
    }

    let re_outer = RE_OUTER_BRACKETS
        .get_or_init(|| Regex::new(r"^[\[【\(（]([^\[\]【】\(\)（）]+)[\]】\)）]$").unwrap());
    let mut core = trimmed.to_string();
    if let Some(c) = re_outer.captures(&core) {
        core = c[1].trim().to_string();
    }
    let re_trail = RE_TRAIL_ANNOTATION
        .get_or_init(|| Regex::new(r"[\s._-]*[\(（\[【][^\)）\]】]{1,40}[\)）\]】]\s*$").unwrap());
    let without_trail = re_trail.replace(&core, "").trim().to_string();

    let re_pure_s = RE_PURE_SEASON.get_or_init(|| {
        Regex::new(r"(?i)^(?:Season[\s._-]*0*\d{1,2}|S0*\d{1,2}|\d{1,2}(?:st|nd|rd|th)[\s._-]*Season|第[一二三四五六七八九十\d]+季)$")
            .unwrap()
    });
    let re_pure_sp = RE_PURE_SPECIAL.get_or_init(|| {
        Regex::new(r"(?i)^(?:OVA|OAD|SPs?|Specials?|Extras?|特别篇|番外|番外篇)(?:[\s._-]*\d{0,2})?$")
            .unwrap()
    });

    if re_pure_s.is_match(&core)
        || re_pure_sp.is_match(&core)
        || (!without_trail.is_empty()
            && (re_pure_s.is_match(&without_trail) || re_pure_sp.is_match(&without_trail)))
    {
        return true;
    }

    if !(detect_season_in_text(trimmed).is_some() || is_special_folder_name(trimmed)) {
        return false;
    }

    let (parent_q, _, _) = super::query::clean_query_name(parent_name);
    let (child_q, _, _) = super::query::clean_query_name(trimmed);
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_' | '.' | ':' | '：'))
            .flat_map(|c| c.to_lowercase())
            .collect()
    };
    let pn = norm(&parent_q);
    let cn = norm(&child_q);
    pn.chars().count() >= 2 && cn.chars().count() >= 2 && (cn.contains(&pn) || pn.contains(&cn))
}

pub fn detect_season(rel_parts: &[String], fname: &str, root_folder_name: &str) -> i32 {
    static RE_SXE: OnceLock<Regex> = OnceLock::new();
    static RE_X: OnceLock<Regex> = OnceLock::new();
    static RE_FLAT_SP: OnceLock<Regex> = OnceLock::new();

    let re_sxe = RE_SXE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[^A-Za-z])S0*(\d{1,2})[\s._-]?E\d{1,4}(?:\.\d)?(?:v\d+)?(?:[^A-Za-z0-9]|$)",
        )
        .unwrap()
    });
    if let Some(c) = re_sxe.captures(fname) {
        if let Ok(s) = c[1].parse::<i32>() {
            return s;
        }
    }

    let re_x = RE_X.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z0-9])0*(\d{1,2})x\d{2,4}(?:\.\d)?(?:v\d+)?(?:[^A-Za-z0-9]|$)")
            .unwrap()
    });
    if let Some(c) = re_x.captures(fname) {
        if let Ok(s) = c[1].parse::<i32>() {
            return s;
        }
    }

    let parent_parts = if rel_parts.len() > 1 {
        &rel_parts[..rel_parts.len() - 1]
    } else {
        &[]
    };
    for part in parent_parts
        .iter()
        .rev()
        .map(|s| s.as_str())
        .chain(if root_folder_name.is_empty() {
            None
        } else {
            Some(root_folder_name)
        })
    {
        if is_special_folder_name(part) {
            return 0;
        }
        if let Some(s) = detect_season_in_text(part) {
            return s;
        }
    }

    let (stem, _) = split_media_ext(fname);
    let re_flat_sp = RE_FLAT_SP.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z0-9])(?:SP\d{1,3}|OVA\d*|OAD\d*|OAV\d*)(?:[^A-Za-z0-9]|$)")
            .unwrap()
    });
    if re_flat_sp.is_match(&stem) {
        return 0;
    }

    if let Some(s) = detect_season_in_text(&stem) {
        return s;
    }

    1
}

pub fn extract_sxe_numbers(fname: &str) -> Option<(i32, i32)> {
    static RE_SXE_PAIR: OnceLock<Regex> = OnceLock::new();
    let re = RE_SXE_PAIR
        .get_or_init(|| Regex::new(r"(?i)(?:^|[^A-Za-z])S0*(\d{1,2})[\s._-]?E(\d{1,4})(?:[^0-9]|$)").unwrap());
    let caps = re.captures(fname)?;
    Some((caps[1].parse().ok()?, caps[2].parse().ok()?))
}

/// Return true when filename itself contains an explicit `SxxExx` tag.
pub fn has_explicit_sxe_season(fname: &str) -> bool {
    static RE_SXE: OnceLock<Regex> = OnceLock::new();
    static RE_X: OnceLock<Regex> = OnceLock::new();
    let re_sxe = RE_SXE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[^A-Za-z])S0*\d{1,2}[\s._-]?E\d{1,4}(?:\.\d)?(?:v\d+)?(?:[^A-Za-z0-9]|$)",
        )
        .unwrap()
    });
    if re_sxe.is_match(fname) {
        return true;
    }
    let re_x = RE_X.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z0-9])\d{1,2}x\d{2,4}(?:\.\d)?(?:v\d+)?(?:[^A-Za-z0-9]|$)")
            .unwrap()
    });
    re_x.is_match(fname)
}

fn is_plausible_ep_with_res(ep_str: &str, allow_resolution: bool) -> bool {
    let head = ep_str.split('.').next().unwrap_or("");
    let val: i32 = match head.parse() {
        Ok(v) => v,
        Err(_) => return false,
    };
    if val <= 0 || val > 2200 || (1900..=2099).contains(&val) {
        return false;
    }
    if COMMON_RESOLUTIONS.contains(&val) && (!allow_resolution || val > 1500) {
        return false;
    }
    true
}

fn is_plausible_ep(ep_str: &str) -> bool {
    is_plausible_ep_with_res(ep_str, false)
}

pub fn extract_episode_range(fname: &str) -> (Option<String>, Option<i32>) {
    static RE_SXE: OnceLock<Regex> = OnceLock::new();
    static RE_X: OnceLock<Regex> = OnceLock::new();
    static RE_CN: OnceLock<Regex> = OnceLock::new();
    static RE_EP: OnceLock<Regex> = OnceLock::new();
    static RE_E2: OnceLock<Regex> = OnceLock::new();
    static RE_DASH: OnceLock<Regex> = OnceLock::new();
    static RE_SP: OnceLock<Regex> = OnceLock::new();
    static RE_BRACKET: OnceLock<Regex> = OnceLock::new();
    static RE_TRAIL: OnceLock<Regex> = OnceLock::new();
    static RE_LEAD: OnceLock<Regex> = OnceLock::new();

    let (stem, _) = split_media_ext(fname);

    let parse_valid_end =
        |s_str: &str, m2: Option<regex::Match<'_>>, allow_res: bool| -> Option<i32> {
            let e2: i32 = m2?.as_str().parse().ok()?;
            let e1: i32 = s_str.parse().ok()?;
            if e2 > e1 && e2 - e1 <= 12 && is_plausible_ep_with_res(&e2.to_string(), allow_res) {
                Some(e2)
            } else {
                None
            }
        };

    // Supports S01E01, S01 E01, S01E01-E02, S01E01-02, and hyphenless S01E01E02
    let re_sxe = RE_SXE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z])S\d{1,2}[\s._-]?E(\d{1,4}(?:\.\d)?)(?:-?E(\d{1,4})|-(\d{1,4}))?(?:v\d+)?(?:[^A-Za-z0-9]|$)").unwrap()
    });
    if let Some(c) = re_sxe.captures(&stem) {
        let e1 = c[1].to_string();
        let e2 = parse_valid_end(&e1, c.get(2).or_else(|| c.get(3)), true);
        return (Some(e1), e2);
    }

    let re_x = RE_X.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[^A-Za-z0-9])\d{1,2}x(\d{2,4}(?:\.\d)?)(?:-(\d{2,4}))?(?:v\d+)?(?:[^A-Za-z0-9]|$)",
        )
        .unwrap()
    });
    if let Some(c) = re_x.captures(&stem) {
        let e1 = c[1].to_string();
        let e2 = parse_valid_end(&e1, c.get(2), true);
        return (Some(e1), e2);
    }

    let re_cn = RE_CN.get_or_init(|| {
        Regex::new(r"第([〇零一二三四五六七八九十百]+|\d{1,4}(?:\.\d)?)[话話集回]").unwrap()
    });
    if let Some(c) = re_cn.captures(&stem) {
        let raw = &c[1];
        if raw.chars().all(|ch| ch.is_ascii_digit() || ch == '.') {
            return (Some(raw.to_string()), None);
        }
        if let Some(v) = cn_num_to_i32(raw) {
            return (Some(v.to_string()), None);
        }
    }

    let re_ep = RE_EP.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[^A-Za-z])(?:EP|Episode)\.?\s*(\d{1,4}(?:\.\d)?)(?:v\d+)?(?:[^A-Za-z0-9pPxXiI]|$)",
        )
        .unwrap()
    });
    if let Some(c) = re_ep.captures(&stem) {
        return (Some(c[1].to_string()), None);
    }

    let re_e2 = RE_E2.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z])E(\d{2,4}(?:\.\d)?)(?:-?E(\d{1,4})|-(\d{1,4}))?(?:v\d+)?(?:[^A-Za-z0-9]|$)").unwrap()
    });
    if let Some(c) = re_e2.captures(&stem) {
        let e1 = c[1].to_string();
        let e2 = parse_valid_end(&e1, c.get(2).or_else(|| c.get(3)), true);
        return (Some(e1), e2);
    }

    let re_dash = RE_DASH.get_or_init(|| {
        Regex::new(r"(?i)\s-\s(\d{1,4}(?:\.\d)?)(?:-E?(\d{1,4}))?(?:v\d+)?(?:\s|\[|\(|_|\.|$)")
            .unwrap()
    });
    if let Some(c) = re_dash.captures(&stem) {
        if is_plausible_ep_with_res(&c[1], true) {
            let e1 = c[1].to_string();
            let e2 = parse_valid_end(&e1, c.get(2), true);
            return (Some(e1), e2);
        }
    }

    let re_sp = RE_SP.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z0-9])(?:SP|OVA|OAD|OAV)[\s._-]*(\d{1,3}(?:\.\d)?)(?:v\d+)?(?:[^A-Za-z0-9]|$)")
            .unwrap()
    });
    if let Some(c) = re_sp.captures(&stem) {
        return (Some(c[1].to_string()), None);
    }

    // Prevent weak bracket/trailing number patterns from treating part of a calendar air-date
    // (e.g. `2024-03-10` -> `-10`) as an episode number when no explicit episode tag exists.
    if extract_air_date(fname).is_some() {
        return (None, None);
    }

    let re_br = RE_BRACKET
        .get_or_init(|| Regex::new(r"(?i)\[(\d{1,4}(?:\.\d)?)(?:v\d+)?\]").unwrap());
    for c in re_br.captures_iter(&stem) {
        if is_plausible_ep(&c[1]) {
            return (Some(c[1].to_string()), None);
        }
    }

    let re_tr = RE_TRAIL.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._-])(\d{2,4}(?:\.\d)?)(?:v\d+)?(?:\s*[\[\(].*)?$").unwrap()
    });
    if let Some(c) = re_tr.captures(&stem) {
        if is_plausible_ep(&c[1]) {
            return (Some(c[1].to_string()), None);
        }
    }

    static RE_BEFORE_TECH: OnceLock<Regex> = OnceLock::new();
    let re_btech = RE_BEFORE_TECH.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[\s._-])(\d{2,4}(?:\.5)?)(?:v\d+)?[\s._-]+(?:2160p|1080p|720p|480p|4K|WEB-?DL|WEBRip|BDRip|BluRay|HDTV|x264|x265|H\.?264|H\.?265|HEVC)(?:[^A-Za-z0-9]|$)",
        )
        .unwrap()
    });
    for c in re_btech.captures_iter(&stem) {
        let Some(m) = c.get(1) else {
            continue;
        };
        let val = m.as_str();
        // Skip codec digits in `H.264` / `H.265` (e.g. `Movie.H.264.1080p.mkv`).
        if val == "264" || val == "265" {
            let prefix = stem[..m.start()].trim_end_matches(['.', '_', '-', ' ']);
            let preceded_by_h = prefix.ends_with(['h', 'H'])
                && prefix[..prefix.len() - 1]
                    .chars()
                    .next_back()
                    .is_none_or(|ch| !ch.is_ascii_alphanumeric());
            if preceded_by_h {
                continue;
            }
        }
        if is_plausible_ep(val) {
            return (Some(val.to_string()), None);
        }
    }

    let re_ld =
        RE_LEAD.get_or_init(|| Regex::new(r"^(\d{1,3}(?:\.\d)?)(?:v\d+)?(?:[\s._-]|$)").unwrap());
    if let Some(c) = re_ld.captures(&stem) {
        if is_plausible_ep(&c[1]) {
            return (Some(c[1].to_string()), None);
        }
    }

    // Fallback to anitomy-ng for multi-bracket anime filenames or unusual version/episode layouts
    if stem.matches('[').count() + stem.matches('【').count() >= 2 {
        let hint = super::query::parse_with_anitomy(fname);
        if let Some(ep) = hint.episode {
            if is_plausible_ep(&ep) {
                let end_valid = hint
                    .episode_end
                    .filter(|&e2| {
                        ep.parse::<i32>()
                            .ok()
                            .is_some_and(|e1| e2 > e1 && e2 - e1 <= 12)
                    });
                return (Some(ep), end_valid);
            }
        }
    }

    (None, None)
}

pub fn extract_episode(fname: &str) -> Option<String> {
    extract_episode_range(fname).0
}

/// Extract air-date episode identifiers (`YYYY-MM-DD`, `YYYY.MM.DD`, `YYYY_MM_DD`, `YYYYMMDD`)
/// commonly used by variety shows and talk shows, returning normalized `YYYY-MM-DD`.
pub fn extract_air_date(fname: &str) -> Option<String> {
    static RE_DATE_SEP: OnceLock<Regex> = OnceLock::new();
    static RE_DATE_COMPACT: OnceLock<Regex> = OnceLock::new();

    let (stem, _) = split_media_ext(fname);
    let valid_ymd = |y: i32, m: u32, d: u32| -> bool {
        if !(1950..=2099).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return false;
        }
        let max_day = match m {
            2 => {
                if (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0) {
                    29
                } else {
                    28
                }
            }
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        d <= max_day
    };

    let re_sep = RE_DATE_SEP.get_or_init(|| {
        Regex::new(r"(?:^|[^0-9])((?:19|20)\d{2})[-._](0[1-9]|1[0-2])[-._](0[1-9]|[12]\d|3[01])(?:[^0-9]|$)")
            .unwrap()
    });
    if let Some(c) = re_sep.captures(&stem) {
        let (y, m, d) = (
            c[1].parse::<i32>().unwrap_or(0),
            c[2].parse::<u32>().unwrap_or(0),
            c[3].parse::<u32>().unwrap_or(0),
        );
        if valid_ymd(y, m, d) {
            return Some(format!("{:04}-{:02}-{:02}", y, m, d));
        }
    }

    let re_compact = RE_DATE_COMPACT.get_or_init(|| {
        Regex::new(r"(?:^|[^0-9A-Za-z])((?:19|20)\d{2})(0[1-9]|1[0-2])(0[1-9]|[12]\d|3[01])(?:[^0-9A-Za-z]|$)")
            .unwrap()
    });
    if let Some(c) = re_compact.captures(&stem) {
        let (y, m, d) = (
            c[1].parse::<i32>().unwrap_or(0),
            c[2].parse::<u32>().unwrap_or(0),
            c[3].parse::<u32>().unwrap_or(0),
        );
        if valid_ymd(y, m, d) {
            return Some(format!("{:04}-{:02}-{:02}", y, m, d));
        }
    }

    None
}

/// Preserve multi-part episode tags like 'Part1' / 'Part 2' to avoid collapsing split episodes.
pub fn extract_part_tag(fname: &str) -> String {
    static RE_PART: OnceLock<Regex> = OnceLock::new();
    let (stem, _) = split_media_ext(fname);
    let re = RE_PART.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._-])Part\s*0*(\d+)(?:[^A-Za-z0-9]|$)").unwrap()
    });
    if let Some(c) = re.captures(&stem) {
        return format!(" - Part{}", &c[1]);
    }
    String::new()
}

pub fn fmt_episode(ep_str: &str) -> String {
    if let Some((a, b)) = ep_str.split_once('.') {
        let n: i32 = a.parse().unwrap_or(0);
        format!("{:02}.{}", n, b)
    } else {
        let n: i32 = ep_str.parse().unwrap_or(0);
        format!("{:02}", n)
    }
}

pub fn is_extra_rel(rel_parts: &[String]) -> bool {
    is_extra_rel_with_custom(rel_parts, &[])
}

pub fn is_extra_rel_with_custom(rel_parts: &[String], custom_extra_dirs: &[String]) -> bool {
    static RE_EXTRA_WORD: OnceLock<Regex> = OnceLock::new();
    if rel_parts.len() > 1 {
        for p in &rel_parts[..rel_parts.len() - 1] {
            let pl = p.to_lowercase();
            let suffix_is_extra = pl.rsplit_once(" - ").is_some_and(|(_, tail)| {
                let t = tail.trim();
                EXTRA_DIRS.contains(&t)
                    || matches!(
                        t,
                        "openings & endings"
                            | "openings and endings"
                            | "bonus"
                            | "bonus features"
                            | "映像特典"
                    )
            });
            if EXTRA_DIRS.contains(&pl.as_str())
                || suffix_is_extra
                || pl.contains("[fonts]")
                || custom_extra_dirs
                    .iter()
                    .any(|c| !c.trim().is_empty() && c.trim().to_lowercase() == pl)
            {
                return true;
            }
        }
    }
    let last = match rel_parts.last() {
        Some(v) => v,
        None => return false,
    };
    let fn_l = last.to_lowercase();
    if EXTRA_FILE_TAGS.iter().any(|t| fn_l.contains(t)) {
        return true;
    }
    let (stem, _) = split_media_ext(last);
    let re_ew = RE_EXTRA_WORD.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z])(?:sample|trailer|teaser|pv\d*|cm\d*|menu\d*|ncop\d*|nced\d*)(?:[^A-Za-z0-9]|$)").unwrap()
    });
    re_ew.is_match(&stem)
}

pub(crate) fn extract_movie_part(stem: &str) -> String {
    static RE_PART: OnceLock<Regex> = OnceLock::new();
    let re = RE_PART.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^A-Za-z])(cd|disc|disk|part|pt)[\s._-]*(\d{1,2})(?:[^A-Za-z0-9]|$)")
            .unwrap()
    });
    if let Some(c) = re.captures(stem) {
        let mut label = c[1].to_lowercase();
        if label == "pt" {
            label = "part".to_string();
        }
        if let Ok(n) = c[2].parse::<i32>() {
            return format!("-{}{}", label, n);
        }
    }
    String::new()
}

/// Extract normalized multi-version suffix (e.g. ` - 2160p HDR`, ` - 1080p`, ` - Director's Cut`) when multi-version retention is enabled.
pub fn extract_version_tag(stem: &str) -> String {
    static RE_RES: OnceLock<Regex> = OnceLock::new();
    static RE_ED: OnceLock<Regex> = OnceLock::new();

    let mut tokens: Vec<String> = Vec::new();
    let re_ed = RE_ED.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s._\-\[\(])(Director'?s[\s._-]?Cut|Extended(?:\s+Cut)?|Theatrical(?:\s+Cut)?|Unrated|IMAX|3D|Remux|导演剪辑版|加长版)(?:[\s._\-\]\)]|$)").unwrap()
    });
    if let Some(c) = re_ed.captures(stem) {
        let ed = c[1].replace(['.', '_'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
        tokens.push(ed);
    }

    let re_res = RE_RES
        .get_or_init(|| Regex::new(r"(?i)(?:^|[^A-Za-z0-9])(2160p|4K|1080p|720p)(?:[^A-Za-z0-9]|$)").unwrap());
    if let Some(c) = re_res.captures(stem) {
        let res = match c[1].to_uppercase().as_str() {
            "4K" | "2160P" => "2160p".to_string(),
            other => other.to_lowercase(),
        };
        tokens.push(res);
    }

    static RE_DV: OnceLock<Regex> = OnceLock::new();
    static RE_HDR: OnceLock<Regex> = OnceLock::new();
    let re_dv = RE_DV.get_or_init(|| Regex::new(r"(?i)(?:^|[\s._\-\[\(])dv(?:[\s._\-\]\)]|$)").unwrap());
    let re_hdr = RE_HDR.get_or_init(|| Regex::new(r"(?i)(?:^|[\s._\-\[\(])hdr(?:[\s._\-\]\)]|$)").unwrap());

    let low = stem.to_lowercase();
    let has_dovi = low.contains("dovi") || low.contains("dolby vision") || re_dv.is_match(&low);
    if has_dovi {
        tokens.push("DoVi".to_string());
    } else if low.contains("hdr10+") {
        tokens.push("HDR10+".to_string());
    } else if low.contains("hdr10") {
        tokens.push("HDR10".to_string());
    } else if re_hdr.is_match(&low) {
        tokens.push("HDR".to_string());
    }

    if tokens.is_empty() {
        String::new()
    } else {
        format!(" - {}", tokens.join(" "))
    }
}
