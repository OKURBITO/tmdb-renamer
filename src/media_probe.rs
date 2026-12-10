use crate::config::MediaType;
use crate::parser_rules::{clean_query_name, is_extra_rel_with_custom, is_video_filename};
use regex::Regex;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use walkdir::WalkDir;

/// Lightweight metadata probed directly from local video container headers (MKV/WebM EBML or MP4/MOV/M4V boxes).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaProbeInfo {
    /// Sanitized embedded title from container metadata (only set when it passes noise filtering).
    pub title: Option<String>,
    /// 4-digit release year from explicit release tags (MP4 `©day` or MKV `DATE_RELEASED`/`YEAR`).
    pub year: Option<String>,
    /// Video duration in seconds.
    pub duration_secs: Option<f64>,
    /// Deduplicated normalized ISO 639-1 audio track language codes (e.g. `["ja", "zh"]`).
    pub audio_languages: Vec<String>,
    /// Explicit IMDb ID (`tt1234567`) discovered inside container tags/comments.
    pub imdb_id: Option<String>,
    /// Explicit TMDB ID discovered inside container tags (e.g. `TMDB=movie/550` or `TMDB_ID=1396`).
    pub tmdb_id: Option<i64>,
    /// Optional media type parsed from prefixed TMDB tags (`TMDB=movie/550` or `TMDB=tv/1396`).
    pub tmdb_type_hint: Option<MediaType>,
    /// Total number of main video files discovered in the scan target (used for single-file movie duration hints).
    pub video_file_count: usize,
}

impl MediaProbeInfo {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.year.is_none()
            && self.duration_secs.is_none()
            && self.audio_languages.is_empty()
            && self.imdb_id.is_none()
            && self.tmdb_id.is_none()
    }
}

/// Probe the largest main video file inside a scan target's directories or loose files.
/// Never reads media payload (`Cluster` / `mdat`); safe and fast over SMB/NAS shares.
pub fn probe_target_media(
    src_dirs: &[PathBuf],
    src_files: &[PathBuf],
    custom_extra_dirs: &[String],
) -> Option<MediaProbeInfo> {
    let mut best_path: Option<PathBuf> = None;
    let mut best_size: u64 = 0;
    let mut video_count: usize = 0;

    let mut consider = |p: &Path| {
        let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
            return;
        };
        if !is_video_filename(fname) {
            return;
        }
        video_count += 1;
        if !is_probable_container_ext(fname) {
            return;
        }
        let sz = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        if sz == 0 {
            return;
        }
        if best_path.is_none() || sz > best_size {
            best_size = sz;
            best_path = Some(p.to_path_buf());
        }
    };

    for f in src_files {
        if f.is_file() {
            consider(f);
        }
    }

    for dir in src_dirs {
        if !dir.is_dir() {
            continue;
        }
        for entry in WalkDir::new(dir)
            .max_depth(3)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            if let Ok(rel) = p.strip_prefix(dir) {
                let parts: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect();
                if is_extra_rel_with_custom(&parts, custom_extra_dirs) {
                    continue;
                }
            }
            consider(p);
        }
    }

    let path = best_path?;
    let mut info = probe_video_file(&path)?;
    info.video_file_count = video_count;
    if info.is_empty() {
        None
    } else {
        Some(info)
    }
}

fn is_probable_container_ext(filename: &str) -> bool {
    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "mkv" | "webm" | "mp4" | "m4v" | "mov")
}

/// Probe a single MKV/WebM or MP4/M4V/MOV file's container headers.
pub fn probe_video_file(path: &Path) -> Option<MediaProbeInfo> {
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len < 12 {
        return None;
    }

    let mut head = [0u8; 12];
    file.read_exact(&mut head).ok()?;
    file.seek(SeekFrom::Start(0)).ok()?;

    // EBML magic header: 0x1A 0x45 0xDF 0xA3 (MKV / WebM)
    if head[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return probe_mkv(&mut file, file_len);
    }

    // ISO Base Media File Format (MP4 / M4V / MOV): `ftyp`, `moov`, `wide`, `free`, `skip`, `mdat`
    if matches!(
        &head[4..8],
        b"ftyp" | b"moov" | b"wide" | b"free" | b"skip" | b"mdat" | b"pnot"
    ) {
        return probe_mp4(&mut file, file_len);
    }

    None
}

// ============================================================================
// MKV / WebM (EBML) Header Parser
// ============================================================================

const EBML_ID_EBML: u32 = 0x1A45DFA3;
const EBML_ID_SEGMENT: u32 = 0x18538067;
const EBML_ID_SEEK_HEAD: u32 = 0x114D9B74;
const EBML_ID_SEEK: u32 = 0x4DBB;
const EBML_ID_SEEK_ID: u32 = 0x53AB;
const EBML_ID_SEEK_POS: u32 = 0x53AC;
const EBML_ID_INFO: u32 = 0x1549A966;
const EBML_ID_TIMESTAMP_SCALE: u32 = 0x2AD7B1;
const EBML_ID_DURATION: u32 = 0x4489;
const EBML_ID_TITLE: u32 = 0x7BA9;
const EBML_ID_TRACKS: u32 = 0x1654AE6B;
const EBML_ID_TRACK_ENTRY: u32 = 0xAE;
const EBML_ID_TRACK_TYPE: u32 = 0x83;
const EBML_ID_LANGUAGE: u32 = 0x22B59C;
const EBML_ID_LANGUAGE_IETF: u32 = 0x22B59D;
const EBML_ID_TAGS: u32 = 0x1254C367;
const EBML_ID_TAG: u32 = 0x7373;
const EBML_ID_SIMPLE_TAG: u32 = 0x67C8;
const EBML_ID_TAG_NAME: u32 = 0x45A3;
const EBML_ID_TAG_STRING: u32 = 0x4487;
const EBML_ID_CLUSTER: u32 = 0x1F43B675;

