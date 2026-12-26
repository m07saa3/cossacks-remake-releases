//! Сверка модели наций с оригиналом, планка **data** (допуск ноль).
//!
//! Эталон — `docs/spec/nations.md` и сами скрипты Cossacks 3
//! (`data/scripts/lib/country.script`, cp1251). Каждое ожидание ниже несёт
//! ссылку `файл:строка`.

use data::nation::{self, ai_role, category, dlc, Nation};

fn nations() -> Vec<Nation> {
    nation::all()
}

fn by_sid(sid: &str) -> Nation {
    nation::build(nation::cid_by_sid(sid).expect("нация есть в COUNTRY_SIDS"))
}

/// §13.1 — порядок cid посимвольно (`country.script:10-33`).
#[test]
fn cid_order_matches_script() {
    // Литерал списан со `_country_GetSIDByID` (country.script:10-33);
    // тот же порядок — country.script:47-71, 83-106, map.script:162-187.
    const EXPECTED: [&str; 24] = [
        "aus", "fra", "eng", "spa", "rus", "ukr", "pol", "swe", "pru", "ven", "tur", "alg", "mis",
        "net", "den", "por", "pie", "sax", "bav", "hun", "swi", "sco", "tat", "lit",
    ];
    assert_eq!(nation::COUNTRY_SIDS, EXPECTED);
    assert_eq!(nation::NUM_COUNTRIES, 24); // dmscript.global:120
    for (i, sid) in EXPECTED.iter().enumerate() {
        let cid = i as u8;
        assert_eq!(nation::sid_by_cid(cid), Some(*sid));
        assert_eq!(nation::cid_by_sid(sid), Some(cid));
        assert_eq!(nation::build(cid).sid, *sid);
    }
    assert_eq!(nation::sid_by_cid(24), None);
    assert_eq!(nation::cid_by_sid("spe"), None); // cid=-2 в оригинале, у нас нет
}

/// §13.2 — слот 0 всегда `null`, неизвестное имя даёт 0
/// (`country.script:2610`, `unit.script:441-451`).
#[test]
fn null_slot_is_zero() {
    for n in nations() {
        assert_eq!(n.members[0].sid, "null", "нация {}", n.sid);
        assert!(!n.members[0].enabled);
        assert_eq!(n.members[0].category, category::NONE);
        assert_eq!(n.id_of("null"), 0);
        assert_eq!(n.id_of("такого-объекта-нет"), 0);
        assert_eq!(n.sid_of(0), "null");
        assert!(!n.is_member(""));
        assert!(!n.is_member("такого-объекта-нет"));
    }
}

/// §11 — ростер не переполняет `gc_country_maxmembers`
/// (`country.script:328-329`, dmscript.global:708).
#[test]
fn roster_fits_capacity() {
    for n in nations() {
        assert!(
            n.members.len() <= nation::MAX_MEMBERS,
            "{}: {} членов",
            n.sid,
            n.members.len()
        );
    }
    // Максимум по факту — Австрия (спека §11).
    let max = nations().iter().map(|n| n.members.len()).max().unwrap();
    assert_eq!(max, 63);
}

/// §5 «Итог по нациям» — число членов, из них enabled, и распределение по
/// категориям палитры. Получено прогоном секции MEMBERS
/// (`country.script:2609-2909`) для каждого набора флагов.
#[test]
fn member_counts_match_spec() {
    /// (cid, всего, enabled, инф, кав, дип, арт, флот, зда, без категории)
    type Counts = (
        u8,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    );
    const T: [Counts; 24] = [
        (0, 63, 60, 13, 7, 8, 4, 6, 18, 7),
        (1, 62, 59, 12, 7, 8, 4, 6, 18, 7),
        (2, 61, 58, 12, 6, 8, 4, 6, 18, 7),
        (3, 61, 57, 12, 6, 8, 4, 6, 18, 7),
        (4, 60, 57, 11, 6, 8, 4, 6, 18, 7),
        (5, 43, 40, 3, 4, 8, 3, 4, 15, 6),
        (6, 62, 58, 11, 8, 8, 4, 6, 18, 7),
        (7, 61, 58, 11, 7, 8, 4, 6, 18, 7),
        (8, 61, 57, 12, 6, 8, 4, 6, 18, 7),
        (9, 60, 57, 11, 6, 8, 4, 6, 18, 7),
        (10, 53, 50, 8, 4, 8, 3, 6, 17, 7),
        (11, 49, 46, 7, 2, 8, 3, 5, 17, 7),
        (12, 17, 16, 5, 0, 0, 0, 0, 11, 1),
        (13, 60, 57, 11, 6, 8, 4, 6, 18, 7),
        (14, 60, 57, 11, 6, 8, 4, 6, 18, 7),
        (15, 61, 58, 12, 6, 8, 4, 6, 18, 7),
        (16, 60, 57, 11, 6, 8, 4, 6, 18, 7),
        (17, 61, 57, 11, 7, 8, 4, 6, 18, 7),
        (18, 60, 57, 11, 6, 8, 4, 6, 18, 7),
        (19, 60, 58, 12, 5, 8, 4, 6, 18, 7),
        (20, 61, 58, 12, 6, 8, 4, 6, 18, 7),
        (21, 53, 50, 8, 3, 8, 4, 5, 18, 7),
        (22, 42, 39, 0, 1, 8, 4, 4, 18, 7),
        (23, 42, 39, 0, 1, 8, 4, 4, 18, 7),
    ];
    for (cid, total, enabled, inf, cav, dip, art, ships, bld, nocat) in T {
        let n = nation::build(cid);
        let got_enabled = n.members.iter().filter(|m| m.enabled).count();
        let got_nocat = n
            .members
            .iter()
            .filter(|m| m.category == category::NONE)
            .count();
        assert_eq!(n.members.len(), total, "{}: всего членов", n.sid);
        assert_eq!(got_enabled, enabled, "{}: enabled", n.sid);
        assert_eq!(n.enabled.len(), enabled, "{}: плоский enabled", n.sid);
        assert_eq!(n.palette(category::INFANTRY).len(), inf, "{}: инф", n.sid);
        assert_eq!(n.palette(category::CAVALRY).len(), cav, "{}: кав", n.sid);
        assert_eq!(n.palette(category::DIPLOMATIC).len(), dip, "{}: дип", n.sid);
        assert_eq!(n.palette(category::ARTILLERY).len(), art, "{}: арт", n.sid);
        assert_eq!(n.palette(category::SHIPS).len(), ships, "{}: флот", n.sid);
        assert_eq!(n.palette(category::BUILDINGS).len(), bld, "{}: зда", n.sid);
        assert_eq!(got_nocat, nocat, "{}: без категории", n.sid);
    }
}

