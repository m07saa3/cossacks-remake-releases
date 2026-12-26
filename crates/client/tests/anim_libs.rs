//! Реестр библиотек циклов (`coverage/anim.ron`) против ПРОДУКТОВЫХ путей
//! загрузки клиента.
//!
//! Статус `client` у записи означает ровно одно: клиент ДОХОДИТ до этой
//! библиотеки и крутит её кадры. Проверяется это не памятью агента и не
//! списком имён, а тем же кодом, которым кадры читает продукт:
//! [`importer::anim_lib_of`] — это `ObjectRefs::aaf_path`, то есть буквально
//! строка из загрузчика модели ([`importer::load_model`]).
//!
//! Потребители библиотек в клиенте:
//!
//! 1. **боевые классы** — `world.classes[..].sid` → `bake_class`
//!    (`render/mod.rs`), кадры уходят в VAT, состояния — в ACL-проигрыватель
//!    (`tests/acl_states.rs`). Для обломков отдельный меш
//!    `<sid>_death` и свой переход `wreck::Clip::resolve`;
//! 2. **анимированные детали зданий** — `<actor>anim`/`anim2`
//!    (`importer::building_anim_sid`), меш на кадр цикла `idle`
//!    (`buildings::warm::parse_anim`), кадр меняется по времени
//!    (`buildings/lifecycle.rs:128`), а также створки ворот
//!    (`gate_door` и клипы `open`/`close`) и буй порта (кадры `.tlf`);
//! 3. **мировой маркер** `misc/movearrow` (`marker.rs`).
//!
//! Загрузить модель недостаточно. Например, без контроллера
//! `framegun_death` отображается статично и остаётся в `core`.

use client::logic::anim::wreck;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn game_dir() -> Option<PathBuf> {
    importer::find_game_dir(None).ok()
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// Библиотека → кто её тянет. Порядок обхода — порядок продуктовых
/// потребителей, первый занявший имя и остаётся его владельцем.
fn played(dir: &Path) -> BTreeMap<String, String> {
    let root = repo_root();
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let add = |lib: Option<String>, who: String, out: &mut BTreeMap<String, String>| {
        if let Some(l) = lib {
            out.entry(l).or_insert(who);
        }
    };

    // 1. Боевые классы: ровно тот список sid, что клиент печёт в VAT.
    let db = sim::classgen::SpecDb::load(&root.join("extracted/units.ron")).expect("units.ron");
    let binder = importer::acl::AnimBinder::load(dir);
    for c in sim::classgen::build(&db) {
        add(
            importer::anim_lib_of(dir, importer::RACE_UNITS, &c.sid),
            format!("unit {}", c.sid),
            &mut out,
        );
        if let Some(name) = wreck::sid(&c.sid) {
            let object = binder.object(name).expect("объект обломка");
            let model = importer::load_unit(dir, name).expect("меш обломка");
            if wreck::Clip::resolve(&object, model.frame_count() as u32).is_some() {
                add(object.aaf_lib, format!("wreck {name}"), &mut out);
            }
        }
    }

    // 2. Здания: корпус (циклов у него, как правило, нет) и обе анимированные
    //    детали. Список классов — тот же, по которому идёт прогрев палитры
    //    (`buildings::warm::warm_buildings` берёт `world.building_classes`).
    let bdb =
        sim::classgen::BuildingDb::load(&root.join("extracted/buildings.ron")).expect("buildings");
    for b in sim::classgen::build_buildings(&bdb) {
        add(
            importer::anim_lib_of(dir, importer::RACE_BUILDINGS, &b.sid),
            format!("building {}", b.sid),
            &mut out,
        );
        for i in 0..2u8 {
            if let Some(child) = importer::building_anim_sid(dir, &b.sid, i) {
                add(
                    importer::anim_lib_of(dir, importer::RACE_BUILDINGS, &child),
                    format!("anim {child}"),
                    &mut out,
                );
            }
        }
        if b.bgate {
            for v in 14..=17 {
                if let Some((sid, _)) = client::logic::detail::gate_door(&b.sid, v) {
                    add(
                        importer::anim_lib_of(dir, importer::RACE_BUILDINGS, sid),
                        format!("gate {sid}"),
                        &mut out,
                    );
                }
            }
        }
        if b.usage == sim::building::USAGE_PORT {
            let buoy = client::logic::detail::BUOY;
            add(
                importer::anim_lib_of(dir, importer::RACE_MISC, buoy),
                format!("port {}", b.sid),
                &mut out,
            );
        }
    }

    // 3. Мировые маркеры и узлы среды (у среды циклов нет — но проверяется
    //    это здесь, а не верой).
    for sid in ["movearrow", "rallypoint"] {
        add(
            importer::anim_lib_of(dir, importer::RACE_MISC, sid),
            format!("misc {sid}"),
            &mut out,
        );
    }
    for sid in [
        "field",
        "pine",
        "landstone",
        "minegold",
        "mineiron",
        "minecoal",
        "pinestump",
    ] {
        add(
            importer::anim_lib_of(dir, importer::RACE_ENV, sid),
            format!("env {sid}"),
            &mut out,
        );
    }
    out
}

/// Записи реестра по состояниям. `coverage/anim.ron` читается построчно
/// нарочно: тест обязан видеть ФАЙЛ, а не структуру, иначе он проверял бы сам
/// себя.
fn coverage_states() -> BTreeMap<String, String> {
    let ron =
        std::fs::read_to_string(repo_root().join("coverage/anim.ron")).expect("coverage/anim.ron");
    let mut out = BTreeMap::new();
    let mut key = String::new();
    for line in ron.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('"') {
            if let Some(name) = rest.split('"').next() {
                key = name.to_string();
            }
        }
        if let Some(state) = t.strip_prefix("state: ").and_then(|s| s.strip_suffix(',')) {
            if !key.is_empty() {
                out.insert(std::mem::take(&mut key), state.to_string());
            }
        }
    }
    out
}

