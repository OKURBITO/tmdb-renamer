use crate::config::{MediaType, MediaTypePref};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const BASE_URL: &str = "https://api.themoviedb.org/3";

#[derive(Debug, Clone)]
pub struct TMDBMatch {
    pub tmdb_id: i64,
    pub media_type: MediaType,
    pub title: String,
    pub original_title: String,
    pub year: String,
    pub overview: String,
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
pub struct TvMeta {
    pub title: String,
    pub original_title: String,
    pub year: String,
    pub seasons: HashMap<i32, String>,
}

type SeasonCacheMap = Arc<Mutex<HashMap<(i64, i32), HashMap<i32, String>>>>;
type SearchCacheMap = Arc<Mutex<HashMap<(String, String, Option<String>), Vec<TMDBMatch>>>>;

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
    season_cache: SeasonCacheMap,
    tv_meta_cache: Arc<Mutex<HashMap<i64, TvMeta>>>,
    search_cache: SearchCacheMap,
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
            season_cache: Arc::new(Mutex::new(HashMap::new())),
            tv_meta_cache: Arc::new(Mutex::new(HashMap::new())),
            search_cache: Arc::new(Mutex::new(HashMap::new())),
        })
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
    pub fn get_tv_meta(&self, tmdb_id: i64) -> Result<TvMeta, String> {
        if let Ok(cache) = self.tv_meta_cache.lock() {
            if let Some(hit) = cache.get(&tmdb_id) {
                return Ok(hit.clone());
            }
        }

        let path = format!("/tv/{}", tmdb_id);
        let data = match self.get_json(&path, &[("language", "zh-CN")]) {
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
        if let Some(seasons) = data.get("seasons").and_then(|v| v.as_array()) {
            for s in seasons {
                if let (Some(num), Some(name)) = (
                    s.get("season_number").and_then(|v| v.as_i64()),
                    s.get("name").and_then(|v| v.as_str()),
                ) {
                    let trimmed = name.trim();
                    if !trimmed.is_empty() {
                        mapping.insert(num as i32, trimmed.to_string());
                    }
                }
            }
        }

        let meta = TvMeta {
            title,
            original_title,
            year,
            seasons: mapping,
        };
        if let Ok(mut cache) = self.tv_meta_cache.lock() {
            cache.insert(tmdb_id, meta.clone());
        }
        Ok(meta)
    }

    /// Fetch {season_number: season_name} for a TV show (cached on success or 404).
    pub fn get_seasons_names(&self, tmdb_id: i64) -> Result<HashMap<i32, String>, String> {
        self.get_tv_meta(tmdb_id).map(|m| m.seasons)
    }

    pub fn get_season_episodes(
        &self,
        tmdb_id: i64,
        season_number: i32,
    ) -> Result<HashMap<i32, String>, String> {
        if let Ok(cache) = self.season_cache.lock() {
            if let Some(hit) = cache.get(&(tmdb_id, season_number)) {
                return Ok(hit.clone());
            }
        }

        let path = format!("/tv/{}/season/{}", tmdb_id, season_number);
        let data = match self.get_json(&path, &[("language", "zh-CN")]) {
            Ok(v) => v,
            Err(e) if e == "HTTP 404" => {
                if let Ok(mut cache) = self.season_cache.lock() {
                    cache.insert((tmdb_id, season_number), HashMap::new());
                }
                return Ok(HashMap::new());
            }
            Err(e) => return Err(e),
        };

        let mut mapping = HashMap::new();
        if let Some(eps) = data.get("episodes").and_then(|v| v.as_array()) {
            for ep in eps {
                if let Some(num) = ep.get("episode_number").and_then(|v| v.as_i64()) {
                    let trimmed = ep
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    mapping.insert(num as i32, trimmed.to_string());
                }
            }
        }

        if let Ok(mut cache) = self.season_cache.lock() {
            cache.insert((tmdb_id, season_number), mapping.clone());
        }
        Ok(mapping)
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
                let id = match item.get("id").and_then(|v| v.as_i64()) {
                    Some(v) => v,
                    None => continue,
                };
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

                results.push(TMDBMatch {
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
                });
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

/// Rank TMDB candidates by same-script title similarity, year proximity, preferred media type,
/// and TMDB's original relevance order. Returns `MatchConfidence::Low` when the best candidate
/// appears unrelated (weak same-script overlap or large year discrepancy).
pub fn score_and_rank_matches(
    matches: &mut [TMDBMatch],
    queries: &[String],
    year_hint: Option<&str>,
    preferred_type: Option<MediaType>,
) -> MatchConfidence {
    if matches.is_empty() {
        return MatchConfidence::Low;
    }
    let hint_yr = year_hint.and_then(|s| s.trim().parse::<i32>().ok());
    let mut scored: Vec<(usize, f32, bool, f32, Option<i32>, TMDBMatch)> = matches
        .iter()
        .cloned()
        .enumerate()
        .map(|(idx, m)| {
            let mut comparable = false;
            let mut best_same_script_sim = 0.0_f32;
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
                    if (q_cjk && t_cjk) || (q_lat && t_lat) {
                        comparable = true;
                        let sim = title_similarity(qt, cand_t);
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
            let rank_bonus = 0.015 / ((idx + 1) as f32);
            let total_score = effective_sim + yr_bonus + type_bonus + rank_bonus;
            (idx, total_score, comparable, best_same_script_sim, yr_diff, m)
        })
        .collect();

    scored.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });

    let (_, _, top_comparable, top_sim, top_yr_diff, _) = &scored[0];
    let confidence = if (*top_comparable && *top_sim < 0.45)
        || (matches!(top_yr_diff, Some(d) if *d >= 3) && (!*top_comparable || *top_sim < 0.78))
    {
        MatchConfidence::Low
    } else {
        MatchConfidence::High
    };

    for (dst, (_, _, _, _, _, m)) in matches.iter_mut().zip(scored) {
        *dst = m;
    }
    confidence
}