/// §5 — полный ростер Австрии по порядку вызовов `country.script:2610-2901`.
/// Порядок = нумерация id прототипов, поэтому проверяется посимвольно.
#[test]
fn roster_aus_exact() {
    const EXPECTED: [&str; 63] = [
        "null",             // 2610
        "peaaus",           // 2655
        "pikeman",          // 2680
        "roundshier",       // 2681
        "pikeman18",        // 2690
        "musketeeraus",     // 2694
        "musketeer18",      // 2707
        "pandur",           // 2713
        "grenadier",        // 2720
        "officer",          // 2728
        "drummer",          // 2733
        "officer18",        // 2736
        "drummer18",        // 2739
        "priest",           // 2743
        "croat",            // 2749
        "hussar",           // 2754
        "reiter",           // 2773
        "cuirassier",       // 2775
        "dragoon",          // 2778
        "dragoon18",        // 2784
        "lightinfantrydip", // 2786
        "roundshierdip",    // 2787
        "grenadierdip",     // 2788
        "archerdip",        // 2791
        "cossacksichdip",   // 2792
        "dragoon18dip",     // 2793
        "fishboat",         // 2795
        "ferry",            // 2796
        "galley",           // 2797
        "yacht",            // 2801
        "frigate",          // 2802
        "battleship",       // 2812
        "cannon",           // 2814
        "howitzer",         // 2815
        "mortar",           // 2816
        "multicannon",      // 2818
        "auscen",           // 2823
        "aushou",           // 2824
        "ausbla",           // 2825
        "aussta",           // 2826
        "austem",           // 2827
        "ausaca",           // 2828
        "ausdip",           // 2829
        "ausbar",           // 2830
        "ausart",           // 2831
        "ausba2",           // 2833
        "eurmil",           // 2860
        "eursto",           // 2861
        "eurmar",           // 2862
        "eurpor",           // 2863
        "eurgol",           // 2864
        "euriro",           // 2865
        "eurcoa",           // 2866
        "eurtow",           // 2868
        "ukrwwa",           // 2870
        "ukrwga",           // 2871
        "eurswa",           // 2874
        "eursga",           // 2875
        "field",            // 2889
        "unitbox",          // 2890
        "lightcavalry",     // 2899
        "archerturdip",     // 2900
        "lightcavalrydip",  // 2901
    ];
    let n = by_sid("aus");
    let got: Vec<&str> = n.members.iter().map(|m| m.sid.as_str()).collect();
    assert_eq!(got, EXPECTED);
    // Аргументы 5/6/7 вызова у образцовых членов (country.script:2680-2681).
    assert_eq!(n.member("pikeman").unwrap().category, category::INFANTRY);
    assert_eq!(n.member("pikeman").unwrap().priority, 31);
    assert_eq!(n.member("pikeman").unwrap().airole, ai_role::INFANTRY17);
    assert_eq!(n.member("roundshier").unwrap().priority, 30);
    assert_eq!(n.member("roundshier").unwrap().airole, ai_role::UNIQ_INF17);
    // Ратуша: категория «Здания», приоритет 18, роль center (2823).
    assert_eq!(n.member("auscen").unwrap().category, category::BUILDINGS);
    assert_eq!(n.member("auscen").unwrap().priority, 18);
    assert_eq!(n.member("auscen").unwrap().airole, ai_role::CENTER);
}