const MAX_META_ELEMENT_BYTES: u64 = 2 * 1024 * 1024; // 2 MiB safety cap for any single metadata block

fn read_ebml_id<R: Read>(r: &mut R) -> Option<(u32, usize)> {
    let mut first = [0u8; 1];
    r.read_exact(&mut first).ok()?;
    let b0 = first[0];
    if b0 == 0 {
        return None;
    }
    let len = b0.leading_zeros() as usize + 1;
    if len > 4 {
        return None;
    }
    let mut val = b0 as u32;
    if len > 1 {
        let mut rest = [0u8; 3];
        r.read_exact(&mut rest[..len - 1]).ok()?;
        for &b in &rest[..len - 1] {
            val = (val << 8) | (b as u32);
        }
    }
    Some((val, len))
}

/// Returns `(size, bytes_read)` where `size == None` means unknown/infinite EBML size (all 1s).
fn read_ebml_size<R: Read>(r: &mut R) -> Option<(Option<u64>, usize)> {
    let mut first = [0u8; 1];
    r.read_exact(&mut first).ok()?;
    let b0 = first[0];
    if b0 == 0 {
        return None;
    }
    let len = b0.leading_zeros() as usize + 1;
    if len > 8 {
        return None;
    }
    let mask = if len == 8 { 0u8 } else { (1u8 << (8 - len)) - 1 };
    let mut val = (b0 & mask) as u64;
    let mut all_ones = (b0 & mask) == mask;
    if len > 1 {
        let mut rest = [0u8; 7];
        r.read_exact(&mut rest[..len - 1]).ok()?;
        for &b in &rest[..len - 1] {
            if b != 0xFF {
                all_ones = false;
            }
            val = (val << 8) | (b as u64);
        }
    }
    if all_ones {
        Some((None, len))
    } else {
        Some((Some(val), len))
    }
}

fn read_ebml_uint(buf: &[u8]) -> Option<u64> {
    if buf.is_empty() || buf.len() > 8 {
        return None;
    }
    let mut val = 0u64;
    for &b in buf {
        val = (val << 8) | (b as u64);
    }
    Some(val)
}

fn read_ebml_float(buf: &[u8]) -> Option<f64> {
    match buf.len() {
        4 => Some(f32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as f64),
        8 => Some(f64::from_be_bytes([
            buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7],
        ])),
        _ => None,
    }
}

fn probe_mkv<R: Read + Seek>(r: &mut R, file_len: u64) -> Option<MediaProbeInfo> {
    // 1. Skip EBML header element
    let (ebml_id, _) = read_ebml_id(r)?;
    if ebml_id != EBML_ID_EBML {
        return None;
    }
    let (ebml_sz, _) = read_ebml_size(r)?;
    let ebml_sz = ebml_sz?;
    let after_ebml_hdr = r.stream_position().ok()?;
    let next_pos = after_ebml_hdr.saturating_add(ebml_sz);
    if next_pos >= file_len {
        return None;
    }
    r.seek(SeekFrom::Start(next_pos)).ok()?;

    // 2. Locate Segment element
    let mut seg_data_start = None;
    let mut seg_end = file_len;
    for _ in 0..8 {
        let pos = r.stream_position().ok()?;
        if pos >= file_len {
            break;
        }
        let (id, _) = read_ebml_id(r)?;
        let (sz_opt, _) = read_ebml_size(r)?;
        let data_pos = r.stream_position().ok()?;
        if id == EBML_ID_SEGMENT {
            seg_data_start = Some(data_pos);
            if let Some(sz) = sz_opt {
                seg_end = data_pos.saturating_add(sz).min(file_len);
            }
            break;
        }
        let sz = sz_opt?;
        let next = data_pos.saturating_add(sz);
        if next >= file_len {
            break;
        }
        r.seek(SeekFrom::Start(next)).ok()?;
    }

    let seg_start = seg_data_start?;
    let mut info = MediaProbeInfo::default();
    let mut seen_info = false;
    let mut seen_tracks = false;
    let mut seen_tags = false;
    let mut seek_targets: Vec<(u32, u64)> = Vec::new();

    // 3. Scan top-level Segment children until first Cluster (strictly bounded)
    for _ in 0..128 {
        let pos = r.stream_position().ok()?;
        if pos >= seg_end {
            break;
        }
        let Some((id, _)) = read_ebml_id(r) else {
            break;
        };
        let Some((sz_opt, _)) = read_ebml_size(r) else {
            break;
        };
        let data_pos = r.stream_position().ok()?;

        if id == EBML_ID_CLUSTER {
            break;
        }

        let Some(sz) = sz_opt else {
            break;
        };
        let next_pos = data_pos.saturating_add(sz).min(seg_end);

        if sz <= MAX_META_ELEMENT_BYTES {
            match id {
                EBML_ID_SEEK_HEAD => {
                    if let Some(buf) = read_exact_vec(r, sz as usize) {
                        parse_mkv_seek_head(&buf, &mut seek_targets);
                    }
                }
                EBML_ID_INFO => {
                    if let Some(buf) = read_exact_vec(r, sz as usize) {
                        parse_mkv_info(&buf, &mut info);
                        seen_info = true;
                    }
                }
                EBML_ID_TRACKS => {
                    if let Some(buf) = read_exact_vec(r, sz as usize) {
                        parse_mkv_tracks(&buf, &mut info);
                        seen_tracks = true;
                    }
                }
                EBML_ID_TAGS => {
                    if let Some(buf) = read_exact_vec(r, sz as usize) {
                        parse_mkv_tags(&buf, &mut info);
                        seen_tags = true;
                    }
                }
                _ => {}
            }
        }

        if r.seek(SeekFrom::Start(next_pos)).is_err() {
            break;
        }
        if seen_info && seen_tracks && seen_tags {
            break;
        }
    }

    // 4. If Info/Tracks/Tags were placed at the end of the file, follow SeekHead offsets (max 3 seeks)
    if (!seen_info || !seen_tracks || !seen_tags) && !seek_targets.is_empty() {
        for (target_id, rel_pos) in seek_targets {
            let need = match target_id {
                EBML_ID_INFO => !seen_info,
                EBML_ID_TRACKS => !seen_tracks,
                EBML_ID_TAGS => !seen_tags,
                _ => false,
            };
            if !need {
                continue;
            }
            let abs_pos = seg_start.saturating_add(rel_pos);
            if abs_pos >= seg_end || r.seek(SeekFrom::Start(abs_pos)).is_err() {
                continue;
            }
            let Some((id, _)) = read_ebml_id(r) else {
                continue;
            };
            let Some((Some(sz), _)) = read_ebml_size(r) else {
                continue;
            };
            if id != target_id || sz > MAX_META_ELEMENT_BYTES {
                continue;
            }
            if let Some(buf) = read_exact_vec(r, sz as usize) {
                match id {
                    EBML_ID_INFO => {
                        parse_mkv_info(&buf, &mut info);
                        seen_info = true;
                    }
                    EBML_ID_TRACKS => {
                        parse_mkv_tracks(&buf, &mut info);
                        seen_tracks = true;
                    }
                    EBML_ID_TAGS => {
                        parse_mkv_tags(&buf, &mut info);
                        seen_tags = true;
                    }
                    _ => {}
                }
            }
        }
    }

    Some(info)
}

