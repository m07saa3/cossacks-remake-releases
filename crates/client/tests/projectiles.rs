//! Снаряды на экране: сходятся ли меш, масштаб и правило доворота клиента с
//! ЖИВЫМИ файлами Cossacks 3.
//!
//! Планка `data`: каждое число — из файла поставки со ссылкой `файл:строка`,
//! допуск ноль. Геометрию дуги и интерполяцию проверяют тесты модуля
//! [`client::logic::projectiles`]; здесь второй конец — что таблица
//! `projbasename`, флаг `brotate` и `DefaultScale` объектов-снарядов именно
//! такие, как в игре. Без копии игры тест молча пропускается, как соседние
//! `build_stages.rs` и `world_effects.rs`.
//!
//! Спека: `docs/spec/projectiles.md` §3.2, §3.3, §7.

use client::logic::projectiles::{
    brotate, load_proj_model, proj_object, rotate_to_tangent, ProjObject,
};
use sim::weapon::Propagation;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn game_dir() -> Option<PathBuf> {
    importer::find_game_dir(None).ok()
}

/// Текст скрипта игры (cp1251; латиница и цифры совпадают с ASCII).
fn script(dir: &Path, rel: &str) -> String {
    let bytes = std::fs::read(dir.join("data").join("scripts").join(rel)).expect("файл скрипта");
    String::from_utf8_lossy(&bytes).into_owned()
}