/// §5 — полный ростер Украины: нация без казармы XVIII в., башни, линкора,
/// яхты/фрегата и мультиствольной пушки (`country.script:2832, 2867, 2811,
/// 2799, 2817`), зато с чайкой (`2894`).
#[test]
fn roster_ukr_exact() {
    const EXPECTED: [&str; 43] = [
        "null",             // 2610
        "peaukr",           // 2656
        "serdiuk",          // 2696
        "pope",             // 2741
        "cossacksich",      // 2747
        "cossackregister",  // 2762
        "hetman",           // 2763
        "lightinfantrydip", // 2786
        "roundshierdip",    // 2787
        "grenadierdip",     // 2788
        "archerdip",        // 2791
        "cossacksichdip",   // 2792
        "dragoon18dip",     // 2793
        "fishboat",         // 2795
        "ferry",            // 2796
        "galley",           // 2797
        "cannon",           // 2814
        "howitzer",         // 2815
        "mortar",           // 2816
        "ukrcen",           // 2823
        "ukrhou",           // 2824
        "ukrbla",           // 2825
        "ukrsta",           // 2826
        "ukrtem",           // 2827
        "ukraca",           // 2828
        "ukrdip",           // 2829
        "ukrbar",           // 2830
        "ukrart",           // 2831
        "rusmil",           // 2860
        "russto",           // 2861
        "rusmar",           // 2862
        "ukrpor",           // 2863
        "eurgol",           // 2864
        "euriro",           // 2865
        "eurcoa",           // 2866
        "ukrwwa",           // 2870
        "ukrwga",           // 2871
        "field",            // 2889
        "unitbox",          // 2890
        "chaika",           // 2894
        "lightcavalry",     // 2899
        "archerturdip",     // 2900
        "lightcavalrydip",  // 2901
    ];
    let n = by_sid("ukr");
    let got: Vec<&str> = n.members.iter().map(|m| m.sid.as_str()).collect();
    assert_eq!(got, EXPECTED);
}

/// §5 — полный ростер Шотландии: без галеры (`2797`), с framegun вместо
/// мультиствольной (`2820`), волынщик — барабанщик XVII в. (`2734`).
#[test]
fn roster_sco_exact() {
    const EXPECTED: [&str; 53] = [
        "null",             // 2610
        "peasco",           // 2662
        "pikemansco",       // 2684
        "musketeersco",     // 2701
        "archersco",        // 2704
        "swordsmansco",     // 2705
        "officersco",       // 2729
        "bagpiper",         // 2734
        "priest",           // 2743
        "raidersco",        // 2750
        "lancersco",        // 2772
        "lightinfantrydip", // 2786
        "roundshierdip",    // 2787
        "grenadierdip",     // 2788
        "archerdip",        // 2791
        "cossacksichdip",   // 2792
        "dragoon18dip",     // 2793
        "fishboat",         // 2795
        "ferry",            // 2796
        "yacht",            // 2801
        "frigate",          // 2802
        "battleship",       // 2812
        "cannon",           // 2814
        "howitzer",         // 2815
        "mortar",           // 2816
        "framegun",         // 2820
        "scocen",           // 2823
        "scohou",           // 2824
        "scobla",           // 2825
        "scosta",           // 2826
        "scotem",           // 2827
        "scoaca",           // 2828
        "scodip",           // 2829
        "scobar",           // 2830
        "scoart",           // 2831
        "scoba2",           // 2833
        "eurmil",           // 2860
        "eursto",           // 2861
        "eurmar",           // 2862
        "eurpor",           // 2863
        "eurgol",           // 2864
        "euriro",           // 2865
        "eurcoa",           // 2866
        "eurtow",           // 2868
        "ukrwwa",           // 2870
        "ukrwga",           // 2871
        "eurswa",           // 2874
        "eursga",           // 2875
        "field",            // 2889
        "unitbox",          // 2890
        "lightcavalry",     // 2899
        "archerturdip",     // 2900
        "lightcavalrydip",  // 2901
    ];
    let n = by_sid("sco");
    let got: Vec<&str> = n.members.iter().map(|m| m.sid.as_str()).collect();
    assert_eq!(got, EXPECTED);
    assert_eq!(n.member("bagpiper").unwrap().priority, 25);
    assert_eq!(n.member("bagpiper").unwrap().airole, ai_role::DRUMMER17);
    // У Англии то же имя — барабанщик XVIII в. (country.script:2738).
    let eng = by_sid("eng");
    assert_eq!(eng.member("bagpiper").unwrap().priority, 19);
    assert_eq!(eng.member("bagpiper").unwrap().airole, ai_role::DRUMMER18);
}

