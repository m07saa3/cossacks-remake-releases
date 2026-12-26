//! Данные юнитов, извлечённые из оригинальных скриптов (`tools/spec-extractor`).
//! Числа — только целые (fixed-point интерпретация — забота ядра).
//!
//! Схема M0 намеренно «сырая»: поля повторяют аргументы Set*-вызовов
//! `lib/unit.script`; карта соответствия «args[i] → смысл» подтверждена
//! определениями функций и задокументирована в `tools/spec-extractor/README.md`.

use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub mod formation;
mod formation_table;
pub mod nation;
pub mod patterns;
pub mod starting;
pub mod terrainwater;
mod upgrade_table;

/// Каталог кэша ассетов (`asset-cache/`) — тот же, каким его видит
/// `importer::cache_dir`.
///
/// Искать его приходится, а не брать относительным путём, потому что
/// РАБОЧИЙ КАТАЛОГ у запуска бывает какой угодно: `cargo run` даёт корень
/// репозитория, двойной клик по `target/release/cossacks-remake.exe` — саму
/// `target/release`, а ярлык — что угодно ещё. Относительный путь в этом
/// случае молча промахивается, и партия получает СИНТЕТИЧЕСКИЕ штампы вместо
/// настоящих: лес из одной породы и ноль декора — ровно то, что владелец
/// увидел как «в релизе нет изменений» (2026-08-29).
///
/// Порядок поиска: корень воркспейса вверх от рабочего каталога (по
/// `Cargo.lock`), затем папка рядом с самим `.exe` (так устроен пакет
/// `dist.ps1`), иначе — `asset-cache` от рабочего каталога.
pub fn cache_dir() -> std::path::PathBuf {
    let mut dir = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    loop {
        if dir.join("Cargo.lock").is_file() {
            return dir.join("asset-cache");
        }
        if !dir.pop() {
            break;
        }
    }
    if let Some(near_exe) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("asset-cache")))
        .filter(|d| d.is_dir())
    {
        return near_exe;
    }
    std::path::PathBuf::from("asset-cache")
}

/// Файл внутри [`cache_dir`].
pub fn cache_path(name: &str) -> std::path::PathBuf {
    cache_dir().join(name)
}

/// Оружие: сырые аргументы SetObjBaseWeapon в порядке вызова:
/// `[index, damage, pause, radiusmin, radiusmax, detectradiusmin, detectradiusmax]`.
/// `-1` в скриптах означает «не менять» (константа `default`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeaponSpec {
    pub args: Vec<i64>,
    /// Вид оружия: имя константы `gc_obj_weapon_kind_*` как в скрипте
    /// (нерезолвящиеся значения остаются исходной строкой).
    pub kind: String,
    /// bSearchMinAttackRadius — последний аргумент SetObjBaseWeapon.
    pub flag: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UnitSpec {
    /// Идентификатор из скриптов (sid), напр. "pikeman".
    pub sid: String,
    pub maxhp: i64,
    /// SetObjBasePrice: (food, wood, stone, gold, iron, coal) — подтверждено определением.
    pub price: Vec<i64>,
    /// SetObjBaseProtection: (pike, sword, bullet, cannister, arrow, cannonball).
    pub protection: Vec<i64>,
    /// SetObjBaseMaterialCanKill: (material, ck0, ck1, ck2, ck3, ck4).
    pub material_can_kill: Vec<i64>,
    pub weapons: Vec<WeaponSpec>,
    /// Прочие целочисленные свойства (usage, aiforce, searchradius, ...) по имени;
    /// булевы флаги (bstandground, ...) — как 0/1.
    pub extra: BTreeMap<String, i64>,
    /// Свойства, не сводящиеся к целому: строки, нецелые числа (walkintervalfactor),
    /// нерезолвящиеся выражения — исходным текстом.
    pub extra_named: BTreeMap<String, String>,
    /// Пометки экстрактора: какие ветвления (case nation / if по sid) были
    /// пропущены — то есть где у юнита есть неучтённые вариации.
    pub notes: Vec<String>,
    /// Секция `ExitPoints` ЮНИТА из `data/game/var/objcustom.cfg` — смещения
    /// `[x, z]` от центра в СОТЫХ мировой единицы, в порядке файла. У юнитов
    /// она есть только у парома (`objcustom.cfg:26628-26639`: `(0, 0)` и
    /// `(5.5, 0)`): последняя точка — конец аппарели, к ней идёт десант
    /// (`_unit_GetAbsLastExitPoint`, unit.script:4255-4270), а вращается она
    /// вместе с корпусом (`VectorRotateY(angle(dir))`, `:4196-4201`). Пусто —
    /// секции нет (кирпич N-K81b).
    #[serde(default)]
    pub exit_points: Vec<[i64; 2]>,
    /// Секция `CustomAABB` объекта из `objcustom.cfg` при `buse = True`:
    /// `[minx, maxx, miny, maxy, minz, maxz]` в СОТЫХ мировой единицы, в
    /// порядке ключей файла (`objcustom.cfg:26619-26627` — паром
    /// `X ±1`, `Y −0.2…1`, `Z ±3.5`). Высоты дописаны кирпичом N-K142:
    /// «пробой» снаряда стал трёхмерным, и без них крутая дуга сталкивалась
    /// бы с корпусом, над которым проходит. Есть у
    /// девяти водных sid (`objcustom.cfg:26606-27266`); у `fishboat` все нули
    /// намеренно — «leave true, so ships would ignore fishboats in friendonline
    /// check». `None` — секции нет либо `buse = False` (кирпич N-K81b).
    #[serde(default)]
    pub custom_aabb: Option<[i64; 6]>,
}