fn read_exact_vec<R: Read>(r: &mut R, len: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn iter_ebml_children(buf: &[u8]) -> Vec<(u32, &[u8])> {
    let mut out = Vec::new();
    let mut cur = std::io::Cursor::new(buf);
    let total = buf.len() as u64;
    while cur.position() < total {
        let Some((id, _)) = read_ebml_id(&mut cur) else {
            break;
        };
        let Some((Some(sz), _)) = read_ebml_size(&mut cur) else {
            break;
        };
        let start = cur.position() as usize;
        let end = start.saturating_add(sz as usize);
        if end > buf.len() {
            break;
        }
        out.push((id, &buf[start..end]));
        cur.set_position(end as u64);
    }
    out
}

fn parse_mkv_seek_head(buf: &[u8], out: &mut Vec<(u32, u64)>) {
    for (id, payload) in iter_ebml_children(buf) {
        if id != EBML_ID_SEEK {
            continue;
        }
        let mut seek_id: Option<u32> = None;
        let mut seek_pos: Option<u64> = None;
        for (cid, cdata) in iter_ebml_children(payload) {
            match cid {
                EBML_ID_SEEK_ID => {
                    if let Some(v) = read_ebml_uint(cdata) {
                        seek_id = Some(v as u32);
                    }
                }
                EBML_ID_SEEK_POS => {
                    seek_pos = read_ebml_uint(cdata);
                }
                _ => {}
            }
        }
        if let (Some(sid), Some(spos)) = (seek_id, seek_pos) {
            if matches!(sid, EBML_ID_INFO | EBML_ID_TRACKS | EBML_ID_TAGS)
                && !out.iter().any(|(x, _)| *x == sid)
            {
                out.push((sid, spos));
            }
        }
    }
}

fn parse_mkv_info(buf: &[u8], info: &mut MediaProbeInfo) {
    let mut ts_scale: u64 = 1_000_000; // default 1ms in nanoseconds
    let mut raw_dur: Option<f64> = None;

    for (id, data) in iter_ebml_children(buf) {
        match id {
            EBML_ID_TIMESTAMP_SCALE => {
                if let Some(v) = read_ebml_uint(data) {
                    if v > 0 {
                        ts_scale = v;
                    }
                }
            }
            EBML_ID_DURATION => {
                raw_dur = read_ebml_float(data);
            }
            EBML_ID_TITLE => {
                if let Ok(s) = std::str::from_utf8(data) {
                    extract_ids_from_text(s, info);
                    if info.title.is_none() {
                        info.title = sanitize_embedded_title(s);
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(d) = raw_dur {
        let secs = d * (ts_scale as f64) / 1_000_000_000.0;
        if secs.is_finite() && secs > 1.0 && secs < 86400.0 * 3.0 {
            info.duration_secs = Some(secs);
        }
    }
}

fn parse_mkv_tracks(buf: &[u8], info: &mut MediaProbeInfo) {
    for (id, payload) in iter_ebml_children(buf) {
        if id != EBML_ID_TRACK_ENTRY {
            continue;
        }
        let mut track_type: u64 = 0;
        let mut lang_legacy: Option<&str> = None;
        let mut lang_ietf: Option<&str> = None;

        for (cid, cdata) in iter_ebml_children(payload) {
            match cid {
                EBML_ID_TRACK_TYPE => {
                    if let Some(v) = read_ebml_uint(cdata) {
                        track_type = v;
                    }
                }
                EBML_ID_LANGUAGE => {
                    if let Ok(s) = std::str::from_utf8(cdata) {
                        lang_legacy = Some(s.trim_end_matches('\0'));
                    }
                }
                EBML_ID_LANGUAGE_IETF => {
                    if let Ok(s) = std::str::from_utf8(cdata) {
                        lang_ietf = Some(s.trim_end_matches('\0'));
                    }
                }
                _ => {}
            }
        }

        // TrackType == 2 is Audio in Matroska spec
        if track_type == 2 {
            // Note: Matroska default for omitted Language is "eng", but many muxers omit Language
            // on Chinese/Japanese tracks without setting it, so only record explicitly present tags.
            if let Some(raw_lang) = lang_ietf.or(lang_legacy) {
                if let Some(code) = normalize_lang_code(raw_lang) {
                    push_unique_lang(&mut info.audio_languages, code);
                }
            }
        }
    }
}

fn parse_mkv_tags(buf: &[u8], info: &mut MediaProbeInfo) {
    for (id, tag_payload) in iter_ebml_children(buf) {
        if id != EBML_ID_TAG {
            continue;
        }
        for (cid, st_payload) in iter_ebml_children(tag_payload) {
            if cid != EBML_ID_SIMPLE_TAG {
                continue;
            }
            let mut name = "";
            let mut val = "";
            for (sid, sdata) in iter_ebml_children(st_payload) {
                match sid {
                    EBML_ID_TAG_NAME => {
                        if let Ok(s) = std::str::from_utf8(sdata) {
                            name = s.trim();
                        }
                    }
                    EBML_ID_TAG_STRING => {
                        if let Ok(s) = std::str::from_utf8(sdata) {
                            val = s.trim();
                        }
                    }
                    _ => {}
                }
            }
            if name.is_empty() || val.is_empty() {
                continue;
            }
            let upper = name.to_ascii_uppercase();
            if upper == "IMDB" || upper == "IMDB_ID" {
                extract_ids_from_text(val, info);
            } else if upper == "TMDB" || upper == "TMDB_ID" {
                if info.tmdb_id.is_none() {
                    if let Some((id, kind)) = parse_tmdb_tag_value(val) {
                        info.tmdb_id = Some(id);
                        if info.tmdb_type_hint.is_none() {
                            info.tmdb_type_hint = kind;
                        }
                    }
                }
            } else if upper == "TITLE" && info.title.is_none() {
                info.title = sanitize_embedded_title(val);
            } else if matches!(
                upper.as_str(),
                "DATE_RELEASED" | "YEAR" | "RELEASE_DATE" | "ORIGINAL_RELEASE_DATE"
            ) && info.year.is_none()
            {
                info.year = extract_valid_year(val);
            } else if matches!(upper.as_str(), "COMMENT" | "DESCRIPTION" | "SUMMARY") {
                extract_ids_from_text(val, info);
            }
        }
    }
}

// ============================================================================
// MP4 / M4V / MOV (ISO BMFF Box) Header Parser
// ============================================================================

fn probe_mp4<R: Read + Seek>(r: &mut R, file_len: u64) -> Option<MediaProbeInfo> {
    let mut info = MediaProbeInfo::default();
    let mut pos: u64 = 0;

    for _ in 0..128 {
        if pos + 8 > file_len {
            break;
        }
        r.seek(SeekFrom::Start(pos)).ok()?;
        let mut hdr = [0u8; 8];
        if r.read_exact(&mut hdr).is_err() {
            break;
        }
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let box_type = [hdr[4], hdr[5], hdr[6], hdr[7]];

        let (box_size, header_len) = if size32 == 1 {
            if pos + 16 > file_len {
                break;
            }
            let mut ext = [0u8; 8];
            if r.read_exact(&mut ext).is_err() {
                break;
            }
            (u64::from_be_bytes(ext), 16u64)
        } else if size32 == 0 {
            (file_len - pos, 8u64)
        } else {
            (size32, 8u64)
        };

        if box_size < header_len || pos + box_size > file_len {
            break;
        }

        if &box_type == b"moov" {
            let payload_len = box_size - header_len;
            if payload_len <= 16 * 1024 * 1024 {
                if let Some(buf) = read_exact_vec(r, payload_len as usize) {
                    parse_mp4_moov(&buf, &mut info);
                }
            }
            break;
        }

        pos = pos.saturating_add(box_size);
    }

    Some(info)
}

fn iter_mp4_boxes(buf: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= buf.len() {
        let size32 = u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]) as u64;
        let box_type = [buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]];
        let (box_size, header_len) = if size32 == 1 {
            if pos + 16 > buf.len() {
                break;
            }
            let sz = u64::from_be_bytes([
                buf[pos + 8],
                buf[pos + 9],
                buf[pos + 10],
                buf[pos + 11],
                buf[pos + 12],
                buf[pos + 13],
                buf[pos + 14],
                buf[pos + 15],
            ]);
            (sz, 16usize)
        } else if size32 == 0 {
            ((buf.len() - pos) as u64, 8usize)
        } else {
            (size32, 8usize)
        };

        if box_size < header_len as u64 {
            break;
        }
        let end = pos.saturating_add(box_size as usize);
        if end > buf.len() {
            break;
        }
        out.push((box_type, &buf[pos + header_len..end]));
        pos = end;
    }
    out
}

fn parse_mp4_moov(buf: &[u8], info: &mut MediaProbeInfo) {
    for (btype, payload) in iter_mp4_boxes(buf) {
        match &btype {
            b"mvhd" => parse_mp4_mvhd(payload, info),
            b"trak" => parse_mp4_trak(payload, info),
            b"udta" => parse_mp4_udta(payload, info),
            b"meta" => parse_mp4_meta(payload, info),
            _ => {}
        }
    }
}

fn parse_mp4_mvhd(buf: &[u8], info: &mut MediaProbeInfo) {
    if buf.len() < 20 {
        return;
    }
    let version = buf[0];
    let (timescale, duration) = if version == 1 {
        if buf.len() < 32 {
            return;
        }
        let ts = u32::from_be_bytes([buf[20], buf[21], buf[22], buf[23]]) as f64;
        let dur = u64::from_be_bytes([
            buf[24], buf[25], buf[26], buf[27], buf[28], buf[29], buf[30], buf[31],
        ]) as f64;
        (ts, dur)
    } else {
        let ts = u32::from_be_bytes([buf[12], buf[13], buf[14], buf[15]]) as f64;
        let dur = u32::from_be_bytes([buf[16], buf[17], buf[18], buf[19]]) as f64;
        (ts, dur)
    };
    if timescale > 0.0 && duration > 0.0 {
        let secs = duration / timescale;
        if secs.is_finite() && secs > 1.0 && secs < 86400.0 * 3.0 {
            info.duration_secs = Some(secs);
        }
    }
}

fn parse_mp4_trak(buf: &[u8], info: &mut MediaProbeInfo) {
    for (btype, payload) in iter_mp4_boxes(buf) {
        if &btype != b"mdia" {
            continue;
        }
        let mut is_audio = false;
        let mut lang_code: Option<String> = None;

        for (mtype, mdata) in iter_mp4_boxes(payload) {
            match &mtype {
                b"hdlr" => {
                    if mdata.len() >= 12 && &mdata[8..12] == b"soun" {
                        is_audio = true;
                    }
                }
                b"mdhd" if mdata.len() >= 22 => {
                    let ver = mdata[0];
                    let off = if ver == 1 { 32 } else { 20 };
                    if mdata.len() >= off + 2 {
                        let packed = u16::from_be_bytes([mdata[off], mdata[off + 1]]);
                        lang_code = decode_mp4_packed_lang(packed);
                    }
                }
                _ => {}
            }
        }

        if is_audio {
            if let Some(raw) = lang_code {
                if let Some(norm) = normalize_lang_code(&raw) {
                    push_unique_lang(&mut info.audio_languages, norm);
                }
            }
        }
    }
}

fn decode_mp4_packed_lang(packed: u16) -> Option<String> {
    let c1 = ((packed >> 10) & 0x1F) as u8;
    let c2 = ((packed >> 5) & 0x1F) as u8;
    let c3 = (packed & 0x1F) as u8;
    if c1 == 0 || c2 == 0 || c3 == 0 {
        return None;
    }
    let b1 = c1 + 0x60;
    let b2 = c2 + 0x60;
    let b3 = c3 + 0x60;
    if b1.is_ascii_lowercase() && b2.is_ascii_lowercase() && b3.is_ascii_lowercase() {
        Some(String::from_utf8_lossy(&[b1, b2, b3]).to_string())
    } else {
        None
    }
}

fn parse_mp4_udta(buf: &[u8], info: &mut MediaProbeInfo) {
    for (btype, payload) in iter_mp4_boxes(buf) {
        if &btype == b"meta" {
            parse_mp4_meta(payload, info);
        }
    }
}

fn parse_mp4_meta(buf: &[u8], info: &mut MediaProbeInfo) {
    // Standard ISO `meta` is a FullBox (4 bytes version/flags), though some writers omit them.
    let children = if buf.len() >= 12 && (&buf[8..12] == b"hdlr" || &buf[8..12] == b"ilst") {
        iter_mp4_boxes(&buf[4..])
    } else {
        iter_mp4_boxes(buf)
    };
    for (btype, payload) in children {
        if &btype == b"ilst" {
            parse_mp4_ilst(payload, info);
        }
    }
}

fn parse_mp4_ilst(buf: &[u8], info: &mut MediaProbeInfo) {
    for (atom, payload) in iter_mp4_boxes(buf) {
        let Some(text) = extract_mp4_ilst_text(payload) else {
            continue;
        };
        match &atom {
            b"\xA9nam" | b"tvsh" => {
                extract_ids_from_text(&text, info);
                if info.title.is_none() {
                    info.title = sanitize_embedded_title(&text);
                }
            }
            b"\xA9day" => {
                if info.year.is_none() {
                    info.year = extract_valid_year(&text);
                }
            }
            b"\xA9cmt" | b"desc" | b"ldes" => {
                extract_ids_from_text(&text, info);
            }
            _ => {}
        }
    }
}

fn extract_mp4_ilst_text(payload: &[u8]) -> Option<String> {
    for (btype, data) in iter_mp4_boxes(payload) {
        if &btype == b"data" && data.len() > 8 {
            // `data` payload: 4 bytes type indicator (1 = UTF-8) + 4 bytes locale + value bytes
            let type_ind = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            if type_ind == 1 || type_ind == 0 {
                if let Ok(s) = std::str::from_utf8(&data[8..]) {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

// ============================================================================
// Normalization & Noise Filtering Helpers
// ============================================================================

fn extract_ids_from_text(text: &str, info: &mut MediaProbeInfo) {
    static RE_IMDB: OnceLock<Regex> = OnceLock::new();
    let re_imdb = RE_IMDB.get_or_init(|| Regex::new(r"(?i)\b(tt\d{7,10})\b").unwrap());
    if info.imdb_id.is_none() {
        if let Some(cap) = re_imdb.captures(text) {
            info.imdb_id = Some(cap[1].to_ascii_lowercase());
        }
    }
}

fn parse_tmdb_tag_value(val: &str) -> Option<(i64, Option<MediaType>)> {
    static RE_TMDB_VAL: OnceLock<Regex> = OnceLock::new();
    let re = RE_TMDB_VAL.get_or_init(|| {
        Regex::new(r"(?i)^(?:(movie|tv)[/:_-])?(\d{1,9})$").unwrap()
    });
    let cap = re.captures(val.trim())?;
    let kind = cap.get(1).and_then(|m| {
        match m.as_str().to_ascii_lowercase().as_str() {
            "movie" => Some(MediaType::Movie),
            "tv" => Some(MediaType::Tv),
            _ => None,
        }
    });
    let id = cap[2].parse::<i64>().ok()?;
    (id > 0).then_some((id, kind))
}

fn extract_valid_year(text: &str) -> Option<String> {
    static RE_YR: OnceLock<Regex> = OnceLock::new();
    let re = RE_YR.get_or_init(|| Regex::new(r"\b((?:19|20)\d{2})\b").unwrap());
    let cap = re.captures(text)?;
    let yr: i32 = cap[1].parse().ok()?;
    (1900..=2099).contains(&yr).then(|| cap[1].to_string())
}

/// Clean an embedded container title and reject typical encoder/website/placeholder noise.
pub fn sanitize_embedded_title(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 140 {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    for bad in [
        "http://",
        "https://",
        "www.",
        ".com",
        ".net",
        ".org",
        "encoded by",
        "ripped by",
        "downloaded from",
        "mkvmerge",
        "handbrake",
        "lavf",
        "untitled",
        "video_ts",
        "bdmv",
    ] {
        if lower.contains(bad) {
            return None;
        }
    }
    // Reject short-TLD spam domains (.cc/.tv/.me) without false-positives on dot-separated titles
    // like "Catch.Me.If.You.Can.2002" or "Despicable.Me.2010".
    static RE_SHORT_DOMAIN: OnceLock<Regex> = OnceLock::new();
    let re_short_domain = RE_SHORT_DOMAIN.get_or_init(|| {
        Regex::new(
            r"(?i)(?:(?:^|[\s\[\(【「（@/-])[a-z0-9][a-z0-9-]+\.cc(?:$|[\s\]\)】」）/:])|(?:^|[\s\[\(【「（@/-])(?:[a-z0-9-]*\d[a-z0-9-]*\.(?:tv|me)(?:$|[\s\]\)】」）/:])|[a-z0-9][a-z0-9-]+\.(?:tv|me)/)|[\[\(【「（][a-z0-9][a-z0-9-]+\.(?:tv|me)[\]\)】」）])",
        )
        .unwrap()
    });
    if re_short_domain.is_match(trimmed) {
        return None;
    }
    static RE_GENERIC: OnceLock<Regex> = OnceLock::new();
    let re_gen = RE_GENERIC
        .get_or_init(|| Regex::new(r"(?i)^(?:track|title|chapter|disc|disk|video)\s*\d+$").unwrap());
    if re_gen.is_match(trimmed) {
        return None;
    }

    let (cleaned, _, _) = clean_query_name(trimmed);
    let cleaned = cleaned.trim();
    if cleaned.chars().count() < 2 {
        return None;
    }
    // Reject pure digits / pure hex hashes (e.g. "00001", "a1b2c3d4e5")
    if cleaned.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if cleaned.len() >= 8
        && cleaned.chars().all(|c| c.is_ascii_hexdigit())
        && cleaned.chars().any(|c| c.is_ascii_digit())
    {
        return None;
    }

    Some(cleaned.to_string())
}

/// Normalize ISO 639-2 / BCP-47 language tag to ISO 639-1 (matching TMDB `original_language`).
pub fn normalize_lang_code(raw: &str) -> Option<String> {
    let base = raw
        .trim()
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_string();
    let mapped = match base.as_str() {
        "" | "und" | "zxx" | "mul" | "mis" => return None,
        "ja" | "jpn" => "ja",
        "zh" | "zho" | "chi" | "cmn" | "yue" | "cn" => "zh",
        "en" | "eng" => "en",
        "ko" | "kor" => "ko",
        "fr" | "fre" | "fra" => "fr",
        "de" | "ger" | "deu" => "de",
        "es" | "spa" => "es",
        "it" | "ita" => "it",
        "ru" | "rus" => "ru",
        "th" | "tha" => "th",
        "hi" | "hin" => "hi",
        "pt" | "por" => "pt",
        "sv" | "swe" => "sv",
        "da" | "dan" => "da",
        "no" | "nor" | "nob" | "nno" => "no",
        "nl" | "dut" | "nld" => "nl",
        "pl" | "pol" => "pl",
        "tr" | "tur" => "tr",
        "ar" | "ara" => "ar",
        "vi" | "vie" => "vi",
        "id" | "ind" => "id",
        other if other.len() == 2 && other.chars().all(|c| c.is_ascii_lowercase()) => other,
        _ => return None,
    };
    Some(mapped.to_string())
}

fn push_unique_lang(langs: &mut Vec<String>, code: String) {
    if !langs.iter().any(|x| x == &code) {
        langs.push(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn ebml_vint_size(len: usize) -> Vec<u8> {
        if len < 0x7F {
            vec![(len as u8) | 0x80]
        } else if len < 0x3FFF {
            let v = (len as u16) | 0x4000;
            v.to_be_bytes().to_vec()
        } else {
            let v = (len as u32) | 0x2000_0000;
            v.to_be_bytes().to_vec()
        }
    }

    fn ebml_elem(id_bytes: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(id_bytes);
        out.extend_from_slice(&ebml_vint_size(payload.len()));
        out.extend_from_slice(payload);
        out
    }

    fn mp4_box(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(size as usize);
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(fourcc);
        out.extend_from_slice(payload);
        out
    }

    fn temp_file(ext: &str, bytes: &[u8]) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("tmdb_probe_test_{}.{}", nanos, ext));
        let mut f = File::create(&p).unwrap();
        f.write_all(bytes).unwrap();
        p
    }

    #[test]
    fn test_probe_mkv_info_tracks_tags_and_cluster_stop() {
        // Build minimal valid MKV: EBML + Segment(Info + Tracks + Tags + Cluster)
        let ebml = ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &[0x42, 0x86, 0x81, 0x01]);

        let mut info_body = Vec::new();
        // TimestampScale = 1_000_000 (0x0F4240)
        info_body.extend_from_slice(&ebml_elem(&[0x2A, 0xD7, 0xB1], &[0x0F, 0x42, 0x40]));
        // Duration = 7200_000.0 ms (120 min) as f64
        info_body.extend_from_slice(&ebml_elem(&[0x44, 0x89], &7_200_000.0f64.to_be_bytes()));
        // Title = "Spirited Away (2001)"
        info_body.extend_from_slice(&ebml_elem(&[0x7B, 0xA9], b"Spirited Away (2001)"));
        let info_el = ebml_elem(&[0x15, 0x49, 0xA9, 0x66], &info_body);

        // Audio track with Language = "jpn"
        let mut te_body = Vec::new();
        te_body.extend_from_slice(&ebml_elem(&[0x83], &[0x02])); // Audio
        te_body.extend_from_slice(&ebml_elem(&[0x22, 0xB5, 0x9C], b"jpn"));
        let tracks_el = ebml_elem(&[0x16, 0x54, 0xAE, 0x6B], &ebml_elem(&[0xAE], &te_body));

        // Tags with IMDB + DATE_RELEASED
        let mut st1 = Vec::new();
        st1.extend_from_slice(&ebml_elem(&[0x45, 0xA3], b"IMDB"));
        st1.extend_from_slice(&ebml_elem(&[0x44, 0x87], b"tt0245429"));
        let mut st2 = Vec::new();
        st2.extend_from_slice(&ebml_elem(&[0x45, 0xA3], b"DATE_RELEASED"));
        st2.extend_from_slice(&ebml_elem(&[0x44, 0x87], b"2001-07-20"));
        let mut tag_body = Vec::new();
        tag_body.extend_from_slice(&ebml_elem(&[0x67, 0xC8], &st1));
        tag_body.extend_from_slice(&ebml_elem(&[0x67, 0xC8], &st2));
        let tags_el = ebml_elem(&[0x12, 0x54, 0xC3, 0x67], &ebml_elem(&[0x73, 0x73], &tag_body));

        // Fake Cluster payload that should never be scanned
        let cluster_el = ebml_elem(&[0x1F, 0x43, 0xB6, 0x75], &[0u8; 64]);

        let mut seg_body = Vec::new();
        seg_body.extend_from_slice(&info_el);
        seg_body.extend_from_slice(&tracks_el);
        seg_body.extend_from_slice(&tags_el);
        seg_body.extend_from_slice(&cluster_el);
        let seg = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &seg_body);

        let mut file_bytes = Vec::new();
        file_bytes.extend_from_slice(&ebml);
        file_bytes.extend_from_slice(&seg);

        let p = temp_file("mkv", &file_bytes);
        let probed = probe_video_file(&p).expect("mkv should probe");
        let _ = fs::remove_file(&p);

        assert_eq!(probed.title.as_deref(), Some("Spirited Away"));
        assert_eq!(probed.year.as_deref(), Some("2001"));
        assert_eq!(probed.imdb_id.as_deref(), Some("tt0245429"));
        assert_eq!(probed.audio_languages, vec!["ja".to_string()]);
        assert!((probed.duration_secs.unwrap() - 7200.0).abs() < 0.01);
    }

    #[test]
    fn test_probe_mp4_moov_after_mdat() {
        let ftyp = mp4_box(b"ftyp", b"isom\x00\x00\x02\x00isommp41");
        let mdat = mp4_box(b"mdat", &[0xABu8; 128]);

        // mvhd v0: timescale=1000, duration=5400000 (90 min)
        let mut mvhd_body = vec![0u8; 24];
        mvhd_body[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd_body[16..20].copy_from_slice(&5_400_000u32.to_be_bytes());
        let mvhd = mp4_box(b"mvhd", &mvhd_body);

        // trak -> mdia -> (hdlr "soun" + mdhd lang "zho")
        let mut hdlr_body = vec![0u8; 16];
        hdlr_body[8..12].copy_from_slice(b"soun");
        let hdlr = mp4_box(b"hdlr", &hdlr_body);

        // "zho": z=26, h=8, o=15 -> (26<<10) | (8<<5) | 15
        let packed_zho: u16 = (26 << 10) | (8 << 5) | 15;
        let mut mdhd_body = vec![0u8; 24];
        mdhd_body[20..22].copy_from_slice(&packed_zho.to_be_bytes());
        let mdhd = mp4_box(b"mdhd", &mdhd_body);
        let trak = mp4_box(b"trak", &mp4_box(b"mdia", &[hdlr, mdhd].concat()));

        // udta -> meta (FullBox 4 zero bytes) -> ilst -> ©nam + ©day
        let mut nam_data = vec![0, 0, 0, 1, 0, 0, 0, 0];
        nam_data.extend_from_slice("流浪地球2".as_bytes());
        let nam_atom = mp4_box(b"\xA9nam", &mp4_box(b"data", &nam_data));

        let mut day_data = vec![0, 0, 0, 1, 0, 0, 0, 0];
        day_data.extend_from_slice(b"2023-01-22");
        let day_atom = mp4_box(b"\xA9day", &mp4_box(b"data", &day_data));

        let ilst = mp4_box(b"ilst", &[nam_atom, day_atom].concat());
        let mut meta_body = vec![0u8; 4];
        meta_body.extend_from_slice(&ilst);
        let udta = mp4_box(b"udta", &mp4_box(b"meta", &meta_body));

        let moov = mp4_box(b"moov", &[mvhd, trak, udta].concat());
        let file_bytes = [ftyp, mdat, moov].concat();

        let p = temp_file("mp4", &file_bytes);
        let probed = probe_video_file(&p).expect("mp4 should probe");
        let _ = fs::remove_file(&p);

        assert_eq!(probed.title.as_deref(), Some("流浪地球2"));
        assert_eq!(probed.year.as_deref(), Some("2023"));
        assert_eq!(probed.audio_languages, vec!["zh".to_string()]);
        assert!((probed.duration_secs.unwrap() - 5400.0).abs() < 0.01);
    }

    #[test]
    fn test_sanitize_embedded_title_filters_noise() {
        assert_eq!(sanitize_embedded_title("www.dytt8.com 电影天堂"), None);
        assert_eq!(sanitize_embedded_title("Encoded by HandBrake 1.7"), None);
        assert_eq!(sanitize_embedded_title("Track 1"), None);
        assert_eq!(sanitize_embedded_title("00001"), None);
        assert_eq!(sanitize_embedded_title("a1b2c3d4e5f6"), None);
        assert_eq!(
            sanitize_embedded_title("Dune.Part.Two.2024.2160p.WEB-DL").as_deref(),
            Some("Dune Part Two")
        );
    }

    #[test]
    fn test_probe_mkv_seek_head_reads_tail_info_after_cluster() {
        let ebml = ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &[0x42, 0x86, 0x81, 0x01]);

        let mut info_body = Vec::new();
        info_body.extend_from_slice(&ebml_elem(&[0x44, 0x89], &5_000_000.0f64.to_be_bytes()));
        info_body.extend_from_slice(&ebml_elem(&[0x7B, 0xA9], b"Your Name"));
        let info_el = ebml_elem(&[0x15, 0x49, 0xA9, 0x66], &info_body);

        let cluster_el = ebml_elem(&[0x1F, 0x43, 0xB6, 0x75], &[0x55u8; 96]);

        // Calculate exact offset of info_el inside Segment payload (SeekHead + Cluster come first).
        // First build a dummy SeekHead with 2-byte SeekPosition so its length is stable.
        let make_seek_head = |pos: u16| {
            let mut sk = Vec::new();
            sk.extend_from_slice(&ebml_elem(&[0x53, 0xAB], &[0x15, 0x49, 0xA9, 0x66]));
            sk.extend_from_slice(&ebml_elem(&[0x53, 0xAC], &pos.to_be_bytes()));
            ebml_elem(&[0x11, 0x4D, 0x9B, 0x74], &ebml_elem(&[0x4D, 0xBB], &sk))
        };
        let sh_len = make_seek_head(0).len();
        let info_offset = (sh_len + cluster_el.len()) as u16;
        let seek_head_el = make_seek_head(info_offset);
        assert_eq!(seek_head_el.len(), sh_len);

        let seg_body = [seek_head_el, cluster_el, info_el].concat();
        let seg = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &seg_body);
        let file_bytes = [ebml, seg].concat();

        let p = temp_file("mkv", &file_bytes);
        let probed = probe_video_file(&p).expect("mkv with tail Info should probe via SeekHead");
        let _ = fs::remove_file(&p);

        assert_eq!(probed.title.as_deref(), Some("Your Name"));
        assert!((probed.duration_secs.unwrap() - 5000.0).abs() < 0.01);
    }

    #[test]
    fn test_sanitize_embedded_title_does_not_reject_dot_separated_me_or_tv_titles() {
        // Real English dot-separated titles containing "Me" or "TV" must survive
        assert_eq!(
            sanitize_embedded_title("Catch.Me.If.You.Can.2002.1080p.BluRay").as_deref(),
            Some("Catch Me If You Can")
        );
        assert_eq!(
            sanitize_embedded_title("Despicable.Me.2010.2160p.WEB-DL").as_deref(),
            Some("Despicable Me")
        );
        assert_eq!(
            sanitize_embedded_title("Remember.Me").as_deref(),
            Some("Remember Me")
        );
        assert_eq!(
            sanitize_embedded_title("Stand.By.Me.1986.1080p").as_deref(),
            Some("Stand By Me")
        );

        // Actual short-TLD spam domains must still be rejected
        assert_eq!(sanitize_embedded_title("[bt4g.me] 电影"), None);
        assert_eq!(sanitize_embedded_title("[dytt.tv] 某电影"), None);
        assert_eq!(sanitize_embedded_title("dy2018.tv 电影天堂"), None);
        assert_eq!(sanitize_embedded_title("site.me/movie/123"), None);
        assert_eq!(sanitize_embedded_title("dytt.cc 电影天堂"), None);
    }

    #[test]
    fn test_mkv_tmdb_tag_preserves_media_type_hint_and_guards_ebml_size() {
        assert_eq!(
            parse_tmdb_tag_value("movie/550"),
            Some((550, Some(MediaType::Movie)))
        );
        assert_eq!(
            parse_tmdb_tag_value("tv:1396"),
            Some((1396, Some(MediaType::Tv)))
        );
        assert_eq!(parse_tmdb_tag_value("1396"), Some((1396, None)));

        // End-to-end MKV with TMDB=movie/550 tag
        let ebml = ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &[0x42, 0x86, 0x81, 0x01]);
        let mut st = Vec::new();
        st.extend_from_slice(&ebml_elem(&[0x45, 0xA3], b"TMDB"));
        st.extend_from_slice(&ebml_elem(&[0x44, 0x87], b"movie/550"));
        let tags_el = ebml_elem(
            &[0x12, 0x54, 0xC3, 0x67],
            &ebml_elem(&[0x73, 0x73], &ebml_elem(&[0x67, 0xC8], &st)),
        );
        let seg = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &tags_el);
        let file_bytes = [ebml, seg].concat();
        let p = temp_file("mkv", &file_bytes);
        let probed = probe_video_file(&p).expect("mkv with TMDB tag should probe");
        let _ = fs::remove_file(&p);
        assert_eq!(probed.tmdb_id, Some(550));
        assert_eq!(probed.tmdb_type_hint, Some(MediaType::Movie));

        // Malformed EBML header with huge size (> file_len) must safely return None
        let malformed = [
            0x1A, 0x45, 0xDF, 0xA3, // EBML ID
            0x01, 0x7F, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE, // 8-byte VINT size near max
            0x00, 0x00, 0x00, 0x00,
        ];
        let mut cur = std::io::Cursor::new(&malformed[..]);
        assert_eq!(probe_mkv(&mut cur, malformed.len() as u64), None);
    }
}