/// §5 — сценарная нация `mis` идёт отдельной веткой (`country.script:2612-2637`).
#[test]
fn roster_mis_exact() {
    const EXPECTED: [&str; 17] = [
        "null",             // 2610
        "peaaus",           // 2614
        "misdonkey",        // 2615
        "misflagman",       // 2616
        "misgeneral",       // 2617
        "mistrader",        // 2618
        "misblg",           // 2619
        "misblg2",          // 2620
        "miscauldron",      // 2621
        "mischest1",        // 2622
        "mischest2",        // 2623
        "miswel1",          // 2624
        "miswel2",          // 2625
        "miswel3",          // 2626
        "misyurt",          // 2627
        "mistent",          // 2628
        "miscommandcenter", // 2629
    ];
    let n = by_sid("mis");
    let got: Vec<&str> = n.members.iter().map(|m| m.sid.as_str()).collect();
    assert_eq!(got, EXPECTED);
    // У mis нет ни лимитов, ни апгрейдов, ни строёв (§11 спеки).
    assert!(n.unit_lock.is_empty());
    assert!(n.upgrades.is_empty());
    assert!(n.officers.is_empty());
    // Единственный fixedproduce — две сценарные постройки (2635-2636).
    assert_eq!(n.fixed_produce.len(), 1);
    let p = n.produce_of("peaaus").unwrap();
    assert_eq!(p.build.len(), 2);
    assert_eq!(p.build[0].sid, "misblg");
    assert_eq!((p.build[0].x, p.build[0].y), (6, 0));
    assert_eq!(p.build[1].sid, "misblg2");
    assert_eq!((p.build[1].x, p.build[1].y), (7, 0));
}

/// §13.4 — производство запрещено ровно в семи случаях.
#[test]
fn disabled_members_are_exactly_the_documented_cases() {
    for n in nations() {
        for m in &n.members {
            let expected_disabled = match m.sid.as_str() {
                "null" => true,                   // 2610
                "unitbox" => true,                // 2890 (тестовый)
                "pikeman" => n.sid == "spa",      // 2685
                "grenadier" => n.sid == "pru",    // 2720
                "cuirassier" => n.sid == "sax",   // 2775
                "dragoon" => n.sid == "pol",      // 2778
                "lightcavalry" => n.sid != "hun", // 2899
                _ => false,
            };
            assert_eq!(
                !m.enabled, expected_disabled,
                "{}: {} enabled={}",
                n.sid, m.sid, m.enabled
            );
            assert_eq!(n.is_enabled(&m.sid), m.enabled, "{}: {}", n.sid, m.sid);
        }
    }
    // Замещающие юниты у этих наций есть и они производятся.
    assert!(by_sid("spa").is_enabled("pikemanspa")); // 2908
    assert!(by_sid("pru").is_enabled("grenadierpru")); // 2907
    assert!(by_sid("sax").is_enabled("guardcavalrysax")); // 2759
    assert!(by_sid("pol").is_enabled("dragoonpol")); // 2904
    assert!(by_sid("hun").is_enabled("lightcavalry")); // 2899
}

/// §13.5 — категория `misc` пуста у всех, и «невидимые» члены имеют -1.
#[test]
fn palette_categories() {
    for n in nations() {
        assert!(
            n.palette(category::MISC).is_empty(),
            "{}: категория misc не пуста",
            n.sid
        );
        for sid in [
            "euriro", "eurcoa", "ukrwga", "eursga", "field", "unitbox", "null",
        ] {
            if let Some(m) = n.member(sid) {
                assert_eq!(m.category, category::NONE, "{}: {}", n.sid, sid);
                assert_eq!(m.priority, 0, "{}: {}", n.sid, sid);
            }
        }
        // Палитра не содержит члена с категорией -1 и содержит всех остальных.
        let in_palette: usize = (0..nation::NUM_PALETTE_CATEGORIES)
            .map(|c| n.palette(c as i8).len())
            .sum();
        let expect = n
            .members
            .iter()
            .filter(|m| m.category != category::NONE)
            .count();
        assert_eq!(in_palette, expect, "{}", n.sid);
    }
    // Ключи локали заголовков (showeditorcontrol.inc:31-37, gui.txt:203-216).
    assert_eq!(
        category::title_key(category::INFANTRY),
        Some("gui|placeunits.category.infantry")
    );
    assert_eq!(
        category::title_key(category::BUILDINGS),
        Some("gui|placeunits.category.buildings")
    );
    assert_eq!(category::title_key(category::NONE), None);
}

/// Порядок отрисовки палитры: приоритет по убыванию, при равном — порядок
/// объявления (`showeditorcontrol.inc:170-195`).
#[test]
fn palette_order_is_priority_then_declaration() {
    let n = by_sid("aus");
    let inf: Vec<&str> = n
        .palette_ordered(category::INFANTRY)
        .iter()
        .map(|e| e.sid.as_str())
        .collect();
    assert_eq!(
        inf,
        [
            "peaaus",       // 32
            "pikeman",      // 31
            "roundshier",   // 30
            "musketeeraus", // 28
            "officer",      // 26
            "drummer",      // 25
            "pikeman18",    // 24
            "pandur",       // 23
            "musketeer18",  // 22
            "grenadier",    // 21
            "officer18",    // 20
            "drummer18",    // 19
            "priest",       // 16
        ]
    );
    // Равные приоритеты (Дания: grenadierden 22 и musketeer18den 22) —
    // порядок объявления: 2709 раньше 2721.
    let den = by_sid("den");
    let ordered: Vec<&str> = den
        .palette_ordered(category::INFANTRY)
        .iter()
        .filter(|e| e.priority == 22)
        .map(|e| e.sid.as_str())
        .collect();
    assert_eq!(ordered, ["musketeer18den", "grenadierden"]);
}

