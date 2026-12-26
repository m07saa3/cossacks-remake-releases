//! Стадии недостроя: сходится ли правило клиента с ЖИВЫМИ файлами игры.
//!
//! Чистое правило «прогресс → стадия» проверено в модуле
//! [`client::logic::construct`]; здесь второй конец — те меши, которые правило
//! называет, действительно лежат в актёрах Cossacks 3, а те, которых по правилу
//! быть не должно (третья стадия стены, стадии ворот, леса стены), там
//! отсутствуют. Без копии игры тест молча пропускается — как соседние тесты
//! импортёра.
//!
//! Спеки: `docs/spec/construction-visual.md` §5.1, §11.5, §12.5,
//! `docs/spec/world-effects.md` §3.1-3.2, §8.

use client::logic::construct;
use importer::BuildStage;
use sim::building::{BuildingClass, Footprint};
use sim::map::Map;
use std::path::{Path, PathBuf};

fn game_dir() -> Option<PathBuf> {
    importer::find_game_dir(None).ok()
}

/// Имя файла меша без расширения (`…\ausbar1.osm` → `ausbar1`).
fn stem(p: &Path) -> String {
    p.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

/// Текст скрипта игры (cp1251; латиница и цифры совпадают с ASCII, кириллица
/// живёт только в комментариях — читаем lossy).
fn script(dir: &Path, rel: &str) -> String {
    let bytes = std::fs::read(dir.join("data").join("scripts").join(rel)).expect("файл скрипта");
    String::from_utf8_lossy(&bytes).into_owned()
}

/// §11.5: у обычного здания четыре стадии корпуса `<actor>1..4` и столько же
/// лесов `<actor>1..4a` с материалом `scaffold`; пороги прогресса — 0, 0.25,
/// 0.5, 0.75.
#[test]
fn regular_building_has_four_stages_with_scaffold() {
    let Some(dir) = game_dir() else { return };
    // Прогресс → ожидаемое имя меша (`ausbar.actor:4-19`).
    let cases = [
        (0.0_f32, "ausbar1"),
        (0.24, "ausbar1"),
        (0.25, "ausbar2"),
        (0.5, "ausbar3"),
        (0.75, "ausbar4"),
        (0.99, "ausbar4"),
    ];
    for (progress, want) in cases {
        let stage = construct::body_stage(progress, false, false);
        assert_eq!(
            construct::body_mesh_name("ausbar", stage),
            format!("{want}.mesh"),
            "прогресс {progress}"
        );
        let body = importer::load_building_stage(&dir, "ausbar", stage)
            .unwrap_or_else(|e| panic!("прогресс {progress}: корпус не загрузился: {e:#}"));
        assert_eq!(stem(&body.mesh_path), want, "прогресс {progress}");
        assert!(!body.frames.is_empty(), "пустой меш стадии {want}");

        // Леса: тот же суффикс + `a`, текстура `constructor/scaffold.dds`.
        assert!(construct::has_child(false, false));
        let child = importer::load_building_child(&dir, "ausbar", stage)
            .unwrap_or_else(|e| panic!("прогресс {progress}: лесов нет: {e:#}"));
        assert_eq!(stem(&child.mesh_path), format!("{want}a"));
        assert_eq!(construct::child_material(stage), "scaffold");
        let tex = child
            .texture_path
            .as_ref()
            .expect("у лесов есть текстура")
            .to_string_lossy()
            .to_lowercase();
        assert!(tex.contains("scaffold"), "текстура лесов: {tex}");
        assert!(
            !tex.contains("scaffoldw"),
            "зимнего материала у лесов не бывает: скрипт ставит строку 'scaffold' \
             без сезонного суффикса (ontagstates.inc:257), {tex}"
        );
    }
    // Пятой стадии в актёре нет — правило и не может её попросить.
    assert!(
        importer::load_building_stage(&dir, "ausbar", BuildStage::Under(4)).is_err(),
        "у обычного здания стадий ровно четыре"
    );
    // Готовое: меш без суффикса, ребёнок — детализация `detail`.
    let done = construct::body_stage(1.0, true, false);
    let body = importer::load_building_stage(&dir, "ausbar", done).unwrap();
    assert_eq!(stem(&body.mesh_path), "ausbar");
    let child = importer::load_building_child(&dir, "ausbar", done).unwrap();
    assert_eq!(stem(&child.mesh_path), "ausbara");
    assert_eq!(construct::child_material(done), "detail");
    assert!(child
        .texture_path
        .as_ref()
        .unwrap()
        .to_string_lossy()
        .to_lowercase()
        .contains("detail"));
}

/// §8 п. 2: у стены стадий ровно ДВЕ (`1 + stage div 3`). Меши лежат у
/// ВАРИАЦИИ, а не у голого sid: `eurswa_01.prop` → `LODActorName = eurswa_v1`
/// → `eurswa_v11.mesh`, `eurswa_v12.mesh` — и третьей в актёре нет.
#[test]
fn wall_has_exactly_two_stages_and_no_scaffold() {
    let Some(dir) = game_dir() else { return };
    // Порог — СЕРЕДИНА прогресса: скриптовые стадии 1,2 дают меш 1, стадии
    // 3,4 — меш 2 (`ontagstates.inc:242-248`).
    for (progress, want) in [
        (0.0_f32, "eurswa_v11"),
        (0.49, "eurswa_v11"),
        (0.5, "eurswa_v12"),
        (0.74, "eurswa_v12"),
        (0.75, "eurswa_v12"),
        (0.99, "eurswa_v12"),
    ] {
        let stage = construct::body_stage(progress, false, true);
        let body = importer::load_building_stage(&dir, "eurswa_01", stage)
            .unwrap_or_else(|e| panic!("стена, прогресс {progress}: {e:#}"));
        assert_eq!(stem(&body.mesh_path), want, "прогресс {progress}");
    }
    assert!(
        importer::load_building_stage(&dir, "eurswa_01", BuildStage::Under(2)).is_err(),
        "третьей стадии у стены нет — потому формула и делит на 3"
    );
    // Излом с другим актёром (`eurswa_07` → `eurswa_turnmirror`) — те же две.
    for (stage, want) in [
        (BuildStage::Under(0), "eurswa_turnmirror1"),
        (BuildStage::Under(1), "eurswa_turnmirror2"),
    ] {
        let body = importer::load_building_stage(&dir, "eurswa_07", stage).unwrap();
        assert_eq!(stem(&body.mesh_path), want);
    }
    // Лесов у стены нет: авточайлда в `.prop` нет вовсе, attach-актёра тоже.
    assert!(!construct::has_child(true, false));
    assert!(
        importer::load_building_child(&dir, "eurswa_01", BuildStage::Under(0)).is_err(),
        "attach-актёра `eurswa_v1a` в игре не существует"
    );
    let prop = std::fs::read_to_string(
        dir.join("data")
            .join("objects")
            .join("buildings")
            .join("eurswa_01.prop"),
    )
    .unwrap()
    .to_lowercase();
    assert!(
        !prop.contains("autochildrenproperty"),
        "у стены нет авточайлда — потому ветка лесов и пропускается (ontagstates.inc:253)"
    );
}

/// Ворота: `bwall` у них тоже True (`extracted/buildings.ron`, `eursga`), но
/// стадийных мешей у актёра `eurswa_gate` НЕТ ни одной — клиент откатывается на
/// готовый меш. И лесов у них нет по явному `not bgate`.
#[test]
fn gate_falls_back_to_the_finished_mesh() {
    let Some(dir) = game_dir() else { return };
    assert!(!construct::has_child(true, true));
    for stage in [BuildStage::Under(0), BuildStage::Under(1)] {
        assert!(
            importer::load_building_stage(&dir, "eursga_14", stage).is_err(),
            "у ворот стадийных мешей нет — только откат на готовый"
        );
    }
    let done = importer::load_building_stage(&dir, "eursga_14", BuildStage::Finished).unwrap();
    assert_eq!(stem(&done.mesh_path), "eurswa_gate");
}

/// §3.2 и §8 п. 5: сроки руин — `gc_building_deathtime_0/1` из живого
/// `dmscript.global`, шахта вдвое дольше (`_unit_GetUsage = gc_obj_usage_mine`),
/// а у УБИТОГО НЕДОСТРОЯ второй срок не удваивается — ветка `essential_birth`
/// планирует `DeathStage2` голой константой.
///
/// Считает эти сроки ЯДРО ([`sim::ruins`], кирпич N-R1-d): по ним же
/// освобождаются клетки футпринта, поэтому и сверяем со скриптами именно
/// константы ядра, а не копию в клиенте — копии больше нет (N-R1-d2).
#[test]
fn ruin_timings_come_from_the_live_scripts() {
    let Some(dir) = game_dir() else { return };
    let global = script(&dir, "dmscript.global");
    for (name, ours) in [
        ("gc_building_deathtime_0", sim::ruins::DEATHTIME_0_SEC),
        ("gc_building_deathtime_1", sim::ruins::DEATHTIME_1_SEC),
    ] {
        let line = global
            .lines()
            .find(|l| l.trim_start().starts_with(name))
            .unwrap_or_else(|| panic!("{name} в dmscript.global"));
        let value: f32 = line
            .split('=')
            .nth(1)
            .unwrap()
            .trim()
            .trim_end_matches(';')
            .parse()
            .unwrap();
        assert_eq!(value, ours as f32, "{name}");
    }
    // Индекс usage шахты — тот же, что держит ядро.
    let usage = global
        .lines()
        .find(|l| l.trim_start().starts_with("gc_obj_usage_mine"))
        .unwrap();
    let usage: i64 = usage
        .split('=')
        .nth(1)
        .unwrap()
        .trim()
        .trim_end_matches(';')
        .parse()
        .unwrap();
    assert_eq!(usage, sim::building::USAGE_MINE);

    // Удвоение шахте: и в первой стадии (settagstates), и во второй (deathstage1).
    let settag = script(&dir, "units/building.inc/settagstates.inc");
    let stage1 = script(&dir, "units/building.inc/deathstage1.inc");
    for (name, text) in [("settagstates", &settag), ("deathstage1", &stage1)] {
        assert!(
            text.contains("gc_obj_usage_mine") && text.contains("deathtime := deathtime*2"),
            "{name}: не нашлась ветка удвоения срока шахте"
        );
    }
    // Недострой: DeathStage2 планируется ГОЛОЙ константой, без множителя.
    assert!(
        settag.contains("GameObjectMyDelayExecuteState('DeathStage2', gc_building_deathtime_1)"),
        "ветка essential_birth планирует снос без удвоения"
    );

    // Итог правила ЯДРА: 60/30/120/30 секунд, считанные тиками мира.
    let mut mine = BuildingClass::simple("ausmin", 1000, Footprint::rect(3, 3));
    mine.usage = sim::building::USAGE_MINE;
    let w = sim::World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![
        BuildingClass::simple("ausbar", 1000, Footprint::rect(3, 3)),
        mine,
    ]);
    let secs = |class: u16, built: bool| sim::ruins::total_ticks(&w, class, built) / sim::TICK_RATE;
    assert_eq!(secs(0, true), 60, "готовое здание");
    assert_eq!(secs(0, false), 30, "недострой — одна стадия");
    assert_eq!(secs(1, true), 120, "шахта — вдвое");
    assert_eq!(secs(1, false), 30, "убитый недострой шахты: без ×2");
}