fn line(text: &str, no: usize) -> String {
    text.lines()
        .nth(no - 1)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Все объекты-снаряды игры, у которых есть меш.
const WITH_MESH: &[ProjObject] = &[
    ProjObject::Arrow,
    ProjObject::CannonBall,
    ProjObject::HowitzerBall,
    ProjObject::HowitzerFragment,
    ProjObject::MortarBall,
    ProjObject::Grenade,
    ProjObject::DebrisStone,
    ProjObject::DebrisWood,
];

/// `basename` из файла → наш вариант перечисления.
fn object_by_basename(name: &str) -> ProjObject {
    // `cProjNone` = `cProjPoint` = `gc_basename_point` (`weapon.script:297`,
    // `299`; `dmscript.global:966`), пустая строка — только у нулевого оружия.
    if name.is_empty() || name == "point" {
        return ProjObject::Point;
    }
    *WITH_MESH
        .iter()
        .find(|o| o.basename() == name)
        .unwrap_or_else(|| panic!("незнакомый projbasename {name:?}"))
}

/// Константы `cProj*` → значение (`weapon.script:296-309`).
fn proj_consts(weapon: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for l in weapon.lines() {
        let l = l.trim();
        let Some(rest) = l.strip_prefix("const cProj") else {
            continue;
        };
        let Some((name, value)) = rest.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_end_matches(';').trim();
        let value = if value == "gc_basename_point" {
            "point".to_string()
        } else {
            value.trim_matches('\'').to_string()
        };
        map.insert(format!("cProj{}", name.trim()), value);
    }
    map
}

/// Строки таблицы `_weapon_AddWeapon` → (`weaponsid`, `projbasename`).
fn weapon_rows(weapon: &str) -> Vec<(String, String)> {
    let consts = proj_consts(weapon);
    let mut rows = Vec::new();
    for l in weapon.lines() {
        let l = l.trim();
        let Some(args) = l.strip_prefix("_weapon_AddWeapon(") else {
            continue;
        };
        let args: Vec<&str> = args.split(',').map(str::trim).collect();
        if args.len() < 4 {
            continue;
        }
        let sid = args[1].trim_matches('\'').to_string();
        // У нулевого оружия (`weapon.script:314`) все три строковых аргумента —
        // литералы `''`, а не константы.
        let base = match args[3] {
            "''" => String::new(),
            name => consts
                .get(name)
                .unwrap_or_else(|| panic!("неизвестная константа снаряда {name}"))
                .clone(),
        };
        rows.push((sid, base));
    }
    rows
}

/// §7: каждая строка каталога оригинала кладётся в тот объект, который
/// назван четвёртым аргументом `_weapon_AddWeapon` (`weapon.script:39`,
/// таблица `:316-391`).
#[test]
fn projbasename_table_matches_weapon_script() {
    let Some(dir) = game_dir() else { return };
    let weapon = script(&dir, "lib/weapon.script");
    let rows = weapon_rows(&weapon);
    assert!(rows.len() > 60, "таблица оружия усохла: {}", rows.len());
    for (sid, base) in &rows {
        assert_eq!(
            proj_object(sid),
            object_by_basename(base),
            "тип снаряда {sid}: projbasename = {base}"
        );
    }
    // В диапазоне `:316-391` ровно 76 вызовов `_weapon_AddWeapon`; с нулевым
    // оружием (`:314`) — 77.
    assert_eq!(rows.len(), 77, "строк в таблице оружия");
    // Мешем рисуются ровно 15 строк из 76: три ядра, ядро гаубицы, три мины,
    // граната, мортирка рамного, шрапнель, три стрелы и два дебриса. Всё
    // остальное — `cProjNone`/`cProjPoint`, то есть невидимая точка.
    let visible = rows
        .iter()
        .filter(|(_, b)| b != "point" && !b.is_empty())
        .count();
    assert_eq!(visible, 15, "строк с настоящим мешем в таблице");
}

/// §3.2: `brotate` конструктора (`weapon.script:54`) плюс две ручные строки
/// (`:475-480`), и отдельно — что `RotateToTangent` живёт ТОЛЬКО в ветке `fly`
/// (`:951-952`). Ядро пушки не вертится и не доворачивается, а обломок
/// вертится, но не доворачивается — это данные, а не наша лень.
#[test]
fn brotate_rule_and_overrides_are_where_the_spec_says() {
    let Some(dir) = game_dir() else { return };
    let weapon = script(&dir, "lib/weapon.script");
    let rule = line(&weapon, 54);
    assert!(
        rule.contains("weapon.brotate")
            && rule.contains("gc_weapon_propagation_random1")
            && rule.contains("(projbasename<>'point')"),
        "правило brotate уехало: {rule}"
    );
    // Ручное включение: STRELA (:475-477) и OSTRELA (:478-480).
    assert!(line(&weapon, 475).contains("GetWeaponIDBySIDConst('STRELA')"));
    assert!(line(&weapon, 477).contains("gWeapons[id].brotate := True"));
    assert!(line(&weapon, 478).contains("GetWeaponIDBySIDConst('OSTRELA')"));
    assert!(line(&weapon, 480).contains("gWeapons[id].brotate := True"));
    // Доворот по касательной ставится ОДИН раз и только внутри ветки `fly`.
    assert!(
        line(&weapon, 951).contains("gc_weapon_propagation_fly"),
        "ветка fly начинается строкой 951: {}",
        line(&weapon, 951)
    );
    assert!(
        line(&weapon, 952).contains("'RotateToTangent'") && line(&weapon, 952).contains("brotate"),
        "доворот по касательной привязан к brotate: {}",
        line(&weapon, 952)
    );
    assert_eq!(
        weapon.matches("'RotateToTangent'").count(),
        1,
        "RotateToTangent во всём файле ровно один — в ветке fly"
    );
    // Вращение вокруг оси — другое свойство и другая строка (`:928`).
    assert!(
        line(&weapon, 928).contains("'Rotate'") && line(&weapon, 928).contains("brotate"),
        "вращение вокруг оси — строка 928: {}",
        line(&weapon, 928)
    );

    assert!(brotate("STRELA", Propagation::Fly));
    assert!(!brotate("NUCL2P", Propagation::Angle));
    assert!(rotate_to_tangent("STRELA", Propagation::Fly));
    assert!(
        brotate("debrisstone", Propagation::Random1)
            && !rotate_to_tangent("debrisstone", Propagation::Random1),
        "обломок вертится вокруг оси, но носом вперёд не летит"
    );
}

/// §3.3: `DefaultScale` объектов-снарядов (`data/objects/misc/pfx/proj*.prop`)
/// — он и есть размер снаряда на экране, поэтому проверяется через загрузчик
/// клиента вместе с получившимся габаритом в тайлах.
///
/// ДОЛГ (сознательно вне этой проверки): `StateMachineInterval` тех же
/// `.prop` — 22 / 21 / 19 / 13 / 29 мс у `projarrow` / `projcannonball` /
/// `projgrenade` / `projmortarball` / `projhowitzerball`. Это темп тика
/// стейт-машины `projectile.aix` (коллизии, досрочный взрыв), к рендеру он
/// отношения не имеет и не переносится: у нас снаряд ведёт ядро в своём тике.
#[test]
fn proj_object_scales_come_from_the_shipped_props() {
    let Some(dir) = game_dir() else { return };
    // (объект, DefaultScale, габарит меша в тайлах ±0.001)
    // Четыре «шара» (ядро, ядро гаубицы, мина, граната) — ОДНА И ТА ЖЕ
    // геометрия 0.863 модельной единицы в поперечнике, различает их только
    // `DefaultScale` и материал.
    let want: &[(ProjObject, f32, f32)] = &[
        (ProjObject::Arrow, 0.16, 0.5383),
        (ProjObject::CannonBall, 0.133, 0.1148),
        (ProjObject::HowitzerBall, 0.16, 0.1381),
        (ProjObject::MortarBall, 0.122, 0.1053),
        (ProjObject::Grenade, 0.09, 0.0777),
    ];
    for (obj, scale, size) in want {
        let m = load_proj_model(&dir, *obj).expect("модель снаряда");
        assert!(
            (m.scale[0] - scale).abs() < 1e-6
                && (m.scale[1] - scale).abs() < 1e-6
                && (m.scale[2] - scale).abs() < 1e-6,
            "{}: DefaultScale {:?}, ждали {scale}",
            obj.basename(),
            m.scale
        );
        assert!(
            (m.size() - size).abs() < 1e-3,
            "{}: габарит {} тайла, ждали {size}",
            obj.basename(),
            m.size()
        );
        assert!(!m.indices.is_empty() && m.positions.len() == m.uvs.len());
        assert!(m.texture.is_some(), "{}: нет диффузки", obj.basename());
    }
}

/// Все объекты-снаряды игры вообще грузятся (в том числе дебрис и шрапнель,
/// до которых наш каталог ядра ещё не дотянулся).
#[test]
fn every_projectile_object_of_the_game_loads() {
    let Some(dir) = game_dir() else { return };
    for obj in WITH_MESH {
        let m = load_proj_model(&dir, *obj).unwrap_or_else(|e| panic!("{}: {e:#}", obj.basename()));
        assert!(!m.positions.is_empty(), "{}: пустой меш", obj.basename());
    }
}

/// Стрела в модели лежит вдоль оси Y игры остриём в −Y, а после `vat::to_bevy`
/// — вдоль Z остриём в −Z, ровно в конвенции клиента «перёд модели — −Z».
/// Поэтому доворот по касательной берётся от `Vec3::NEG_Z`.
#[test]
fn arrow_mesh_points_forward_along_minus_z() {
    let Some(dir) = game_dir() else { return };
    let m = load_proj_model(&dir, ProjObject::Arrow).expect("модель стрелы");
    let (min, max) = m.extent();
    let len = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
    assert!(
        len[2] > 6.0 * len[0] && len[2] > 6.0 * len[1],
        "древко должно лежать вдоль Z мира: {len:?}"
    );
    // Остриё — ОДИНОЧНАЯ вершина на конце −Z, оперение — пучок на +Z.
    let tip = m
        .positions
        .iter()
        .filter(|p| p[2] < min[2] + 0.05 * len[2])
        .count();
    let tail = m
        .positions
        .iter()
        .filter(|p| p[2] > max[2] - 0.05 * len[2])
        .count();
    assert!(
        tip < tail,
        "остриё (тонкий конец) должно быть в −Z: {tip} против {tail}"
    );
}

/// `point` — не меш, а невидимая точка-носитель эффекта: у объекта отключён
/// сам `actorproperty` (`objects/misc/point.prop`). Отсюда и правило клиента
/// «у `cProjPoint` рисуем заглушку, потому что тракта `pfx` у нас нет».
#[test]
fn point_object_has_no_visible_actor() {
    let Some(dir) = game_dir() else { return };
    let text = std::fs::read_to_string(
        dir.join("data")
            .join("objects")
            .join("misc")
            .join("point.prop"),
    )
    .expect("point.prop");
    let actor = text
        .split("refkey=actorproperty}")
        .nth(1)
        .expect("секция actorproperty");
    let enabled = actor
        .lines()
        .find(|l| l.trim().starts_with("Enabled"))
        .unwrap_or_default();
    assert!(
        enabled.contains("False"),
        "у точки должен быть выключен актёр: {enabled}"
    );
    assert!(!ProjObject::Point.has_mesh());
}