/// §13.6 — ровно две записи `unitlock` у каждой не-`mis` нации
/// (`country.script:3118-3129`).
#[test]
fn unit_lock_matches_script() {
    for n in nations() {
        if n.sid == "mis" {
            assert!(n.unit_lock.is_empty());
            continue;
        }
        let dip = format!("{}dip", n.sid);
        assert_eq!(n.unit_lock.len(), 2, "{}", n.sid);
        assert_eq!(n.unit_lock[0].sid, dip); // 3120-3123
        assert_eq!(n.unit_lock[0].lock_sid, dip);
        assert_eq!(n.unit_lock[0].count, 1);
        assert_eq!(n.unit_lock[1].sid, "ferry"); // 3126-3129
        assert_eq!(n.unit_lock[1].lock_sid, "ferry");
        assert_eq!(n.unit_lock[1].count, 10);
        assert_eq!(n.lock_of("ferry").unwrap().count, 10);
        // Обе записи запирают тип ЕГО ЖЕ счётчиком. На этом держится
        // упрощение ядра: лимит лежит прямо на классе, а не парой
        // (id, lockid) — `crates/sim/src/classgen.rs::attach_production`
        // запись с `id <> lockid` молча пропускает. Если следующий срез
        // справочника такую запись принесёт, она должна упасть ЗДЕСЬ, а не
        // потеряться в ядре.
        assert!(
            n.unit_lock.iter().all(|l| l.sid == l.lock_sid),
            "{}: появился unitlock с id <> lockid — чинить attach_production",
            n.sid
        );
    }
}

/// §13.7 — разрешение «общих» имён (`country.script:2646-2652, 2839-2868`),
/// включая мёртвую ветку со складом Польши.
#[test]
fn common_names_resolve_as_in_script() {
    let cases = [
        // (sid, commonName, склад, рынок, порт, башня)
        ("rus", "rus", "russto", "rusmar", "ruspor", Some("rustow")),
        ("ukr", "rus", "russto", "rusmar", "ukrpor", None),
        ("tur", "tur", "tursto", "turmar", "turpor", Some("turtow")),
        ("alg", "tur", "tursto", "turmar", "turpor", Some("turtow")),
        ("spa", "eur", "spasto", "spamar", "eurpor", Some("eurtow")),
        ("por", "eur", "spasto", "spamar", "porpor", Some("eurtow")),
        // Польша: мёртвая ветка country.script:2839-2840 перетирается 2851.
        ("pol", "eur", "eursto", "eurmar", "eurpor", Some("eurtow")),
        ("aus", "eur", "eursto", "eurmar", "eurpor", Some("eurtow")),
    ];
    for (sid, common, sto, mar, port, tow) in cases {
        let n = by_sid(sid);
        assert_eq!(n.common_name(), common, "{sid}");
        assert_eq!(n.storehouse(), sto, "{sid}");
        assert_eq!(n.market(), mar, "{sid}");
        assert_eq!(n.port(), port, "{sid}");
        assert_eq!(n.tower().as_deref(), tow, "{sid}");
        assert_eq!(n.mill(), format!("{common}mil"), "{sid}");
        // Все они — члены нации.
        assert!(n.is_member(&n.storehouse()));
        assert!(n.is_member(&n.market()));
        assert!(n.is_member(&n.port()));
        assert!(n.is_member(&n.mill()));
        assert_eq!(
            n.is_member("eurtow") || n.is_member("rustow") || n.is_member("turtow"),
            tow.is_some()
        );
    }
}

