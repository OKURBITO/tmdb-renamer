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
        ..TMDBMatch::default()
    };
    let pe3 = TMDBMatch {
        tmdb_id: 116156,
        media_type: MediaType::Tv,
        title: "地球脉动 III".into(),
        original_title: "Planet Earth III".into(),
        year: "2023".into(),
        ..TMDBMatch::default()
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
        ..TMDBMatch::default()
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
            ..TMDBMatch::default()
        },
        TMDBMatch {
            tmdb_id: 1,
            media_type: MediaType::Movie,
            title: "黑客帝国".into(),
            original_title: "The Matrix".into(),
            year: "1999".into(),
            ..TMDBMatch::default()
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
        ..TMDBMatch::default()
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
        ..TMDBMatch::default()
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
        ..TMDBMatch::default()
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
fn test_sub_arc_folder_bleach_tybw_reconciles_to_target_season_and_renumbers() {
    use crate::tmdb_client::{SeasonMeta, TvMeta};

    // 1. Search candidate fallback includes parent show title ("死神") for "死神：千年血战篇"
    let (q, yr, _) = clean_query_name("死神：千年血战篇 (2022)");
    assert_eq!(q, "死神：千年血战篇");
    assert_eq!(yr.as_deref(), Some("2022"));
    let cands = build_search_query_candidates("死神：千年血战篇 (2022)", &q);
    assert!(cands.iter().any(|c| c == "死神"), "{:?}", cands);
    assert!(cands.iter().any(|c| c == "千年血战篇"), "{:?}", cands);

    // Build local items matching user's exact folder: S01(1..13) + S02(1..13) + S03(1..14)
    let make_local_items = || {
        let mut items = Vec::new();
        for (s, max_e) in [(1, 13), (2, 13), (3, 14)] {
            for e in 1..=max_e {
                items.push(RenameItem {
                    src: PathBuf::from(format!("src/Season {:02}/死神：千年血战篇 S{:02}E{:02}.mkv", s, s, e)),
                    dst: PathBuf::from(format!("dst/死神 (2004)/Season {:02}/死神 S{:02}E{:02}.mkv", s, s, e)),
                    kind: ItemKind::Main,
                });
            }
        }
        items
    };

    let meta = TvMeta {
        title: "死神".into(),
        original_title: "BLEACH".into(),
        year: "2004".into(),
        seasons: [(1, "第 1 季".into()), (2, "千年血战篇".into())]
            .into_iter()
            .collect(),
        season_details: [
            (
                1,
                SeasonMeta {
                    season_number: 1,
                    name: "第 1 季".into(),
                    year: "2004".into(),
                    episode_count: 366,
                },
            ),
            (
                2,
                SeasonMeta {
                    season_number: 2,
                    name: "千年血战篇".into(),
                    year: "2022".into(),
                    episode_count: 40,
                },
            ),
        ]
        .into_iter()
        .collect(),
    };
    let r_ctx = ReconcileContext {
        query: "死神：千年血战篇",
        folder_name: "死神：千年血战篇 (2022)",
        year_hint: Some("2022"),
        tv_meta: Some(&meta),
    };

    // Case A: TMDB Season 02 numbered E01..E40
    let s1_map: HashMap<i32, String> = (1..=366).map(|i| (i, format!("Orig{}", i))).collect();
    let s2_zero_based: HashMap<i32, String> = (1..=40).map(|i| (i, format!("TYBW{}", i))).collect();
    let (res_a, cols_a, _) = reconcile_tv_episodes_with_ctx(
        make_local_items(),
        |_| Ok(meta.seasons.clone()),
        |_, s| Ok(if s == 2 { s2_zero_based.clone() } else { s1_map.clone() }),
        30984,
        &r_ctx,
    );
    assert!(cols_a.is_empty(), "{:?}", cols_a);
    assert!(res_a.iter().any(|it| it.dst.ends_with("Season 02\\死神 S02E01.mkv") || it.dst.ends_with("Season 02/死神 S02E01.mkv")));
    assert!(res_a.iter().any(|it| it.dst.ends_with("Season 02\\死神 S02E14.mkv") || it.dst.ends_with("Season 02/死神 S02E14.mkv")));
    assert!(res_a.iter().any(|it| it.dst.ends_with("Season 02\\死神 S02E27.mkv") || it.dst.ends_with("Season 02/死神 S02E27.mkv")));
    assert!(res_a.iter().any(|it| it.dst.ends_with("Season 02\\死神 S02E40.mkv") || it.dst.ends_with("Season 02/死神 S02E40.mkv")));
    assert!(!res_a.iter().any(|it| it.dst.to_string_lossy().contains("Season 01")));
    assert!(!res_a.iter().any(|it| it.dst.to_string_lossy().contains("Season 03")));

    // Case B: TMDB Season 02 continuous numbered E367..E406
    let s2_abs: HashMap<i32, String> = (367..=406).map(|i| (i, format!("TYBW{}", i))).collect();
    let (res_b, cols_b, _) = reconcile_tv_episodes_with_ctx(
        make_local_items(),
        |_| Ok(meta.seasons.clone()),
        |_, s| Ok(if s == 2 { s2_abs.clone() } else { s1_map.clone() }),
        30984,
        &r_ctx,
    );
    assert!(cols_b.is_empty(), "{:?}", cols_b);
    assert!(res_b.iter().any(|it| it.dst.ends_with("Season 02\\死神 S02E367.mkv") || it.dst.ends_with("Season 02/死神 S02E367.mkv")));
    assert!(res_b.iter().any(|it| it.dst.ends_with("Season 02\\死神 S02E380.mkv") || it.dst.ends_with("Season 02/死神 S02E380.mkv")));
    assert!(res_b.iter().any(|it| it.dst.ends_with("Season 02\\死神 S02E393.mkv") || it.dst.ends_with("Season 02/死神 S02E393.mkv")));
    assert!(res_b.iter().any(|it| it.dst.ends_with("Season 02\\死神 S02E406.mkv") || it.dst.ends_with("Season 02/死神 S02E406.mkv")));
}

#[test]
fn test_phase1_explicit_ids_and_nfo_extraction() {
    let ids1 = extract_explicit_ids("盗梦空间 Inception (2010) [tmdbid=272]");
    assert_eq!(ids1.tmdb_id, Some(272));

    let ids2 = extract_explicit_ids("Show (2024) {tmdb-99887} tt1234567");
    assert_eq!(ids2.tmdb_id, Some(99887));
    assert_eq!(ids2.imdb_id.as_deref(), Some("tt1234567"));

    let nfo_tv = r#"<tvshow><title>Test</title><uniqueid type="tmdb" default="true">30984</uniqueid><uniqueid type="imdb">tt0434665</uniqueid></tvshow>"#;
    let parsed_tv = parse_nfo_ids(nfo_tv);
    assert_eq!(parsed_tv.tmdb_id, Some(30984));
    assert_eq!(parsed_tv.imdb_id.as_deref(), Some("tt0434665"));
    assert_eq!(parsed_tv.tmdb_type_hint, Some(MediaType::Tv));

    let nfo_mv = r#"<movie><tmdbid>157336</tmdbid><imdbid>tt0816692</imdbid></movie>"#;
    let parsed_mv = parse_nfo_ids(nfo_mv);
    assert_eq!(parsed_mv.tmdb_id, Some(157336));
    assert_eq!(parsed_mv.imdb_id.as_deref(), Some("tt0816692"));
    assert_eq!(parsed_mv.tmdb_type_hint, Some(MediaType::Movie));

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("tmdb_renamer_nfo_ids_{}", stamp));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("movie.nfo"), nfo_mv).unwrap();
    let from_dir = extract_explicit_ids_from_target(std::slice::from_ref(&dir), &[], "Random Folder");
    assert_eq!(from_dir.tmdb_id, Some(157336));
    assert_eq!(from_dir.tmdb_type_hint, Some(MediaType::Movie));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_phase1_category_routing_and_disc_protection_and_hardlink_undo() {
    use crate::config::{default_category_rules, TransferMode};
    use crate::planner::{resolve_category_subdir, PlanExecConfig};

    let rules = default_category_rules();
    let m_anime_jp = TMDBMatch {
        tmdb_id: 1,
        media_type: MediaType::Tv,
        genre_ids: vec![16, 18],
        origin_country: vec!["JP".into()],
        ..TMDBMatch::default()
    };
    assert_eq!(resolve_category_subdir(&m_anime_jp, &rules), Some("动漫/日漫"));

    let m_donghua = TMDBMatch {
        tmdb_id: 2,
        media_type: MediaType::Tv,
        genre_ids: vec![16],
        origin_country: vec!["CN".into()],
        ..TMDBMatch::default()
    };
    assert_eq!(resolve_category_subdir(&m_donghua, &rules), Some("动漫/国漫"));

    let m_zh_movie = TMDBMatch {
        tmdb_id: 3,
        media_type: MediaType::Movie,
        genre_ids: vec![28],
        original_language: "zh".into(),
        ..TMDBMatch::default()
    };
    assert_eq!(resolve_category_subdir(&m_zh_movie, &rules), Some("电影/华语电影"));

    let m_doc = TMDBMatch {
        tmdb_id: 4,
        media_type: MediaType::Tv,
        genre_ids: vec![99],
        origin_country: vec!["GB".into()],
        ..TMDBMatch::default()
    };
    assert_eq!(resolve_category_subdir(&m_doc, &rules), Some("纪录片"));

    let out_root = PathBuf::from("LibRoot");
    let cfg = PlanExecConfig {
        output_root_dir: Some(&out_root),
        enable_category_routing: true,
        category_rules: &rules,
        ..PlanExecConfig::default()
    };
    assert_eq!(
        cfg.resolve_target_parent(Path::new("OrigParent"), Some(&m_anime_jp)),
        out_root.join("动漫").join("日漫")
    );

    // Disc root (BDMV) whole-directory protection + Hardlink transfer + safe Undo
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_disc_hl_{}", stamp));
    let src_disc = root.join("Downloads").join("Inception.2010.BDMV");
    let stream_dir = src_disc.join("BDMV").join("STREAM");
    fs::create_dir_all(&stream_dir).unwrap();
    fs::write(src_disc.join("BDMV").join("index.bdmv"), b"idx").unwrap();
    fs::write(stream_dir.join("00001.m2ts"), b"stream_bytes").unwrap();

    assert!(is_disc_root(&src_disc));
    assert!(!dir_looks_like_tv(&src_disc));
    assert!(dir_looks_like_single_movie(&src_disc, "Inception.2010.BDMV"));

    let lib_dir = root.join("Library");
    let plan = FolderPlan {
        src_dir: src_disc.clone(),
        src_dirs: vec![src_disc.clone()],
        src_files: Vec::new(),
        target_parent_dir: lib_dir.clone(),
        folder_name: "Inception.2010.BDMV".into(),
        query: "Inception".into(),
        year_hint: Some("2010".into()),
        media_type: MediaType::Movie,
        display_title: "盗梦空间 (2010)".into(),
        tmdb_id: 27205,
        season_override: None,
        folder_season_overrides: BTreeMap::new(),
        items: Vec::new(),
        collisions: Vec::new(),
        status: PlanStatus::Ready,
        executed: false,
    };
    let (items, cols) = build_plan_items_with_opts(&plan, &BuildPlanOptions::default());
    assert!(cols.is_empty());
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].src, src_disc);
    assert_eq!(items[0].dst, lib_dir.join("盗梦空间 (2010)"));

    let moves = vec![(items[0].src.clone(), items[0].dst.clone())];
    let res = execute_chained_transfers(&moves, TransferMode::Hardlink, true, |_, _| {});
    assert_eq!(res, vec![Ok(true)]);
    assert!(lib_dir.join("盗梦空间 (2010)/BDMV/index.bdmv").is_file());
    assert_eq!(
        fs::read(lib_dir.join("盗梦空间 (2010)/BDMV/STREAM/00001.m2ts")).unwrap(),
        b"stream_bytes"
    );
    assert!(stream_dir.join("00001.m2ts").is_file());

    let hist = root.join("history.jsonl");
    append_transfer_history(&hist, &moves, TransferMode::Hardlink);
    let (_, loaded_mode, loaded_moves) = load_last_transfer_batch(&hist).unwrap().unwrap();
    assert_eq!(loaded_mode, TransferMode::Hardlink);
    assert_eq!(loaded_moves, moves);

    // Undo in Hardlink mode removes target copy while preserving original seeding disc
    assert_eq!(
        undo_transferred_target(&moves[0].0, &moves[0].1),
        Ok(true)
    );
    assert!(!moves[0].1.exists());
    assert!(stream_dir.join("00001.m2ts").is_file());

    let _ = fs::remove_dir_all(&root);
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