/// §4.6: у стройки нет НИ ОДНОГО эффекта — в полном списке движка
/// (`data/pfx/fx.tree`) нет ни «строительного» ключа, ни пыли из-под молотка.
/// Единственный дым зданий — `buildingsmoke`, и он привязан к повреждению
/// ГОТОВОГО (`building.inc/nothing.inc`, ветка `bbuilt`).
#[test]
fn construction_spawns_no_effects_at_all() {
    let Some(dir) = game_dir() else { return };
    let tree = std::fs::read(dir.join("data").join("pfx").join("fx.tree")).unwrap();
    let tree = String::from_utf8_lossy(&tree).to_lowercase();
    let names: Vec<&str> = tree
        .lines()
        .filter_map(|l| l.split_once("effectname"))
        .filter_map(|(_, v)| v.split('=').nth(1))
        .map(str::trim)
        .collect();
    assert!(!names.is_empty(), "fx.tree разобрался в ноль эффектов");
    for n in &names {
        assert!(
            !(n.contains("construct") || n.contains("scaffold") || n.contains("hammer")),
            "в fx.tree нашёлся строительный эффект: {n}"
        );
        // Всё, что вообще упоминает здание, — это либо дым повреждения, либо
        // разрыв снаряда ПО зданию (`cannonexpbuilding`, `howitzerexpbuilding`).
        if n.contains("build") {
            assert!(
                *n == "buildingsmoke" || n.contains("exp"),
                "неожиданный эффект зданий: {n}"
            );
        }
    }
    assert!(names.contains(&"buildingsmoke"), "дым повреждения на месте");
    // И он именно про готовое здание: ветка живёт под `arg_obj.bbuilt`.
    let nothing = script(&dir, "units/building.inc/nothing.inc");
    let smoke = nothing.find("buildingsmoke").expect("эмиттер дыма");
    assert!(
        nothing[..smoke].contains("bbuilt"),
        "дым зданий висит на ветке bbuilt, у недостроя её не исполняют"
    );
}