/// §13.8 — доступность (`country.script:4227-4279`), ветка живой игры.
#[test]
fn availability_matches_script() {
    // cid < 12 — играбельны всегда (country.script:4239-4240).
    for cid in 0..12u8 {
        let a = nation::availability(cid, dlc::NONE);
        assert!(a.playable, "cid {cid}");
        assert!(a.visible_in_editor && a.visible_in_mp, "cid {cid}");
    }
    // mis — только редактор (country.script:4235-4236).
    let mis = nation::availability(nation::COUNTRY_IND_MIS, dlc::ALL);
    assert!(mis.visible_in_editor);
    assert!(!mis.playable && !mis.visible_in_mp);
    // net/den — без гейта (country.script:4245).
    for sid in ["net", "den"] {
        let a = by_sid(sid).availability(dlc::NONE);
        assert!(a.playable, "{sid}");
    }
    // DLC-нации: в живой игре ветка `not _net_IsReplay` даёт playable всегда
    // (country.script:4247, 4253, 4259).
    for sid in ["sax", "bav", "por", "hun", "pie", "swi"] {
        assert!(by_sid(sid).availability(dlc::NONE).playable, "{sid}");
    }
    // Шотландия — единственный реальный гейт: `and`, а не `or`
    // (country.script:4265), бит exp1 = 1 shl 6 (dmscript.global:1647).
    let sco_without = by_sid("sco").availability(dlc::ALL & !dlc::EXP1);
    assert!(!sco_without.playable);
    assert!(sco_without.visible_in_mp && !sco_without.visible_in_editor);
    let sco_with = by_sid("sco").availability(dlc::EXP1);
    assert!(sco_with.playable && sco_with.visible_in_editor && sco_with.visible_in_mp);
    // tat/lit в case не перечислены — недоступны при любом наборе DLC
    // (country.script:4244-4270); играть за них нельзя (решение владельца).
    for sid in ["tat", "lit"] {
        let a = by_sid(sid).availability(dlc::ALL);
        assert!(
            !a.playable && !a.visible_in_editor && !a.visible_in_mp,
            "{sid}"
        );
    }
    // Слоты tat/lit при этом существуют: индекс нации = id прототипа, удалять
    // их нельзя (unit.script:431-453).
    assert_eq!(nation::build(22).members.len(), 42);
    assert_eq!(nation::build(23).members.len(), 42);
}

/// §6 — сетка построек крестьянина (`country.script:2926-2951`).
#[test]
fn peasant_build_grid_matches_script() {
    let n = by_sid("aus");
    let p = n.produce_of("peaaus").expect("крестьянин — производитель");
    let cells: Vec<(&str, u8, u8)> = p.build.iter().map(|s| (s.sid.as_str(), s.x, s.y)).collect();
    assert_eq!(
        cells,
        [
            ("auscen", 2, 2), // 2926
            ("aushou", 0, 0), // 2927
            ("ausbla", 2, 1), // 2928
            ("aussta", 3, 1), // 2929
            ("austem", 4, 0), // 2930
            ("ausaca", 5, 1), // 2931
            ("ausdip", 0, 2), // 2932
            ("ausbar", 1, 1), // 2933
            ("ausba2", 1, 2), // 2937
            ("ausart", 4, 1), // 2938
            ("eurmil", 1, 0), // 2939
            ("eursto", 2, 0), // 2940
            ("eurmar", 0, 1), // 2941
            ("eurtow", 5, 2), // 2942
            ("eurpor", 5, 0), // 2943
            ("eurgol", 3, 0), // 2944
            ("ukrwwa", 3, 2), // 2947
            ("eurswa", 4, 2), // 2948
        ]
    );
    // Требования (country.script:2926-2951).
    assert!(n.requirements("auscen").is_empty());
    assert_eq!(n.requirements("aushou"), ["auscen"]);
    assert_eq!(n.requirements("aussta"), ["ausbla"]);
    assert_eq!(n.requirements("ausaca"), ["ausbar"]);
    assert_eq!(n.requirements("ausdip"), ["ausaca"]);
    assert_eq!(n.requirements("eurmar"), ["eurmil", "eursto"]);
    assert_eq!(n.requirements("eurpor"), ["eurmar"]);
    assert_eq!(n.requirements("eurtow"), ["eursto"]);
    // Шахты железа и угля закомментированы (2945-2946): напрямую не строятся.
    assert!(!p
        .build
        .iter()
        .any(|s| s.sid == "euriro" || s.sid == "eurcoa"));
    // Украина: ни башни, ни казармы XVIII в. в сетке.
    let ukr = by_sid("ukr");
    let up = ukr.produce_of("peaukr").unwrap();
    assert!(!up.build.iter().any(|s| s.sid.ends_with("tow")));
    assert!(!up.build.iter().any(|s| s.sid == "ukrba2"));
    assert_eq!(ukr.requirements("ukrpor"), ["rusmar"]);
}

/// §13.9 — казарма XVIII в. Шотландии открывается кузницей, а не эпохой
/// (`country.script:2934-2937`), у остальных — апгрейдом `<csid>cen.1`.
#[test]
fn sco_ba2_requires_smithy_not_century() {
    let sco = by_sid("sco");
    assert!(sco.is_member("scoba2"));
    assert_eq!(sco.requirements("scoba2"), ["scobla"]); // 2935

    // Апгрейда `scocen.1` у Шотландии нет и в оригинале
    // (country.script:3435: bhave18century исключает sco), то есть требование
    // `scoba2` = кузница и есть единственный путь.
    assert!(!sco.upgrades.iter().any(|u| u.id == "scocen.1"));
    assert!(by_sid("aus").upgrades.iter().any(|u| u.id == "auscen.1"));
    let aus = by_sid("aus");
    assert_eq!(aus.requirements("ausba2"), ["auscen.1"]); // 2937
}