/// Статус `client` = «клиент это играет», буква в букву.
///
/// Тест двусторонний нарочно. Лишняя запись `client` — враньё о готовности
/// (процент покрытия тем и меряется); недостающая — потерянная работа.
#[test]
#[ignore = "requires the internal coverage registry"]
fn registry_client_status_is_exactly_what_the_client_plays() {
    let Some(dir) = game_dir() else { return };
    let played = played(&dir);
    let states = coverage_states();

    let marked: BTreeSet<&str> = states
        .iter()
        .filter(|(_, s)| *s == "client")
        .map(|(k, _)| k.as_str())
        .collect();
    // Библиотеки, которых нет в реестре (папка `pfx` — не файл), в сверку не
    // идут: реестр перечисляет `.aaf`, а не всё подряд.
    let plays: BTreeSet<&str> = played
        .keys()
        .map(String::as_str)
        .filter(|k| states.contains_key(*k))
        .collect();

    let lost: Vec<&&str> = plays.difference(&marked).collect();
    let lied: Vec<&&str> = marked.difference(&plays).collect();
    assert!(
        lost.is_empty(),
        "клиент играет, а в реестре не `client`: {lost:?}"
    );
    assert!(
        lied.is_empty(),
        "в реестре `client`, а клиент не проигрывает: {lied:?}"
    );
}