/// Набор спеков; ключ — sid. BTreeMap — детерминированный порядок.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SpecDb {
    pub units: BTreeMap<String, UnitSpec>,
}

impl SpecDb {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        load_ron(path)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        save_ron(self, path)
    }
}

/// Спек здания: те же Set*-вызовы `lib/unit.script`, что и у юнитов, плюс
/// «строительные» аргументы `SetObjBuildingBaseSettings` /
/// `SetObjBuildingProperties` (unit.script:461,478,503) и маска занятости
/// из `data/objects/buildings/<sid>.prop`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildingSpec {
    /// Нация, для которой прочитаны ЭТИ числа (`cid`, `nation::COUNTRY_SIDS`).
    ///
    /// Оригинал исполняет описание объекта по разу на каждую нацию:
    /// `_unit_InitBase(incid, inid)` берёт sid из ростера `gCountry[incid]`
    /// (unit.script:597) и тут же раскладывает `incid` в двадцать четыре
    /// булевых флага `_country_IDToBoolean(incid, aus, fra, …, lit)`
    /// (unit.script:2100-2101). Ветки зданий этими флагами пользуются, поэтому
    /// одному sid могут отвечать РАЗНЫЕ наборы чисел — см. `ukrwwa`/`ukrwga`
    /// (unit.script:2285-2309) и порт `<com>por` (unit.script:2183-2187).
    /// Ключ справочника — пара (`cid`, `sid`), а не один `sid`.
    pub cid: u8,
    pub sid: String,
    pub maxhp: i64,
    /// SetObjBasePrice: (food, wood, stone, gold, iron, coal).
    pub price: Vec<i64>,
    /// SetObjBaseProtection: (pike, sword, bullet, cannister, arrow, cannonball).
    pub protection: Vec<i64>,
    pub material_can_kill: Vec<i64>,
    pub weapons: Vec<WeaponSpec>,
    /// `buildtime` из SetObjBuildingProperties: «хиты» строителя, движок
    /// переводит их в секунды через `_misc_BuildtimeToTime`
    /// (misc.script:478 — `val*gc_frames_to_time*gc_buildtime_modifier`).
    /// `-1` — не задан в ветке.
    pub buildtime: i64,
    /// `costpercent`: процент цены, возвращаемый/начисляемый движком; 0 в
    /// скрипте означает 100 (unit.script:483-487). `-1` — не задан.
    pub costpercent: i64,
    /// `score` и `usage` из SetObjBuildingBaseSettings (gc_obj_usage_*).
    pub score: i64,
    pub usage: i64,
    /// `bcapture`: здание захватывается, а не разрушается насмерть.
    pub capture: bool,
    /// Маска занятости (collisionmaskproperty.Mask из .prop), строки из
    /// '0'/'1', row-major; ЯЧЕЙКА МАСКИ = ПОЛТАЙЛА (см. вывод в
    /// `units/building.inc/initial.inc:20-38`). Пусто — .prop не найден.
    pub mask: Vec<String>,
    /// Смещение точки выхода юнита от центра здания, `[x, z]` в СОТЫХ мировой
    /// единицы — ПОСЛЕДНЯЯ запись секции `ExitPoints` объекта в
    /// `data/game/var/objcustom.cfg` (`exitPoints[exitCount-1]`,
    /// units/building.inc/doprogressorders.inc:256-258). Плоскость мира —
    /// (x, z), y это высота. `None` — секции нет: движок рождает юнит в центре
    /// здания (там же, ветка `exitCount = 0`). Сотые точны: во всём файле у
    /// `ExitPoints` не больше двух знаков после точки.
    #[serde(default)]
    pub exit_point: Option<[i64; 2]>,
    /// ПРЕДПОСЛЕДНЯЯ запись той же секции `ExitPoints`, те же сотые мировой
    /// единицы. Нужна ровно для одного: направление, которым юнит выходит «из
    /// двери наружу», считается по вектору от предпоследней точки к последней
    /// (`angle := _misc_VectorAngle(1, 0, x_last - x_prev, z_last - z_prev)`,
    /// `units/building.inc/doprogressorders.inc` → `_unit_OrderLeave`,
    /// `lib/unit.script:4443-4454`). `None` — точек меньше двух (`eCount > 1`
    /// не выполнено), доворот на выходе НЕ заказывается.
    #[serde(default)]
    pub exit_point_prev: Option<[i64; 2]>,
    /// ВЕСЬ список `ExitPoints` в порядке файла, те же сотые мировой единицы.
    ///
    /// [`Self::exit_point`] — его последняя запись, [`Self::exit_point_prev`] —
    /// предпоследняя; оба оставлены отдельно, чтобы не переписывать
    /// потребителей. Список нужен целиком, потому что движок ведёт по нему
    /// КОРИДОР выхода: юнит рождается в последней точке невидимым, при приходе
    /// пути телепортируется в `all[0]` внутрь контура здания и идёт наружу по
    /// всем точкам подряд (`progress/progress.inc/nothing.inc:219-266`, спека
    /// `unit-birth-exit.md` §3.1). Точки НЕ поворачиваются по ориентации
    /// здания (`unit.script:4196` + `:62`).
    #[serde(default)]
    pub exit_points: Vec<[i64; 2]>,
    /// Точки строителя из секции `BuilderPoints` того же `objcustom.cfg`,
    /// `[x, z]` в ТЫСЯЧНЫХ мировой единицы (в файле встречаются три знака
    /// после точки: `-1.325`). Заданы вручную у восьми объектов и ПОДАВЛЯЮТ
    /// обход контура маски, потому что `_player_OrderUnitsToBuild` зовёт
    /// `_unit_CalcBuilderPoints` только при `builderCount = 0`
    /// (player.script:1143-1144, country.script:4110-4160). Пусто — секции
    /// нет, точки считаются по маске.
    #[serde(default)]
    pub builder_points: Vec<[i64; 2]>,
    /// Точка сдачи ресурса — секция `ResourcePoint` того же `objcustom.cfg`,
    /// `[x, z]` в СОТЫХ мировой единицы, смещение от центра здания.
    ///
    /// Крестьянин с полной ношей идёт НЕ к контуру склада, а именно в эту
    /// точку: по ней движок и выбирает ближайший склад
    /// (`_unit_GetNearestStorehouse`, unit.script:9591), и ставит цель
    /// движения (`_unit_SetSTP`, unit.script:9626 и :9642), и засчитывает
    /// сдачу (`dstSqr < 0.5`, unit.script:9702-9705). Лежит у «двери» —
    /// например у мельницы `eurmil` это `(-0.02, -1.61)`, а у склада
    /// `eursto` `(0.20, -1.69)` (objcustom.cfg).
    ///
    /// `None` — секции нет (в файле она есть у 27 объектов из 244): движок
    /// оставляет нули глобала `gCustomObjPoints`, то есть центр здания.
    /// Так живёт испанский склад `spasto` — у него центр маски свободен.
    #[serde(default)]
    pub resource_point: Option<[i64; 2]>,
    /// Секция `collisionmeshproperty` из `.prop` здания — СОБСТВЕННЫЙ AABB
    /// коллизии в МИРОВЫХ осях объекта (после `scaleproperty`), сотые мировой
    /// единицы, порядок `[minx, maxx, miny, maxy, minz, maxz]`.
    ///
    /// Пример: `turbar.prop:62-67` — `X -1.65…1.50`, `Y 0.00…1.80`,
    /// `Z -2.20…2.10`. Ключи плоские (`CustomBoundingAABBMin.Y = 0.00`), и
    /// только в этой секции; во всех 352 зданиях с секцией знаков после
    /// точки не больше двух, поэтому сотые точны.
    ///
    /// Секция может встретиться в файле ДВАЖДЫ (шестьдесят стеновых `.prop`
    /// вида `eurswa_01.prop:37-45` и `:57-64`): движок применяет их по порядку в
    /// одно свойство, поэтому позднейшая пара `Y 0…1.5` перекрывает
    /// первую `Y 0…1.65`, а X/Z остаются из первой. Разбор повторяет это
    /// ключ за ключом.
    ///
    /// `None` — не прочитан НИ ОДИН из шести ключей: тогда действует шаблон
    /// `refbuilding.prop:85-94` (куб `±0.5`), и подставляет его потребитель.
    /// Это НЕ «секции нет ни в файле, ни у шаблона»: разбор
    /// (`spec_extractor::props::parse_aabb`) идёт ключ за ключом от нулевого
    /// массива, поэтому частичная секция дала бы `Some` с НУЛЯМИ по
    /// непрочитанным осям, а не значениями шаблона. В поставке таких файлов
    /// нет: из 369 `.prop` в `data/objects/buildings` у 352 прочитаны все
    /// шесть ключей, у остальных 17 секции нет вовсе.
    #[serde(default)]
    pub aabb: Option<[i64; 6]>,
    /// `directionupproperty.DefaultRollAngle` из `.prop` — угол крена здания,
    /// градусы, знаковый (`docs/spec/object-direction.md` §4.1). Здание НИКОГДА
    /// не доворачивается: угол целиком задан файлом объекта и одинаков у всех
    /// экземпляров одной нации. Все значения кратны 45°. Не свойство ветки
    /// скрипта, а поле `.prop` — подставляет [`extract_buildings`] так же, как
    /// маску. Умолчание 0 (`refbuilding.prop:267`).
    #[serde(default)]
    pub roll_deg: i64,
    /// Прочие целые свойства ветки (vision, farm, resourcebase[i], ...).
    pub extra: BTreeMap<String, i64>,
    pub extra_named: BTreeMap<String, String>,
    /// Пометки интерпретатора: что не вычислилось и было пропущено.
    pub notes: Vec<String>,
}