/// §6 — производители нации и фильтрация «шаблонного» списка по членству
/// (`country.script:512`).
#[test]
fn producers_are_filtered_by_membership() {
    let aus = by_sid("aus");
    let producers: Vec<&str> = aus
        .fixed_produce
        .iter()
        .map(|f| f.producer.as_str())
        .collect();
    assert_eq!(
        producers,
        [
            "peaaus", // 2923
            "auscen", // 2954
            "aussta", // 2966
            "austem", // 3002
            "ausdip", // 3010
            "ausbar", // 3025
            "ausba2", // 3059
            "ausart", // 3092
            "eurpor", // 3101
            "eurmil", // 3114
        ]
    );
    // Ратуша производит только «своего» крестьянина (2956-2963).
    let cen = aus.produce_of("auscen").unwrap();
    assert_eq!(cen.build.len(), 1);
    assert_eq!(cen.build[0].sid, "peaaus");
    // Дипцентр: 6 наёмников + 2 early-bird, bEarlyBird=True (country.script:2575).
    assert_eq!(aus.produce_of("ausdip").unwrap().build.len(), 8);
    // Порт: линейный корабль в клетке x=6 (country.script:3111).
    let port = aus.produce_of("eurpor").unwrap();
    let bs = port.build.iter().find(|s| s.sid == "battleship").unwrap();
    assert_eq!((bs.x, bs.y), (6, 0));
    assert_eq!(aus.requirements("battleship"), ["ausart", "ausaca.29"]);
    assert_eq!(aus.requirements("frigate"), ["ausart", "ausaca.6"]);
    assert_eq!(aus.requirements("multicannon"), ["ausbla", "ausaca.19"]);

    // У Турции нет казармы XVIII в. — и производителя тоже
    // (country.script:2832, 3061).
    let tur = by_sid("tur");
    assert!(tur.produce_of("turba2").is_none());
    assert!(tur.is_member("turpor"));
    // tat: ни крестьян, ни пехоты, ни конницы — остаются четыре производителя.
    let tat = nation::build(22);
    let tat_producers: Vec<&str> = tat
        .fixed_produce
        .iter()
        .map(|f| f.producer.as_str())
        .collect();
    assert_eq!(tat_producers, ["tatdip", "tatart", "eurpor", "eurmil"]);
}