/// Каждая библиотека, до которой клиент доходит, обязана РЕЗОЛВИТЬСЯ: файл на
/// месте и в нём есть циклы. Пустой `.aaf` дал бы «анимацию» из нуля кадров, и
/// заметить это можно было бы только глазами.
#[test]
fn every_played_library_resolves_to_a_real_file_with_cycles() {
    let Some(dir) = game_dir() else { return };
    let libs = importer::load_all_anim_cycles(&dir).libs;
    let played = played(&dir);
    // Счёт нужен затем, чтобы тест нельзя было пройти пустотой: сломайся
    // резолв `.aaf` целиком — обход ниже стал бы вырожденным и молчал.
    // 169 = 110 боевых классов + 49 деталей + 4 створки + 4 обломка + буй + маркер приказа. Девять
    // корпусов прибавились с водными классами ядра (N-K81); ту же 110 считает
    // независимо `acl_states::every_built_class_reaches_the_acl_player`.
    assert_eq!(
        played.len(),
        169,
        "потребителей библиотек стало другое число"
    );
    for (lib, who) in played {
        let Some(cycles) = libs.get(&lib) else {
            panic!("{who}: библиотека {lib} не читается");
        };
        assert!(!cycles.is_empty(), "{who}: в {lib} нет ни одного цикла");
    }
}

/// Анимированная деталь здания играет цикл `idle` — и он обязан существовать
/// и целиком лежать внутри кадров меша.
///
/// Идём продуктовым вызовом `importer::load_building_anim`: ровно его зовёт
/// `buildings::warm::parse_anim`, и берём из результата ровно те два поля,
/// которые он берёт.
#[test]
fn building_details_have_an_idle_cycle_inside_the_mesh() {
    let Some(dir) = game_dir() else { return };
    let root = repo_root();
    let bdb =
        sim::classgen::BuildingDb::load(&root.join("extracted/buildings.ron")).expect("buildings");
    let mut checked = 0usize;
    for b in sim::classgen::build_buildings(&bdb) {
        for i in 0..2u8 {
            let Some(child) = importer::building_anim_sid(&dir, &b.sid, i) else {
                continue;
            };
            let m = importer::load_building_anim(&dir, &b.sid, i)
                .unwrap_or_else(|e| panic!("{child}: деталь не загрузилась ({e:#})"));
            let idle = m
                .cycles
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case("idle"))
                .unwrap_or_else(|| panic!("{child}: нет цикла idle — крутить нечего"));
            assert!(
                (idle.end as usize) < m.frames.len(),
                "{child}: цикл idle {}..{} шире меша ({} кадров)",
                idle.start,
                idle.end,
                m.frames.len()
            );
            assert!(idle.end > idle.start, "{child}: цикл idle вырожден");
            checked += 1;
        }
    }
    // 52 детали на 49 библиотек: вторая деталь угольной шахты берёт файлы
    // золотой (`eurcoaanim2` → `eurgolanim`), и так же дублируются ещё две.
    assert_eq!(checked, 52, "число анимированных деталей у зданий");
}

#[test]
fn wreck_models_have_their_own_mesh_and_only_registered_clips_play() {
    let Some(dir) = game_dir() else { return };
    let binder = importer::acl::AnimBinder::load(&dir);
    assert!(wreck::sid("pikeman").is_none());
    // data/animations/aaf/<sid>_death.aaf:3, acl.lib:26,118,150,166.
    for (live, end) in [
        ("cannon", 33),
        ("howitzer", 23),
        ("mortar", 29),
        ("multicannon", 26),
        ("framegun", 33),
    ] {
        let name = wreck::sid(live).unwrap();
        assert_eq!(name, format!("{live}_death"));
        let model = importer::load_unit(&dir, name).unwrap();
        assert_eq!(model.sid, name);
        if live == "mortar" {
            assert_eq!(model.scale.xyz, [0.38; 3]);
        }
        let object = binder.object(name).unwrap();
        assert_eq!(object.interval_ms, 33);
        let cycle = object.clip("death").unwrap();
        assert_eq!((cycle.start, cycle.end), (1, end));
        let rows = model.frame_count() as u32;
        assert!(end < rows);
        let clip = wreck::Clip::resolve(&object, rows);
        if live == "framegun" {
            assert!(clip.is_none());
            continue;
        }
        assert!(wreck::Clip::resolve(&object, end).is_none());
        let clip = clip.unwrap();
        let sample = clip.pose(123, 10.).current;
        assert_eq!((sample.start, sample.len), (1, end));
        assert_eq!(sample.phase, (end - 1) as f32);
    }
}