/// Набор спеков зданий; ключ — ПАРА (`cid`, `sid`), см. [`BuildingSpec::cid`].
/// `sid` — `csid`+суффикс (`polbar`, `ruscen`) либо общий (`eurmil`, `ukrwwa`).
/// BTreeMap — детерминированный порядок обхода.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BuildingDb {
    pub buildings: BTreeMap<(u8, String), BuildingSpec>,
    /// `wallcustom.cfg:1-511`, `country.script:4081-4106` — точки строителя
    /// по WallVariation. Порядок точек значим, координаты в тысячных тайла.
    /// Пустая таблица допустима для старого кэша до его обновления.
    #[serde(default)]
    pub wall_builder_points: BTreeMap<u8, Vec<[i64; 2]>>,
    /// Маски фактических вариантов ворот, sid -> variation -> строки маски.
    /// Базовые sid ворот могут иметь иную маску (eursga.prop:46-54), поэтому
    /// реальная маска нужна для проверки региона точек строителя.
    #[serde(default)]
    pub gate_masks: BTreeMap<String, BTreeMap<u8, Vec<String>>>,
}

impl BuildingDb {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let mut db: Self = load_ron(path)?;
        db.repair_inherited_masks();
        Ok(db)
    }

    /// Старый buildings.ron мог быть уже извлечён без файлового refurl.
    /// Семь объектов наследуют Mask турецких классов (algaca.prop:1,
    /// algart.prop:1, algbar.prop:1, algbla.prop:1, algdip.prop:1,
    /// algsta.prop:1, algtem.prop:1; родительские Mask:46).
    /// Числа класса Алжира и собственная непустая маска сохраняются.
    fn repair_inherited_masks(&mut self) {
        for suffix in ["aca", "art", "bar", "bla", "dip", "sta", "tem"] {
            let parent = format!("tur{suffix}");
            let child = format!("alg{suffix}");
            let mask = self
                .variants(&parent)
                .find(|b| !b.mask.is_empty())
                .map(|b| b.mask.clone());
            if let Some(mask) = mask {
                for ((_, sid), b) in &mut self.buildings {
                    if *sid == child && b.mask.is_empty() {
                        b.mask.clone_from(&mask);
                    }
                }
            }
        }
    }
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        save_ron(self, path)
    }

    /// Числа здания `sid` глазами нации `cid`; `None` — этого объекта в
    /// ростере нации нет (`gCountry[cid].members`, country.script:2610-2909).
    pub fn get(&self, cid: u8, sid: &str) -> Option<&BuildingSpec> {
        self.buildings.get(&(cid, sid.to_string()))
    }

    /// Все наборы чисел этого sid, по возрастанию `cid`. Длина > 1 не значит
    /// расхождения: у общего здания (`eurmil`) запись есть у каждой нации,
    /// которая его строит, и числа у них совпадают.
    pub fn variants<'a>(&'a self, sid: &'a str) -> impl Iterator<Item = &'a BuildingSpec> + 'a {
        self.buildings
            .iter()
            .filter(move |((_, s), _)| s == sid)
            .map(|(_, v)| v)
    }
}