/// §5 — точечная сверка аргументов 5/6/7 вызова `_country_AddMember`
/// (категория / приоритет / роль ИИ) с матрицей ростера и шаблоном зданий из
/// спеки. Независимая от кода транскрипция: числа взяты из таблиц §5, а не из
/// реализации.
#[test]
fn member_arguments_match_spec_matrix() {
    // (нация, sid, категория, приоритет, роль ИИ)
    const T: [(&str, &str, i8, i16, u8); 49] = [
        // не-здания, матрица §5
        ("aus", "peaaus", 0, 32, ai_role::PEASANT),
        ("pol", "pikemanpol", 0, 31, ai_role::INFANTRY17),
        ("tur", "lightinfantry", 0, 30, ai_role::UNIQ_INF17),
        ("swe", "pikeman18swe", 0, 24, ai_role::PIKEMAN18),
        ("rus", "strelet", 0, 28, ai_role::MUSK17),
        ("alg", "archer", 0, 28, ai_role::ARCHER),
        ("sco", "archersco", 0, 28, ai_role::MUSK18),
        ("sco", "swordsmansco", 0, 28, ai_role::UNIQ_INF18),
        ("aus", "musketeer18", 0, 22, ai_role::MUSK18),
        ("aus", "pandur", 0, 23, ai_role::UNIQ_INF18),
        ("den", "grenadierden", 0, 22, ai_role::GRENADIER),
        ("pru", "grenadierpru", 0, 21, ai_role::GRENADIER),
        ("rus", "officerrus", 0, 26, ai_role::OFFICER17),
        ("pol", "officer18", 0, 20, ai_role::OFFICER18),
        ("rus", "drummerrus", 0, 25, ai_role::DRUMMER17),
        ("rus", "drummer18", 0, 19, ai_role::DRUMMER18),
        ("ukr", "pope", 0, 16, ai_role::PRIEST),
        ("pie", "padre", 0, 16, ai_role::PRIEST),
        ("tur", "archertur", 0, 26, ai_role::ARCHER),
        ("pol", "wingedhussar", 1, 32, ai_role::REITAR),
        ("pru", "hussarpru", 1, 19, ai_role::HUSSAR),
        ("ukr", "hetman", 1, 20, ai_role::NONE),
        ("aus", "cuirassier", 1, 20, ai_role::CUIRASSIER),
        ("fra", "dragoon18fra", 1, 18, ai_role::DRAGUN18),
        ("fra", "kingmusketeer", 1, 29, ai_role::UNIQ_CAV17),
        ("tur", "sipahi", 1, 31, ai_role::UNIQ_CAV17),
        ("swe", "hackapell", 1, 30, ai_role::UNIQ_CAV17),
        ("hun", "lightcavalry", 1, 25, ai_role::UNIQ_CAV17),
        ("aus", "lightinfantrydip", 2, 32, ai_role::LIGHT_DIP),
        ("aus", "roundshierdip", 2, 31, ai_role::ROUND_DIP),
        ("aus", "grenadierdip", 2, 30, ai_role::GRENDIP),
        ("aus", "cossacksichdip", 2, 28, ai_role::COSSACKDIP),
        ("aus", "dragoon18dip", 2, 27, ai_role::DRAGUNDIP),
        ("aus", "archerturdip", 2, 26, ai_role::NONE),
        ("aus", "lightcavalrydip", 2, 25, ai_role::NONE),
        ("aus", "fishboat", 4, 32, ai_role::BOAT),
        ("aus", "ferry", 4, 31, ai_role::FERRY),
        ("aus", "galley", 4, 29, ai_role::GALLEY),
        ("aus", "battleship", 4, 27, ai_role::LINESHIP),
        ("tur", "yachttur", 4, 30, ai_role::YACHT),
        ("ukr", "chaika", 4, 28, ai_role::FRIGATE),
        ("aus", "cannon", 3, 32, ai_role::CANNON),
        ("aus", "multicannon", 3, 29, ai_role::MBARREL),
        ("sco", "framegun", 3, 29, ai_role::MBARREL),
        ("aus", "ukrwwa", 5, 17, ai_role::NONE),
        ("aus", "eurgol", 5, 29, ai_role::MINEGOLD),
        ("aus", "euriro", -1, 0, ai_role::MINEIRON),
        ("aus", "eurcoa", -1, 0, ai_role::MINECOAL),
        ("aus", "field", -1, 0, ai_role::NONE),
    ];
    for (nat, sid, cat, pri, role) in T {
        let n = by_sid(nat);
        let m = n.member(sid).unwrap_or_else(|| panic!("{nat}: нет {sid}"));
        assert_eq!(m.category, cat, "{nat}/{sid}: категория");
        assert_eq!(m.priority, pri, "{nat}/{sid}: приоритет");
        assert_eq!(m.airole, role, "{nat}/{sid}: роль ИИ");
    }

    // Шаблон зданий §5 (country.script:2823-2833, 2860-2868), csid = код нации.
    const B: [(&str, i16, u8); 15] = [
        ("cen", 18, ai_role::CENTER),
        ("hou", 32, ai_role::HOUSE),
        ("bla", 24, ai_role::SMITH),
        ("sta", 23, ai_role::STABLE),
        ("tem", 28, ai_role::TEMPLE),
        ("aca", 21, ai_role::ACADEMI),
        ("dip", 20, ai_role::DIPCENTER),
        ("bar", 25, ai_role::BA17),
        ("art", 22, ai_role::ARTDEPO),
        ("ba2", 19, ai_role::BA18),
        ("mil", 31, ai_role::MILL),
        ("sto", 30, ai_role::STORE),
        ("mar", 26, ai_role::MARKET),
        ("por", 27, ai_role::PORT),
        ("tow", 15, ai_role::TOWER),
    ];
    let n = by_sid("aus");
    for (suffix, pri, role) in B {
        let sid = match suffix {
            "mil" => n.mill(),
            "sto" => n.storehouse(),
            "mar" => n.market(),
            "por" => n.port(),
            "tow" => n.tower().unwrap(),
            other => format!("aus{other}"),
        };
        let m = n.member(&sid).unwrap_or_else(|| panic!("нет {sid}"));
        assert_eq!(m.category, category::BUILDINGS, "{sid}: категория");
        assert_eq!(m.priority, pri, "{sid}: приоритет");
        assert_eq!(m.airole, role, "{sid}: роль ИИ");
    }
}

/// Роли ИИ, где нации меняют их местами (`country.script:2668-2677`,
/// `2789-2791`).
#[test]
fn ai_roles_swapped_for_tur_and_alg() {
    let tur = by_sid("tur");
    assert_eq!(
        tur.member("pikemantur").unwrap().airole,
        ai_role::INFANTRY17
    ); // 2670
    assert_eq!(
        tur.member("lightinfantry").unwrap().airole,
        ai_role::UNIQ_INF17
    ); // 2671
    let alg = by_sid("alg");
    assert_eq!(
        alg.member("pikemantur").unwrap().airole,
        ai_role::UNIQ_INF17
    ); // 2675
    assert_eq!(
        alg.member("lightinfantry").unwrap().airole,
        ai_role::INFANTRY17
    ); // 2676
    assert_eq!(alg.member("archerdip").unwrap().airole, ai_role::NONE); // 2790
    assert_eq!(tur.member("archerdip").unwrap().airole, ai_role::ARCHER); // 2789
}

/// Сериализация нации в RON и обратно — модель целиком в snapshot-совместимых
/// типах (без float, без HashMap).
#[test]
fn nation_round_trips_through_ron() {
    let n = by_sid("ukr");
    let text = ron::ser::to_string(&n).expect("сериализация");
    let back: Nation = ron::from_str(&text).expect("десериализация");
    assert_eq!(n, back);
}
