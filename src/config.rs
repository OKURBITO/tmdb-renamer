use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub api_key: String,
    pub proxy: String,
    pub media_dir: String,
    pub extras_dir: String,
    pub archive_extras: bool,
    pub append_ep_title: bool,
    pub append_season_name: bool,
    pub scan_mode: ScanMode,
    pub media_type: MediaTypePref,
    pub id_tag_mode: TmdbIdTagMode,
    pub keep_version_tag: bool,
    pub ignore_metadata_files: bool,
    pub auto_scan_on_drop: bool,
    pub dark_mode: bool,
    pub custom_extra_dirs: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            proxy: String::new(),
            media_dir: String::new(),
            extras_dir: String::new(),
            archive_extras: true,
            append_ep_title: false,
            append_season_name: false,
            scan_mode: ScanMode::Auto,
            media_type: MediaTypePref::Auto,
            id_tag_mode: TmdbIdTagMode::None,
            keep_version_tag: false,
            ignore_metadata_files: false,
            auto_scan_on_drop: false,
            dark_mode: true,
            custom_extra_dirs: Vec::new(),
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

    pub fn history_path() -> PathBuf {
        Self::config_path().with_file_name("rename_history.jsonl")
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