#[test]
fn test_phase2_anitomy_multi_bracket_and_episode_extraction() {
    let f1 = "[Group][Steins Gate][01v2][1080p][JPSC].mkv";
    let (q1, _, _) = clean_query_name(f1);
    assert!(!q1.starts_with('['), "got {}", q1);
    assert!(q1.to_lowercase().contains("steins gate"), "got {}", q1);
    assert_eq!(extract_episode_range(f1), (Some("01".into()), None));

    let f2 = "[TaigaSubs]_Toradora!_(2008)_-_01v2_-_Tiger_and_Dragon_[1280x720][1234ABCD].mkv";
    let ani = parse_with_anitomy(f2);
    assert_eq!(ani.year.as_deref(), Some("2008"));
    assert_eq!(ani.episode.as_deref(), Some("01"));
    let cands = build_search_query_candidates(f2, "Toradora!");
    assert!(cands.iter().any(|c| c.contains("Toradora")));

    let f3 = "[SweetSub][Dungeon Meshi][01-24][WebRip][1080p][CHS].mp4";
    let c3 = build_search_query_candidates(f3, &clean_query_name(f3).0);
    assert!(
        c3.iter().any(|c| c.eq_ignore_ascii_case("Dungeon Meshi")),
        "cands={:?}",
        c3
    );
}

#[test]
fn test_phase2_popularity_tiebreak_and_alias_verification() {
    use crate::tmdb_client::{
        score_and_rank_matches, score_and_rank_matches_with_aliases, MatchConfidence,
    };

    // Popularity/votes break exact title+year ties over obscure short entries
    let mut ties = vec![
        TMDBMatch {
            tmdb_id: 9001,
            media_type: MediaType::Movie,
            title: "沙丘".into(),
            original_title: "Dune".into(),
            year: "2021".into(),
            popularity: 0.8,
            vote_count: 2,
            ..TMDBMatch::default()
        },
        TMDBMatch {
            tmdb_id: 438631,
            media_type: MediaType::Movie,
            title: "沙丘".into(),
            original_title: "Dune".into(),
            year: "2021".into(),
            popularity: 120.5,
            vote_count: 11000,
            ..TMDBMatch::default()
        },
    ];
    let conf = score_and_rank_matches(
        &mut ties,
        &["Dune".into()],
        Some("2021"),
        Some(MediaType::Movie),
    );
    assert_eq!(conf, MatchConfidence::High);
    assert_eq!(ties[0].tmdb_id, 438631);

    // Secondary alias lookup rescues Traditional Chinese HK/TW localized titles (e.g. 神隱少女 -> 千与千寻)
    let mut aliased = vec![TMDBMatch {
        tmdb_id: 129,
        media_type: MediaType::Movie,
        title: "千与千寻".into(),
        original_title: "千と千尋の神隠し".into(),
        year: "2001".into(),
        popularity: 95.0,
        vote_count: 16000,
        ..TMDBMatch::default()
    }];
    let c_before = score_and_rank_matches(
        &mut aliased,
        &["神隱少女".into()],
        Some("2001"),
        Some(MediaType::Movie),
    );
    assert_eq!(c_before, MatchConfidence::Low);

    let mut alias_map = HashMap::new();
    alias_map.insert(
        (MediaType::Movie, 129),
        vec!["神隱少女".into(), "Spirited Away".into()],
    );
    let c_after = score_and_rank_matches_with_aliases(
        &mut aliased,
        &["神隱少女".into()],
        Some("2001"),
        Some(MediaType::Movie),
        &alias_map,
    );
    assert_eq!(c_after, MatchConfidence::High);
}