fn load_ron<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("чтение спеков: {}", path.display()))?;
    ron::from_str(&text).with_context(|| format!("парсинг RON: {}", path.display()))
}

fn save_ron<T: Serialize>(value: &T, path: &Path) -> anyhow::Result<()> {
    let pretty = ron::ser::PrettyConfig::new();
    let text = ron::ser::to_string_pretty(value, pretty)?;
    std::fs::write(path, text)?;
    Ok(())
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    /// Каталог кэша находится по корню воркспейса, а не по рабочему каталогу:
    /// `cargo test` запускает тест из папки ПАКЕТА (`crates/data`), а
    /// `asset-cache` лежит в корне. Сломается — и запуск не из корня снова
    /// уедет на синтетические штампы: лес из одной породы и ноль декора.
    #[test]
    fn cache_dir_climbs_to_the_workspace_root() {
        let dir = cache_dir();
        assert!(dir.ends_with("asset-cache"), "{}", dir.display());
        assert!(
            dir.parent().is_some_and(|p| p.join("Cargo.lock").is_file()),
            "каталог кэша обязан лежать рядом с Cargo.lock: {}",
            dir.display()
        );
        assert_eq!(cache_path("patterns.bin"), dir.join("patterns.bin"));
        assert_eq!(patterns::cache_path(), dir.join("patterns.bin"));
        assert_eq!(terrainwater::cache_path(), dir.join("terrainwater.bin"));
    }
}

