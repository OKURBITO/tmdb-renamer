use super::*;
use crate::config::MediaTypePref;
use crate::tmdb_client::TMDBMatch;
use std::fs;

#[test]
fn test_clean_query_name_cases() {
    let (q, yr, g) = clean_query_name(
        "A.Ninja.and.an.Assassin.Under.One.Roof.S01.1080p.BluRay.Opus.2.0.x265-YURASUKA",
    );
    assert_eq!(q, "A Ninja and an Assassin Under One Roof");
    assert_eq!(yr, None);
    assert_eq!(g, MediaTypePref::Auto);

    let (q, yr, _) = clean_query_name("[VCB-Studio] 胆大党 (2024) [1080p HEVC]");
    assert_eq!(q, "胆大党");
    assert_eq!(yr.as_deref(), Some("2024"));

    let (q, yr, _) = clean_query_name("Spy.x.Family.2022.S02.1080p.WEB-DL.x265-Group");
    assert_eq!(q, "Spy x Family");
    assert_eq!(yr.as_deref(), Some("2022"));

    // Future/scifi title numbers must NOT be misparsed as release years
    let (q, yr, _) = clean_query_name("Blade Runner 2049.2160p.BluRay");
    assert_eq!(q, "Blade Runner 2049");
    assert_eq!(yr, None);

    let (q, yr, _) = clean_query_name("Blade Runner 2049 (2017) [2160p HDR]");
    assert_eq!(q, "Blade Runner 2049");
    assert_eq!(yr.as_deref(), Some("2017"));

    let (q, yr, _) = clean_query_name("Cyberpunk 2077 Edgerunners");
    assert_eq!(q, "Cyberpunk 2077 Edgerunners");
    assert_eq!(yr, None);

    let (q, yr, _) = clean_query_name("Cyberpunk (2077)");
    assert_eq!(q, "Cyberpunk (2077)");
    assert_eq!(yr, None);

    // Real Nyaa/fansub formats: 10-bit hyphen, banners, batch/cour/dual-audio, strict TV file hints & fallback aliases
    let (q, yr, _) = clean_query_name(
        "[Anime Time] Bleach: Thousand-Year Blood War (Cour 4) Episodes 41-50 [1080p][HEVC 10-bit x265][Dual-Audio][ENG Sub] [Batch]",
    );
    assert_eq!(q, "Bleach: Thousand-Year Blood War");
    assert_eq!(yr, None);

    let (q, _, _) = clean_file_group_query(
        "【喵萌奶茶屋】★10月新番★[药师少女的独语 / 药屋少女的呢喃 / Kusuriya no Hitorigoto][56][1080p][简日双语].mkv",
    );
    assert_eq!(q, "药师少女的独语 / 药屋少女的呢喃 / Kusuriya no Hitorigoto");
    let cands = build_search_query_candidates(
        "【喵萌奶茶屋】★10月新番★[药师少女的独语 / 药屋少女的呢喃 / Kusuriya no Hitorigoto][56][1080p][简日双语].mkv",
        &q,
    );
    assert!(cands.contains(&"药屋少女的呢喃".to_string()), "{:?}", cands);
    assert!(cands.contains(&"Kusuriya no Hitorigoto".to_string()), "{:?}", cands);

    let (q_rr, y_rr, g_rr) = clean_file_group_query(
        "Red River (2026) S01E22 SUBFRENCH 1080p CR WEB-DL x264-Tsundere-Raws (VOSTFR, Sora wa Akai Kawa no Hotori).mkv",
    );
    assert_eq!(q_rr, "Red River");
    assert_eq!(y_rr.as_deref(), Some("2026"));
    assert_eq!(g_rr, MediaTypePref::Tv);

    let cands_dora = build_search_query_candidates(
        "[ZG] Doraemon Movie 43 - Nobita's Earth Symphony (2024) (BDRip 1080p)",
        "Doraemon Movie 43 - Nobita's Earth Symphony",
    );
    assert!(
        cands_dora.contains(&"Doraemon Nobita's Earth Symphony".to_string()),
        "{:?}",
        cands_dora
    );

    // Chinese cloud-drive naming: TMDB ID tag, CJK-adjacent tech tags, EP ranges, bilingual split, no pure-year fallback bug
    let (q_inc, y_inc, _) = clean_query_name("盗梦空间 Inception (2010) [TMDB-272]");
    assert_eq!(q_inc, "盗梦空间 Inception");
    assert_eq!(y_inc.as_deref(), Some("2010"));
    let cands_inc = build_search_query_candidates("盗梦空间 Inception (2010) [TMDB-272]", &q_inc);
    assert!(!cands_inc.iter().any(|c| c == "2010"), "{:?}", cands_inc);
    assert!(cands_inc.contains(&"盗梦空间".to_string()), "{:?}", cands_inc);

    let (q_bh, y_bh, _) = clean_query_name("霸王别姬 (1993) 4K修复版 蓝光原盘REMUX 国语内封简繁");
    assert_eq!(q_bh, "霸王别姬");
    assert_eq!(y_bh.as_deref(), Some("1993"));

    let (q_mc, y_mc, _) = clean_query_name("漫长的季节.2023.EP01-EP12.全12集.1080P.国语中字");
    assert_eq!(q_mc, "漫长的季节");
    assert_eq!(y_mc.as_deref(), Some("2023"));

    let (q_gq, _, _) = clean_query_name("怪奇物语 第1-4季 4K 杜比视界 中英双字");
    assert_eq!(q_gq, "怪奇物语");

    // Benchmark v2.5.1+ edge cases: season ranges without 第, Scene language/edition tags, multi-bracket sub groups, "The Long Season 2023", TV+Movie bundles, banners & numbering
    assert_eq!(clean_query_name("【美剧】绝命毒师 1-5季全 4K HDR").0, "绝命毒师");
    assert_eq!(clean_query_name("雾山五行 (2020) 1-2季 4K").0, "雾山五行");
    assert_eq!(clean_query_name("进击的巨人 全四季+完结篇").0, "进击的巨人");

    let (q_par, y_par, _) = clean_query_name("Parasite.2019.KOREAN.1080p.BluRay.x265");
    assert_eq!(q_par, "Parasite");
    assert_eq!(y_par.as_deref(), Some("2019"));
    assert_eq!(clean_query_name("Se7en.1995.REMASTERED.1080p.BluRay.x264").0, "Se7en");
    assert_eq!(clean_query_name("[阳光电影-www.ygdy8.com]流浪地球2.2023.BD.1080P").0, "流浪地球2");

    let (q_ying, _, _) = clean_query_name("【樱都字幕组】 [我推的孩子 第二季 / Oshi no Ko S2] [01-13] [1080p] [简体内嵌]");
    assert_eq!(q_ying, "我推的孩子");
    let (q_sg, _, _) = clean_query_name("[异域-11番小队][命运石之门][Steins;Gate][1-24+OVA][BDRIP]");
    assert_eq!(q_sg, "命运石之门 / Steins;Gate");
    let (q_jelly, _, _) = clean_query_name("【喵萌奶茶屋】★04月新番★[夜晚的水母不会游泳 / Yoru no Kurage wa Oyogenai][01-12][1080p][简日双语][招募翻译]");
    assert_eq!(q_jelly, "夜晚的水母不会游泳 / Yoru no Kurage wa Oyogenai");

    let (q_ls, y_ls, _) = clean_query_name("The.Long.Season.2023.S01.2160p.WEB-DL");
    assert_eq!(q_ls, "The Long Season");
    assert_eq!(y_ls.as_deref(), Some("2023"));

    let (_, _, g_kon) = clean_query_name("[VCB-Studio] K-ON! / 轻音少女 10-bit 1080p HEVC BDRip [S1+S2+Movie Fin]");
    assert_ne!(g_kon, MediaTypePref::Movie);
    let (_, _, g_jjk) = clean_query_name("咒术回战 第1-2季+剧场版0");
    assert_ne!(g_jjk, MediaTypePref::Movie);

    assert_eq!(clean_query_name("01. 教父").0, "教父");
    assert_eq!(clean_query_name("🔥2024必看🔥 好东西").0, "好东西");
    assert_eq!(clean_query_name("奥本海默 IMAX版").0, "奥本海默");
    assert_eq!(clean_query_name("战狼2 HD国语中字").0, "战狼2");
}

