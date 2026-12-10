use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanMode {
    Batch,
    Single,
    #[default]
    #[serde(other)]
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaTypePref {
    Tv,
    Movie,
    #[default]
    #[serde(other)]
    Auto,
}

impl MediaTypePref {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Tv => "tv",
            Self::Movie => "movie",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaType {
    #[default]
    Tv,
    Movie,
}

impl MediaType {
    pub fn from_api_str(s: &str) -> Option<Self> {
        match s {
            "tv" => Some(Self::Tv),
            "movie" => Some(Self::Movie),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tv => "tv",
            Self::Movie => "movie",
        }
    }

    pub fn zh_label(self) -> &'static str {
        match self {
            Self::Tv => "剧集",
            Self::Movie => "电影",
        }
    }

    pub fn is_movie(self) -> bool {
        self == Self::Movie
    }
}

impl std::fmt::Display for MediaType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TmdbIdTagMode {
    Emby,
    Plex,
    #[default]
    #[serde(other)]
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferMode {
    Hardlink,
    Copy,
    #[default]
    #[serde(other)]
    Move,
}

impl TransferMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Hardlink => "hardlink",
            Self::Copy => "copy",
        }
    }

    pub fn zh_label(self) -> &'static str {
        match self {
            Self::Move => "移动重命名",
            Self::Hardlink => "硬链接（保种）",
            Self::Copy => "仅复制",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct CategoryRule {
    pub subdir: String,
    pub media_type: String,
    pub any_genres: Vec<i64>,
    pub exclude_genres: Vec<i64>,
    pub any_countries: Vec<String>,
}

pub fn default_category_rules() -> Vec<CategoryRule> {
    vec![
        CategoryRule {
            subdir: "电影/动画电影".into(),
            media_type: "movie".into(),
            any_genres: vec![16],
            exclude_genres: Vec::new(),
            any_countries: Vec::new(),
        },
        CategoryRule {
            subdir: "纪录片".into(),
            media_type: String::new(),
            any_genres: vec![99],
            exclude_genres: Vec::new(),
            any_countries: Vec::new(),
        },
        CategoryRule {
            subdir: "电影/华语电影".into(),
            media_type: "movie".into(),
            any_genres: Vec::new(),
            exclude_genres: vec![16, 99],
            any_countries: vec!["CN".into(), "HK".into(), "TW".into(), "SG".into()],
        },
        CategoryRule {
            subdir: "电影/外语电影".into(),
            media_type: "movie".into(),
            any_genres: Vec::new(),
            exclude_genres: vec![16, 99],
            any_countries: Vec::new(),
        },
        CategoryRule {
            subdir: "动漫/日漫".into(),
            media_type: "tv".into(),
            any_genres: vec![16],
            exclude_genres: Vec::new(),
            any_countries: vec!["JP".into()],
        },
        CategoryRule {
            subdir: "动漫/国漫".into(),
            media_type: "tv".into(),
            any_genres: vec![16],
            exclude_genres: Vec::new(),
            any_countries: vec!["CN".into(), "TW".into(), "HK".into()],
        },
        CategoryRule {
            subdir: "动漫/其他动画".into(),
            media_type: "tv".into(),
            any_genres: vec![16],
            exclude_genres: Vec::new(),
            any_countries: Vec::new(),
        },
        CategoryRule {
            subdir: "剧集/国产剧".into(),
            media_type: "tv".into(),
            any_genres: Vec::new(),
            exclude_genres: vec![16, 99],
            any_countries: vec!["CN".into(), "TW".into(), "HK".into(), "SG".into()],
        },
        CategoryRule {
            subdir: "剧集/日韩剧".into(),
            media_type: "tv".into(),
            any_genres: Vec::new(),
            exclude_genres: vec![16, 99],
            any_countries: vec!["JP".into(), "KR".into()],
        },
        CategoryRule {
            subdir: "剧集/欧美剧".into(),
            media_type: "tv".into(),
            any_genres: Vec::new(),
            exclude_genres: vec![16, 99],
            any_countries: vec![
                "US".into(),
                "GB".into(),
                "CA".into(),
                "AU".into(),
                "FR".into(),
                "DE".into(),
                "ES".into(),
                "IT".into(),
                "NL".into(),
                "SE".into(),
                "DK".into(),
                "NO".into(),
            ],
        },
        CategoryRule {
            subdir: "剧集/其他剧集".into(),
            media_type: "tv".into(),
            any_genres: Vec::new(),
            exclude_genres: vec![16, 99],
            any_countries: Vec::new(),
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ForceTmdbTarget {
    IdPair {
        media_type: MediaType,
        tmdb_id: i64,
    },
    Compact(String),
}

impl ForceTmdbTarget {
    /// Resolve either `{"media_type":"tv","tmdb_id":123}` or `"tv:123"` / `"movie:456"`.
    pub fn resolve(&self) -> Option<(MediaType, i64)> {
        match self {
            Self::IdPair { media_type, tmdb_id } => (*tmdb_id > 0).then_some((*media_type, *tmdb_id)),
            Self::Compact(raw) => {
                let s = raw.trim();
                if let Some((kind, id_str)) = s.split_once(':') {
                    let tid = id_str.trim().parse::<i64>().ok()?;
                    if tid <= 0 {
                        return None;
                    }
                    match kind.trim().to_ascii_lowercase().as_str() {
                        "tv" | "series" | "show" => Some((MediaType::Tv, tid)),
                        "movie" | "film" => Some((MediaType::Movie, tid)),
                        _ => None,
                    }
                } else {
                    None
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomRules {
    pub ignore_patterns: Vec<String>,
    pub replace_rules: BTreeMap<String, String>,
    pub force_tmdb_map: BTreeMap<String, ForceTmdbTarget>,
}

impl CustomRules {
    pub fn merge_from(&mut self, other: Self) {
        for pat in other.ignore_patterns {
            if !pat.trim().is_empty() && !self.ignore_patterns.contains(&pat) {
                self.ignore_patterns.push(pat);
            }
        }
        for (k, v) in other.replace_rules {
            if !k.trim().is_empty() {
                self.replace_rules.insert(k, v);
            }
        }
        for (k, v) in other.force_tmdb_map {
            if !k.trim().is_empty() {
                self.force_tmdb_map.insert(k, v);
            }
        }
    }

    pub fn load_from_path(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path).ok()?;
        serde_json::from_str::<Self>(&text).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaServerKind {
    Emby,
    Jellyfin,
    Plex,
    #[default]
    #[serde(other)]
    None,
}

impl MediaServerKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Emby => "emby",
            Self::Jellyfin => "jellyfin",
            Self::Plex => "plex",
        }
    }

    pub fn zh_label(&self) -> &'static str {
        match self {
            Self::None => "关闭",
            Self::Emby => "Emby",
            Self::Jellyfin => "Jellyfin",
            Self::Plex => "Plex",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub api_key: String,
    pub proxy: String,
    pub media_dir: String,
    pub extras_dir: String,
    pub output_root_dir: String,
    pub enable_category_routing: bool,
    pub category_rules: Vec<CategoryRule>,
    pub transfer_mode: TransferMode,
    pub hardlink_cross_device_copy: bool,
    pub archive_extras: bool,
    pub append_ep_title: bool,
    pub append_season_name: bool,
    pub prefer_episode_group_seasons: bool,
    pub enable_media_probe: bool,
    pub scan_mode: ScanMode,
    pub media_type: MediaTypePref,
    pub id_tag_mode: TmdbIdTagMode,
    pub keep_version_tag: bool,
    pub ignore_metadata_files: bool,
    pub auto_scan_on_drop: bool,
    pub dark_mode: bool,
    pub custom_extra_dirs: Vec<String>,
    pub ignore_patterns: Vec<String>,
    pub replace_rules: BTreeMap<String, String>,
    pub force_tmdb_map: BTreeMap<String, ForceTmdbTarget>,
    pub write_minimal_nfo: bool,
    pub isolate_needs_review: bool,
    pub review_quarantine_dir: String,
    pub webhook_url: String,
    pub media_server_kind: MediaServerKind,
    pub media_server_url: String,
    pub media_server_token: String,
    pub auto_check_updates: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            proxy: String::new(),
            media_dir: String::new(),
            extras_dir: String::new(),
            output_root_dir: String::new(),
            enable_category_routing: true,
            category_rules: default_category_rules(),
            transfer_mode: TransferMode::Move,
            hardlink_cross_device_copy: false,
            archive_extras: true,
            append_ep_title: false,
            append_season_name: false,
            prefer_episode_group_seasons: false,
            enable_media_probe: true,
            scan_mode: ScanMode::Auto,
            media_type: MediaTypePref::Auto,
            id_tag_mode: TmdbIdTagMode::None,
            keep_version_tag: false,
            ignore_metadata_files: false,
            auto_scan_on_drop: false,
            dark_mode: true,
            custom_extra_dirs: Vec::new(),
            ignore_patterns: Vec::new(),
            replace_rules: BTreeMap::new(),
            force_tmdb_map: BTreeMap::new(),
            write_minimal_nfo: false,
            isolate_needs_review: true,
            review_quarantine_dir: "_待人工核对".to_string(),
            webhook_url: String::new(),
            media_server_kind: MediaServerKind::None,
            media_server_url: String::new(),
            media_server_token: String::new(),
            auto_check_updates: true,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("config.json")))
            .unwrap_or_else(|| PathBuf::from("config.json"))
    }

    pub fn custom_rules_path() -> PathBuf {
        Self::config_path().with_file_name("custom_rules.json")
    }

    pub fn history_path() -> PathBuf {
        Self::config_path().with_file_name("rename_history.jsonl")
    }

    pub fn effective_custom_rules(&self) -> CustomRules {
        let mut out = CustomRules {
            ignore_patterns: self.ignore_patterns.clone(),
            replace_rules: self.replace_rules.clone(),
            force_tmdb_map: self.force_tmdb_map.clone(),
        };
        if let Some(ext) = CustomRules::load_from_path(&Self::custom_rules_path()) {
            out.merge_from(ext);
        }
        out
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<Self>(&text) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, text);
        }
    }
}