#[cfg(test)]
mod inherited_masks_tests {
    use super::*;

    #[test]
    fn old_extracted_algerian_masks_are_repaired_without_replacing_stats() {
        let mut db = BuildingDb::default();
        for suffix in ["aca", "art", "bar", "bla", "dip", "sta", "tem"] {
            let tur = format!("tur{suffix}");
            let alg = format!("alg{suffix}");
            db.buildings.insert(
                (0, tur.clone()),
                BuildingSpec {
                    sid: tur,
                    mask: vec!["01".into(), "11".into()],
                    maxhp: 100,
                    ..Default::default()
                },
            );
            db.buildings.insert(
                (11, alg.clone()),
                BuildingSpec {
                    sid: alg,
                    maxhp: 200,
                    ..Default::default()
                },
            );
        }
        // Собственный Mask не должен перезаписываться.
        db.buildings.get_mut(&(11, "algaca".into())).unwrap().mask = vec!["1".into()];
        db.repair_inherited_masks();
        for suffix in ["aca", "art", "bar", "bla", "dip", "sta", "tem"] {
            let alg = db.get(11, &format!("alg{suffix}")).unwrap();
            assert_eq!(alg.maxhp, 200);
            if suffix == "aca" {
                assert_eq!(alg.mask, ["1"]);
            } else {
                assert_eq!(alg.mask, ["01", "11"]);
            }
        }
    }
}