/// Мировой маркер приказа: `marker.rs` печёт кадры цикла `idle` из
/// `movearrow.aaf`.
#[test]
fn move_arrow_plays_its_own_library() {
    let Some(dir) = game_dir() else { return };
    assert_eq!(
        importer::anim_lib_of(&dir, importer::RACE_MISC, "movearrow").as_deref(),
        Some("movearrow")
    );
    let m = importer::load_model(&dir, importer::RACE_MISC, "movearrow").expect("movearrow");
    let idle = m
        .cycles
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("idle"))
        .expect("цикл idle стрелки");
    // `movearrow.aaf:3` — "idle",1,23; кадры адресуются с единицы.
    assert_eq!((idle.start, idle.end), (1, 23));
    assert!((idle.end as usize) < m.frames.len());
}

/// Что клиент НЕ проигрывает — списком, по группам. Это не «прочее»: каждая
/// строка тут — незакрытая работа или парк, и молча уехать из этого списка
/// запись не должна (уедет — упадёт верхний тест, попадёт лишняя — этот).
#[test]
#[ignore = "requires the internal coverage registry"]
fn the_libraries_the_client_never_plays_are_the_known_list() {
    let Some(dir) = game_dir() else { return };
    let played = played(&dir);
    let states = coverage_states();
    let rest: BTreeSet<&str> = states
        .keys()
        .map(String::as_str)
        .filter(|k| !played.contains_key(*k))
        .collect();

    // Флот: КОРПУСА с N-K81 играются (водные классы ядра) и из списка ушли —
    // здесь остаётся только оснастка. Паруса, флаги и вёсла — отдельные
    // объекты, клиент их пока не подставляет: это долг, а не парк.
    let fleet = [
        "battleship_flag",
        "battleship_sail",
        "chaika_flag",
        "chaikaa",
        "frigate_flag",
        "frigate_sail",
        "galley_flag",
        "galley_paddle",
        "galley_sail",
        "xebec_flag",
        "xebec_sail",
        "yacht_flag",
        "yacht_sail",
        "yachttur_sail",
    ];
    // Прибрежная экономика: сами `ferry`/`fishboat` с N-K81 играются, без
    // потребителя остались их подвижные части.
    let coast = [
        "ferry_ladder",
        "ferry_paddle",
        "ferrya",
        "fishboat_paddle",
        "fishboata",
    ];
    // Есть меш, но без записи в acl.lib контроллер не доказан.
    let wrecks = ["framegun_death"];
    // Прочее без потребителя: воздушный шар и четвёрка
    // «сценарных» объектов (осёл торговца, знаменосец, генерал, торговец) —
    // классов под них в мире нет.
    let misc = [
        "balloon",
        "misdonkey",
        "misflagman",
        "misgeneral",
        "mistrader",
    ];

    let mut known: Vec<&str> = Vec::new();
    known.extend(fleet);
    known.extend(coast);
    known.extend(wrecks);
    known.extend(misc);
    let known: BTreeSet<&str> = known.into_iter().collect();
    assert_eq!(rest, known, "список библиотек без потребителя изменился");

    // И ни одна из них не смеет утверждать, что клиент её проигрывает.
    //
    // Допустимых ответов ДВА, и разница между ними содержательна:
    // `core` — «перенесено в ядро, клиент ещё не дошёл» (долг, работа впереди);
    // `out_of_scope` — «решением владельца делать не будем» (работы не будет,
    // запись выведена из знаменателя покрытия). Флот `xebec`/`yacht`/`yachttur`
    // переведён во второй решением владельца 2026-08-26 — граница парка
    // расширена по находке этого же кирпича. Запрещён здесь ровно один ответ:
    // `client` (и `accepted`) — то есть враньё о готовности.
    for id in &rest {
        let st = states.get(*id).map(String::as_str);
        assert!(
            matches!(st, Some("core") | Some("out_of_scope")),
            "{id}: клиент библиотеку не проигрывает — нужен core или out_of_scope, а не {st:?}"
        );
    }
}
