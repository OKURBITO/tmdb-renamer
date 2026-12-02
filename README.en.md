<div align="center">

<img src="assets/app_icon.png" width="128" alt="TMDB Media Renamer Icon" />

# TMDB Media Renamer

A native Windows desktop utility built with **Rust + `eframe` / `egui`** for organizing anime, TV series, and movies to follow **TMDB / Emby / Jellyfin / Plex / fnOS** naming standards.<br/>
Ships as a single lightweight executable with zero runtime dependencies, dark/light themes, and high-DPI support.

[![Release](https://img.shields.io/github/v/release/OKURBITO/tmdb-renamer?style=flat-square&color=0ea5e9)](https://github.com/OKURBITO/tmdb-renamer/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-10b981?style=flat-square)](https://github.com/OKURBITO/tmdb-renamer/releases/latest)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-f97316?style=flat-square)](Cargo.toml)

[简体中文](README.md) · **English** · [日本語](README.ja.md)

</div>

---

## Key Features

- **TMDB Auto-Matching & Auth**
  - Supports both **TMDB API Key (v3)** and **Read Access Token (Bearer v4)**, with automatic retries (429 / 5xx) and HTTP / SOCKS5 proxy support.
  - Strips fansub/encoder tags, resolutions, and codec noise from folder names to match localized TMDB titles and release years.
- **Standard Media Library Naming**
  - **TV Shows / Anime**: `Title (Year)/Season 01/Title S01E01.ext`
    - Routes OVA / SP folders and untagged decimal specials to `Season 00`.
    - Preserves split-part suffixes (`Part1` / `Part 2`), recognizes revision suffixes (`S01E01v2`) and hyphenless double episodes (`S01E01E02`), and respects explicit season tags on decimal recaps (e.g., `S20E1073.5`).
    - **TMDB Continuous-Episode Reconciliation & Standalone Sequel Splitting**: Automatically distinguishes 1-based seasonal shows from continuous long-running series, realigns drifted local season folders, and automatically splits local `Season 02+` folders that live as separate standalone entries on TMDB.
    - **Optional Titles, ID Tags & Multi-Version Support**: Appends TMDB season names (`Season 01（Season Name）`), episode titles (`S01E01 [Title]`, filtering generic placeholders), optional root folder TMDB ID tags (`[tmdbid=]` / `{tmdb-}`), and optional version suffixes (`2160p HDR` / `1080p` / `Director's Cut`).
  - **Movies**: `Title (Year)/Title (Year).ext` (preserving multi-disc suffixes such as `-cd1`, `-part2`, plus optional multi-version tags).
  - **Subtitle & External Audio Pairing**: Detects `.ass`, `.ssa`, `.srt`, `.vtt`, `.mks`, `.mka`, etc., preserving language/forced suffixes (e.g., `.zh-CN.forced.srt`, `.sc.mks`) alongside the matched video file.
- **Extras & Bonus Archiving**
  - Automatically isolates bonus directories (`CDs`, `Scans`, `Fonts`, `NCOP&NCED`, `PV`, `menu`, `SPs`, `特典映像`, etc., plus user-defined `custom_extra_dirs` in [`config.json`](config.example.json)) into a dedicated archive path to prevent scraper pollution.
  - Optional **Keep Existing Metadata (.nfo / posters)** toggle prevents `.nfo` and local poster/backdrop images (`.jpg`, `.png`, `.webp`, `.tbn`) from being archived into extras—leaving in-place files untouched or migrating them cleanly alongside renamed show folders.
- **Interactive Preview & Power-User Workflow**
  - **Auto / Batch / Single Scan Modes**: **Auto** mode detects single series, multi-work subfolders, or mixed loose files (grouping loose movies/specials by title and matching each TMDB entry independently), plus split-cour merging and TV-to-Specials overflow.
  - **Streamlined Main View + Settings Modal**: Moves API credentials, proxy, extras path, visual `custom_extra_dirs` editor, and naming toggles into a dedicated **⚙ Settings** modal; supports **Drag & Drop folder loading** (with optional auto-scan), a **draggable split-pane divider** with auto-fit height, quick **table filters**, full-path tooltips, and right-click **Open in Explorer**.
  - **Selective Batch Execution & Guardrails**: Per-row checkboxes to skip specific shows, clickable **TMDB ID** hyperlinks for instant web verification, and automatic stale-preview protection whenever config options change after a scan.
  - **Manual Match & Per-Folder Season Override**: Double-click any row (or click **Manual Match**) to re-search TMDB or force a target season (`S00`–`S99`), including individual season overrides per merged subfolder.
  - **Global Collision Detection & One-Click Undo**: Checks cross-folder and existing-disk conflicts before renaming, supports two-step Windows case-only renames, cross-device fallback, empty folder pruning, and **Undo Last Rename** rollback.

---

## Quick Start

### Option 1: Download Prebuilt Binary (Recommended)

Download **`tmdb_renamer.exe`** from [GitHub Releases](https://github.com/OKURBITO/tmdb-renamer/releases/latest) and run it directly.

### Usage

1. Click **⚙ Settings** to enter your **TMDB API Key** or **Read Access Token** (plus optional proxy, extras archive path, `custom_extra_dirs`, and naming rules), then click **Test Connection**.
2. **Drag & drop a folder** into the window (or click **Browse...**, supporting local drives and Windows UNC NAS shares).
3. Choose the scan mode (**Auto** / **Batch** / **Single**) and media type, then click **Scan & Match TMDB (Preview)**.
4. Review results using filter pills or clickable **TMDB ID** links, double-click any row to adjust matches/seasons, and uncheck any shows you want to skip for now.
5. Verify checked ready items have 0 conflicts and click **Execute Rename**.

> Settings are persisted to `config.json` next to the executable (see [`config.example.json`](config.example.json)). Never commit `config.json` with personal credentials; it is already excluded by [`.gitignore`](.gitignore).

---

## Building from Source

### Native Windows (`x86_64-pc-windows-msvc`)

```powershell
cargo test --all-targets
cargo build --release
```

The compiled binary is written to `target/release/tmdb_renamer.exe`. [`build.rs`](build.rs) automatically locates `rc.exe` from Windows Kits 10 to embed [`assets/app_icon.ico`](assets/app_icon.ico) (and skips resource embedding with a warning if no Windows SDK is present).

### Cross-Compiling from Linux (`x86_64-pc-windows-gnu`)

Requires `mingw-w64` (`x86_64-w64-mingw32-gcc` and `x86_64-w64-mingw32-windres`):

```bash
cargo test --lib
cargo build --release --target x86_64-pc-windows-gnu
```
