//! Эффекты смерти и повреждения здания: сходятся ли числа клиента с ЖИВЫМИ
//! файлами Cossacks 3.
//!
//! Правила («взрывать ли», «сколько точек горит») проверены тестами модуля
//! [`client::logic::worldfx`]; здесь второй конец — что именно эти числа лежат
//! в скриптах и в `objcustom.cfg` поставки. Без копии игры тест молча
//! пропускается, как соседний `build_stages.rs`.
//!
//! Спека: `docs/spec/world-effects.md` §3.3-3.4, §4.2-4.3.

use client::logic::worldfx::{self, DebrisKind};
use std::path::{Path, PathBuf};

fn game_dir() -> Option<PathBuf> {
    importer::find_game_dir(None).ok()
}

/// Текст скрипта игры (cp1251; латиница и цифры совпадают с ASCII).
fn script(dir: &Path, rel: &str) -> String {
    let bytes = std::fs::read(dir.join("data").join("scripts").join(rel)).expect("файл скрипта");
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Строка файла по номеру (1-based), без служебного префикса `[*] = ;`.
fn line(text: &str, no: usize) -> String {
    text.lines()
        .nth(no - 1)
        .unwrap_or_default()
        .replace("[*] = ;", "")
        .trim()
        .to_string()
}

/// §3.3: гейты взрыва и звука смерти стоят там, где сказано, и с теми же
/// `usage`. Это сверка планки `data`: файл:строка → константа клиента.
#[test]
fn death_gates_are_where_the_spec_says() {
    let Some(dir) = game_dir() else { return };
    let tags = script(&dir, "units/building.inc/ontagstates.inc");
    // Звук: гейт кадра ворот + частокол (`ontagstates.inc:84`).
    let snd = line(&tags, 84);
    assert!(
        snd.contains("not gbool_gui_gatefinished") && snd.contains("gc_obj_usage_weakwall"),
        "гейт звука смерти уехал: {snd}"
    );
    assert!(
        line(&tags, 85).contains("gc_snd_ind_deathbld"),
        "звук смерти здания — deathbld"
    );
    // Вызов взрыва: стадия 2/3 у недостроя либо готовое (`:309-311`).
    let call = format!("{} {}", line(&tags, 309), line(&tags, 310));
    assert!(
        call.contains("gc_statetag_essential_none")
            && call.contains("gc_statetag_visual_stage_2")
            && call.contains("gc_statetag_visual_stage_3"),
        "условие вызова взрыва уехало: {call}"
    );
    assert!(
        line(&tags, 311).contains("_unit_DoExplosion"),
        "взрыв зовётся строкой 311"
    );

    let unit = script(&dir, "lib/unit.script");
    // Сам взрыв: здание кроме weakwall, и гейт ворот ТОЛЬКО для hardwall.
    assert!(
        line(&unit, 11427).contains("gc_obj_usage_weakwall"),
        "взрыв частокола отсечён на 11427"
    );
    let gate = line(&unit, 11429);
    assert!(
        gate.contains("not gbool_gui_gatefinished") && gate.contains("gc_obj_usage_hardwall"),
        "узкий гейт ворот у взрыва уехал: {gate}"
    );
    // Порог 0.5 у нас и есть «стадия 2 из четырёх» (`unit.script:6596`).
    assert!(!worldfx::explosion_stage_ok(false, 0.49));
    assert!(worldfx::explosion_stage_ok(false, 0.5));
}

/// §4.2: четыре попытки на клетку, 33 % на попытку, четверть-центры и
/// «магическая» 0.3 в высоте — всё это буквы `unit.script:11475-11488`.
#[test]
fn debris_numbers_are_quoted_from_the_script() {
    let Some(dir) = game_dir() else { return };
    let unit = script(&dir, "lib/unit.script");
    assert!(
        line(&unit, 11475).contains(&format!("k:=0 to {}", worldfx::DEBRIS_TRIES - 1)),
        "попыток на клетку: {}",
        line(&unit, 11475)
    );
    assert!(
        line(&unit, 11477).contains("RandomExt<0.33"),
        "вероятность попытки: {}",
        line(&unit, 11477)
    );
    assert!(
        line(&unit, 11480).contains("+0.125+(k div 2)*0.25"),
        "четверти клетки по X: {}",
        line(&unit, 11480)
    );
    assert!(
        line(&unit, 11481).contains("+0.125+(k mod 2)*0.25"),
        "четверти клетки по Z: {}",
        line(&unit, 11481)
    );
    assert!(
        line(&unit, 11482).contains("(0.675-RandomExt)*aabbheight*0.5"),
        "доля AABB в высоте: {}",
        line(&unit, 11482)
    );
    assert!(
        line(&unit, 11488).contains("py+0.3+aabbmod+zmod"),
        "высота рождения обломка: {}",
        line(&unit, 11488)
    );
    // Наши константы — те же числа.
    assert_eq!(worldfx::DEBRIS_TRIES, 4);
    assert!((worldfx::DEBRIS_CHANCE - 0.33).abs() < 1e-6);
    assert!((worldfx::QUARTER_BIAS - 0.125).abs() < 1e-6);
    assert!((worldfx::QUARTER - 0.25).abs() < 1e-6);
    assert!((worldfx::DEBRIS_BASE_HEIGHT - 0.3).abs() < 1e-6);
    assert!((worldfx::DEBRIS_AABB_BIAS - 0.675).abs() < 1e-6);

    // `gDestructListBuilding` — два камня и взрыв (`weapon.script:614-617`).
    let weapon = script(&dir, "lib/weapon.script");
    let list: Vec<String> = (615..=617).map(|n| line(&weapon, n)).collect();
    assert_eq!(list.iter().filter(|s| s.contains("debrisstone")).count(), 2);
    assert_eq!(
        list.iter()
            .filter(|s| s.contains("PUEXPBUILDINGDEATH"))
            .count(),
        1
    );
    assert_eq!(
        worldfx::DESTRUCT_LIST_BUILDING,
        [DebrisKind::Stone, DebrisKind::Stone, DebrisKind::Blast]
    );
}

/// Планка `data`: высота взрыва берётся из АВТОРСКОГО `CustomBoundingAABB`
/// `.prop`, а не из габарита меша. У барака Австрии `ausbar.prop:65-70` даёт
/// `Min.Y = 0.05`, `Max.Y = 2.45` ⇒ `aabbheight = 2.45` тайла ровно.
#[test]
fn aabb_height_comes_from_the_prop_of_the_building() {
    let Some(dir) = game_dir() else { return };
    let shape =
        importer::load_shape(&dir, importer::RACE_BUILDINGS, "ausbar").expect("ausbar.prop");
    assert!(shape.aabb_custom, "габарит записан в самом .prop");
    assert!(
        (shape.aabb_min[1] - 0.05).abs() < 1e-6,
        "Min.Y: {:?}",
        shape.aabb_min
    );
    assert!(
        (shape.aabb_max[1] - 2.45).abs() < 1e-6,
        "Max.Y: {:?}",
        shape.aabb_max
    );
    let h = worldfx::aabb_height(shape.aabb_min[1], shape.aabb_max[1]);
    assert!((h - 2.45).abs() < 1e-6, "aabbheight барака: {h}");

    // Сеттера `SetGameObjectCustomBoundingAABB*` у зданий нет — движку неоткуда
    // взять другое число (проверка живым grep'ом по всем скриптам зданий).
    let tags = script(&dir, "units/building.inc/ontagstates.inc");
    assert!(
        !tags.contains("SetGameObjectCustomBoundingAABB"),
        "зданию габарит никто не переписывает"
    );
    assert!(
        line(&script(&dir, "lib/unit.script"), 11436).contains("GetGameObjectCustomBoundingAABB"),
        "взрыв берёт габарит объекта: {}",
        line(&script(&dir, "lib/unit.script"), 11436)
    );
}

/// §3.4: пороги дыма — буквы `building.inc/nothing.inc` и `dmscript.global`.
#[test]
fn smoke_constants_are_quoted_from_the_script() {
    let Some(dir) = game_dir() else { return };
    let nothing = script(&dir, "units/building.inc/nothing.inc");
    assert!(
        line(&nothing, 15).contains(&format!(
            "cProgressSmokeIncrease = {}",
            worldfx::SMOKE_TICKS
        )),
        "период розжига: {}",
        line(&nothing, 15)
    );
    assert!(
        line(&nothing, 31).contains("cSmokeHPLimit = 0.85"),
        "порог дыма: {}",
        line(&nothing, 31)
    );
    assert!((worldfx::SMOKE_HP_LIMIT - 0.85).abs() < 1e-6);
    assert!(
        line(&nothing, 78).contains("'buildingsmoke'"),
        "эффект точки: {}",
        line(&nothing, 78)
    );
    let global = script(&dir, "dmscript.global");
    assert!(
        line(&global, 129).contains(&format!(
            "gc_BuildingSlowDeathHP = {}",
            worldfx::SLOW_DEATH_HP
        )),
        "порог медленной смерти: {}",
        line(&global, 129)
    );
    // `bslowdeath` ставится ВСЕМ зданиям и снимается точечно: стенам, украинским
    // стенам/воротам и шахтам (`unit.script:467`, `:2278`, `:2300`, `:2316`).
    // Отсюда наш суррогат `!bwall && usage != mine`, а не порог по hp.
    let unit = script(&dir, "lib/unit.script");
    assert!(
        line(&unit, 467).contains("objprop.bslowdeath := True"),
        "флаг ставится всем: {}",
        line(&unit, 467)
    );
    for n in [2278, 2300, 2316] {
        assert!(
            line(&unit, n).contains("objprop.bslowdeath := False"),
            "снятие флага на {n}: {}",
            line(&unit, n)
        );
    }
    assert!(
        line(&unit, 2312).contains("gc_obj_usage_mine"),
        "строка 2316 снимает флаг именно ШАХТЕ: {}",
        line(&unit, 2312)
    );
}

/// Точки привязки дыма читаются из ЖИВОГО `objcustom.cfg`: у австрийского
/// барака они есть, лежат над землёй и не текут из соседней записи.
#[test]
fn smoke_points_come_from_the_shipped_objcustom() {
    let Some(dir) = game_dir() else { return };
    let raw = std::fs::read_to_string(
        dir.join("data")
            .join("game")
            .join("var")
            .join("objcustom.cfg"),
    )
    .expect("objcustom.cfg");

    let bar = worldfx::smoke_points(&raw, "ausbar");
    assert!(!bar.is_empty(), "у барака точки дыма есть");
    // Запись барака — первая в файле (`objcustom.cfg:3`), в ней 18 точек.
    assert_eq!(bar.len(), 18, "число точек барака: {}", bar.len());
    for p in &bar {
        assert!(
            p.height > 0.0 && p.height < 8.0,
            "точка дыма над землёй и не в небе: {p:?}"
        );
        assert!(
            p.x.abs() < 8.0 && p.y.abs() < 8.0,
            "точка дыма в пределах здания: {p:?}"
        );
    }
    // Соседняя запись читается своими точками, а не барачными.
    let swetem = worldfx::smoke_points(&raw, "swetem");
    assert!(!swetem.is_empty());
    assert_ne!(swetem, bar, "записи не смешиваются");
    // Несуществующий sid — пусто (значит, дыма у здания не будет вовсе).
    assert!(worldfx::smoke_points(&raw, "нет-такого").is_empty());

    // Сколько точек горит при половине hp — правило клиента на живых числах.
    let count = bar.len();
    let full = worldfx::smoke_max_index(2500, 2500, count, false);
    let half = worldfx::smoke_max_index(1250, 2500, count, false);
    let dead = worldfx::smoke_max_index(1, 2500, count, false);
    assert_eq!(full, -1, "целый барак не дымит");
    assert!(
        half > 0 && half < count as i32,
        "на половине hp горит часть точек: {half}"
    );
    assert_eq!(dead, count as i32 - 1, "перед смертью горят все");
}
