use crate::config::{MediaType, MediaTypePref};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const BASE_URL: &str = "https://api.themoviedb.org/3";
const MIN_REQ_INTERVAL: Duration = Duration::from_millis(35);

#[derive(Debug, Clone, Default)]
pub struct TMDBMatch {
    pub tmdb_id: i64,
    pub media_type: MediaType,
    pub title: String,
    pub original_title: String,
    pub year: String,
    pub overview: String,
    pub genre_ids: Vec<i64>,
    pub origin_country: Vec<String>,
    pub original_language: String,
    pub popularity: f64,
    pub vote_count: i64,
}

impl TMDBMatch {
    pub fn display_name(&self) -> String {
        let name = if !self.title.is_empty() {
            &self.title
        } else {
            &self.original_title
        };
        if !self.year.is_empty() {
            format!("{} ({})", name, self.year)
        } else {
            name.to_string()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SeasonMeta {
    pub season_number: i32,
    pub name: String,
    pub year: String,
    pub episode_count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct TvMeta {
    pub title: String,
    pub original_title: String,
    pub year: String,
    pub seasons: HashMap<i32, String>,
    pub season_details: HashMap<i32, SeasonMeta>,
}

#[derive(Debug, Clone, Default)]
pub struct EpisodeDetail {
    pub season_number: i32,
    pub episode_number: i32,
    pub name: String,
    pub air_date: String,
}

#[derive(Debug, Clone, Default)]
pub struct EpisodeGroupSummary {
    pub id: String,
    pub name: String,
    pub group_type: i32,
    pub episode_count: i64,
    pub group_count: i64,
}

#[derive(Debug, Clone, Default)]
pub struct EpisodeGroupEntry {
    pub group_season: i32,
    pub group_episode: i32,
    pub aired_season: i32,
    pub aired_episode: i32,
    pub name: String,
    pub air_date: String,
}

type SeasonCacheMap = Arc<Mutex<HashMap<(i64, i32), Vec<EpisodeDetail>>>>;
type SearchCacheMap = Arc<Mutex<HashMap<(String, String, Option<String>), Vec<TMDBMatch>>>>;
type AliasCacheMap = Arc<Mutex<HashMap<(MediaType, i64), Vec<String>>>>;
type EpisodeGroupsCacheMap = Arc<Mutex<HashMap<i64, Vec<EpisodeGroupSummary>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchConfidence {
    High,
    Low,
}

#[derive(Clone)]
pub struct TMDBClient {
    credential: String,
    agent: ureq::Agent,
    max_retries: usize,
    prefer_episode_group_seasons: bool,
    rate_limiter: Arc<Mutex<Option<Instant>>>,
    season_cache: SeasonCacheMap,
    tv_meta_cache: Arc<Mutex<HashMap<i64, TvMeta>>>,
    search_cache: SearchCacheMap,
    alias_cache: AliasCacheMap,
    episode_groups_cache: EpisodeGroupsCacheMap,
}

impl TMDBClient {
    pub fn new(api_key_or_token: &str, proxy: &str) -> Result<Self, String> {
        let cred = api_key_or_token.trim().to_string();
        if cred.is_empty() {
            return Err("请先输入 TMDB API Key 或 Read Access Token。".to_string());
        }

        let mut builder = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(15))
            .user_agent("TMDB-Media-Renamer-RS/2.3");

        #[cfg(windows)]
        {
            let tls = native_tls::TlsConnector::new()
                .map_err(|e| format!("TLS 初始化失败: {}", e))?;
            builder = builder.tls_connector(Arc::new(tls));
        }

        let proxy_trimmed = proxy.trim();
        if !proxy_trimmed.is_empty() {
            let p = ureq::Proxy::new(proxy_trimmed)
                .map_err(|e| format!("代理地址无效 ({}): {}", proxy_trimmed, e))?;
            builder = builder.proxy(p);
        }

        Ok(Self {
            credential: cred,
            agent: builder.build(),
            max_retries: 2,
            prefer_episode_group_seasons: false,
            rate_limiter: Arc::new(Mutex::new(None)),
            season_cache: Arc::new(Mutex::new(HashMap::new())),
            tv_meta_cache: Arc::new(Mutex::new(HashMap::new())),
            search_cache: Arc::new(Mutex::new(HashMap::new())),
            alias_cache: Arc::new(Mutex::new(HashMap::new())),
            episode_groups_cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Control whether `get_tv_meta` promotes TMDB's canonical `"Seasons"` Episode Group
    /// (e.g. Jujutsu Kaisen / SPY x FAMILY) when native `/tv/{id}` exposes only Season 1.
    pub fn with_prefer_episode_group_seasons(mut self, enabled: bool) -> Self {
        self.prefer_episode_group_seasons = enabled;
        self
    }

    fn throttle_request(&self) {
        let wait_dur = if let Ok(mut guard) = self.rate_limiter.lock() {
            let now = Instant::now();
            let target = match *guard {
                Some(prev) if prev + MIN_REQ_INTERVAL > now => prev + MIN_REQ_INTERVAL,
                _ => now,
            };
            *guard = Some(target);
            target.saturating_duration_since(now)
        } else {
            Duration::ZERO
        };
        if !wait_dur.is_zero() {
            thread::sleep(wait_dur);
        }
    }

    fn get_json(&self, path: &str, params: &[(&str, &str)]) -> Result<Value, String> {
        let is_bearer = self.credential.len() > 40 || self.credential.starts_with("eyJ");
        let mut query_parts: Vec<String> = params
            .iter()
            .map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v)))
            .collect();
        if !is_bearer {
            query_parts.push(format!("api_key={}", urlencoding::encode(&self.credential)));
        }

        let url = if query_parts.is_empty() {
            format!("{}{}", BASE_URL, path)
        } else {
            format!("{}{}?{}", BASE_URL, path, query_parts.join("&"))
        };

        let mut last_err = String::new();
        for attempt in 0..=self.max_retries {
            self.throttle_request();
            let mut req = self.agent.get(&url).set("Accept", "application/json");
            if is_bearer {
                req = req.set("Authorization", &format!("Bearer {}", self.credential));
            }

            match req.call() {
                Ok(resp) => {
                    return resp
                        .into_json::<Value>()
                        .map_err(|e| format!("JSON 解析失败: {}", e));
                }
                Err(ureq::Error::Status(code, resp)) => {
                    let retry_after = resp
                        .header("Retry-After")
                        .and_then(|s| s.parse::<f64>().ok());
                    last_err = format!("HTTP {}", code);
                    if matches!(code, 429 | 500 | 502 | 503 | 504) && attempt < self.max_retries {
                        let secs = retry_after
                            .map(|v| v.min(5.0))
                            .unwrap_or(0.8 * (attempt + 1) as f64);
                        thread::sleep(Duration::from_secs_f64(secs));
                        continue;
                    }
                    return Err(last_err);
                }
                Err(ureq::Error::Transport(t)) => {
                    last_err = format!("网络错误: {}", t);
                    if attempt < self.max_retries {
                        thread::sleep(Duration::from_secs_f64(0.6 * (attempt + 1) as f64));
                        continue;
                    }
                    return Err(last_err);
                }
            }
        }
        Err(last_err)
    }

    pub fn test_connection(&self) -> Result<bool, String> {
        let data = self.get_json("/configuration", &[])?;
        Ok(data.get("images").is_some())
    }

    /// Fetch cached TV show metadata and `{season_number: season_name}` (cached on success or 404).
    /// When TMDB's native `/tv/{id}` collapses a multi-season show into a single Season 1 while
    /// exposing a canonical multi-season `"Seasons"` Episode Group (e.g. Jujutsu Kaisen / SPY x FAMILY / Solo Leveling),
    /// transparently promote that Episode Group's season/episode layout into `TvMeta` and `season_cache`.
    pub fn get_tv_meta(&self, tmdb_id: i64) -> Result<TvMeta, String> {
        if let Ok(cache) = self.tv_meta_cache.lock() {
            if let Some(hit) = cache.get(&tmdb_id) {
                return Ok(hit.clone());
            }
        }

        let path = format!("/tv/{}", tmdb_id);
        let data = match self.get_json(
            &path,
            &[("language", "zh-CN"), ("append_to_response", "episode_groups")],
        ) {
            Ok(v) => v,
            Err(e) if e == "HTTP 404" => {
                let empty = TvMeta::default();
                if let Ok(mut cache) = self.tv_meta_cache.lock() {
                    cache.insert(tmdb_id, empty.clone());
                }
                return Ok(empty);
            }
            Err(e) => return Err(e),
        };

        let title = data
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let original_title = data
            .get("original_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let date_str = data
            .get("first_air_date")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let year = if date_str.len() >= 4 {
            date_str[..4].to_string()
        } else {
            String::new()
        };

        let mut mapping = HashMap::new();
        let mut details = HashMap::new();
        if let Some(seasons) = data.get("seasons").and_then(|v| v.as_array()) {
            for s in seasons {
                if let Some(num) = s.get("season_number").and_then(|v| v.as_i64()) {
                    let s_num = num as i32;
                    let name = s
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if !name.is_empty() {
                        mapping.insert(s_num, name.clone());
                    }
                    let s_date = s.get("air_date").and_then(|v| v.as_str()).unwrap_or("");
                    let s_year = if s_date.len() >= 4 {
                        s_date[..4].to_string()
                    } else {
                        String::new()
                    };
                    let ep_cnt = s
                        .get("episode_count")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as usize;
                    details.insert(
                        s_num,
                        SeasonMeta {
                            season_number: s_num,
                            name,
                            year: s_year,
                            episode_count: ep_cnt,
                        },
                    );
                }
            }
        }

        let has_ep_groups_field = data.get("episode_groups").is_some();
        let ep_groups = data
            .get("episode_groups")
            .and_then(|v| v.get("results"))
            .and_then(|v| v.as_array())
            .map(|a| parse_episode_group_summaries_json(a))
            .unwrap_or_default();
        if has_ep_groups_field {
            if let Ok(mut cache) = self.episode_groups_cache.lock() {
                cache.insert(tmdb_id, ep_groups.clone());
            }
        }

        let mut meta = TvMeta {
            title,
            original_title,
            year,
            seasons: mapping,
            season_details: details,
        };

        if self.prefer_episode_group_seasons {
            let native_regular = meta
                .seasons
                .keys()
                .chain(meta.season_details.keys())
                .copied()
                .filter(|&k| k > 0)
                .collect::<HashSet<_>>()
                .len();

            if let Some(canonical) = pick_canonical_seasons_group(&ep_groups, native_regular) {
                if let Ok((g_names, entries)) = self.fetch_episode_group_parsed(&canonical.id) {
                    if let Some(grouped) =
                        apply_canonical_episode_group_to_meta(&mut meta, &g_names, &entries)
                    {
                        if let Ok(mut cache) = self.season_cache.lock() {
                            for (s_num, eps) in grouped {
                                cache.insert((tmdb_id, s_num), eps);
                            }
                        }
                    }
                }
            }
        }

        if let Ok(mut cache) = self.tv_meta_cache.lock() {
            cache.insert(tmdb_id, meta.clone());
        }
        Ok(meta)
    }

    /// Fetch {season_number: season_name} for a TV show (cached on success or 404).
    pub fn get_seasons_names(&self, tmdb_id: i64) -> Result<HashMap<i32, String>, String> {
        self.get_tv_meta(tmdb_id).map(|m| m.seasons)
    }

    pub fn get_season_episode_details(
        &self,
        tmdb_id: i64,
        season_number: i32,
    ) -> Result<Vec<EpisodeDetail>, String> {
        if let Ok(cache) = self.season_cache.lock() {
            if let Some(hit) = cache.get(&(tmdb_id, season_number)) {
                return Ok(hit.clone());
            }
        }

        let meta_cached = self
            .tv_meta_cache
            .lock()
            .map(|c| c.contains_key(&tmdb_id))
            .unwrap_or(false);
        if !meta_cached && self.get_tv_meta(tmdb_id).is_ok() {
            if let Ok(cache) = self.season_cache.lock() {
                if let Some(hit) = cache.get(&(tmdb_id, season_number)) {
                    return Ok(hit.clone());
                }
            }
        }

        let path = format!("/tv/{}/season/{}", tmdb_id, season_number);
        let data = match self.get_json(&path, &[("language", "zh-CN")]) {
            Ok(v) => v,
            Err(e) if e == "HTTP 404" => {
                if let Ok(mut cache) = self.season_cache.lock() {
                    cache.insert((tmdb_id, season_number), Vec::new());
                }
                return Ok(Vec::new());
            }
            Err(e) => return Err(e),
        };

        let mut details = Vec::new();
        if let Some(eps) = data.get("episodes").and_then(|v| v.as_array()) {
            for ep in eps {
                if let Some(num) = ep.get("episode_number").and_then(|v| v.as_i64()) {
                    let s_num = ep
                        .get("season_number")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .unwrap_or(season_number);
                    let name = ep
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let air_date = ep
                        .get("air_date")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    details.push(EpisodeDetail {
                        season_number: s_num,
                        episode_number: num as i32,
                        name,
                        air_date,
                    });
                }
            }
        }

        if let Ok(mut cache) = self.season_cache.lock() {
            cache.insert((tmdb_id, season_number), details.clone());
        }
        Ok(details)
    }

    pub fn get_season_episodes(
        &self,
        tmdb_id: i64,
        season_number: i32,
    ) -> Result<HashMap<i32, String>, String> {
        let details = self.get_season_episode_details(tmdb_id, season_number)?;
        Ok(details
            .into_iter()
            .map(|d| (d.episode_number, d.name))
            .collect())
    }

    pub fn get_tv_episode_groups(&self, tmdb_id: i64) -> Result<Vec<EpisodeGroupSummary>, String> {
        if let Ok(cache) = self.episode_groups_cache.lock() {
            if let Some(hit) = cache.get(&tmdb_id) {
                return Ok(hit.clone());
            }
        }
        let path = format!("/tv/{}/episode_groups", tmdb_id);
        let data = match self.get_json(&path, &[]) {
            Ok(v) => v,
            Err(e) if e == "HTTP 404" => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let out = data
            .get("results")
            .and_then(|v| v.as_array())
            .map(|a| parse_episode_group_summaries_json(a))
            .unwrap_or_default();
        if let Ok(mut cache) = self.episode_groups_cache.lock() {
            cache.insert(tmdb_id, out.clone());
        }
        Ok(out)
    }

    fn fetch_episode_group_parsed(
        &self,
        group_id: &str,
    ) -> Result<(HashMap<i32, String>, Vec<EpisodeGroupEntry>), String> {
        let path = format!("/tv/episode_group/{}", group_id);
        let data = match self.get_json(&path, &[("language", "zh-CN")]) {
            Ok(v) => v,
            Err(e) if e == "HTTP 404" => return Ok((HashMap::new(), Vec::new())),
            Err(e) => return Err(e),
        };
        Ok(parse_episode_group_payload(&data))
    }

    pub fn get_episode_group_entries(&self, group_id: &str) -> Result<Vec<EpisodeGroupEntry>, String> {
        self.fetch_episode_group_parsed(group_id)
            .map(|(_, entries)| entries)
    }

    /// Fetch alternative titles and `zh-TW`/`zh-HK`/`en-US`/`ja-JP` translations for secondary disambiguation.
    pub fn fetch_candidate_aliases(&self, tmdb_id: i64, media_type: MediaType) -> Vec<String> {
        if let Ok(cache) = self.alias_cache.lock() {
            if let Some(hit) = cache.get(&(media_type, tmdb_id)) {
                return hit.clone();
            }
        }

        let mut aliases: Vec<String> = Vec::new();
        let mut push_alias = |raw: &str| {
            let t = raw.trim();
            if !t.is_empty() && !aliases.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                aliases.push(t.to_string());
            }
        };

        let alt_path = match media_type {
            MediaType::Movie => format!("/movie/{}/alternative_titles", tmdb_id),
            MediaType::Tv => format!("/tv/{}/alternative_titles", tmdb_id),
        };
        if let Ok(data) = self.get_json(&alt_path, &[]) {
            for key in ["titles", "results"] {
                if let Some(arr) = data.get(key).and_then(|v| v.as_array()) {
                    for it in arr {
                        if let Some(t) = it.get("title").and_then(|v| v.as_str()) {
                            push_alias(t);
                        }
                    }
                }
            }
        }

        let tr_path = match media_type {
            MediaType::Movie => format!("/movie/{}/translations", tmdb_id),
            MediaType::Tv => format!("/tv/{}/translations", tmdb_id),
        };
        if let Ok(data) = self.get_json(&tr_path, &[]) {
            if let Some(arr) = data.get("translations").and_then(|v| v.as_array()) {
                for it in arr {
                    let lang = it.get("iso_639_1").and_then(|v| v.as_str()).unwrap_or("");
                    let country = it.get("iso_3166_1").and_then(|v| v.as_str()).unwrap_or("");
                    if matches!(lang, "zh" | "en" | "ja" | "ko")
                        || matches!(country, "TW" | "HK" | "CN" | "US" | "GB")
                    {
                        if let Some(d) = it.get("data") {
                            for field in ["title", "name"] {
                                if let Some(t) = d.get(field).and_then(|v| v.as_str()) {
                                    push_alias(t);
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Ok(mut cache) = self.alias_cache.lock() {
            cache.insert((media_type, tmdb_id), aliases.clone());
        }
        aliases
    }

    pub fn search(
        &self,
        query: &str,
        media_type: MediaTypePref,
        year: Option<&str>,
    ) -> Result<Vec<TMDBMatch>, String> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let mtype_key = media_type.as_str();
        let cache_key = (
            q.to_lowercase(),
            mtype_key.to_string(),
            year.map(|s| s.trim().to_string()),
        );
        if let Ok(cache) = self.search_cache.lock() {
            if let Some(hit) = cache.get(&cache_key) {
                return Ok(hit.clone());
            }
        }
        let endpoint = match media_type {
            MediaTypePref::Tv => "/search/tv",
            MediaTypePref::Movie => "/search/movie",
            MediaTypePref::Auto => "/search/multi",
        };

        let mut params = vec![
            ("query", q),
            ("language", "zh-CN"),
            ("include_adult", "false"),
        ];
        if let Some(yr) = year {
            match media_type {
                MediaTypePref::Tv => params.push(("first_air_date_year", yr)),
                MediaTypePref::Movie => params.push(("year", yr)),
                MediaTypePref::Auto => {}
            }
        }

        let data = self.get_json(endpoint, &params)?;
        let mut results = Vec::new();
        if let Some(arr) = data.get("results").and_then(|v| v.as_array()) {
            for item in arr {
                let resolved_str = item
                    .get("media_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or(mtype_key);
                let Some(mtype) = MediaType::from_api_str(resolved_str) else {
                    continue;
                };
                if let Some(m) = parse_tmdb_item_match(item, mtype) {
                    results.push(m);
                }
            }
        }
        if let Some(yr) = year {
            if endpoint == "/search/multi" {
                sort_matches_by_year_hint(&mut results, Some(yr));
            }
        }
        if let Ok(mut cache) = self.search_cache.lock() {
            cache.insert(cache_key, results.clone());
        }
        Ok(results)
    }

    pub fn get_movie_by_id(&self, tmdb_id: i64) -> Result<Option<TMDBMatch>, String> {
        let path = format!("/movie/{}", tmdb_id);
        match self.get_json(&path, &[("language", "zh-CN")]) {
            Ok(data) => Ok(parse_tmdb_item_match(&data, MediaType::Movie)),
            Err(e) if e == "HTTP 404" => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn get_tv_by_id(&self, tmdb_id: i64) -> Result<Option<TMDBMatch>, String> {
        let path = format!("/tv/{}", tmdb_id);
        match self.get_json(&path, &[("language", "zh-CN")]) {
            Ok(data) => Ok(parse_tmdb_item_match(&data, MediaType::Tv)),
            Err(e) if e == "HTTP 404" => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn find_by_imdb_id(&self, imdb_id: &str) -> Result<Vec<TMDBMatch>, String> {
        let path = format!("/find/{}", urlencoding::encode(imdb_id.trim()));
        let data = self.get_json(
            &path,
            &[("external_source", "imdb_id"), ("language", "zh-CN")],
        )?;
        let mut results = Vec::new();
        for (field, mtype) in [
            ("movie_results", MediaType::Movie),
            ("tv_results", MediaType::Tv),
        ] {
            if let Some(arr) = data.get(field).and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(m) = parse_tmdb_item_match(item, mtype) {
                        results.push(m);
                    }
                }
            }
        }
        Ok(results)
    }
}

fn parse_tmdb_item_match(item: &Value, mtype: MediaType) -> Option<TMDBMatch> {
    let id = item.get("id").and_then(|v| v.as_i64())?;
    let title_zh = if mtype == MediaType::Tv {
        item.get("name")
    } else {
        item.get("title")
    }
    .and_then(|v| v.as_str())
    .unwrap_or("")
    .trim();

    let orig = if mtype == MediaType::Tv {
        item.get("original_name")
    } else {
        item.get("original_title")
    }
    .and_then(|v| v.as_str())
    .unwrap_or("")
    .trim();

    let date_str = if mtype == MediaType::Tv {
        item.get("first_air_date")
    } else {
        item.get("release_date")
    }
    .and_then(|v| v.as_str())
    .unwrap_or("");

    let yr = if date_str.len() >= 4 {
        date_str[..4].to_string()
    } else {
        String::new()
    };

    let overview: String = item
        .get("overview")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(120)
        .collect();

    let mut genre_ids: Vec<i64> = Vec::new();
    if let Some(arr) = item.get("genre_ids").and_then(|v| v.as_array()) {
        for g in arr {
            if let Some(gid) = g.as_i64() {
                genre_ids.push(gid);
            }
        }
    } else if let Some(arr) = item.get("genres").and_then(|v| v.as_array()) {
        for g in arr {
            if let Some(gid) = g.get("id").and_then(|v| v.as_i64()) {
                genre_ids.push(gid);
            }
        }
    }

    let mut origin_country: Vec<String> = Vec::new();
    if let Some(arr) = item.get("origin_country").and_then(|v| v.as_array()) {
        for c in arr {
            if let Some(cs) = c.as_str() {
                let u = cs.trim().to_ascii_uppercase();
                if !u.is_empty() && !origin_country.contains(&u) {
                    origin_country.push(u);
                }
            }
        }
    }
    if origin_country.is_empty() {
        if let Some(arr) = item.get("production_countries").and_then(|v| v.as_array()) {
            for c in arr {
                if let Some(cs) = c.get("iso_3166_1").and_then(|v| v.as_str()) {
                    let u = cs.trim().to_ascii_uppercase();
                    if !u.is_empty() && !origin_country.contains(&u) {
                        origin_country.push(u);
                    }
                }
            }
        }
    }

    let original_language = item
        .get("original_language")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let popularity = item.get("popularity").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let vote_count = item.get("vote_count").and_then(|v| v.as_i64()).unwrap_or(0);

    Some(TMDBMatch {
        tmdb_id: id,
        media_type: mtype,
        title: if !title_zh.is_empty() {
            title_zh.to_string()
        } else {
            orig.to_string()
        },
        original_title: orig.to_string(),
        year: yr,
        overview,
        genre_ids,
        origin_country,
        original_language,
        popularity,
        vote_count,
    })
}

/// Stable-sort TMDB candidates by proximity to `year_hint` (exact -> ±1 yr -> ±2 yrs -> rest).
pub fn sort_matches_by_year_hint(matches: &mut [TMDBMatch], year_hint: Option<&str>) {
    let hint_yr: i32 = match year_hint.and_then(|s| s.trim().parse::<i32>().ok()) {
        Some(y) => y,
        None => return,
    };
    matches.sort_by_key(|m| match m.year.trim().parse::<i32>() {
        Ok(cy) => {
            let diff = (cy - hint_yr).abs();
            if diff == 0 {
                0
            } else if diff == 1 {
                1
            } else if diff <= 2 {
                2
            } else {
                3
            }
        }
        Err(_) => 3,
    });
}

fn script_profile(s: &str) -> (bool, bool) {
    let mut has_cjk = false;
    let mut has_latin = false;
    for ch in s.chars() {
        let code = ch as u32;
        if (0x4E00..=0x9FFF).contains(&code)
            || (0x3400..=0x4DBF).contains(&code)
            || (0x3040..=0x30FF).contains(&code)
            || (0xAC00..=0xD7AF).contains(&code)
        {
            has_cjk = true;
        } else if ch.is_ascii_alphabetic() {
            has_latin = true;
        }
    }
    (has_cjk, has_latin)
}

fn norm_tokens_and_compact(s: &str) -> (Vec<String>, String) {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut compact = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            let lc = ch.to_ascii_lowercase();
            compact.push(lc);
            if ch.is_ascii_alphanumeric() {
                cur.push(lc);
            } else {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
                tokens.push(lc.to_string());
            }
        } else if !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    (tokens, compact)
}

fn dice_bigrams(a: &str, b: &str) -> f32 {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.len() < 2 || bc.len() < 2 {
        return if a == b && !a.is_empty() { 1.0 } else { 0.0 };
    }
    let a_bi: Vec<(char, char)> = ac.windows(2).map(|w| (w[0], w[1])).collect();
    let mut b_bi: Vec<(char, char)> = bc.windows(2).map(|w| (w[0], w[1])).collect();
    let total = a_bi.len() + b_bi.len();
    let mut hits = 0usize;
    for pair in &a_bi {
        if let Some(pos) = b_bi.iter().position(|x| x == pair) {
            hits += 1;
            b_bi.swap_remove(pos);
        }
    }
    (2.0 * hits as f32) / (total as f32)
}

pub fn title_similarity(a: &str, b: &str) -> f32 {
    let (toks_a, comp_a) = norm_tokens_and_compact(a);
    let (toks_b, comp_b) = norm_tokens_and_compact(b);
    if comp_a.is_empty() || comp_b.is_empty() {
        return 0.0;
    }
    if comp_a == comp_b {
        return 1.0;
    }

    let len_a = comp_a.chars().count();
    let len_b = comp_b.chars().count();
    let min_l = len_a.min(len_b) as f32;
    let max_l = len_a.max(len_b) as f32;
    let len_ratio = min_l / max_l;

    let (cjk_a, _) = script_profile(a);
    let (cjk_b, _) = script_profile(b);
    let mut best = dice_bigrams(&comp_a, &comp_b);

    if (cjk_a || cjk_b) && len_a.min(len_b) >= 2 && (comp_a.contains(&comp_b) || comp_b.contains(&comp_a)) {
        best = best.max(0.55 + 0.40 * len_ratio);
    }

    if !toks_a.is_empty() && !toks_b.is_empty() {
        let mut common = 0usize;
        let mut rem_b = toks_b.clone();
        for t in &toks_a {
            if let Some(pos) = rem_b.iter().position(|x| x == t) {
                common += 1;
                rem_b.swap_remove(pos);
            }
        }
        let tok_score = (2.0 * common as f32) / ((toks_a.len() + toks_b.len()) as f32);
        best = best.max(tok_score);
    }

    best.min(1.0)
}

fn score_and_rank_matches_core(
    matches: &mut [TMDBMatch],
    queries: &[String],
    year_hint: Option<&str>,
    preferred_type: Option<MediaType>,
    extra_aliases: &HashMap<(MediaType, i64), Vec<String>>,
    audio_langs: &[String],
) -> (MatchConfidence, bool) {
    if matches.is_empty() {
        return (MatchConfidence::Low, false);
    }
    let hint_yr = year_hint.and_then(|s| s.trim().parse::<i32>().ok());
    let mut scored: Vec<(usize, f32, bool, f32, Option<i32>, TMDBMatch)> = matches
        .iter()
        .cloned()
        .enumerate()
        .map(|(idx, m)| {
            let mut comparable = false;
            let mut best_same_script_sim = 0.0_f32;
            let alt_list = extra_aliases.get(&(m.media_type, m.tmdb_id));
            for q in queries {
                let qt = q.trim();
                if qt.is_empty() {
                    continue;
                }
                let (q_cjk, q_lat) = script_profile(qt);
                let cand_iter = [m.title.as_str(), m.original_title.as_str()]
                    .into_iter()
                    .chain(alt_list.into_iter().flat_map(|v| v.iter().map(|s| s.as_str())));
                for cand_t in cand_iter {
                    if cand_t.trim().is_empty() {
                        continue;
                    }
                    let (t_cjk, t_lat) = script_profile(cand_t);
                    if (q_cjk && t_cjk) || (q_lat && t_lat) {
                        comparable = true;
                        let mut sim = title_similarity(qt, cand_t);
                        // Bilingual localized titles like "赛马娘 Pretty Derby" pair a translated CJK prefix
                        // with the original Latin subtitle; if a pure-Latin query matches most Latin words
                        // inside that mixed title, do not score it below an uncomparable pure-CJK title (0.72).
                        if !q_cjk && q_lat && t_cjk && t_lat {
                            let cand_lat: String = cand_t
                                .chars()
                                .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
                                .collect();
                            let (cand_lat_toks, cand_lat_comp) = norm_tokens_and_compact(&cand_lat);
                            let (q_toks, q_comp) = norm_tokens_and_compact(qt);
                            let lat_char_len = cand_lat_comp.chars().count();
                            if lat_char_len >= 4 && !cand_lat_toks.is_empty() && !q_toks.is_empty() {
                                let mut matched_toks = 0usize;
                                let mut rem_q = q_toks;
                                for lt in &cand_lat_toks {
                                    if let Some(pos) = rem_q.iter().position(|x| x == lt) {
                                        matched_toks += 1;
                                        rem_q.swap_remove(pos);
                                    }
                                }
                                let lat_cov = (matched_toks as f32) / (cand_lat_toks.len() as f32);
                                if lat_cov >= 0.80 {
                                    let q_cov = (lat_char_len as f32
                                        / q_comp.chars().count().max(1) as f32)
                                        .min(1.0);
                                    let cjk_chars = cand_t
                                        .chars()
                                        .filter(|c| !c.is_ascii_alphanumeric() && !c.is_whitespace())
                                        .count();
                                    let mixed_floor = (0.72 + 0.14 * q_cov
                                        - 0.008 * (cjk_chars as f32))
                                        .max(0.73);
                                    sim = sim.max(mixed_floor);
                                }
                            }
                        }
                        if sim > best_same_script_sim {
                            best_same_script_sim = sim;
                        }
                    }
                }
            }

            let effective_sim = if comparable {
                best_same_script_sim
            } else {
                // TMDB resolved an alias across scripts (e.g. English anime title -> zh-CN/ja result)
                0.72
            };

            let yr_diff = hint_yr.and_then(|hy| {
                m.year
                    .trim()
                    .parse::<i32>()
                    .ok()
                    .map(|cy| (cy - hy).abs())
            });
            let yr_bonus = match yr_diff {
                Some(0) => 0.25,
                Some(1) => 0.12,
                Some(2) => 0.02,
                Some(d) if d >= 4 => -0.18,
                Some(_) => -0.06,
                None => 0.0,
            };
            let type_bonus = match preferred_type {
                Some(pt) if pt == m.media_type => 0.06,
                _ => 0.0,
            };
            // Bounded log-smoothed tie-breaker so popular entries win ties over obscure short/fan entries
            // without overriding stronger title or exact year matches.
            let pop_bonus = (((1.0 + m.popularity.max(0.0)).ln() * 0.008)
                + ((1.0 + m.vote_count.max(0) as f64).ln() * 0.006))
                .min(0.055) as f32;
            // Gentle tie-breaker when container audio tracks (1-2 languages, excluding multi-dub BDMV)
            // match the TMDB candidate's original_language. Never overrides strong title/year matches.
            let lang_bonus = if !audio_langs.is_empty()
                && audio_langs.len() <= 2
                && !m.original_language.is_empty()
                && audio_langs
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case(&m.original_language))
            {
                0.045
            } else {
                0.0
            };
            let rank_bonus = 0.015 / ((idx + 1) as f32);
            let total_score =
                effective_sim + yr_bonus + type_bonus + pop_bonus + lang_bonus + rank_bonus;
            (idx, total_score, comparable, best_same_script_sim, yr_diff, m)
        })
        .collect();

    scored.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });

    let (_, top_score, top_comparable, top_sim, top_yr_diff, _) = &scored[0];
    let confidence = if (*top_comparable && *top_sim < 0.45)
        || (matches!(top_yr_diff, Some(d) if *d >= 3) && (!*top_comparable || *top_sim < 0.78))
    {
        MatchConfidence::Low
    } else {
        MatchConfidence::High
    };

    let clear_year_lead = matches!(top_yr_diff, Some(0) | Some(1))
        && scored
            .get(1)
            .is_some_and(|second| (*top_score - second.1) >= 0.15);
    let need_alias = confidence == MatchConfidence::Low
        || (scored.len() >= 2
            && !clear_year_lead
            && !has_strong_direct_title_match(&scored[0].5, queries));

    for (dst, (_, _, _, _, _, m)) in matches.iter_mut().zip(scored) {
        *dst = m;
    }
    (confidence, need_alias)
}

/// Rank TMDB candidates by same-script title similarity, year proximity, preferred media type,
/// popularity/vote-count tie-breaking, and optional alternative/translated titles.
pub fn score_and_rank_matches_with_aliases(
    matches: &mut [TMDBMatch],
    queries: &[String],
    year_hint: Option<&str>,
    preferred_type: Option<MediaType>,
    extra_aliases: &HashMap<(MediaType, i64), Vec<String>>,
) -> MatchConfidence {
    score_and_rank_matches_core(matches, queries, year_hint, preferred_type, extra_aliases, &[]).0
}

/// Rank TMDB candidates with optional container audio-language tie-breaking hints and aliases.
pub fn score_and_rank_matches_with_aliases_and_hints(
    matches: &mut [TMDBMatch],
    queries: &[String],
    year_hint: Option<&str>,
    preferred_type: Option<MediaType>,
    extra_aliases: &HashMap<(MediaType, i64), Vec<String>>,
    audio_langs: &[String],
) -> MatchConfidence {
    score_and_rank_matches_core(
        matches,
        queries,
        year_hint,
        preferred_type,
        extra_aliases,
        audio_langs,
    )
    .0
}

/// Rank TMDB candidates and also indicate whether secondary alias/translation lookup is needed
/// to disambiguate competing candidates (skipped on clear year+score leads to avoid API bursts).
pub fn score_and_rank_matches_with_disambig(
    matches: &mut [TMDBMatch],
    queries: &[String],
    year_hint: Option<&str>,
    preferred_type: Option<MediaType>,
) -> (MatchConfidence, bool) {
    score_and_rank_matches_core(matches, queries, year_hint, preferred_type, &HashMap::new(), &[])
}

/// Rank TMDB candidates with container audio-language hints and disambiguation signal.
pub fn score_and_rank_matches_with_hints(
    matches: &mut [TMDBMatch],
    queries: &[String],
    year_hint: Option<&str>,
    preferred_type: Option<MediaType>,
    audio_langs: &[String],
) -> (MatchConfidence, bool) {
    score_and_rank_matches_core(
        matches,
        queries,
        year_hint,
        preferred_type,
        &HashMap::new(),
        audio_langs,
    )
}

/// Rank TMDB candidates by same-script title similarity, year proximity, preferred media type,
/// popularity tie-breaking, and TMDB's original relevance order.
pub fn score_and_rank_matches(
    matches: &mut [TMDBMatch],
    queries: &[String],
    year_hint: Option<&str>,
    preferred_type: Option<MediaType>,
) -> MatchConfidence {
    score_and_rank_matches_with_aliases(matches, queries, year_hint, preferred_type, &HashMap::new())
}

/// Return true when `m` already strongly matches one of `queries` directly in the same script
/// without needing secondary alias/translation lookups to disambiguate competing candidates.
pub fn has_strong_direct_title_match(m: &TMDBMatch, queries: &[String]) -> bool {
    for q in queries {
        let qt = q.trim();
        if qt.is_empty() {
            continue;
        }
        let (q_cjk, q_lat) = script_profile(qt);
        for cand_t in [m.title.as_str(), m.original_title.as_str()] {
            if cand_t.trim().is_empty() {
                continue;
            }
            let (t_cjk, t_lat) = script_profile(cand_t);
            if ((q_cjk && t_cjk) || (q_lat && t_lat)) && title_similarity(qt, cand_t) >= 0.85 {
                return true;
            }
        }
    }
    false
}

pub fn parse_episode_group_summaries_json(arr: &[Value]) -> Vec<EpisodeGroupSummary> {
    let mut out = Vec::new();
    for g in arr {
        let id = g
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if id.is_empty() {
            continue;
        }
        out.push(EpisodeGroupSummary {
            id,
            name: g
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string(),
            group_type: g.get("type").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            episode_count: g.get("episode_count").and_then(|v| v.as_i64()).unwrap_or(0),
            group_count: g.get("group_count").and_then(|v| v.as_i64()).unwrap_or(0),
        });
    }
    out
}

/// Select TMDB's canonical `"Seasons"` Episode Group when native `/tv/{id}` collapses a multi-season
/// series (commonly anime such as Jujutsu Kaisen or SPY x FAMILY) into a single Season 1.
pub fn pick_canonical_seasons_group(
    groups: &[EpisodeGroupSummary],
    native_regular_seasons: usize,
) -> Option<&EpisodeGroupSummary> {
    if native_regular_seasons > 1 || groups.is_empty() {
        return None;
    }
    // Prefer exact "Seasons" (excluding Story Arcs type=5), keeping TMDB's earliest listing first
    // so the show's primary Default order group wins over later duplicates.
    groups
        .iter()
        .find(|g| g.group_count >= 2 && g.group_type != 5 && g.name.eq_ignore_ascii_case("seasons"))
        .or_else(|| {
            groups.iter().find(|g| {
                g.group_count >= 2
                    && g.group_type != 5
                    && (g.name.eq_ignore_ascii_case("season")
                        || g.name.eq_ignore_ascii_case("season order")
                        || g.name == "分季")
            })
        })
}

pub fn parse_episode_group_payload(
    data: &Value,
) -> (HashMap<i32, String>, Vec<EpisodeGroupEntry>) {
    let mut groups_raw: Vec<&Value> = data
        .get("groups")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    groups_raw.sort_by_key(|g| g.get("order").and_then(|v| v.as_i64()).unwrap_or(i64::MAX));

    let mut group_names: HashMap<i32, String> = HashMap::new();
    let mut out = Vec::new();
    let mut used_seasons: HashSet<i32> = HashSet::new();
    let mut ep_counters: HashMap<i32, i32> = HashMap::new();
    let mut next_season = 1i32;

    for g in groups_raw {
        let gname = g.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
        let low = gname.to_ascii_lowercase();
        let g_season = if low == "specials"
            || low == "ova"
            || low == "ovas"
            || gname == "特别篇"
            || gname == "第0季"
        {
            0
        } else {
            let explicit = crate::parser_rules::detect_season_in_text(gname)
                .filter(|&s| s >= 1 && !used_seasons.contains(&s));
            let assigned = explicit.unwrap_or(next_season);
            used_seasons.insert(assigned);
            while used_seasons.contains(&next_season) {
                next_season += 1;
            }
            assigned
        };
        if !gname.is_empty() {
            group_names.entry(g_season).or_insert_with(|| gname.to_string());
        }

        let mut eps_raw: Vec<(i64, usize, &Value)> = g
            .get("episodes")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .enumerate()
                    .map(|(idx, ep)| {
                        let ord = ep.get("order").and_then(|v| v.as_i64()).unwrap_or(idx as i64);
                        (ord, idx, ep)
                    })
                    .collect()
            })
            .unwrap_or_default();
        eps_raw.sort_by_key(|(ord, idx, _)| (*ord, *idx));

        let counter = ep_counters.entry(g_season).or_insert(0);
        for (_, _, ep) in eps_raw {
            *counter += 1;
            let aired_season = ep
                .get("season_number")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            let aired_episode = ep
                .get("episode_number")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            let name = ep
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let air_date = ep
                .get("air_date")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            out.push(EpisodeGroupEntry {
                group_season: g_season,
                group_episode: *counter,
                aired_season,
                aired_episode,
                name,
                air_date,
            });
        }
    }
    (group_names, out)
}

pub fn apply_canonical_episode_group_to_meta(
    meta: &mut TvMeta,
    group_names: &HashMap<i32, String>,
    entries: &[EpisodeGroupEntry],
) -> Option<HashMap<i32, Vec<EpisodeDetail>>> {
    if entries.is_empty() {
        return None;
    }
    let mut grouped: HashMap<i32, Vec<EpisodeDetail>> = HashMap::new();
    for e in entries {
        grouped
            .entry(e.group_season)
            .or_default()
            .push(EpisodeDetail {
                season_number: e.group_season,
                episode_number: e.group_episode,
                name: e.name.clone(),
                air_date: e.air_date.clone(),
            });
    }
    let regular_cnt = grouped.keys().filter(|&&k| k >= 1).count();
    if regular_cnt < 2 {
        return None;
    }

    let has_group_s0 = grouped.contains_key(&0);
    meta.seasons.retain(|&k, _| k == 0 && !has_group_s0);
    meta.season_details.retain(|&k, _| k == 0 && !has_group_s0);

    for (s_num, eps) in &mut grouped {
        eps.sort_by_key(|e| e.episode_number);
        let s_name = group_names
            .get(s_num)
            .cloned()
            .unwrap_or_else(|| {
                if *s_num == 0 {
                    "Specials".to_string()
                } else {
                    format!("Season {}", s_num)
                }
            });
        let s_year = eps
            .iter()
            .filter_map(|e| {
                let d = e.air_date.trim();
                (d.len() >= 4 && d.as_bytes()[..4].iter().all(|b| b.is_ascii_digit()))
                    .then(|| d[..4].to_string())
            })
            .min()
            .unwrap_or_default();
        if !s_name.is_empty() {
            meta.seasons.insert(*s_num, s_name.clone());
        }
        meta.season_details.insert(
            *s_num,
            SeasonMeta {
                season_number: *s_num,
                name: s_name,
                year: s_year,
                episode_count: eps.len(),
            },
        );
    }

    Some(grouped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_episode_groups_cache_and_toggle() {
        let client_default = TMDBClient::new("dummy_key", "").unwrap();
        assert!(!client_default.prefer_episode_group_seasons);
        let client_eg = TMDBClient::new("dummy_key", "")
            .unwrap()
            .with_prefer_episode_group_seasons(true);
        assert!(client_eg.prefer_episode_group_seasons);

        // Empty episode groups vector cached in episode_groups_cache is returned directly without HTTP
        client_default
            .episode_groups_cache
            .lock()
            .unwrap()
            .insert(12345, Vec::new());
        let hit = client_default.get_tv_episode_groups(12345).unwrap();
        assert!(hit.is_empty());
    }

    #[test]
    fn test_audio_language_hint_disambiguates_same_title_tie_without_overriding_year() {
        let en_show = TMDBMatch {
            tmdb_id: 1001,
            media_type: MediaType::Tv,
            title: "Signal".into(),
            original_title: "Signal".into(),
            year: "2018".into(),
            original_language: "en".into(),
            popularity: 20.0,
            vote_count: 100,
            ..TMDBMatch::default()
        };
        let ja_show = TMDBMatch {
            tmdb_id: 1002,
            media_type: MediaType::Tv,
            title: "Signal".into(),
            original_title: "シグナル".into(),
            year: "2018".into(),
            original_language: "ja".into(),
            popularity: 18.0,
            vote_count: 90,
            ..TMDBMatch::default()
        };

        // Tie on title+year -> Japanese audio track promotes Japanese show
        let mut cands = vec![en_show.clone(), ja_show.clone()];
        score_and_rank_matches_with_hints(
            &mut cands,
            &["Signal".into()],
            Some("2018"),
            Some(MediaType::Tv),
            &["ja".into()],
        );
        assert_eq!(cands[0].tmdb_id, 1002);

        // Multi-dub disc (3+ audio languages) disables language bonus so higher popularity/rank keeps lead
        let mut cands_multi = vec![en_show.clone(), ja_show.clone()];
        score_and_rank_matches_with_hints(
            &mut cands_multi,
            &["Signal".into()],
            Some("2018"),
            Some(MediaType::Tv),
            &["ja".into(), "zh".into(), "ko".into()],
        );
        assert_eq!(cands_multi[0].tmdb_id, 1001);

        // Exact year match still overrides audio language hint when years differ
        let mut ja_old = ja_show.clone();
        ja_old.year = "2012".into();
        let mut cands_yr = vec![ja_old, en_show];
        score_and_rank_matches_with_hints(
            &mut cands_yr,
            &["Signal".into()],
            Some("2018"),
            Some(MediaType::Tv),
            &["ja".into()],
        );
        assert_eq!(cands_yr[0].tmdb_id, 1001);
    }
}
