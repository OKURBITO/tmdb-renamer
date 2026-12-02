<div align="center">

<img src="assets/app_icon.png" width="128" alt="TMDB Media Renamer Icon" />

# TMDB 影视媒体库智能重命名工具

基于 **Rust + `eframe` / `egui`** 构建的原生 Windows 桌面应用，专为 **飞牛影视 / Emby / Jellyfin / Plex** 等媒体中心设计。<br/>
轻量单文件可执行程序，无需安装 Python 或额外运行库，原生支持深色/浅色主题与高 DPI 显示。

[![Release](https://img.shields.io/github/v/release/OKURBITO/tmdb-renamer?style=flat-square&color=0ea5e9)](https://github.com/OKURBITO/tmdb-renamer/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-10b981?style=flat-square)](https://github.com/OKURBITO/tmdb-renamer/releases/latest)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-f97316?style=flat-square)](Cargo.toml)

**简体中文** · [English](README.en.md) · [日本語](README.ja.md)

</div>

---

## 核心特性

- **TMDB 智能识别与鉴权**
  - 支持 **TMDB API Key (v3)** 与 **Read Access Token (Bearer v4)**，内置请求重试（429 / 5xx）与代理支持（HTTP / SOCKS5）。
  - 自动剥离压制组前缀、分辨率与编码标签，匹配 TMDB 官方中文译名（无中文时自动回退英文名）与发行年份。
- **规范化媒体库命名**
  - **剧集 / 番剧**：`剧名 (年份)/Season 01/剧名 S01E01.ext`
    - 自动将 OVA / SP 与未标注季号的小数集归入 `Season 00`。
    - 保留分段后缀（`Part1` / `Part 2`）、版本号后缀（`S01E01v2`）、无连字符双集（`S01E01E02`）以及显式标注季号的小数回顾篇（如 `S20E1073.5`）。
    - **智能长篇连续集号对齐**：自动区分 TMDB 按季从 `E01` 重置编号与全剧连续编号长篇，在本地分季目录与 TMDB 边界存在偏移时自动对齐到准确的 TMDB 季号。
    - **独立续作自动拆季**：当本地将多个季放入同一父目录（如 `Season 01`～`03`），而 TMDB 上各季作为独立条目收录时，自动匹配各自对应的 TMDB 条目并映射至各自 `Season 01`。
    - **可选附加季名、单集标题与媒体中心增强标签**：支持 `Season 01（季度名）`、`S01E01 [剧集名称]`（自动过滤通用占位标题）、主目录可选 `[tmdbid=]` / `{tmdb-}` 标签，以及多版本后缀保留（`2160p HDR` / `1080p` / `剪辑版`）。
  - **电影 / 剧场版**：`片名 (年份)/片名 (年份).ext`（支持 `-cd1` / `-part2` 等多碟分段后缀与多版本后缀）。
  - **外挂字幕 / 音轨联动**：自动识别 `.ass` / `.ssa` / `.srt` / `.vtt` / `.mks` / `.mka` 等外挂封包字幕与音轨，并保留双语、强制字幕语言后缀（如 `.zh-CN.forced.srt`、`.sc.mks`），与正片视频同名同目录输出。
- **非正片特典隔离**
  - 自动将 `CDs`、`Scans`、`Fonts`、`NCOP&NCED`、`PV`、`menu`、`SPs`、`特典映像` 等特典文件夹或花絮文件归档至指定特典目录（并可在 [`config.json`](config.example.json) 的 `custom_extra_dirs` 字段自定义额外特典目录名），避免媒体中心误刮削。
  - 可选开启 **「保留已有元数据 (.nfo/海报)」**，不将 `.nfo` 及本地海报/背景图（`.jpg`/`.png`/`.webp`/`.tbn`）当作特典移走（原地保持不变，跨目录改名时随作品迁入新主目录）。
- **可视化预览与高频操作效率**
  - **智能自动 / 批量 / 单部三模式**：新增 **「智能自动」** 模式，可自动判别单部作品、多季目录或混装了多部电影/特别篇的平面合集（按文件名分组分别匹配 TMDB）；批量扫描同系列多个季目录时自动合并，并支持自动识别分季拆分目录（`S1`+`S2`）合并为 TMDB 单季，以及按季数自动对齐多季与特别篇溢出集数。
  - **紧凑工作区 +「⚙ 设置」弹窗**：API Key、代理、特典归档目录、`custom_extra_dirs`（可视化逗号输入）及命名后缀等低频配置收纳进独立设置弹窗；支持直接 **拖入文件夹到窗口**（可选拖入后自动扫描）、表格 **可拖拽高度分割线**、汇总与文件预览 **快速筛选胶囊**、长路径悬停显示完整路径与右键「在资源管理器中打开目录」。
  - **单条勾选跳过 & 网页核对**：汇总表支持复选框按条目勾选/跳过执行；点击 **TMDB ID** 直接在浏览器打开对应 TMDB 详情页；修改配置后自动高亮提示重新生成预览并锁定误执行。
  - **手动修正匹配 / 指定 Season**：双击条目或点击「手动修正匹配」可重搜 TMDB 条目，并支持手动覆盖强制指定 `Season 00`～`99`；当合并条目包含多个子目录时支持按子目录分别指定 Season。
  - **全量冲突检测 & 一键撤销**：执行前检查全局目标重名与磁盘已存在文件（冲突项置顶标红，支持详情复制）；支持仅大小写变更的两段式安全重命名、跨盘移动回退、空目录自动清理及 **「↩ 撤销上次」** 一键回滚。

---

## 快速开始

### 方式一：直接下载可执行文件（推荐）

前往 [GitHub Releases](https://github.com/OKURBITO/tmdb-renamer/releases/latest) 下载最新的 **`tmdb_renamer.exe`**，双击即可运行。

### 使用步骤

1. 点击右上角 **「⚙ 设置」** 填写 **TMDB Key**（API Key 或 Read Access Token），国内网络环境如需代理可填写例如 `http://127.0.0.1:7890`，点击「测试连接」确认连通，并按需配置特典目录与命名规则。
2. 直接 **将待整理文件夹拖入窗口**，或点击「选择目录…」（支持本地磁盘或 NAS UNC 路径）。
3. 按需切换模式（「智能自动」/「批量目录」/「单部作品」）和类型（「自动」/「剧集」/「电影」），点击 **「扫描并匹配 TMDB（预览）」**。
4. 通过筛选标签或点击 **TMDB ID** 链接核对识别结果，如有偏差可双击条目手动修正，或取消勾选暂时不整理的条目。
5. 确认已选就绪条目无冲突后，点击 **「执行重命名」**。

> 程序会在可执行文件同目录生成 `config.json` 用于保存配置与密钥（参考 [`config.example.json`](config.example.json)）。`.gitignore` 已忽略 `config.json`，请勿将含个人密钥的配置文件上传至公开仓库。

---

## 从源码编译

### Windows 原生环境 (`x86_64-pc-windows-msvc`)

```powershell
cargo test --all-targets
cargo build --release
```

构建产物位于 `target/release/tmdb_renamer.exe`。[`build.rs`](build.rs) 会自动检索 Windows Kits 10 中的 `rc.exe` 嵌入 [`assets/app_icon.ico`](assets/app_icon.ico) 图标（若未安装 Windows SDK 会自动提示并跳过图标嵌入，不影响编译）。

### Linux 交叉编译到 Windows (`x86_64-pc-windows-gnu`)

需提前安装 `mingw-w64` 工具链（提供 `x86_64-w64-mingw32-gcc` 与 `x86_64-w64-mingw32-windres`）：

```bash
cargo test --lib
cargo build --release --target x86_64-pc-windows-gnu
```