#[test]
fn test_detect_season_cases() {
    assert_eq!(
        detect_season(
            &["Spy.x.Family.S01E01.mkv".into()],
            "Spy.x.Family.S01E01.mkv",
            "Spy x Family (2022)"
        ),
        1
    );
    assert_eq!(
        detect_season(
            &["ep01.mkv".into()],
            "ep01.mkv",
            "Some.Show.1080p.BluRay.Opus 2.0"
        ),
        1
    );
    assert_eq!(detect_season(&["OVA".into(), "01.mkv".into()], "01.mkv", "Show"), 0);
    assert_eq!(detect_season(&["ep01.mkv".into()], "ep01.mkv", "Show 第二季"), 2);
    assert!(!is_extra_rel(&["爆炸".into(), "[DBD-Raws][Explosion][01].mkv".into()]));
    assert!(is_extra_rel_with_custom(
        &["爆炸".into(), "[DBD-Raws][Explosion][01].mkv".into()],
        &["爆炸".into()]
    ));
}

#[test]
fn test_extract_episode_and_part_cases() {
    assert_eq!(
        extract_episode("[SubGroup] Show Name [2024] - 05 [1080p].mkv").as_deref(),
        Some("05")
    );
    assert_eq!(extract_episode("86 -Eighty Six- 01.mkv").as_deref(), Some("01"));
    assert_eq!(extract_episode("Show.S00E05.5.mkv").as_deref(), Some("05.5"));
    assert_eq!(extract_episode("第07集.mkv").as_deref(), Some("07"));
    assert_eq!(
        extract_episode("[Judas] Gintama - Mr. Ginpachi - S01E01v2.mkv").as_deref(),
        Some("01")
    );
    assert_eq!(extract_episode("Show EP03v2.mkv").as_deref(), Some("03"));
    assert_eq!(extract_episode("Show E12v3.mkv").as_deref(), Some("12"));
    assert_eq!(extract_episode("04v2.mkv").as_deref(), Some("04"));
    // Hyphenless double episode
    assert_eq!(extract_episode_range("Show.S01E01E02.1080p.mkv"), (Some("01".into()), Some(2)));
    assert_eq!(
        detect_season(
            &["[Judas] Gintama - Mr. Ginpachi - S02E01v2.mkv".into()],
            "[Judas] Gintama - Mr. Ginpachi - S02E01v2.mkv",
            "Show"
        ),
        2
    );
    assert_eq!(extract_part_tag("Show S01E01 Part 2.mkv"), " - Part2");
    assert_eq!(extract_part_tag("Show S01E01.Part1.mkv"), " - Part1");
}

#[test]
fn test_split_media_ext_cases() {
    assert_eq!(
        split_media_ext("A.Ninja.S01E01.1080p.BluRay.x265.srt"),
        ("A.Ninja.S01E01.1080p.BluRay.x265".into(), ".srt".into())
    );
    assert_eq!(
        split_media_ext("Show S01E01.zh-CN.forced.srt"),
        ("Show S01E01".into(), ".zh-CN.forced.srt".into())
    );
    assert!(is_media_filename("Show.S01E01.mks"));
    assert!(is_media_filename("Show.S01E01.mka"));
    assert_eq!(split_media_ext("Show S01E01.sc.mks"), ("Show S01E01".into(), ".sc.mks".into()));
    assert_eq!(split_media_ext("Show S01E01.jp.mka"), ("Show S01E01".into(), ".jp.mka".into()));
}