#[test]
fn test_phase2_air_date_episodes_and_episode_groups() {
    use crate::tmdb_client::{EpisodeDetail, EpisodeGroupEntry};

    assert_eq!(extract_air_date("Running.Man.2024-03-10.1080p.mkv"), Some("2024-03-10".into()));
    assert_eq!(extract_air_date("天天向上.20230512.HDTV.mp4"), Some("2023-05-12".into()));
    assert_eq!(extract_air_date("BadDate.20241345.mkv"), None);

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_airdate_{}", stamp));
    let show_dir = root.join("Running Man (2010)");
    let extras_dir = root.join("_extras");
    fs::create_dir_all(&show_dir).unwrap();
    fs::write(show_dir.join("Running Man 2024-03-10.mp4"), b"v").unwrap();
    fs::write(show_dir.join("Running Man 2024-03-10.nfo"), b"<nfo/>").unwrap();

    assert!(dir_looks_like_tv(&show_dir));

    let plan = FolderPlan {
        src_dir: show_dir.clone(),
        src_dirs: vec![show_dir.clone()],
        src_files: Vec::new(),
        target_parent_dir: root.clone(),
        folder_name: "Running Man (2010)".into(),
        query: "Running Man".into(),
        year_hint: Some("2010".into()),
        media_type: MediaType::Tv,
        display_title: "Running Man (2010)".into(),
        tmdb_id: 33238,
        season_override: None,
        folder_season_overrides: BTreeMap::new(),
        items: Vec::new(),
        collisions: Vec::new(),
        status: PlanStatus::Ready,
        executed: false,
    };
    let opts = BuildPlanOptions {
        archive_extras: true,
        extras_root_dir: Some(&extras_dir),
        ignore_metadata_files: true,
        ..BuildPlanOptions::default()
    };
    let (items, cols) = build_plan_items_with_opts(&plan, &opts);
    assert!(cols.is_empty());
    // Must not dump air-date episode into Extras
    assert!(!items.iter().any(|it| it.kind == ItemKind::Extra));

    let resolved = resolve_air_date_episodes(items, "Running Man (2010)", &[15], |_| {
        Ok(vec![EpisodeDetail {
            season_number: 15,
            episode_number: 695,
            name: "特辑".into(),
            air_date: "2024-03-10".into(),
        }])
    });
    assert!(resolved.iter().any(|it| {
        it.kind == ItemKind::Main
            && (it.dst.ends_with("Season 15/Running Man S15E695.mp4")
                || it.dst.ends_with("Season 15\\Running Man S15E695.mp4"))
    }));
    assert!(resolved
        .iter()
        .any(|it| it.kind == ItemKind::Metadata && it.dst.to_string_lossy().ends_with("S15E695.nfo")));

    // Episode Group realignment (DVD S02E01..02 -> Aired S01E15..16)
    let dvd_items = vec![
        RenameItem {
            src: root.join("S02/ep01.mkv"),
            dst: root.join("Show/Season 02/Show S02E01.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: root.join("S02/ep02.mkv"),
            dst: root.join("Show/Season 02/Show S02E02.mkv"),
            kind: ItemKind::Main,
        },
    ];
    let entries = vec![
        EpisodeGroupEntry {
            group_season: 2,
            group_episode: 1,
            aired_season: 1,
            aired_episode: 15,
            name: "Ep 15".into(),
            air_date: String::new(),
        },
        EpisodeGroupEntry {
            group_season: 2,
            group_episode: 2,
            aired_season: 1,
            aired_episode: 16,
            name: "Ep 16".into(),
            air_date: String::new(),
        },
    ];
    let grouped = reconcile_with_episode_group(&dvd_items, &entries).unwrap();
    assert!(grouped[0].dst.ends_with("Show S01E15.mkv"));
    assert!(grouped[1].dst.ends_with("Show S01E16.mkv"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_phase2_custom_rules_ignore_replace_and_force_map() {
    use crate::config::{CustomRules, ScanMode};
    use crate::planner::{collect_scan_targets_with_rules, lookup_forced_tmdb};

    let json = r#"{
        "ignore_patterns": ["[某网盘推广]", "regex:^★.*?★"],
        "replace_rules": { "诡秘之主动画": "Lord of the Mysteries" },
        "force_tmdb_map": {
            "死神千年血战": "tv:30984",
            "自建合集电影": { "media_type": "movie", "tmdb_id": 157336 }
        }
    }"#;
    let rules: CustomRules = serde_json::from_str(json).unwrap();
    let cleaned = apply_custom_text_rules("★限时分享★ [某网盘推广] 诡秘之主动画 (2025)", &rules);
    assert_eq!(cleaned, "Lord of the Mysteries (2025)");

    assert_eq!(
        lookup_forced_tmdb(&rules, "死神千年血战 全4季", "死神千年血战", &[]),
        Some((MediaType::Tv, 30984))
    );
    assert_eq!(
        lookup_forced_tmdb(&rules, "自建合集电影 4K", "自建合集电影", &[]),
        Some((MediaType::Movie, 157336))
    );

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_rules_{}", stamp));
    let sub = root.join("★限时分享★ [某网盘推广] 诡秘之主动画 (2025)");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("E01.mkv"), b"v").unwrap();
    let (tgts, _) = collect_scan_targets_with_rules(&root, ScanMode::Batch, &[], &rules);
    assert_eq!(tgts.len(), 1);
    assert_eq!(tgts[0].query, "Lord of the Mysteries");
    assert_eq!(tgts[0].year_hint.as_deref(), Some("2025"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_phase3_cli_parsing_watch_debounce_and_incomplete_filter() {
    use crate::config::TransferMode;
    use crate::headless::{
        is_incomplete_download_name, parse_cli_args, path_has_incomplete_download, CliAction,
        WatchDebouncer,
    };
    use std::time::{Duration, Instant};

    assert_eq!(parse_cli_args(&[]), Ok(CliAction::Gui));
    assert_eq!(parse_cli_args(&["--help".into()]), Ok(CliAction::Help));

    let auto = parse_cli_args(&[
        "--auto-run".into(),
        "D:/DL".into(),
        "--output".into(),
        "D:/Media".into(),
        "--mode".into(),
        "hardlink".into(),
        "--dry-run".into(),
    ])
    .unwrap();
    match auto {
        CliAction::AutoRun(o) => {
            assert_eq!(o.target_dir, PathBuf::from("D:/DL"));
            assert_eq!(o.output_dir, Some(PathBuf::from("D:/Media")));
            assert_eq!(o.transfer_mode, Some(TransferMode::Hardlink));
            assert!(o.dry_run);
        }
        other => panic!("unexpected {:?}", other),
    }

    assert!(parse_cli_args(&["--auto-run".into(), "a".into(), "--watch".into(), "b".into()]).is_err());

    assert!(is_incomplete_download_name("movie.mkv.!qB"));
    assert!(is_incomplete_download_name("ep01.part"));
    assert!(is_incomplete_download_name("download.tmp"));
    assert!(!is_incomplete_download_name("movie.mkv"));

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_watch_{}", stamp));
    let item_dir = root.join("Inception (2010)");
    let q_dir = root.join("_待人工核对");
    fs::create_dir_all(&item_dir).unwrap();
    fs::create_dir_all(&q_dir).unwrap();
    fs::write(q_dir.join("ignored.mkv"), b"q").unwrap();

    let temp_file = item_dir.join("Inception.mkv.!qB");
    fs::write(&temp_file, b"part1").unwrap();
    assert!(path_has_incomplete_download(&item_dir));

    let mut debouncer = WatchDebouncer::new(Duration::from_secs(10));
    let t0 = Instant::now();
    // Blocked while incomplete file exists
    assert!(debouncer.poll_ready(&root, t0, "_待人工核对").is_empty());

    // Finish download and verify 10s stability debounce
    let final_file = item_dir.join("Inception.mkv");
    fs::rename(&temp_file, &final_file).unwrap();
    assert!(debouncer.poll_ready(&root, t0, "_待人工核对").is_empty());
    assert!(debouncer
        .poll_ready(&root, t0 + Duration::from_secs(5), "_待人工核对")
        .is_empty());
    let ready = debouncer.poll_ready(&root, t0 + Duration::from_secs(10), "_待人工核对");
    assert_eq!(ready, vec![item_dir.clone()]);
    // Already dispatched, won't re-trigger while unchanged
    assert!(debouncer
        .poll_ready(&root, t0 + Duration::from_secs(20), "_待人工核对")
        .is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_phase3_tiered_release_quarantine_and_minimal_nfo() {
    use crate::headless::{
        inspect_target_conflicts, is_plan_auto_approved, quarantine_needs_review,
        write_minimal_nfo_if_missing,
    };

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_phase3_{}", stamp));
    let watch_root = root.join("watch");
    let doubtful_dir = watch_root.join("Mystery Show");
    let lib_movie = root.join("Lib/Interstellar (2014)");
    fs::create_dir_all(&doubtful_dir).unwrap();
    fs::create_dir_all(&lib_movie).unwrap();
    fs::write(doubtful_dir.join("ep01.mkv"), b"v").unwrap();

    // Minimal NFO write when absent, no-op when existing
    assert_eq!(
        write_minimal_nfo_if_missing(
            &lib_movie,
            MediaType::Movie,
            157336,
            "Interstellar (2014)",
            "2014"
        ),
        Ok(true)
    );
    let nfo_text = fs::read_to_string(lib_movie.join("movie.nfo")).unwrap();
    assert!(nfo_text.contains("<tmdbid>157336</tmdbid>"));
    assert!(nfo_text.contains("<title>Interstellar</title>"));
    assert_eq!(
        write_minimal_nfo_if_missing(
            &lib_movie,
            MediaType::Movie,
            157336,
            "Interstellar (2014)",
            "2014"
        ),
        Ok(false)
    );

    // Target conflict detection & quarantine isolation
    let dst_existing = lib_movie.join("Interstellar (2014).mkv");
    fs::write(&dst_existing, b"existing").unwrap();
    let mut fp_conflict = FolderPlan {
        src_dir: doubtful_dir.clone(),
        src_dirs: vec![doubtful_dir.clone()],
        src_files: Vec::new(),
        target_parent_dir: root.join("Lib"),
        folder_name: "Mystery Show".into(),
        query: "Mystery Show".into(),
        year_hint: None,
        media_type: MediaType::Movie,
        display_title: "Interstellar (2014)".into(),
        tmdb_id: 157336,
        season_override: None,
        folder_season_overrides: BTreeMap::new(),
        items: vec![RenameItem {
            src: doubtful_dir.join("ep01.mkv"),
            dst: dst_existing,
            kind: ItemKind::Main,
        }],
        collisions: Vec::new(),
        status: PlanStatus::Ready,
        executed: false,
    };
    assert!(is_plan_auto_approved(&fp_conflict));
    inspect_target_conflicts(&mut fp_conflict);
    assert_eq!(fp_conflict.status, PlanStatus::TargetExists(1));
    assert!(!is_plan_auto_approved(&fp_conflict));

    let q_dst = quarantine_needs_review(&fp_conflict, &watch_root, "_待人工核对")
        .unwrap()
        .unwrap();
    assert_eq!(q_dst, watch_root.join("_待人工核对/Mystery Show"));
    assert!(q_dst.join("ep01.mkv").is_file());
    assert!(!doubtful_dir.exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_live_200_high_freq_netdisk_and_bt_fixes() {
    // 1. Netdisk series collections & multi-part bundles
    assert_eq!(clean_query_name("【电影】异形系列合集 4K").0, "异形");
    assert_eq!(clean_query_name("【电影】生化危机系列合集").0, "生化危机");
    assert_eq!(clean_query_name("【电影】终结者系列合集.英语中字4K").0, "终结者");
    assert_eq!(
        clean_query_name("【电影】哈利波特系列 八部合集典藏版（4K蓝光原盘REMUX）[496G]").0,
        "哈利波特"
    );
    assert_eq!(clean_query_name("【电影】叶问 1-4合集【4K蓝光原盘REMUX】[202.2G]").0, "叶问");
    assert_eq!(clean_query_name("【电视剧】琅琊榜 两部合集 4K").0, "琅琊榜");

    // 2. Category prefixes, compact genres/resolutions, season labels & years
    let (q_guoman, y_guoman, _) = clean_query_name("国漫：大夏守墓人 (2026) 第21集");
    assert_eq!(q_guoman, "大夏守墓人");
    assert_eq!(y_guoman.as_deref(), Some("2026"));

    assert_eq!(clean_query_name("一念永恒 完结季（2026） 4K 臻彩 S01E01 - E21").0, "一念永恒");
    assert_eq!(clean_query_name("遮天 年番4（2026） 4K 更新至192集").0, "遮天");
    assert_eq!(
        clean_query_name("不为人知的故事 (2026)剧情 犯罪 4KHQHDR60FPS 更新12集").0,
        "不为人知的故事"
    );

    // 3. Space-separated Simplified+Traditional pairs, cast editions, trailing season digits
    let c_simp_trad = build_search_query_candidates("12怪盗 12怪盜 (2023)", "12怪盗 12怪盜");
    assert!(c_simp_trad.iter().any(|c| c == "12怪盗"));

    let c_cast = build_search_query_candidates("神雕侠侣（1995）古天乐李若彤版", "神雕侠侣 古天乐李若彤版");
    assert!(c_cast.iter().any(|c| c == "神雕侠侣"));

    let c_cang = build_search_query_candidates("沧元图3(2026)4K", "沧元图3");
    assert!(c_cang.iter().any(|c| c == "沧元图"));

    // 4. BT HD1080/HD720, slash without spaces, file extensions & dash-episodes
    assert_eq!(
        clean_query_name("[Anon] Kamen Rider My-th 12 and CMs HD1080 x265 + One Shot MV").0,
        "Kamen Rider My-th 12"
    );
    let c_kr = build_search_query_candidates(
        "[Anon] Kamen Rider My-th 12 and CMs HD1080 x265",
        "Kamen Rider My-th 12",
    );
    assert!(c_kr.iter().any(|c| c == "Kamen Rider My-th"));

    let c_slash = build_search_query_candidates(
        "[DBD-Raws][超电磁侠孔巴特拉V/Chou Denji Robo Combattler V][01-54TV全集+剧场版][1080P]",
        "超电磁侠孔巴特拉V/Chou Denji Robo Combattler V",
    );
    assert!(c_slash.iter().any(|c| c == "超电磁侠孔巴特拉V"));
}


#[test]
fn test_v301_review_fixes_watch_quarantine_bdmv_nfo_and_air_date_versions() {
    use crate::config::{CustomRules, MediaType, TransferMode};
    use crate::headless::{
        extract_display_year, resolve_plan_work_root, should_quarantine_move,
    };
    use crate::planner::collect_scan_targets_for_paths;
    use crate::tmdb_client::EpisodeDetail;

    // 1. Watch per-entry target collection ignores sibling unfinished folders & quarantine dir
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_v301_{}", stamp));
    let done_dir = root.join("Dune.2021.2160p");
    let wip_dir = root.join("StillDownloading.2024");
    let q_dir = root.join("_待人工核对");
    fs::create_dir_all(&done_dir).unwrap();
    fs::create_dir_all(&wip_dir).unwrap();
    fs::create_dir_all(&q_dir).unwrap();
    fs::write(done_dir.join("Dune.2021.mkv"), b"v").unwrap();
    fs::write(wip_dir.join("wip.mkv.!qB"), b"p").unwrap();
    fs::write(q_dir.join("q.mkv"), b"q").unwrap();

    let targets = collect_scan_targets_for_paths(
        &root,
        &[done_dir.clone(), q_dir.clone()],
        &["_待人工核对".to_string()],
        &CustomRules::default(),
    );
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].src_dir, done_dir);

    // 2. Hardlink/Copy mode never physically moves seeding sources into quarantine
    assert!(should_quarantine_move(true, TransferMode::Move));
    assert!(!should_quarantine_move(true, TransferMode::Hardlink));
    assert!(!should_quarantine_move(true, TransferMode::Copy));
    assert!(!should_quarantine_move(false, TransferMode::Move));

    // 3. Single-disc Movie BDMV resolves work root to the movie folder, NOT category parent
    let cat_dir = root.join("Lib/电影/外语电影");
    let bdmv_dst = cat_dir.join("阿凡达 (2009)");
    fs::create_dir_all(bdmv_dst.join("BDMV")).unwrap();
    let bdmv_plan = FolderPlan {
        src_dir: root.join("Avatar.2009.BDMV"),
        src_dirs: vec![root.join("Avatar.2009.BDMV")],
        src_files: Vec::new(),
        target_parent_dir: cat_dir.clone(),
        folder_name: "Avatar.2009.BDMV".into(),
        query: "Avatar".into(),
        year_hint: None,
        media_type: MediaType::Movie,
        display_title: "阿凡达 (2009)".into(),
        tmdb_id: 19995,
        season_override: None,
        folder_season_overrides: BTreeMap::new(),
        items: vec![RenameItem {
            src: root.join("Avatar.2009.BDMV"),
            dst: bdmv_dst.clone(),
            kind: ItemKind::Main,
        }],
        collisions: Vec::new(),
        status: PlanStatus::Ready,
        executed: false,
    };
    assert_eq!(resolve_plan_work_root(&bdmv_plan), Some(bdmv_dst.clone()));

    // 4. Display year extraction falls back to display_title when local folder had no year_hint (UTF-8 safe)
    assert_eq!(extract_display_year("进击的巨人 (2013)", None), "2013");
    assert_eq!(extract_display_year("进击的巨人 (2013)", Some("2013")), "2013");
    assert_eq!(extract_display_year("NoYearTitle", None), "");
    assert_eq!(extract_display_year("测试片)", None), "");

    // 5. Air-date resolution respects keep_version_tag and keeps video/subtitle stems aligned
    let show_dir = root.join("Running Man (2010)/Season 01");
    let items = vec![
        RenameItem {
            src: root.join("Running.Man.2024-03-10.1080p.mkv"),
            dst: show_dir.join("Running Man 2024-03-10.mkv"),
            kind: ItemKind::Main,
        },
        RenameItem {
            src: root.join("Running.Man.2024-03-10.chs.srt"),
            dst: show_dir.join("Running Man 2024-03-10.chs.srt"),
            kind: ItemKind::Main,
        },
    ];
    let resolved = resolve_air_date_episodes_with_opts(
        items,
        "Running Man (2010)",
        &[15],
        false,
        |_| {
            Ok(vec![EpisodeDetail {
                season_number: 15,
                episode_number: 10,
                name: "Ep 10".into(),
                air_date: "2024-03-10".into(),
            }])
        },
    );
    let names: Vec<String> = resolved
        .iter()
        .map(|it| it.dst.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert_eq!(
        names,
        vec![
            "Running Man S15E10.mkv".to_string(),
            "Running Man S15E10.chs.srt".to_string(),
        ]
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_updater_semver_release_parse_swap_and_cli() {
    use crate::headless::{parse_cli_args, CliAction};
    use crate::updater::{
        cleanup_update_leftovers_for, install_staged_binary, is_allowed_download_url,
        is_newer_version, old_backup_path, parse_release_json, parse_semver, sha256_hex,
    };

    assert_eq!(parse_semver("v3.0.1"), Some((3, 0, 1, false)));
    assert_eq!(parse_semver("3.1.0-beta.1"), Some((3, 1, 0, true)));
    assert!(is_newer_version("v3.0.2", "3.0.1"));
    assert!(is_newer_version("3.1.0", "v3.0.9"));
    assert!(is_newer_version("v3.0.2", "3.0.2-rc1"));
    assert!(!is_newer_version("v3.0.1", "3.0.1"));
    assert!(!is_newer_version("v2.9.9", "3.0.1"));

    // FIPS 180-4 SHA-256 test vectors
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    // Download URL whitelist validation
    assert!(is_allowed_download_url(
        "https://github.com/OKURBITO/tmdb-renamer/releases/download/v3.1.0/tmdb_renamer.exe"
    ));
    assert!(!is_allowed_download_url(
        "http://github.com/OKURBITO/tmdb-renamer/releases/download/v3.1.0/tmdb_renamer.exe"
    ));
    assert!(!is_allowed_download_url("https://evil.example.com/tmdb_renamer.exe"));
    assert!(!is_allowed_download_url(
        "https://github.com/OKURBITO/tmdb-renamer/releases/download/v3.1.0/../../other/evil.exe"
    ));

    let mock_json = serde_json::json!({
        "tag_name": "v3.1.0",
        "name": "v3.1.0 - 自动更新测试",
        "body": "新增一键升级能力",
        "html_url": "https://github.com/OKURBITO/tmdb-renamer/releases/tag/v3.1.0",
        "assets": [
            {
                "name": "checksums.txt",
                "browser_download_url": "https://github.com/OKURBITO/tmdb-renamer/releases/download/v3.1.0/checksums.txt",
                "size": 128
            },
            {
                "name": "tmdb_renamer.exe",
                "browser_download_url": "https://github.com/OKURBITO/tmdb-renamer/releases/download/v3.1.0/tmdb_renamer.exe",
                "size": 5000000,
                "digest": "sha256:4d7769e1a5df3d0d7488615b9fc7ead72657ddfa8216c14ee7c1a8d89649ce4f"
            }
        ]
    });
    let rel = parse_release_json(&mock_json).unwrap();
    assert_eq!(rel.tag_name, "v3.1.0");
    assert_eq!(rel.version, "3.1.0");
    assert_eq!(rel.asset_name, "tmdb_renamer.exe");
    assert_eq!(
        rel.download_url,
        "https://github.com/OKURBITO/tmdb-renamer/releases/download/v3.1.0/tmdb_renamer.exe"
    );
    assert_eq!(rel.asset_size, 5_000_000);
    assert_eq!(
        rel.asset_sha256.as_deref(),
        Some("4d7769e1a5df3d0d7488615b9fc7ead72657ddfa8216c14ee7c1a8d89649ce4f")
    );

    // Safe staged binary swap + .old backup + leftover cleanup (including timestamped .old.<ts>)
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("tmdb_renamer_updater_{}", stamp));
    fs::create_dir_all(&root).unwrap();
    let target_exe = root.join("tmdb_renamer.exe");
    let staged_new = root.join("tmdb_renamer.exe.new");
    let stale_ts_old = root.join("tmdb_renamer.exe.old.12345");
    fs::write(&stale_ts_old, b"old_ts").unwrap();
    fs::write(&target_exe, vec![b'A'; 2048]).unwrap();
    fs::write(&staged_new, vec![b'B'; 2048]).unwrap();

    install_staged_binary(&target_exe, &staged_new).unwrap();
    assert_eq!(fs::read(&target_exe).unwrap(), vec![b'B'; 2048]);
    assert_eq!(fs::read(old_backup_path(&target_exe)).unwrap(), vec![b'A'; 2048]);
    assert!(!staged_new.exists());

    assert!(!cleanup_update_leftovers_for(&target_exe));
    assert!(!old_backup_path(&target_exe).exists());
    assert!(!stale_ts_old.exists());

    assert_eq!(parse_cli_args(&["--check-update".into()]), Ok(CliAction::CheckUpdate));
    assert_eq!(parse_cli_args(&["--update".into()]), Ok(CliAction::SelfUpdate));

    let _ = fs::remove_dir_all(&root);
}


#[test]
fn test_v312_tv_benchmark_rules_and_episode_extraction() {
    use crate::config::MediaTypePref;

    // 1. Bracket-year prefix candidate strips trailing cast/edition suffixes
    let (q1, yr1, _) = clean_query_name("潜伏（2009）孙红雷 1080P全30集");
    let c1 = build_search_query_candidates("潜伏（2009）孙红雷 1080P全30集", &q1);
    assert_eq!(yr1.as_deref(), Some("2009"));
    assert!(c1.iter().any(|c| c == "潜伏"), "cands={:?}", c1);

    let (q2, _, _) = clean_query_name("初恋 First Love（2022）满岛光 4K杜比视界 全9集");
    let c2 = build_search_query_candidates("初恋 First Love（2022）满岛光 4K杜比视界 全9集", &q2);
    assert!(c2.iter().any(|c| c == "初恋 First Love"), "cands={:?}", c2);

    // 2. CJK-attached season/part range & 2-digit index prefix before Hanzi
    assert_eq!(clean_query_name("庆余年1-2季 全82集 4K臻彩杜比视界").0, "庆余年");
    assert_eq!(clean_query_name("使徒行者1-3部合集 粤语中字 1080P").0, "使徒行者");
    assert_eq!(clean_query_name("01.狂飙（2023）4K未删减版 全39集").0, "狂飙");
    let (q_3b, _, _) = clean_query_name("02、三体（2023）国产剧版 4K杜比视界 全30集");
    let c_3b = build_search_query_candidates("02、三体（2023）国产剧版 4K杜比视界 全30集", &q_3b);
    assert!(c_3b.iter().any(|c| c == "三体"), "cands={:?}", c_3b);
    // Ensure numeric-titled series are never corrupted
    assert_eq!(clean_query_name("24.S01-S08.1080p.BluRay.x265-RARBG").0, "24");
    assert_eq!(clean_query_name("1883.S01.1080p.BluRay.REMUX").0, "1883");

    // 3. Miniseries, standalone ep count, and "+" bundle split/type guard
    assert_eq!(
        clean_query_name("Chernobyl.2019.Mini-Series.2160p.UHD.BluRay").0,
        "Chernobyl"
    );
    assert_eq!(
        clean_query_name("Band.of.Brothers.2001.Miniseries.1080p.BluRay").0,
        "Band of Brothers"
    );
    assert_eq!(clean_query_name("甄嬛传 76集完整未删减版 1080P高码").0, "甄嬛传");
    let (q_cl, _, _) = clean_query_name("[CASO&VCB-Studio] Clannad + Clannad After Story [Ma10p_1080p]");
    let c_cl = build_search_query_candidates(
        "[CASO&VCB-Studio] Clannad + Clannad After Story [Ma10p_1080p]",
        &q_cl,
    );
    assert!(c_cl.iter().any(|c| c == "Clannad"), "cands={:?}", c_cl);
    let (_, _, g_kon) = clean_query_name("[U2-Rip] 轻音少女 / K-ON! + K-ON!! + Movie (BDMV 1080p)");
    assert_ne!(g_kon, MediaTypePref::Movie);

    // 4. Episode filename season fallback & bare ep before tech tag
    assert_eq!(
        detect_season(
            &["庆余年".to_string(), "庆余年.第二季.第12集.2160p.mp4".to_string()],
            "庆余年.第二季.第12集.2160p.mp4",
            "庆余年",
        ),
        2
    );
    assert_eq!(extract_episode("武林外传.80.1080p.mkv").as_deref(), Some("80"));
    assert_eq!(extract_episode("Show.12.5.1080p.mkv").as_deref(), Some("12.5"));
    assert_eq!(extract_episode("Show.H.264.08.1080p.mkv").as_deref(), Some("08"));
    assert_eq!(extract_episode("Movie.2023.1080p.mkv"), None);
    assert_eq!(extract_episode("Movie.H.264.1080p.mkv"), None);
    assert_eq!(extract_episode("Movie.H.265.2160p.mkv"), None);
    assert_eq!(extract_episode("Movie.DD.5.1.1080p.mkv"), None);
    assert_eq!(extract_episode("Deadpool.2.1080p.BluRay.mkv"), None);
    assert_eq!(extract_episode("Dune.Part.2.2160p.WEB-DL.mkv"), None);

    // 5. v3.1.3 benchmark blind-set gap fixes
    // 5a. Limited Series truncation
    let (q_br, yr_br, _) = clean_query_name("Baby.Reindeer.2024.Limited.Series.1080p.NF.WEB-DL.mkv");
    assert_eq!(q_br, "Baby Reindeer");
    assert_eq!(yr_br.as_deref(), Some("2024"));
    let (q_rp, yr_rp, _) = clean_query_name("Ripley.2024.Limited.Series.2160p.WEB-DL");
    assert_eq!(q_rp, "Ripley");
    assert_eq!(yr_rp.as_deref(), Some("2024"));

    // 5b. Dotted Dolby DD 5.1 & plain-year fallback prefix for custom cut editions
    let (q_inc, yr_inc, _) = clean_query_name("Inception.2010.DD.5.1.1080p.BluRay.x264");
    assert_eq!(q_inc, "Inception");
    assert_eq!(yr_inc.as_deref(), Some("2010"));
    let (q_dp2, yr_dp2, _) = clean_query_name("Deadpool.2.2018.SUPER.DUPER.CUT.2160p.UHD.BluRay");
    assert_eq!(yr_dp2.as_deref(), Some("2018"));
    let c_dp2 = build_search_query_candidates(
        "Deadpool.2.2018.SUPER.DUPER.CUT.2160p.UHD.BluRay",
        &q_dp2,
    );
    assert!(c_dp2.iter().any(|c| c == "Deadpool 2"), "cands={:?}", c_dp2);
    let (q_ww, yr_ww, _) = clean_query_name("Wonder.Woman.1984.2020.OPEN.MATTE.2160p.WEB-DL");
    assert_eq!(yr_ww.as_deref(), Some("2020"));
    let c_ww = build_search_query_candidates(
        "Wonder.Woman.1984.2020.OPEN.MATTE.2160p.WEB-DL",
        &q_ww,
    );
    assert!(
        c_ww.iter().any(|c| c == "Wonder Woman 1984"),
        "cands={:?}",
        c_ww
    );

    // 5c. "第X部：副标题" and "1-3部曲" must NOT be misclassified as TV batches
    assert!(!has_tv_batch_hint("封神第一部：朝歌风云（2023）"));
    let (q_fs, yr_fs, g_fs) = clean_query_name("封神第一部：朝歌风云（2023）");
    assert_eq!(q_fs, "封神第一部：朝歌风云");
    assert_eq!(yr_fs.as_deref(), Some("2023"));
    assert_ne!(g_fs, MediaTypePref::Tv);
    assert!(!has_tv_batch_hint("无间道1-3部曲"));
    let (q_ia, _, g_ia) = clean_query_name("无间道1-3部曲");
    assert_eq!(q_ia, "无间道");
    assert_ne!(g_ia, MediaTypePref::Tv);
}

#[test]
fn test_canonical_seasons_episode_group_promotion_preserves_separated_seasons() {
    use crate::tmdb_client::{
        apply_canonical_episode_group_to_meta, parse_episode_group_payload,
        parse_episode_group_summaries_json, pick_canonical_seasons_group, SeasonMeta, TvMeta,
    };

    let summaries_json = serde_json::json!([
        { "id": "eg_story", "name": "Story Arcs", "type": 5, "episode_count": 59, "group_count": 7 },
        { "id": "eg_it", "name": "Italian Parts", "type": 4, "episode_count": 59, "group_count": 3 },
        { "id": "eg_seasons_main", "name": "Seasons", "type": 6, "episode_count": 64, "group_count": 4 },
        { "id": "eg_seasons_dup", "name": "Seasons", "type": 6, "episode_count": 69, "group_count": 4 }
    ]);
    let summaries = parse_episode_group_summaries_json(summaries_json.as_array().unwrap());
    let picked = pick_canonical_seasons_group(&summaries, 1).unwrap();
    assert_eq!(picked.id, "eg_seasons_main");
    // Multi-season native TMDB shows must keep native seasons[] untouched
    assert!(pick_canonical_seasons_group(&summaries, 2).is_none());

    // Build mock Episode Group payload matching TMDB 95479 (Specials + S1 24 + S2 23)
    let s1_eps: Vec<serde_json::Value> = (1..=24)
        .map(|i| {
            serde_json::json!({
                "order": i,
                "season_number": 1,
                "episode_number": i,
                "name": format!("第一季第{}集", i),
                "air_date": if i == 1 { "2020-10-03" } else { "2020-11-01" }
            })
        })
        .collect();
    let s2_eps: Vec<serde_json::Value> = (1..=23)
        .map(|i| {
            serde_json::json!({
                "order": i,
                "season_number": 1,
                "episode_number": 24 + i,
                "name": format!("怀玉玉折第{}集", i),
                "air_date": if i == 1 { "2023-07-06" } else { "2023-08-01" }
            })
        })
        .collect();
    let payload = serde_json::json!({
        "groups": [
            {
                "name": "Specials",
                "order": 0,
                "episodes": [
                    { "order": 1, "season_number": 0, "episode_number": 1, "name": "特别篇1", "air_date": "2021-01-01" }
                ]
            },
            { "name": "Season 1", "order": 1, "episodes": s1_eps },
            { "name": "Season 2 -Arise from the Shadow-", "order": 2, "episodes": s2_eps }
        ]
    });

    let (g_names, entries) = parse_episode_group_payload(&payload);
    let mut meta = TvMeta {
        title: "咒术回战".into(),
        original_title: "呪術廻戦".into(),
        year: "2020".into(),
        seasons: HashMap::from([(1, "第 1 季".into())]),
        season_details: HashMap::from([(
            1,
            SeasonMeta {
                season_number: 1,
                name: "第 1 季".into(),
                year: "2020".into(),
                episode_count: 59,
            },
        )]),
    };

    let grouped = apply_canonical_episode_group_to_meta(&mut meta, &g_names, &entries).unwrap();
    assert_eq!(grouped.get(&1).map(|v| v.len()), Some(24));
    assert_eq!(grouped.get(&2).map(|v| v.len()), Some(23));
    assert_eq!(meta.season_details.get(&1).map(|d| d.year.as_str()), Some("2020"));
    assert_eq!(meta.season_details.get(&2).map(|d| d.year.as_str()), Some("2023"));
    assert_eq!(meta.season_details.get(&2).map(|d| d.episode_count), Some(23));

    // Reconciling local Season 01 (1..24) + Season 02 (1..23) keeps both seasons separated!
    let mut items = Vec::new();
    for i in 1..=24 {
        items.push(RenameItem {
            src: PathBuf::from(format!("s1/{:02}.mkv", i)),
            dst: PathBuf::from(format!("/tmp/咒术回战 (2020)/Season 01/咒术回战 S01E{:02}.mkv", i)),
            kind: ItemKind::Main,
        });
    }
    for i in 1..=23 {
        items.push(RenameItem {
            src: PathBuf::from(format!("s2/{:02}.mkv", i)),
            dst: PathBuf::from(format!("/tmp/咒术回战 (2020)/Season 02/咒术回战 S02E{:02}.mkv", i)),
            kind: ItemKind::Main,
        });
    }

    let r_ctx = ReconcileContext {
        query: "咒术回战",
        folder_name: "咒术回战 (2020)",
        year_hint: Some("2020"),
        tv_meta: Some(&meta),
    };
    let (rec, cols, warn) = reconcile_tv_episodes_with_ctx(
        items,
        |_| Ok(meta.seasons.clone()),
        |_, s| {
            Ok(grouped
                .get(&s)
                .map(|eps| eps.iter().map(|e| (e.episode_number, e.name.clone())).collect())
                .unwrap_or_default())
        },
        95479,
        &r_ctx,
    );
    assert!(cols.is_empty() && warn.is_none());
    let paths: Vec<String> = rec
        .iter()
        .map(|x| x.dst.to_string_lossy().replace('\\', "/"))
        .collect();
    assert!(paths.iter().any(|p| p.ends_with("Season 01/咒术回战 S01E24.mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 02/咒术回战 S02E01.mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 02/咒术回战 S02E23.mkv")), "{:?}", paths);
    assert!(!paths.iter().any(|p| p.contains("S01E25")));
}

#[test]
fn test_ordinal_season_dash_ep_bilingual_cjk_and_standalone_s02_cumulative_offset() {
    // 1. "2nd Season - 12" must detect Season 2 (not Season 12 from "Season - 12")
    assert_eq!(
        detect_season_in_text("[LoliHouse] Mashle 2nd Season - 12 [WebRip 1080p]"),
        Some(2)
    );
    assert_eq!(
        detect_season(
            &[],
            "[LoliHouse] Mashle 2nd Season - 12 [WebRip 1080p].mkv",
            "Mashle",
        ),
        2
    );
    assert_eq!(
        extract_episode("[LoliHouse] Mashle 2nd Season - 12 [WebRip 1080p].mkv").as_deref(),
        Some("12")
    );
    assert_eq!(detect_season_in_text("Show Second Season - 05"), Some(2));
    assert_eq!(detect_season_in_text("Show Season - 12 [1080p]"), None);
    assert_eq!(detect_season_in_text("Show Season-03"), Some(3));

    // 2. Bilingual CJK+Latin splitting with alphanumeric CJK ("3年A班") & CJK comma ("二十五，二十一")
    let (q1, yr1, _) = clean_query_name("3年A班.Mr.Hiiragis.Homeroom.2019.S01.1080p.WEB-DL");
    assert_eq!(yr1.as_deref(), Some("2019"));
    let c1 = build_search_query_candidates("3年A班.Mr.Hiiragis.Homeroom.2019.S01.1080p.WEB-DL", &q1);
    assert!(c1.iter().any(|c| c == "3年A班"), "cands={:?}", c1);
    assert!(c1.iter().any(|c| c == "Mr Hiiragis Homeroom"), "cands={:?}", c1);

    let (q2, yr2, _) = clean_query_name("二十五，二十一.Twenty.Five.Twenty.One.2022.S01.1080p");
    assert_eq!(yr2.as_deref(), Some("2022"));
    let c2 = build_search_query_candidates("二十五，二十一.Twenty.Five.Twenty.One.2022.S01.1080p", &q2);
    assert!(c2.iter().any(|c| c == "二十五，二十一"), "cands={:?}", c2);
    assert!(c2.iter().any(|c| c == "Twenty Five Twenty One"), "cands={:?}", c2);

    // 3. Standalone local Season >= 2 without local S01 fetches prior TMDB seasons for cumulative offset
    let items: Vec<RenameItem> = (15..=17)
        .map(|ep| RenameItem {
            src: PathBuf::from(format!("ep{}.mkv", ep)),
            dst: PathBuf::from(format!("/tmp/Show (2020)/Season 02/Show S02E{}.mkv", ep)),
            kind: ItemKind::Main,
        })
        .collect();
    let (rec, cols, warn) = reconcile_tv_episodes(
        items,
        |_| Ok(HashMap::from([(1, "Season 1".into()), (2, "Season 2".into())])),
        |_, s| match s {
            1 => Ok((1..=12).map(|i| (i, format!("S1Ep{}", i))).collect()),
            2 => Ok((1..=12).map(|i| (i, format!("S2Ep{}", i))).collect()),
            _ => Ok(HashMap::new()),
        },
        77777,
    );
    assert!(cols.is_empty() && warn.is_none());
    let paths: Vec<String> = rec
        .iter()
        .map(|x| x.dst.to_string_lossy().replace('\\', "/"))
        .collect();
    assert!(paths.iter().any(|p| p.ends_with("Season 02/Show S02E03.mkv")), "{:?}", paths);
    assert!(paths.iter().any(|p| p.ends_with("Season 02/Show S02E05.mkv")), "{:?}", paths);
}

#[test]
fn test_mixed_bilingual_title_beats_uncomparable_cjk_spinoff_like_uma_musume() {
    use crate::tmdb_client::{
        has_strong_direct_title_match, score_and_rank_matches, score_and_rank_matches_with_aliases,
        MatchConfidence,
    };

    let cands = vec!["Uma Musume Pretty Derby".to_string()];
    let make_candidates = || {
        vec![
            TMDBMatch {
                tmdb_id: 77694,
                media_type: MediaType::Tv,
                title: "赛马娘 Pretty Derby".into(),
                original_title: "ウマ娘 プリティーダービー".into(),
                year: "2018".into(),
                popularity: 18.0,
                vote_count: 140,
                ..TMDBMatch::default()
            },
            TMDBMatch {
                tmdb_id: 101668,
                media_type: MediaType::Tv,
                title: "赛马娘四格".into(),
                original_title: "うまよん".into(),
                year: "2020".into(),
                popularity: 4.0,
                vote_count: 25,
                ..TMDBMatch::default()
            },
            TMDBMatch {
                tmdb_id: 223251,
                media_type: MediaType::Tv,
                title: "赛马娘 Pretty Derby 巅峰之路".into(),
                original_title: "ウマ娘 プリティーダービー ROAD TO THE TOP".into(),
                year: "2023".into(),
                popularity: 8.0,
                vote_count: 35,
                ..TMDBMatch::default()
            },
        ]
    };

    let mut m_direct = make_candidates();
    assert!(!has_strong_direct_title_match(&m_direct[0], &cands));
    let conf_direct = score_and_rank_matches(&mut m_direct, &cands, None, Some(MediaType::Tv));
    assert_eq!(conf_direct, MatchConfidence::High);
    assert_eq!(m_direct[0].tmdb_id, 77694);

    // Even if Umayon appeared first or had higher popularity, alias disambiguation + mixed-script floor pick 77694
    let mut m_rev = make_candidates();
    m_rev.swap(0, 1);
    let mut alias_map = HashMap::new();
    alias_map.insert(
        (MediaType::Tv, 77694),
        vec!["Uma Musume: Pretty Derby".into(), "Umamusume: Pretty Derby".into()],
    );
    alias_map.insert(
        (MediaType::Tv, 101668),
        vec!["Umayon".into(), "Uma Musume: Pretty Derby Yonkoma".into()],
    );
    let conf_alias = score_and_rank_matches_with_aliases(
        &mut m_rev,
        &cands,
        None,
        Some(MediaType::Tv),
        &alias_map,
    );
    assert_eq!(conf_alias, MatchConfidence::High);
    assert_eq!(m_rev[0].tmdb_id, 77694);
}

#[test]
fn test_v316_review_final_season_cut_alias_skip_and_ep_group_toggle() {
    use crate::config::AppConfig;
    use crate::tmdb_client::{score_and_rank_matches_with_disambig, MatchConfidence};

    // 1. "Final Season / 完结篇" truncation removes trailing bracketed/CJK resolution tags
    assert_eq!(
        clean_query_name("进击的巨人 Final Season 完结篇（前篇+后篇）1080P蓝光").0,
        "进击的巨人"
    );
    assert_eq!(
        clean_query_name("Attack on Titan The Final Season 1080p").0,
        "Attack on Titan"
    );
    assert_eq!(clean_query_name("进击的巨人完结篇 1080p").0, "进击的巨人");

    // 2. Skip secondary alias requests when Top 1 has exact/±1 year match and clear score lead (>= 0.15)
    let mut romaji_clear = vec![
        TMDBMatch {
            tmdb_id: 1429,
            media_type: MediaType::Tv,
            title: "进击的巨人".into(),
            original_title: "進撃の巨人".into(),
            year: "2013".into(),
            popularity: 120.0,
            vote_count: 6000,
            ..TMDBMatch::default()
        },
        TMDBMatch {
            tmdb_id: 99999,
            media_type: MediaType::Tv,
            title: "进击的巨人 番外".into(),
            original_title: "進撃の巨人 番外".into(),
            year: "2018".into(),
            popularity: 10.0,
            vote_count: 50,
            ..TMDBMatch::default()
        },
    ];
    let (conf_clear, need_alias_clear) = score_and_rank_matches_with_disambig(
        &mut romaji_clear,
        &["Shingeki no Kyojin".into()],
        Some("2013"),
        Some(MediaType::Tv),
    );
    assert_eq!(conf_clear, MatchConfidence::High);
    assert!(!need_alias_clear);
    assert_eq!(romaji_clear[0].tmdb_id, 1429);

    // Competing no-year cross-script candidates still trigger alias disambiguation
    let mut uma_ambig = vec![
        TMDBMatch {
            tmdb_id: 77694,
            media_type: MediaType::Tv,
            title: "赛马娘 Pretty Derby".into(),
            original_title: "ウマ娘 プリティーダービー".into(),
            year: "2018".into(),
            ..TMDBMatch::default()
        },
        TMDBMatch {
            tmdb_id: 223251,
            media_type: MediaType::Tv,
            title: "赛马娘 Pretty Derby 巅峰之路".into(),
            original_title: "ウマ娘 ROAD TO THE TOP".into(),
            year: "2023".into(),
            ..TMDBMatch::default()
        },
    ];
    let (_, need_alias_uma) = score_and_rank_matches_with_disambig(
        &mut uma_ambig,
        &["Uma Musume Pretty Derby".into()],
        None,
        Some(MediaType::Tv),
    );
    assert!(need_alias_uma);

    // 3. AppConfig prefer_episode_group_seasons defaults to false (Emby/Plex Aired Order safe)
    let def_cfg = AppConfig::default();
    assert!(!def_cfg.prefer_episode_group_seasons);
    let parsed_true: AppConfig =
        serde_json::from_str(r#"{"prefer_episode_group_seasons": true}"#).unwrap();
    assert!(parsed_true.prefer_episode_group_seasons);
}

#[test]
fn test_trailing_extra_section_suffix_does_not_match_extras_show() {
    let (q1, _, _) = clean_query_name("[Judas] Black Clover - Extras");
    assert_eq!(q1, "Black Clover");
    let cands1 = build_search_query_candidates("[Judas] Black Clover - Extras", &q1);
    assert_eq!(cands1[0], "Black Clover");
    assert!(!cands1.iter().any(|c| c.eq_ignore_ascii_case("Extras")));

    let (q2, _, _) = clean_query_name("[Judas] Black Clover - Openings & Endings");
    assert_eq!(q2, "Black Clover");

    let (q3, _, _) = clean_query_name("[Judas] Overlord - Specials");
    assert_eq!(q3, "Overlord");

    // Standalone show genuinely named "Extras (2005)" must remain untouched
    let (q4, yr4, _) = clean_query_name("Extras (2005)");
    assert_eq!(q4, "Extras");
    assert_eq!(yr4.as_deref(), Some("2005"));

    // Even if raw primary query still contains " - Extras", candidate splitter must prefer LHS, never standalone "Extras"
    let cands_guard = build_search_query_candidates("Black Clover - Extras", "Black Clover - Extras");
    assert!(cands_guard.iter().any(|c| c == "Black Clover"));
    assert!(!cands_guard.iter().any(|c| c.eq_ignore_ascii_case("Extras")));
}

#[test]
fn test_black_clover_four_seasons_fold_into_tmdb_s01_and_prefixed_extras_archive() {
    // 1. Prefixed extra directories archive their contents (including SP01..SP14), while normal S1 and Specials do not
    assert!(is_extra_rel(&[
        "[Judas] Black Clover - Extras".to_string(),
        "[Judas] Black Clover - SP01 - Clover Clips.mkv".to_string(),
    ]));
    assert!(is_extra_rel(&[
        "[Judas] Black Clover - Openings & Endings".to_string(),
        "OP01.mkv".to_string(),
    ]));
    assert!(!is_extra_rel(&[
        "[Judas] Black Clover S1".to_string(),
        "[Judas] Black Clover - S01E01 (001).mkv".to_string(),
    ]));
    assert!(!is_extra_rel(&[
        "[Judas] Overlord - Specials".to_string(),
        "Overlord S00E01.mkv".to_string(),
    ]));

    // 2. Local S1(51)+S2(51)+S3(52)+S4(16)=170 vs TMDB S1(170)+S2(26) folds all 170 into Season 01
    let mut items = Vec::new();
    let specs = [(1, 51), (2, 51), (3, 52), (4, 16)];
    for (s, cnt) in specs {
        for e in 1..=cnt {
            items.push(RenameItem {
                src: PathBuf::from(format!("/src/S{}/bc_s{:02}e{:02}.mkv", s, s, e)),
                dst: PathBuf::from(format!(
                    "/dst/黑色五叶草 (2017)/Season {:02}/黑色五叶草 S{:02}E{:02}.mkv",
                    s, s, e
                )),
                kind: ItemKind::Main,
            });
        }
    }

    let (reconciled, cols, warn) = reconcile_tv_episodes(
        items,
        |_| {
            Ok(HashMap::from([
                (0, "特别篇".to_string()),
                (1, "第 1 季".to_string()),
                (2, "第 2 季".to_string()),
            ]))
        },
        |_, s| match s {
            0 => Ok(HashMap::from([
                (1, "夜见四重奏".to_string()),
                (2, "全魔法骑士感恩节庆典".to_string()),
            ])),
            1 => Ok((1..=170).map(|e| (e, format!("第{}集", e))).collect()),
            2 => Ok((1..=26).map(|e| (e, format!("S2第{}集", e))).collect()),
            _ => Ok(HashMap::new()),
        },
        73223,
    );
    assert!(warn.is_none(), "unexpected warning: {:?}", warn);
    assert!(cols.is_empty(), "unexpected collisions: {:?}", cols);
    assert_eq!(reconciled.len(), 170);

    let dsts: Vec<String> = reconciled
        .iter()
        .map(|it| it.dst.to_string_lossy().replace('\\', "/"))
        .collect();
    assert!(dsts.iter().all(|d| d.contains("/Season 01/")));
    assert!(dsts.iter().any(|d| d.ends_with("黑色五叶草 S01E01.mkv")));
    assert!(dsts.iter().any(|d| d.ends_with("黑色五叶草 S01E52.mkv")));
    assert!(dsts.iter().any(|d| d.ends_with("黑色五叶草 S01E103.mkv")));
    assert!(dsts.iter().any(|d| d.ends_with("黑色五叶草 S01E170.mkv")));

    // 3. Guard against false-folding an ongoing multi-season show:
    // Local S01(1..12) + S02(1..11) vs TMDB S01(24) + S02(10) must NOT collapse S02 into S01E13..E23!
    let mut ongoing_items = Vec::new();
    for (s, cnt) in [(1, 12), (2, 11)] {
        for e in 1..=cnt {
            ongoing_items.push(RenameItem {
                src: PathBuf::from(format!("/src/S{}/show_s{:02}e{:02}.mkv", s, s, e)),
                dst: PathBuf::from(format!(
                    "/dst/OngoingShow (2024)/Season {:02}/OngoingShow S{:02}E{:02}.mkv",
                    s, s, e
                )),
                kind: ItemKind::Main,
            });
        }
    }
    let (ongoing_out, ongoing_cols, ongoing_warn) = reconcile_tv_episodes(
        ongoing_items,
        |_| {
            Ok(HashMap::from([
                (1, "Season 1".to_string()),
                (2, "Season 2".to_string()),
            ]))
        },
        |_, s| match s {
            1 => Ok((1..=24).map(|e| (e, format!("S1E{}", e))).collect()),
            2 => Ok((1..=10).map(|e| (e, format!("S2E{}", e))).collect()),
            _ => Ok(HashMap::new()),
        },
        99999,
    );
    assert!(ongoing_warn.is_none());
    assert!(ongoing_cols.is_empty());
    let s1_cnt = ongoing_out
        .iter()
        .filter(|it| it.dst.to_string_lossy().replace('\\', "/").contains("/Season 01/"))
        .count();
    let s2_cnt = ongoing_out
        .iter()
        .filter(|it| it.dst.to_string_lossy().replace('\\', "/").contains("/Season 02/"))
        .count();
    assert_eq!(s1_cnt, 12);
    assert_eq!(s2_cnt, 11);
}
