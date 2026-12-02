<div align="center">

<img src="assets/app_icon.png" width="128" alt="TMDB Media Renamer Icon" />

# TMDB メディアライブラリ スマートリネーマー

**Rust + `eframe` / `egui`** で構築されたネイティブ Windows デスクトップアプリです。**Emby / Jellyfin / Plex / fnOS** などのメディアサーバー向けに、アニメ・ドラマ・映画を TMDB 準拠のディレクトリ構成とファイル名へ一括整理します。<br/>
単一実行ファイルで動作し、追加ランタイム不要・ダーク/ライトテーマ・高 DPI 表示に対応しています。

[![Release](https://img.shields.io/github/v/release/OKURBITO/tmdb-renamer?style=flat-square&color=0ea5e9)](https://github.com/OKURBITO/tmdb-renamer/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-10b981?style=flat-square)](https://github.com/OKURBITO/tmdb-renamer/releases/latest)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-f97316?style=flat-square)](Cargo.toml)

[简体中文](README.md) · [English](README.en.md) · **日本語**

</div>

---

## 主な機能

- **TMDB 自動マッチング & 認証**
  - **TMDB API Key (v3)** と **Read Access Token (Bearer v4)** の両方に対応し、リトライ（429 / 5xx）および HTTP / SOCKS5 プロキシをサポート。
  - エンコードグループ名や解像度・コーデック表記を自動除去し、TMDB の公式タイトル・公開年を取得します。
- **標準化されたリネーム規則**
  - **TV シリーズ / アニメ**：`タイトル (年)/Season 01/タイトル S01E01.ext`
    - OVA・SP フォルダやシーズン指定のない小数話数を `Season 00` へ自動分類。
    - `Part1` / `Part 2` 分割表記、`S01E01v2` リビジョン表記、ハイフン無し 2 話連結（`S01E01E02`）、および明示的なシーズン表記付き小数話数（例：`S20E1073.5`）に対応。
    - **長期連続話数・独立続編の自動整合**：シーズンごとリセット作品と通算話数作品を TMDB から自動判別してシーズンずれを補正し、ローカルで同一フォルダ内の `Season 02+` が TMDB 上で別作品として登録されている場合も自動で分割・各 `Season 01` へ割り当てます。
    - **拡張命名オプション**：`Season 01（シーズン名）`・`S01E01 [タイトル]`（汎用プレースホルダー除外）、親フォルダへの `[tmdbid=]` / `{tmdb-}` ID タグ付与、マルチバージョン識別タグ保持（`2160p HDR` / `1080p` 等）に対応。
  - **映画 / 劇場版**：`タイトル (年)/タイトル (年).ext`（`-cd1` / `-part2` 等の分割タグおよびバージョン表記対応）。
  - **外部字幕・音声トラック連動**：`.ass` / `.ssa` / `.srt` / `.vtt` / `.mks` / `.mka` などを検出し、`.zh-CN.forced.srt` や `.sc.mks` などの言語サフィックスを維持したまま映像と揃えて配置します。
- **特典映像・ボーナスコンテンツの分離**
  - `CDs`、`Scans`、`Fonts`、`NCOP&NCED`、`PV`、`menu`、`SPs`、`特典映像` などの非本編フォルダ・ファイル（および [`config.json`](config.example.json) の `custom_extra_dirs` で追加した任意フォルダ名）を指定のアーカイブ先へ自動退避し、メディアサーバーの誤スクレイピングを防ぎます。
  - **既存メタデータ保護（.nfo / ポスター）** を有効にすると、`.nfo` やローカル画像（`.jpg` / `.png` / `.webp` / `.tbn`）を特典側へ移動せず保持します（同一フォルダ時はそのまま維持し、フォルダ改名時は新しい親フォルダへ追従移動）。
- **プレビュー & 高効率なワークフロー**
  - **スマート自動 / 一括 / 単体 3モード**：**スマート自動** モードでは単一作品・複数作品混在・バラ置きコレクションを自動判別し、分割クールの統合や `Season 00` への溢れ話数補正にも対応します。
  - **省スペースUI +「⚙ 設定」モーダル**：API キー・プロキシ・特典退避先・`custom_extra_dirs`（UI 編集対応）・命名オプションを設定画面に集約。**フォルダのドラッグ＆ドロップ読み込み**（自動スキャン設定可）、上下テーブルの **ドラッグ可能スプリッター**、高速フィルタピル、長いパスのホバー全体表示、右クリック「エクスプローラーで開く」を備えています。
  - **個別スキップ & Web 照合ガード**：行ごとのチェックボックスで実行対象を選択可能。**TMDB ID** クリックでブラウザ上の TMDB ページを直接開き、設定変更時は再スキャンを促して誤実行を防ぎます。
  - **手動マッチング & サブフォルダ別 Season 指定**：行をダブルクリックして TMDB を再検索できるほか、作品単位または統合されたサブフォルダ単位で `Season 00`～`99` を個別指定できます。
  - **重複チェック & 安全な移動・ワンクリック取り消し**：宛先重複・既存ファイル競合を事前に検出。Windows 大文字/小文字 2 段階リネーム、別デバイス間移動フォールバック、空フォルダ削除、履歴ログからの **直前バッチ取り消し（Undo）** に対応。

---

## クイックスタート

### 方法 1：ビルド済みバイナリを使用（推奨）

[GitHub Releases](https://github.com/OKURBITO/tmdb-renamer/releases/latest) から最新の **`tmdb_renamer.exe`** をダウンロードしてそのまま起動してください。

### 使い方

1. 右上の **「⚙ 設定」** から **TMDB Key**（API Key または Read Access Token）、プロキシ、特典アーカイブ先、`custom_extra_dirs`、命名規則を設定し、接続テストを実行します。
2. 整理対象フォルダを **ウィンドウへドラッグ＆ドロップ**（または参照選択・NAS UNC パス入力対応）。
3. モード・種別を選び、**スキャン & TMDB マッチング（プレビュー）** をクリックします。
4. フィルタやクリック可能な **TMDB ID** リンクで結果を確認し、必要に応じて手動修正やチェックボックスで一時スキップを指定したうえで実行します。

> 設定は実行ファイルと同じフォルダの `config.json` に保存されます（[`config.example.json`](config.example.json) 参照）。`.gitignore` により除外されていますが、API キーを含む設定ファイルを公開リポジトリへコミットしないようご注意ください。

---

## ソースからのビルド

### Windows ネイティブ環境 (`x86_64-pc-windows-msvc`)

```powershell
cargo test --all-targets
cargo build --release
```

生成物は `target/release/tmdb_renamer.exe` に出力されます。[`build.rs`](build.rs) は Windows Kits 10 の `rc.exe` を自動検出して [`assets/app_icon.ico`](assets/app_icon.ico) を埋め込みます（未導入の場合は警告を出してアイコン埋め込みをスキップします）。

### Linux からのクロスコンパイル (`x86_64-pc-windows-gnu`)

`mingw-w64`（`x86_64-w64-mingw32-gcc` および `x86_64-w64-mingw32-windres`）が必要です：

```bash
cargo test --lib
cargo build --release --target x86_64-pc-windows-gnu
```