#[test]
fn test_attach_episode_and_season_names() {
    let items = vec![
        RenameItem {
            src: PathBuf::from("a.mkv"),
            dst: PathBuf::from("/tmp/物语系列 (2009)/Season 01/物语系列 S01E01 - Part1.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("b.mkv"),
            dst: PathBuf::from("/tmp/物语系列 (2009)/Season 02/物语系列 S02E01.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("c.mkv"),
            dst: PathBuf::from("/tmp/物语系列 (2009)/Season 00/物语系列 S00E05.5.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("d.mkv"),
            dst: PathBuf::from("/tmp/物语系列 (2009)/Season 02/物语系列 S02E02 - 2160p HDR.mkv"),
            kind: ItemKind::Main,
        },
    ];
    let (out1, cols1, warn1) = attach_episode_titles(
        items,
        |_tid, s| {
            let mut m = HashMap::new();
            if s == 1 {
                m.insert(1, "黑仪重蟹 其之一".into());
            } else {
                m.insert(1, "第 1 集".into()); // placeholder -> must be filtered out
                m.insert(2, "Episode 2".into()); // placeholder -> must be filtered out
            }
            m.insert(5, "第五话".into());
            Ok(m)
        },
        123,
    );
    assert!(cols1.is_empty() && warn1.is_none());
    assert_eq!(
        out1[0].dst.file_name().unwrap().to_str().unwrap(),
        "物语系列 S01E01 - Part1 [黑仪重蟹 其之一].mkv"
    );
    assert_eq!(out1[1].dst.file_name().unwrap().to_str().unwrap(), "物语系列 S02E01.mkv");
    assert_eq!(out1[2].dst.file_name().unwrap().to_str().unwrap(), "物语系列 S00E05.5.mkv");
    assert_eq!(
        out1[3].dst.file_name().unwrap().to_str().unwrap(),
        "物语系列 S02E02 - 2160p HDR.mkv"
    );

    let (out2, cols2, warn2) = attach_season_names(
        out1,
        |_tid| {
            let mut m = HashMap::new();
            m.insert(1, "化物语".into());
            m.insert(2, "第 2 季".into());
            Ok(m)
        },
        123,
    );
    assert!(cols2.is_empty() && warn2.is_none());
    assert_eq!(
        out2[0].dst.parent().unwrap().file_name().unwrap().to_str().unwrap(),
        "Season 01（化物语）"
    );
    assert_eq!(
        out2[1].dst.parent().unwrap().file_name().unwrap().to_str().unwrap(),
        "Season 02"
    );
}

#[test]
fn test_season_override_overrides_filename_s01() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_season_override_{}", stamp));
    let src_dir = root.join("数码宝贝大冒险02 (2000)");
    let s02_dir = src_dir.join("Season 02");
    fs::create_dir_all(&s02_dir).unwrap();
    let sample = s02_dir.join("数码宝贝大冒险02 S01E46.mkv");
    fs::write(&sample, b"").unwrap();

    let (items_auto, cols_auto) = build_multi_folder_items(
        std::slice::from_ref(&src_dir),
        &root,
        "数码宝贝 (1999)",
        MediaType::Tv,
        false,
        None,
        None,
        true,
        &[],
    );
    assert!(cols_auto.is_empty());
    assert!(items_auto[0].dst.to_string_lossy().contains("Season 01"));

    let (items_forced, cols_forced) = build_multi_folder_items(
        std::slice::from_ref(&src_dir),
        &root,
        "数码宝贝 (1999)",
        MediaType::Tv,
        false,
        None,
        Some(2),
        true,
        &[],
    );
    assert!(cols_forced.is_empty());
    let dst_str = items_forced[0].dst.to_string_lossy().replace('\\', "/");
    assert!(dst_str.ends_with("数码宝贝 (1999)/Season 02/数码宝贝 S02E46.mkv"), "got {}", dst_str);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_mixed_src_dirs_and_src_files_and_id_tags_and_versions() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_mixed_{}", stamp));
    let s01_dir = root.join("Show S01");
    let scans_dir = s01_dir.join("Scans");
    let extras = root.join("Extras");
    fs::create_dir_all(&scans_dir).unwrap();

    // S01E01 has TWO video versions -> preserves version tags; S02E01 has ONE video + un-tagged subtitle -> strips version tag so subtitle pairs cleanly
    let f1_hd = s01_dir.join("Show.S01E01.1080p.mkv");
    let f1_uhd = s01_dir.join("Show.S01E01.2160p.HDR.mkv");
    let f2_uhd = root.join("Show.S02E01.2160p.DoVi.mkv");
    let f2_sub = root.join("Show.S02E01.chs.ass");
    let nfo = s01_dir.join("tvshow.nfo");
    let scan_img = scans_dir.join("01.jpg");
    for f in [&f1_hd, &f1_uhd, &f2_uhd, &f2_sub, &nfo, &scan_img] {
        fs::write(f, b"").unwrap();
    }

    let plan = FolderPlan {
        src_dir: s01_dir.clone(),
        src_dirs: vec![s01_dir.clone()],
        src_files: vec![f2_uhd.clone(), f2_sub.clone()],
        target_parent_dir: root.clone(),
        folder_name: "Show".into(),
        query: "Show".into(),
        year_hint: Some("2024".into()),
        media_type: MediaType::Tv,
        display_title: "Show (2024)".into(),
        tmdb_id: 98765,
        season_override: None,
        folder_season_overrides: BTreeMap::new(),
        items: Vec::new(),
        collisions: Vec::new(),
        status: PlanStatus::default(),
        executed: false,
    };

    let (items, cols) = build_plan_items_with_opts(
        &plan,
        &BuildPlanOptions {
            archive_extras: true,
            extras_root_dir: Some(&extras),
            apply_continuous_offset: false,
            custom_extra_dirs: &[],
            id_tag_mode: TmdbIdTagMode::Emby,
            keep_version_tag: true,
            ignore_metadata_files: true,
        },
    );
    assert!(cols.is_empty(), "collisions: {:?}", cols);
    let paths: Vec<String> = items
        .iter()
        .map(|i| i.dst.to_string_lossy().replace('\\', "/"))
        .collect();
    assert!(
        paths.iter().any(|p| p.ends_with("Show (2024) [tmdbid=98765]/Season 01/Show S01E01 - 1080p.mkv")),
        "{:?}",
        paths
    );
    assert!(
        paths.iter().any(|p| p.ends_with("Show (2024) [tmdbid=98765]/Season 01/Show S01E01 - 2160p HDR.mkv")),
        "{:?}",
        paths
    );
    // Single-version S02E01 omits version tag so video and un-tagged subtitle stay paired
    assert!(
        paths.iter().any(|p| p.ends_with("Show (2024) [tmdbid=98765]/Season 02/Show S02E01.mkv")),
        "{:?}",
        paths
    );
    assert!(
        paths.iter().any(|p| p.ends_with("Show (2024) [tmdbid=98765]/Season 02/Show S02E01.chs.ass")),
        "{:?}",
        paths
    );
    // tvshow.nfo migrates cleanly with renamed show folder (not archived into Extras/), while Scans/01.jpg still archives
    assert!(
        items
            .iter()
            .any(|i| i.kind == ItemKind::Metadata && i.dst.to_string_lossy().replace('\\', "/").ends_with("Show (2024) [tmdbid=98765]/tvshow.nfo")),
        "{:?}",
        items
    );
    assert!(
        !items
            .iter()
            .any(|i| i.kind == ItemKind::Extra && i.dst.to_string_lossy().ends_with("tvshow.nfo")),
        "{:?}",
        items
    );
    assert!(paths.iter().any(|p| p.ends_with("Scans/01.jpg")), "{:?}", paths);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_rename_history_load_and_pop() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let hp = std::env::temp_dir().join(format!("tmdb_hist_{}.jsonl", stamp));
    append_rename_history(&hp, &[(PathBuf::from("a"), PathBuf::from("b"))]);
    append_rename_history(&hp, &[(PathBuf::from("c"), PathBuf::from("d"))]);

    let (ts, last) = load_last_rename_batch(&hp).unwrap().unwrap();
    assert!(ts > 0);
    assert_eq!(last, vec![(PathBuf::from("c"), PathBuf::from("d"))]);

    pop_last_rename_batch(&hp).unwrap();
    let (_, prev) = load_last_rename_batch(&hp).unwrap().unwrap();
    assert_eq!(prev, vec![(PathBuf::from("a"), PathBuf::from("b"))]);

    pop_last_rename_batch(&hp).unwrap();
    assert!(load_last_rename_batch(&hp).unwrap().is_none());
    let _ = fs::remove_file(&hp);
}

#[test]
fn test_reconcile_continuous_and_seasonal_offsets() {
    let items = vec![
        RenameItem {
            src: PathBuf::from("01.mkv"),
            dst: PathBuf::from("/tmp/航海王 (1999)/Season 01/航海王 S01E01.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("61.mkv"),
            dst: PathBuf::from("/tmp/航海王 (1999)/Season 01/航海王 S01E61.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("62.mkv"),
            dst: PathBuf::from("/tmp/航海王 (1999)/Season 02/航海王 S02E62.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("892.mkv"),
            dst: PathBuf::from("/tmp/航海王 (1999)/Season 20/航海王 S20E892.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("1073.5.mkv"),
            dst: PathBuf::from("/tmp/航海王 (1999)/Season 20/航海王 S20E1073.5.mkv"),
            kind: ItemKind::Main,
        },
    ];

    let seasons_map = |_tid| {
        let mut m = HashMap::new();
        m.insert(1, "第1季 东海篇".to_string());
        m.insert(2, "第2季 伟大航路突入篇".to_string());
        m.insert(20, "第20季 世界会议篇".to_string());
        m.insert(21, "第21季 和之国篇".to_string());
        Ok(m)
    };
    let ep_fetcher = |_tid, s| {
        let mut m = HashMap::new();
        match s {
            1 => {
                m.insert(1, "我是路飞！".into());
                m.insert(61, "愤怒的结局！".into());
            }
            2 => {
                m.insert(62, "第一道障碍？".into());
            }
            20 => {
                m.insert(878, "世界震惊".into());
            }
            21 => {
                m.insert(892, "和之国".into());
                m.insert(1073, "无路可逃！".into());
            }
            _ => {}
        }
        Ok(m)
    };

    let (rec, cols, warn) = reconcile_tv_episodes(items, seasons_map, ep_fetcher, 37854);
    assert!(cols.is_empty() && warn.is_none());
    let (titled, cols2, _) = attach_episode_titles(rec, ep_fetcher, 37854);
    assert!(cols2.is_empty());

    let paths: Vec<String> = titled
        .iter()
        .map(|x| x.dst.to_string_lossy().replace('\\', "/"))
        .collect();
    assert!(paths.iter().any(|p| p.ends_with("Season 02/航海王 S02E62 [第一道障碍？].mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 21/航海王 S21E892 [和之国].mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 21/航海王 S21E1073.5.mkv")), "{:?}", paths);

    let s_items = vec![
        RenameItem {
            src: PathBuf::from("12.mkv"),
            dst: PathBuf::from("/tmp/Show (2020)/Season 01/Show S01E12.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("13.mkv"),
            dst: PathBuf::from("/tmp/Show (2020)/Season 02/Show S02E13.mkv"),
            kind: ItemKind::Main,
        },
    ];
    let (s_rec, _, _) = reconcile_tv_episodes(
        s_items,
        |_| Ok(HashMap::from([(1, "第1季".into()), (2, "第2季".into())])),
        |_, s| {
            if s == 1 {
                Ok(HashMap::from([(1, "Ep1".into()), (12, "Ep12".into())]))
            } else {
                Ok(HashMap::from([(1, "S2Ep1".into()), (2, "S2Ep2".into())]))
            }
        },
        999,
    );
    assert!(s_rec.iter().any(|x| x.dst.to_string_lossy().ends_with("Show S02E01.mkv")));
}

#[test]
fn test_decimal_ep_preserves_explicit_season() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_dec_{}", stamp));
    let s20 = root.join("海贼王 (1999)").join("Season 20");
    fs::create_dir_all(&s20).unwrap();
    fs::write(s20.join("海贼王 S20E1073.5.mkv"), b"").unwrap();
    let (items, _) = build_multi_folder_items(
        std::slice::from_ref(&root.join("海贼王 (1999)")),
        &root,
        "航海王 (1999)",
        MediaType::Tv,
        false,
        None,
        None,
        false,
        &[],
    );
    let dst = items[0].dst.to_string_lossy().replace('\\', "/");
    assert!(dst.ends_with("Season 20/航海王 S20E1073.5.mkv"), "got {}", dst);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_flat_absolute_pack_splits_into_tmdb_seasons_like_gintama() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_gintama_{}", stamp));
    let src = root.join("银魂");
    fs::create_dir_all(&src).unwrap();
    for name in [
        "[Anime Time] Gintama - 001-002.mkv",
        "[Anime Time] Gintama - 003.mkv",
        "[Anime Time] Gintama - 050.mkv",
        "[Anime Time] Gintama - 100.mkv",
    ] {
        fs::write(src.join(name), b"").unwrap();
    }

    let (items, cols) = build_multi_folder_items(
        std::slice::from_ref(&src),
        &root,
        "银魂 (2006)",
        MediaType::Tv,
        false,
        None,
        None,
        false,
        &[],
    );
    assert!(cols.is_empty());

    let seasons_fn = |_tid| {
        Ok(HashMap::from([
            (1, "其之壹".into()),
            (2, "其之贰".into()),
            (3, "其之叁".into()),
        ]))
    };
    let ep_fn = |_tid, s| match s {
        1 => Ok((1..=49).map(|i| (i, format!("S1E{}", i))).collect()),
        2 => Ok((1..=50).map(|i| (i, format!("S2E{}", i))).collect()),
        3 => Ok((1..=51).map(|i| (i, format!("S3E{}", i))).collect()),
        _ => Ok(HashMap::new()),
    };

    let (rec, cols2, warn) = reconcile_tv_episodes(items, seasons_fn, ep_fn, 57041);
    assert!(cols2.is_empty() && warn.is_none());
    let (titled, cols3, _) = attach_episode_titles(rec, ep_fn, 57041);
    assert!(cols3.is_empty());

    let paths: Vec<String> = titled
        .iter()
        .map(|x| x.dst.to_string_lossy().replace('\\', "/"))
        .collect();
    assert!(paths.iter().any(|p| p.ends_with("Season 01/银魂 S01E01-E02 [S1E1].mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 01/银魂 S01E03 [S1E3].mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 02/银魂 S02E01 [S2E1].mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 03/银魂 S03E01 [S3E1].mkv")), "{:?}", paths);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_reconcile_seasonal_offset_with_missing_episode() {
    let items = vec![
        RenameItem {
            src: PathBuf::from("12.mkv"),
            dst: PathBuf::from("/tmp/Show (2020)/Season 01/Show S01E12.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("14.mkv"),
            dst: PathBuf::from("/tmp/Show (2020)/Season 02/Show S02E14.mkv"),
            kind: ItemKind::Main,
        },
    ];
    let (rec, cols, _) = reconcile_tv_episodes(
        items,
        |_| Ok(HashMap::from([(1, "第1季".into()), (2, "第2季".into())])),
        |_, s| {
            if s == 1 {
                Ok((1..=12).map(|i| (i, format!("Ep{}", i))).collect())
            } else {
                Ok((1..=12).map(|i| (i, format!("S2Ep{}", i))).collect())
            }
        },
        888,
    );
    assert!(cols.is_empty());
    assert!(
        rec.iter().any(|x| x.dst.to_string_lossy().ends_with("Show S02E02.mkv")),
        "{:?}",
        rec.iter().map(|x| &x.dst).collect::<Vec<_>>()
    );
}

#[test]
fn test_komi_split_cours_merge_into_tmdb_s01() {
    let items = vec![
        RenameItem {
            src: PathBuf::from("01.mkv"),
            dst: PathBuf::from("/tmp/古见同学有交流障碍症 (2021)/Season 01/古见同学有交流障碍症 S01E01.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("12.mkv"),
            dst: PathBuf::from("/tmp/古见同学有交流障碍症 (2021)/Season 01/古见同学有交流障碍症 S01E12.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("13.mkv"),
            dst: PathBuf::from("/tmp/古见同学有交流障碍症 (2021)/Season 02/古见同学有交流障碍症 S02E13.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("24.mkv"),
            dst: PathBuf::from("/tmp/古见同学有交流障碍症 (2021)/Season 02/古见同学有交流障碍症 S02E24.mkv"),
            kind: ItemKind::Main,
        },
    ];
    let (rec, cols, warn) = reconcile_tv_episodes(
        items,
        |_| Ok(HashMap::from([(1, "古见同学有交流障碍症".into())])),
        |_, s| {
            if s == 1 {
                Ok((1..=24).map(|i| (i, format!("交流{:02}", i))).collect())
            } else {
                Ok(HashMap::new())
            }
        },
        123876,
    );
    assert!(cols.is_empty() && warn.is_none());
    let paths: Vec<String> = rec.iter().map(|x| x.dst.to_string_lossy().replace('\\', "/")).collect();
    assert!(paths.iter().any(|p| p.ends_with("Season 01/古见同学有交流障碍症 S01E13.mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 01/古见同学有交流障碍症 S01E24.mkv")), "{:?}", paths);
}

#[test]
fn test_saki_achiga_overflow_and_bijective_merge() {
    let items = vec![
        RenameItem {
            src: PathBuf::from("01.mkv"),
            dst: PathBuf::from("/tmp/阿知贺篇 (2012)/Season 01/阿知贺篇 S01E01.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("13.mkv"),
            dst: PathBuf::from("/tmp/阿知贺篇 (2012)/Season 01/阿知贺篇 S01E13.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: PathBuf::from("16.mkv"),
            dst: PathBuf::from("/tmp/阿知贺篇 (2012)/Season 01/阿知贺篇 S01E16.mkv"),
            kind: ItemKind::Main,
        },
    ];
    let (rec, cols, _) = reconcile_tv_episodes(
        items,
        |_| Ok(HashMap::from([(0, "特别篇".into()), (1, "阿知贺篇".into())])),
        |_, s| {
            if s == 1 {
                Ok((1..=12).map(|i| (i, format!("第{}局", i))).collect())
            } else {
                Ok(HashMap::from([
                    (1, "第13局 混战".into()),
                    (2, "第14局 憧憬".into()),
                    (3, "第15局 激化".into()),
                    (4, "第16局 轨迹".into()),
                ]))
            }
        },
        69038,
    );
    assert!(cols.is_empty());
    let paths: Vec<String> = rec.iter().map(|x| x.dst.to_string_lossy().replace('\\', "/")).collect();
    assert!(paths.iter().any(|p| p.ends_with("Season 00/阿知贺篇 S00E01.mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 00/阿知贺篇 S00E04.mkv")), "{:?}", paths);

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_saki_{}", stamp));
    let d1 = root.join("Saki");
    let d2 = root.join("Saki Zenkoku Hen");
    fs::create_dir_all(&d1).unwrap();
    fs::create_dir_all(&d2).unwrap();
    for i in 1..=25 {
        fs::write(d1.join(format!("Saki [{:02}].mkv", i)), b"").unwrap();
    }
    for i in 1..=13 {
        fs::write(d2.join(format!("Zenkoku [{:02}].mkv", i)), b"").unwrap();
    }
    let counts = BTreeMap::from([(1, 25usize), (2, 13usize)]);
    let inferred = infer_merged_folder_seasons(&[d1.clone(), d2.clone()], &counts, &[]).unwrap();
    assert_eq!(inferred.get(&path_key(&d1)), Some(&Some(1)));
    assert_eq!(inferred.get(&path_key(&d2)), Some(&Some(2)));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_clean_file_group_query_groups_multi_works() {
    let (q1, _, _) = clean_file_group_query("[Anime Time] Gintama Special - The Semi-Final - 01.mkv");
    let (q2, _, _) = clean_file_group_query("[Anime Time] Gintama Special - The Semi-Final - 02.chs.ass");
    let (qm, _, gm) = clean_file_group_query("[Anime Time] Gekijouban Gintama - Shinyaku Benizakura Hen.mkv");
    assert_eq!(q1, "Gintama Special - The Semi-Final");
    assert_eq!(q1, q2);
    assert_eq!(qm, "Gekijouban Gintama - Shinyaku Benizakura Hen");
    assert_eq!(gm, MediaTypePref::Movie);
}

#[test]
fn test_dir_looks_like_tv_cases() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_tv_hint_{}", stamp));
    let tv_seasons = root.join("SeriesA").join("Season 01");
    let movie_dir = root.join("MovieA");
    fs::create_dir_all(&tv_seasons).unwrap();
    fs::create_dir_all(&movie_dir).unwrap();
    fs::write(tv_seasons.join("ep01.mkv"), b"").unwrap();
    fs::write(movie_dir.join("MovieA.2020.1080p.mkv"), b"").unwrap();

    assert!(dir_looks_like_tv(&root.join("SeriesA")));
    assert!(!dir_looks_like_tv(&movie_dir));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_sequel_queries_and_scoring() {
    let bases = build_sequel_base_names(&["地球脉动 (2006)", "Planet Earth"]);
    assert_eq!(bases, vec!["地球脉动".to_string(), "Planet Earth".to_string()]);

    let qs2 = build_sequel_search_queries(&bases, 2);
    assert!(qs2.contains(&"地球脉动 II".to_string()));
    assert!(qs2.contains(&"地球脉动2".to_string()));
    assert!(qs2.contains(&"地球脉动第二季".to_string()));
    assert!(qs2.contains(&"Planet Earth II".to_string()));

    let pe2 = TMDBMatch {
        tmdb_id: 68595,
        media_type: MediaType::Tv,
        title: "地球脉动 II".into(),
        original_title: "Planet Earth II".into(),
        year: "2016".into(),
        overview: String::new(),
    };
    let pe3 = TMDBMatch {
        tmdb_id: 116156,
        media_type: MediaType::Tv,
        title: "地球脉动 III".into(),
        original_title: "Planet Earth III".into(),
        year: "2023".into(),
        overview: String::new(),
    };
    let s1_pe2: HashMap<i32, String> = (1..=6).map(|i| (i, format!("Ep{}", i))).collect();
    let s1_pe3: HashMap<i32, String> = (1..=8).map(|i| (i, format!("Ep{}", i))).collect();

    let local_s2: Vec<i32> = (1..=6).collect();
    let local_s2_with_extra: Vec<i32> = (1..=7).collect();
    let local_s3: Vec<i32> = (1..=8).collect();

    assert!(score_sequel_candidate(&pe2, &s1_pe2, &bases, 2, &local_s2, Some(2006)).is_some());
    // Tolerates 1 uncatalogued recap/special episode (6/7 >= 85%)
    assert!(score_sequel_candidate(&pe2, &s1_pe2, &bases, 2, &local_s2_with_extra, Some(2006)).is_some());
    assert!(score_sequel_candidate(&pe3, &s1_pe3, &bases, 2, &local_s2, Some(2006)).is_none());

    assert!(score_sequel_candidate(&pe3, &s1_pe3, &bases, 3, &local_s3, Some(2016)).is_some());
    assert!(score_sequel_candidate(&pe2, &s1_pe2, &bases, 3, &local_s3, Some(2016)).is_none());

    let bp_bases = build_sequel_base_names(&["蓝色星球 (2001)", "The Blue Planet"]);
    assert!(bp_bases.contains(&"Blue Planet".to_string()));
    let bp2 = TMDBMatch {
        tmdb_id: 74313,
        media_type: MediaType::Tv,
        title: "蓝色星球2".into(),
        original_title: "Blue Planet II".into(),
        year: "2017".into(),
        overview: String::new(),
    };
    let s1_bp2: HashMap<i32, String> = (1..=7).map(|i| (i, format!("Ep{}", i))).collect();
    assert!(score_sequel_candidate(&bp2, &s1_bp2, &bp_bases, 2, &(1..=7).collect::<Vec<_>>(), Some(2001)).is_some());
}

#[test]
fn test_prune_empty_undo_dirs_nested_extras_and_movie() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_undo_prune_{}", stamp));
    let media_dir = root.join("Media");
    let extras_dir = root.join("Extras");

    let movie_orig = media_dir.join("MyMovie.2024.mkv");
    let movie_dst_dir = media_dir.join("MyMovie (2024)");
    let movie_dst = movie_dst_dir.join("MyMovie (2024).mkv");

    let extra_orig_dir = media_dir.join("OldShow").join("CDs").join("Booklet");
    let extra_orig = extra_orig_dir.join("01.jpg");
    let extra_dst_dir = extras_dir.join("Show (2024)").join("CDs").join("Booklet");
    let extra_dst = extra_dst_dir.join("01.jpg");

    fs::create_dir_all(&movie_dst_dir).unwrap();
    fs::create_dir_all(&extra_dst_dir).unwrap();
    fs::create_dir_all(&extra_orig_dir).unwrap();
    // Simulate files already moved back to orig_src during undo (dst folders are now empty)
    fs::write(&movie_orig, b"").unwrap();
    fs::write(&extra_orig, b"").unwrap();

    let moves = vec![(movie_orig, movie_dst), (extra_orig, extra_dst)];
    let removed = prune_empty_undo_dirs(&moves, &[media_dir.as_path(), extras_dir.as_path()]);
    assert!(!movie_dst_dir.exists());
    assert!(!extras_dir.join("Show (2024)").exists());
    // Stop roots themselves remain intact
    assert!(media_dir.exists());
    assert!(extras_dir.exists());
    assert!(removed.len() >= 4, "{:?}", removed);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_batch1_episode_and_season_edge_cases() {
    // Long-running anime resolution collisions when explicitly delimited as episode
    assert_eq!(extract_episode("One Piece - 1080 [1080p].mkv").as_deref(), Some("1080"));
    assert_eq!(extract_episode("Naruto - 720.mkv").as_deref(), Some("720"));
    assert_eq!(extract_episode("Conan - 480 [WEBRip].mp4").as_deref(), Some("480"));
    assert_eq!(extract_episode("One Piece S01E1080.mkv").as_deref(), Some("1080"));
    assert_eq!(extract_episode("海贼王 第1080集.mkv").as_deref(), Some("1080"));
    assert_eq!(extract_episode("One Piece 1071.mkv").as_deref(), Some("1071"));
    assert_eq!(extract_episode("One Piece 1071 [1080p].mkv").as_deref(), Some("1071"));

    // Resolution tags themselves remain rejected as episode numbers
    assert_eq!(extract_episode("Movie [1080].mkv"), None);
    assert_eq!(extract_episode("Movie 1080p.mkv"), None);

    // Additional episode and season formats
    assert_eq!(extract_episode("Show 1x05.mkv").as_deref(), Some("05"));
    assert_eq!(extract_episode("Show Episode 5 [1080p].mkv").as_deref(), Some("5"));
    assert_eq!(extract_episode("动画 第五集.mkv").as_deref(), Some("5"));
    assert_eq!(extract_episode("动画 第5回.mkv").as_deref(), Some("5"));
    assert_eq!(extract_episode("Show - SP01.mkv").as_deref(), Some("01"));
    assert_eq!(extract_episode("Show OVA1.mkv").as_deref(), Some("1"));

    assert_eq!(detect_season_in_text("第2期"), Some(2));
    assert_eq!(detect_season_in_text("进击的巨人 二期"), Some(2));
    assert_eq!(detect_season_in_text("Second Season"), Some(2));
    assert_eq!(detect_season_in_text("第十三季"), Some(13));
    assert_eq!(detect_season_in_text("二十五期"), Some(25));
    assert_eq!(detect_season_in_text("第25期"), Some(25));

    // S02 E05 with space and 1x05 season detection
    assert_eq!(detect_season(&["Show S02 E05.mkv".into()], "Show S02 E05.mkv", ""), 2);
    assert!(has_explicit_sxe_season("Show S02 E05.mkv"));
    assert_eq!(detect_season(&["Show 2x05.mkv".into()], "Show 2x05.mkv", ""), 2);
    assert!(has_explicit_sxe_season("Show 2x05.mkv"));

    // Nearest parent wins: Season 01/OVA/ep.mkv -> Season 00; flat SP01/OVA1 -> Season 00
    assert_eq!(
        detect_season(&["Season 01".into(), "OVA".into(), "ep.mkv".into()], "ep.mkv", "Show"),
        0
    );
    assert_eq!(detect_season(&["Show - SP01.mkv".into()], "Show - SP01.mkv", "Show"), 0);
    assert_eq!(detect_season(&["Show OVA1.mkv".into()], "Show OVA1.mkv", "Show"), 0);
}

#[test]
fn test_batch1_query_cleaning_and_dir_detection() {
    let (q, _, _) = clean_query_name("[SubGroup][Sword Art Online][01-24][1080p][JPSC]");
    assert_eq!(q, "Sword Art Online");

    let (q, yr, _) = clean_query_name("Wonder Woman 1984 (2020) 1080p BluRay");
    assert_eq!(q, "Wonder Woman 1984");
    assert_eq!(yr.as_deref(), Some("2020"));

    let (q, yr, _) = clean_query_name("Wonder.Woman.1984.2020.1080p.BluRay");
    assert_eq!(q, "Wonder Woman 1984");
    assert_eq!(yr.as_deref(), Some("2020"));

    let (q, yr, _) = clean_query_name("Magnum Opus (2024)");
    assert_eq!(q, "Magnum Opus");
    assert_eq!(yr.as_deref(), Some("2024"));

    let (q, yr, g) = clean_file_group_query("WALL-E.2008.1080p.BluRay.x264.mkv");
    assert_eq!(q, "WALL-E");
    assert_eq!(yr.as_deref(), Some("2008"));
    assert_eq!(g, MediaTypePref::Movie);

    let (q, _, _) = clean_query_name("进击的巨人第三季");
    assert_eq!(q, "进击的巨人");

    let (q, _, _) = clean_query_name("霸王别姬4K修复版");
    assert_eq!(q, "霸王别姬");

    // Movie BD directory containing SPs/ extras folder without episodic files is still a Movie
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_bd_sps_{}", stamp));
    fs::create_dir_all(root.join("SPs")).unwrap();
    fs::write(root.join("Movie.2020.1080p.BluRay.mkv"), b"").unwrap();
    fs::write(root.join("SPs").join("Making Of.mkv"), b"").unwrap();
    assert!(!dir_looks_like_tv(&root));
    assert!(dir_looks_like_single_movie(&root, "Movie (2020)"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_batch1_single_movie_part2_and_metadata_sync() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_batch1_meta_{}", stamp));
    let movie_dir = root.join("Deathly Hallows Part 2");
    fs::create_dir_all(&movie_dir).unwrap();
    fs::write(
        movie_dir.join("Harry Potter and the Deathly Hallows Part 2.mkv"),
        b"",
    )
    .unwrap();

    let mut m_plan = FolderPlan {
        src_dir: movie_dir.clone(),
        src_dirs: vec![movie_dir.clone()],
        src_files: Vec::new(),
        target_parent_dir: root.clone(),
        folder_name: "Deathly Hallows Part 2".into(),
        query: "Harry Potter".into(),
        year_hint: Some("2011".into()),
        media_type: MediaType::Movie,
        display_title: "Harry Potter and the Deathly Hallows Part 2 (2011)".into(),
        tmdb_id: 12445,
        season_override: None,
        folder_season_overrides: BTreeMap::new(),
        items: Vec::new(),
        collisions: Vec::new(),
        status: PlanStatus::Ready,
        executed: false,
    };
    let (m_items, m_cols) = build_plan_items_with_opts(&m_plan, &BuildPlanOptions::default());
    assert!(m_cols.is_empty());
    assert_eq!(m_items.len(), 1);
    let m_dst_name = m_items[0].dst.file_name().unwrap().to_str().unwrap();
    assert!(!m_dst_name.contains("-part2"), "unexpected part suffix: {}", m_dst_name);

    // Episode metadata (.nfo + -thumb.jpg) follows video rename and episode title attachment
    let tv_dir = root.join("ShowRaw");
    fs::create_dir_all(&tv_dir).unwrap();
    fs::write(tv_dir.join("Show - 01.mkv"), b"").unwrap();
    fs::write(tv_dir.join("Show - 01.nfo"), b"").unwrap();
    fs::write(tv_dir.join("Show - 01-thumb.jpg"), b"").unwrap();
    fs::write(tv_dir.join("tvshow.nfo"), b"").unwrap();

    m_plan.src_dir = tv_dir.clone();
    m_plan.src_dirs = vec![tv_dir.clone()];
    m_plan.folder_name = "ShowRaw".into();
    m_plan.media_type = MediaType::Tv;
    m_plan.tmdb_id = 999;
    m_plan.display_title = "Show (2024)".into();

    let opts = BuildPlanOptions {
        ignore_metadata_files: true,
        ..BuildPlanOptions::default()
    };
    let (tv_items, _) = build_plan_items_with_opts(&m_plan, &opts);
    assert!(tv_items.iter().any(|it| it.dst.ends_with("Show S01E01.nfo")));
    assert!(tv_items.iter().any(|it| it.dst.ends_with("Show S01E01-thumb.jpg")));

    let ep_map: HashMap<i32, String> = [(1, "First Flight".into()), (2, "".into())]
        .into_iter()
        .collect();
    let (mut tv_items, _, _) = attach_episode_titles(tv_items, |_, _| Ok(ep_map.clone()), 999);
    sync_episode_metadata_names(&mut tv_items);
    assert!(
        tv_items
            .iter()
            .any(|it| it.dst.ends_with("Show S01E01 [First Flight].nfo")),
        "{:?}",
        tv_items
    );
    assert!(
        tv_items
            .iter()
            .any(|it| it.dst.ends_with("Show S01E01 [First Flight]-thumb.jpg")),
        "{:?}",
        tv_items
    );
    assert!(
        tv_items.iter().any(|it| it.dst.ends_with("tvshow.nfo")),
        "{:?}",
        tv_items
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_batch1_empty_tmdb_episode_names_preserved_in_reconcile() {
    let items = (1..=5)
        .map(|ep| RenameItem {
            src: PathBuf::from(format!("src/ep{:02}.mkv", ep)),
            dst: PathBuf::from(format!("dst/Show (2024)/Season 01/Show S01E{:02}.mkv", ep)),
            kind: ItemKind::Main,
        })
        .collect();
    let seasons: HashMap<i32, String> = [(1, "Season 1".into()), (2, "Season 2".into())]
        .into_iter()
        .collect();
    // Episode 2 has an empty name "" on TMDB, which must remain in the season episode map (count = 3)
    let s1_eps: HashMap<i32, String> = [(1, "One".into()), (2, "".into()), (3, "Three".into())]
        .into_iter()
        .collect();
    let s2_eps: HashMap<i32, String> = [(1, "Four".into()), (2, "".into())].into_iter().collect();

    let (reconciled, cols, _) = reconcile_tv_episodes(
        items,
        |_| Ok(seasons.clone()),
        |_, s| match s {
            1 => Ok(s1_eps.clone()),
            2 => Ok(s2_eps.clone()),
            _ => Ok(HashMap::new()),
        },
        12345,
    );
    assert!(cols.is_empty(), "{:?}", cols);
    assert!(reconciled.iter().any(|it| it.dst.ends_with("Show S01E02.mkv")));
    assert!(reconciled.iter().any(|it| it.dst.ends_with("Show S02E01.mkv")));
    assert!(reconciled.iter().any(|it| it.dst.ends_with("Show S02E02.mkv")));

    let (titled, cols2, _) = attach_episode_titles(
        reconciled,
        |_, s| match s {
            1 => Ok(s1_eps.clone()),
            2 => Ok(s2_eps.clone()),
            _ => Ok(HashMap::new()),
        },
        12345,
    );
    assert!(cols2.is_empty(), "{:?}", cols2);
    assert!(titled.iter().any(|it| it.dst.ends_with("Show S01E01 [One].mkv")));
    // Empty TMDB episode title does not corrupt filename
    assert!(titled.iter().any(|it| it.dst.ends_with("Show S01E02.mkv")));
    assert!(titled.iter().any(|it| it.dst.ends_with("Show S02E01 [Four].mkv")));
}

#[test]
fn test_batch2_tmdb_match_scoring_and_status_preservation() {
    use crate::tmdb_client::{score_and_rank_matches, MatchConfidence};

    // 1. Exact title + year reranks above popular sequel / mismatched hit
    let mut m1 = vec![
        TMDBMatch {
            tmdb_id: 2,
            media_type: MediaType::Movie,
            title: "黑客帝国：矩阵重启".into(),
            original_title: "The Matrix Resurrections".into(),
            year: "2021".into(),
            overview: String::new(),
        },
        TMDBMatch {
            tmdb_id: 1,
            media_type: MediaType::Movie,
            title: "黑客帝国".into(),
            original_title: "The Matrix".into(),
            year: "1999".into(),
            overview: String::new(),
        },
    ];
    let c1 = score_and_rank_matches(
        &mut m1,
        &["The Matrix".into()],
        Some("1999"),
        Some(MediaType::Movie),
    );
    assert_eq!(c1, MatchConfidence::High);
    assert_eq!(m1[0].tmdb_id, 1);

    // 2. Unrelated same-script result is flagged as Low confidence
    let mut m_wrong = vec![TMDBMatch {
        tmdb_id: 99,
        media_type: MediaType::Tv,
        title: "完全无关的电视剧".into(),
        original_title: "Something Else".into(),
        year: "2023".into(),
        overview: String::new(),
    }];
    let c_wrong = score_and_rank_matches(&mut m_wrong, &["进击的巨人".into()], None, Some(MediaType::Tv));
    assert_eq!(c_wrong, MatchConfidence::Low);

    // 3. Large year mismatch (Dune 2021 query falling back to 1984 movie) is Low confidence
    let mut m_yr = vec![TMDBMatch {
        tmdb_id: 841,
        media_type: MediaType::Movie,
        title: "沙丘".into(),
        original_title: "Dune".into(),
        year: "1984".into(),
        overview: String::new(),
    }];
    let c_yr = score_and_rank_matches(
        &mut m_yr,
        &["Dune Part Two".into()],
        Some("2024"),
        Some(MediaType::Movie),
    );
    assert_eq!(c_yr, MatchConfidence::Low);

    // 4. Cross-script TMDB alias match with matching year stays High confidence
    let mut m_anime = vec![TMDBMatch {
        tmdb_id: 209867,
        media_type: MediaType::Tv,
        title: "葬送的芙莉莲".into(),
        original_title: "葬送のフリーレン".into(),
        year: "2023".into(),
        overview: String::new(),
    }];
    let c_anime = score_and_rank_matches(
        &mut m_anime,
        &["Frieren Beyond Journeys End".into()],
        Some("2023"),
        Some(MediaType::Tv),
    );
    assert_eq!(c_anime, MatchConfidence::High);

    // 5. validate_all_plans preserves DoubtfulMatch when there are zero collisions
    let mut plans = vec![FolderPlan {
        src_dir: PathBuf::from("a"),
        src_dirs: vec![PathBuf::from("a")],
        src_files: Vec::new(),
        target_parent_dir: PathBuf::from("dst"),
        folder_name: "a".into(),
        query: "a".into(),
        year_hint: None,
        media_type: MediaType::Tv,
        display_title: "X (2020)".into(),
        tmdb_id: 10,
        season_override: None,
        folder_season_overrides: BTreeMap::new(),
        items: vec![RenameItem {
            src: PathBuf::from("a/ep01.mkv"),
            dst: PathBuf::from("dst/X (2020)/Season 01/X S01E01.mkv"),
            kind: ItemKind::Main,
        }],
        collisions: Vec::new(),
        status: PlanStatus::DoubtfulMatch,
        executed: false,
    }];
    validate_all_plans(&mut plans, false);
    assert_eq!(plans[0].status, PlanStatus::DoubtfulMatch);
}

#[test]
fn test_batch1_chained_and_cyclic_moves() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_chain_swap_{}", stamp));
    fs::create_dir_all(&root).unwrap();

    // Chain: A -> B, B -> C (even when listed A->B first!)
    let a = root.join("a.mkv");
    let b = root.join("b.mkv");
    let c = root.join("c.mkv");
    fs::write(&a, b"content_a").unwrap();
    fs::write(&b, b"content_b").unwrap();

    let res = execute_chained_moves(&[(a.clone(), b.clone()), (b.clone(), c.clone())], |_, _| {});
    assert_eq!(res, vec![Ok(true), Ok(true)]);
    assert!(!a.exists());
    assert_eq!(fs::read(&b).unwrap(), b"content_a");
    assert_eq!(fs::read(&c).unwrap(), b"content_b");

    // 2-cycle swap: X <-> Y
    let x = root.join("x.mkv");
    let y = root.join("y.mkv");
    fs::write(&x, b"content_x").unwrap();
    fs::write(&y, b"content_y").unwrap();
    let res_swap = execute_chained_moves(&[(x.clone(), y.clone()), (y.clone(), x.clone())], |_, _| {});
    assert_eq!(res_swap, vec![Ok(true), Ok(true)]);
    assert_eq!(fs::read(&x).unwrap(), b"content_y");
    assert_eq!(fs::read(&y).unwrap(), b"content_x");

    let _ = fs::remove_dir_all(&root);
}
