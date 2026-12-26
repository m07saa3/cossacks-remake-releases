//! Апгрейды: заказ в постройке или у юнита, прогресс, применение эффекта, связи уровней.
//!
//! Реверс (пути от `data\` Steam-копии; спека — `docs/spec/upgrades.md`):
//!
//! * описание апгрейда — `TCountryUpgrade` (dmscript.global:1828-1853),
//!   собирается `_country_AddUpgrade` (country.script:654-670); ВЛАДЕЛЕЦ
//!   ПАНЕЛИ кодируется префиксом sid до первой точки (country.script:661-667),
//!   отдельного поля нет — отсюда [`UpgradeDef::place`];
//! * доступность — `_player_CheckAccessControlRequirements`
//!   (player.script:326-449): `enabled and not done` (player.script:355),
//!   затем список требований (player.script:382-441);
//! * заказ — `_unit_MakeUpgrade` (unit.script:10225-10347): берётся ПЕРВАЯ
//!   построенная живая постройка без приказа `performupgrade`
//!   (unit.script:10251-10279), для индивидуального дополнительно
//!   `upgrade.level = obj.individual.upglevel+2` (unit.script:10269);
//! * ЦЕНА СПИСЫВАЕТСЯ ПРИ ЗАКАЗЕ (unit.script:10301, 5792-5806), а не по
//!   завершении; отмена возвращает её целиком (unit.script:5837-5890), прогресс
//!   при этом теряется — он жил в приказе;
//! * прогресс — `_misc_UnitProgressOrderPerformUpgrade` (miscext.script:65-106):
//!   `progress += Δt / upgrade.time`, при `progress >= 1` — применение;
//! * применение — `_player_ApplyUpgrade` (player.script:1649-2022): у
//!   НЕиндивидуального ставится `done`, у индивидуального растёт
//!   `obj.individual.upglevel` (player.script:1699-1703, 1956-1963);
//! * связи — `upgradelinks` (player.script:1986-2000): выполнение апгрейда
//!   ставит цели связи `enabled := True; done := False`, поэтому связь «на
//!   себя» (`aca.21`, `aca.26`, `<por>.1`) делает апгрейд повторяемым.
//!
//! # Какие эффекты ядро применяет
//!
//! Экономические: `effectfood(perc)`, `effectwood(perc)`, `effectstone(perc)`
//! (player.script:1812-1828), `fieldlifeperc` (:1830), `geology` (:1905),
//! `single_inside_mine` (:1956-1963). Плюс `enableunit`, который в шиппящейся
//! игре НИЧЕГО не делает: все 20 слотов `sarrparam2` пусты
//! (country.script:3438, спека §9.4) — «разблокировка» юнита XVIII века идёт
//! требованием производства, а не эффектом.
//!
//! Боевые типы правят `gPlayer[pl].objbase[cid][id]` — ПОКЛАССОВЫЕ статы
//! игрока. Слой заведён: [`ObjBaseMod`] в [`crate::PlayerState`], разрежённо
//! по классам, целиком в снапшоте и state-hash. Считается он ровно как в
//! оригинале — **от текущего значения, а не от базы класса**: `objbase`
//! правится на месте.
//!
//! Что ЧИТАЕТСЯ ядром (каждый эффект — через свою функцию-читателя, чтобы
//! потребитель не мог случайно взять стат класса мимо `objbase`):
//!
//! | эффект | читатель | потребитель |
//! |---|---|---|
//! | `damage`, `damageperc` | [`damage_of`] | `combat::shoot` |
//! | `protection`, `shield` | [`protection_of`], [`shield_of`] | `combat::do_damage` |
//! | `lifeperc` | [`maxhp_of`] | лечение, стройка, спавн |
//! | `priceperc` | [`price_of`] | `production::unit_cost`, `construction::building_cost` |
//! | `buildtimeperc` | [`buildtime_scale_of`] | `production::hire_ticks_for`, `construction::hit` |
//! | `attpauseperc`, `attrangeperc`, `attdispertionperc` | [`weapon_of`], [`slots_of`], [`building_weapon_of`], [`max_attack_radius_of`] | `combat`, `building_combat`, `movement` |
//! | `speedperc` | [`speed_of`] | `movement` |
//!
//! Плюс `healing`, `single_inside*`, `single_buildgate`, экономические и
//! `fieldlifeperc`/`geology`/`balloon`, которые живут прямо в
//! [`crate::PlayerState`] и в объекте.
//!
//! **Грануляция стволов.** Оригинал правит не «класс», а каждый ствол
//! `objbase.weapon[i]`, и правила у трёх типов разные
//! (player.script:1850-1876):
//!
//! * `attpauseperc` — только стволы вида `iarrparam1[0]` (`:1851`), поэтому
//!   [`ObjBaseMod::attpause_scale`] — массив ПО ВИДУ УРОНА;
//! * `attrangeperc` и `attdispertionperc` — каждый ВКЛЮЧЁННЫЙ ствол
//!   (`:1863`, `:1872`) одним и тем же множителем, поэтому им хватает
//!   поклассового числа: [`crate::UnitClass::weapons`] и есть список
//!   включённых.
//!
//! `fishingperc` меняет вместимость и скорость лова у классов-целей
//! (player.script:1897–1904). Лодка читает их на каждом такте ловли.

use crate::access::{Access, Requirement};
use crate::building::BuildingId;
use crate::class::NUM_RESOURCES;
use crate::fx::Fx;
use crate::player::{contains_sorted, insert_sorted, remove_sorted};
use crate::world::{Order, UnitId, World};
use serde::{Deserialize, Serialize};

pub use data::nation::upg_type;

/// Опция карты «монгольфьеры» — `gMap.settings.additional.balloon`
/// (classes.script:61), значения `gc_mapsettings_balloon_*`
/// (dmscript.global:1047-1049).
///
/// Что она делает (`_player_ApplyMapSettings`, player.script:2640-2660):
///
/// * `DEFAULT` (0) — ничего: апгрейд живёт по общим правилам;
/// * `NO` (1) — `gPlayer[pl].upgstate[cid][ind].enabled := False` ВСЕМ
///   двенадцати слотам, то есть шар не исследовать никому. У нас отдельного
///   списка «выключенных» нет, и запрет выражен прямо в [`access`]: результат
///   тот же (`bEnabled = enabled and not done`, player.script:355), а поля в
///   снапшоте на двенадцать игроков не заводится;
/// * `WITH` (2) — `_player_ApplyUpgrade(plHnd, 0, cid, ind, False)` каждому,
///   то есть шар выдан даром и сразу. Применяет [`crate::start::deploy`].
///
/// Ключевая ловушка: индекс апгрейда ищется ПО ТИПУ
/// (`_country_GetUpgradeIndexByUpgradeType(cid, gc_upg_type_balloon)`,
/// player.script:2642), а не по sid, и `if (ind>0)` — у наций без шара
/// (Турция и Алжир, country.script:3617) опция не делает ничего.
pub mod balloon {
    /// `gc_mapsettings_balloon_default` (dmscript.global:1047).
    pub const DEFAULT: u8 = 0;
    /// `gc_mapsettings_balloon_no` (dmscript.global:1048).
    pub const NO: u8 = 1;
    /// `gc_mapsettings_balloon_with` (dmscript.global:1049).
    pub const WITH: u8 = 2;
}

/// Первый апгрейд нации с этим `itype` —
/// `_country_GetUpgradeIndexByUpgradeType` (country.script:404-416: линейный
/// поиск, `break` на первом совпадении, сторожевой ноль при неудаче). Наша
/// таблица отсортирована по (sid, cid), поэтому «первый» здесь — первый по
/// sid, а не по порядку объявления; у типа шара запись в нации ровно одна
/// (country.script:3621), так что разницы нет.
///
/// Сторожевое значение оригинала — `0`, и вызывающие проверяют `if (ind>0)`
/// (player.script:2644): нулевой индекс у них считается «не найдено», хотя
/// формально это первый апгрейд нации. У нас неудача — `None`, лишней
/// граничной ветки нет.
pub fn def_by_type(defs: &[UpgradeDef], cid: u8, itype: u8) -> Option<u16> {
    defs.iter()
        .position(|d| d.cid == cid && d.itype == itype)
        .map(|i| i as u16)
}

/// Описание апгрейда нации — статика мира, как [`crate::UnitClass`].
/// Индекс в [`World::upgrade_defs`] и есть идентификатор в командах.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeDef {
    /// Нация-владелец записи (`gCountry[cid].upgrade[i]`). В таблице ядра
    /// апгрейды ВСЕХ наций, потому что sid у них пересекается, а числа —
    /// нет: `eurgol.6` стоит 50200 еды у наций с XVIII веком и 7080 у
    /// остальных (country.script:3881-3884), `eurmil.2` — 25600 против 5600
    /// у Украины и Шотландии (country.script:3466-3468). Слить их в одну
    /// запись значило бы соврать в цене, поэтому запись — на (`cid`, `sid`).
    pub cid: u8,
    /// Полный sid, например `ausaca.4` или `eurgol.1`.
    pub sid: String,
    /// sid здания-панели = префикс sid до первой точки
    /// (country.script:661-667).
    pub place: String,
    /// `level` — бейдж в UI и сверка с `individual.upglevel`
    /// (showunitcontrol.inc:1850, unit.script:10269).
    pub level: i32,
    /// `gc_upg_type_*` (dmscript.global:737-764).
    pub itype: u8,
    pub value: i64,
    /// Стартовое `upgstate.enabled` (player.script:44-52).
    pub enabled: bool,
    /// `time` в КАДРАХ оригинала (1/32 с). Тиков = кадры × 20/32; сравнение
    /// целочисленное, см. [`UpgradeDef::is_done_at`].
    pub time_frames: i64,
    /// Ячейка панели (нужна клиенту, не симуляции).
    pub x: u8,
    pub y: u8,
    /// Цена [food, wood, stone, gold, iron, coal].
    pub price: [i64; NUM_RESOURCES],
    /// `bindividual`: эффект идёт объекту, а не игроку (country.script:3872).
    pub individual: bool,
    /// Требования (`country.accesscontrol`, country.script:702-709).
    pub requirements: Vec<Requirement>,
    /// Индексы апгрейдов, которые ВКЛЮЧАЕТ выполнение этого
    /// (`upgradelinks`, player.script:1992-1999). Связь на себя допустима —
    /// она делает апгрейд повторяемым.
    pub links: Vec<u16>,
}

/// Параметры эффекта апгрейда — то, что не влезло в [`UpgradeDef`].
///
/// Отдельной таблицей, а не полями записи, сознательно: `UpgradeDef`
/// конструируется литералом в тестах чужого слоя (клиент), и добавление
/// обязательных полей ломало бы их сборку. Индексация — та же, что у
/// [`World::upgrade_defs`]: обе таблицы сортируются по (sid, cid).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeEffect {
    pub cid: u8,
    pub sid: String,
    /// `tooltiptype` — шаблон подсказки (dmscript.global:766-774). Ядру не
    /// нужен, клиенту нужен.
    pub tooltip_type: u8,
    /// `iarrparam1[0..2]` — виды урона В НУМЕРАЦИИ `gc_obj_weapon_kind_*`
    /// (dmscript.global:279-288), НЕ в нашей ([`crate::class`]); перевод —
    /// [`kind_from_gc`]. Ноль = слот пуст.
    pub weapon_kinds: [u8; 3],
    /// `sarrparam2[0..19]` — МАССИВ на 20 позиций, а не список: позиция
    /// значима. Слоты 0..12 держат sid целей, а 13..18 — ПРОЦЕНТЫ
    /// удешевления по ресурсам у `gc_upg_type_priceperc`
    /// (`sarrparam2[12+res]`: country.script:3513 пишет, player.script:1839
    /// читает). Пустые слоты в середине сохраняются, хвост из пустых —
    /// отрезан, поэтому длина вектора может быть меньше 20.
    ///
    /// Пример из данных: `ausart.cannon.1.1` = `["cannon", "", …, "-25", "",
    /// "-25", "-25"]` — минус 25 % по дереву, золоту и железу
    /// (country.script:3759-3761).
    pub targets: Vec<String>,
}

/// Наш индекс вида урона по `gc_obj_weapon_kind_*` (dmscript.global:279-288).
/// Нумерации не совпадают: у нас порядок СТОЛБЦОВ `SetObjBaseProtection`
/// ([`crate::class`]), у оригинала — свой. `none` (0) и `heal` (9) столбца
/// защиты не имеют.
pub fn kind_from_gc(k: u8) -> Option<u8> {
    use crate::class::*;
    Some(match k {
        1 => KIND_PIKE,
        2 => KIND_SWORD,
        3 => KIND_BULLET,
        4 => KIND_CANNISTER,
        5 => KIND_ARROW,
        6 => KIND_FIREARROW,
        7 => KIND_CANNONBALL,
        8 => KIND_MORTARBALL,
        _ => return None,
    })
}

/// Сколько видов урона знает [`kind_from_gc`] (`none` = 8 — последний наш
/// индекс, поэтому массивы на 9 слотов).
pub const NUM_DAMAGE_KINDS: usize = 9;

/// `gPlayer[pl].objbase[cid][id]` — статы КЛАССА У ЭТОГО ИГРОКА
/// (player.script:1732-1983).
///
/// **Ключевая деталь формул, легко потерять при переносе:** оригинал правит
/// `objbase` НА МЕСТЕ, поэтому каждый следующий апгрейд считает от уже
/// изменённого значения, а не от базы класса. `lifeperc 50` дважды даёт не
/// ×2, а ×2.25; `protection +1` пять раз даёт ровно +5 (там сложение).
/// Поэтому здесь хранится РЕЗУЛЬТАТ, а не список надбавок.
///
/// Абсолютные поля (`maxhp`, `shield`, `protection`, `price`) при заведении
/// записи копируются из класса; множители (`*_scale`) стартуют с единицы.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjBaseMod {
    /// Индекс класса: юнита в `World::classes` или здания в
    /// `World::building_classes` — см. [`ObjBaseMod::building`].
    pub class: u16,
    /// Запись про здание, а не про юнита.
    pub building: bool,
    /// `objbase.maxhp` (player.script:1745-1748).
    pub maxhp: i32,
    /// `objbase.shield` (player.script:1802-1805).
    pub shield: i32,
    /// `objbase.protection[kind]` (player.script:1790-1800).
    pub protection: [i32; crate::class::NUM_KINDS],
    /// `objbase.price[res]` (player.script:1833-1843).
    pub price: [i64; NUM_RESOURCES],
    /// `objbase.weapon[i].damagestatic` по видам урона (player.script:1762).
    pub damage_static: [i32; NUM_DAMAGE_KINDS],
    /// `objbase.weapon[i].damagepercent` по видам урона (player.script:1780).
    pub damage_percent: [i32; NUM_DAMAGE_KINDS],
    /// `objbase.buildtime` (player.script:1845-1848).
    pub buildtime_scale: Fx,
    /// `objbase.weapon[i].pause` ПО ВИДУ УРОНА ствола (player.script:1850-1858).
    ///
    /// Массив, а не одно число, потому что оригинал правит не «все стволы
    /// класса», а ровно те, у которых `weapon[j].kind = iarrparam1[0]`
    /// (player.script:1851-1857) — ОДИН вид из трёх слотов `iarrparam1`, и
    /// именно нулевой. У пушки два ствола (ядро и картечь): апгрейд по
    /// `bullet` не имеет права ускорять ни один из них, а поклассовый
    /// множитель ускорял бы оба.
    pub attpause_scale: [Fx; NUM_DAMAGE_KINDS],
    /// `objbase.weapon[i].radiusmax` (player.script:1860-1867).
    pub attrange_scale: Fx,
    /// `objbase.weapon[i].dispertion` (player.script:1869-1876).
    pub dispersion_scale: Fx,
    /// `objbase.speed` (player.script:1927-1945). У оригинала это ОБРАТНЫЙ
    /// множитель интервала шага (`speed := 1/(speed*(1+v/100))`), у нас —
    /// прямой множитель скорости: ядро хранит скорость, а не интервал.
    pub speed_scale: Fx,
    /// player.script:1897–1904.
    pub fishing: crate::class::FishingStats,
}

impl ObjBaseMod {
    /// Ключ сортировки: (здание?, индекс класса).
    pub fn key(&self) -> (bool, u16) {
        (self.building, self.class)
    }
}

impl UpgradeDef {
    /// Готов ли апгрейд после `ticks` тиков прогресса.
    ///
    /// Оригинал копит дробную долю: `progress += Δt/time`, готово при
    /// `progress >= 1` (miscext.script:88-96). При Δt = 1/20 с и
    /// `time = frames/32` с это ровно `ticks >= frames*20/32`, то есть
    /// `8*ticks >= 5*frames` — целое сравнение без дробей и без float.
    /// Типовой апгрейд (500 кадров) готов на 313-м тике (312.5 в оригинале).
    pub fn is_done_at(&self, ticks: u32) -> bool {
        8 * i64::from(ticks) >= 5 * self.time_frames.max(0)
    }

    /// Длительность в тиках (округление вверх — тик, на котором сработает).
    pub fn ticks(&self) -> u32 {
        let f = self.time_frames.max(0);
        ((5 * f + 7) / 8).clamp(0, i64::from(u32::MAX)) as u32
    }
}

/// Приказ `gc_obj_order_type_performupgrade` (dmscript.global:638).
/// Прогресс живёт в приказе, поэтому отмена его теряет (unit.script:5837-5890).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeOrder {
    /// Индекс в [`World::upgrade_defs`].
    pub def: u16,
    /// Накоплено тиков.
    pub ticks: u32,
}

// ---- доступность --------------------------------------------------------

/// Удешевление рыбацкой лодки в академии (country.script:3471,3512–3513).
fn is_boat_discount(d: &UpgradeDef) -> bool {
    d.itype == upg_type::PRICEPERC && d.sid.ends_with("aca.7")
}

/// `_player_CheckAccessControlRequirements` для АПГРЕЙДА (player.script:353-441).
/// `hide` не переносится (сценариев в ядре нет), `lockcount`/`artlimit` к
/// апгрейдам не применяются.
pub fn access(w: &World, owner: u8, def: u16) -> Access {
    let Some(d) = w.upgrade_defs.get(def as usize) else {
        return Access::NotEnabled;
    };
    let p = w.player(owner);
    // У .7 страна определяется выбранной академией (unit.script:10245–10249).
    if d.cid != p.nation && !is_boat_discount(d) {
        return Access::NotEnabled;
    }
    // Опция карты «без шаров» гасит `upgstate.enabled` всем игрокам
    // (player.script:2646-2650) — у нас это условие, а не поле (см. [`balloon`]).
    if d.itype == upg_type::BALLOON && w.balloon_option() == balloon::NO {
        return Access::NotEnabled;
    }
    // bEnabled = enabled and not done (player.script:355). Стартовое
    // `enabled` — из самого апгрейда, связь может его взвести.
    let enabled = d.enabled || p.enabled.binary_search(&def).is_ok();
    if !enabled || contains_sorted(&p.done, &d.sid) {
        return Access::NotEnabled;
    }
    if is_boat_discount(d) {
        // commonNamePort может быть общим классом. Счётчик постройки
        // всё равно разделён по cid (player.script:396, unit.script:3801,3887).
        for r in &d.requirements {
            if !w.buildings.iter().any(|b| {
                b.alive
                    && b.built
                    && b.owner == owner
                    && b.cid == d.cid
                    && r.buildings.contains(&b.class)
            }) {
                return Access::NoPrerequisite;
            }
        }
    } else if d.requirements.iter().any(|r| !r.met(w, owner)) {
        return Access::NoPrerequisite;
    }
    Access::Ok
}

/// Индекс апгрейда нации по sid (`upgrade_defs` отсортирован по (sid, cid)).
pub fn def_index(defs: &[UpgradeDef], cid: u8, sid: &str) -> Option<u16> {
    defs.binary_search_by(|d| (d.sid.as_str(), d.cid).cmp(&(sid, cid)))
        .ok()
        .map(|i| i as u16)
}

/// Может ли постройка `bi` принять заказ этого апгрейда: живая, достроенная,
/// её класс — панель апгрейда, приказа `performupgrade` ещё нет, а для
/// индивидуального ещё и `level = upglevel + 2` (unit.script:10251-10279).
fn building_accepts(w: &World, bi: usize, def: u16) -> bool {
    let Some(d) = w.upgrade_defs.get(def as usize) else {
        return false;
    };
    let b = &w.buildings[bi];
    if !b.alive || !b.built || b.upgrade.is_some() {
        return false;
    }
    if is_boat_discount(d) && b.cid != d.cid {
        return false;
    }
    if !w
        .building_classes
        .get(b.class as usize)
        .is_some_and(|bc| bc.sid == d.place)
    {
        return false;
    }
    !d.individual || d.level == i32::from(b.upg_level) + 2
}

/// Хватает ли игроку на апгрейд (`_unit_CanApplyUpgradeCostBySID`,
/// unit.script:5766-5788: нужны ВСЕ шесть ресурсов).
///
/// Надбавка бота здесь СВОЯ и БЕЗУСЛОВНАЯ: `food+500`, `gold+25`
/// (unit.script:5774-5778) — в отличие от цены юнита/здания, где +300/+25
/// прибавляются только к ненулевым строкам цены. Перенесена кирпичом N-K62.
pub fn can_afford(w: &World, owner: u8, def: u16) -> bool {
    let Some(d) = w.upgrade_defs.get(def as usize) else {
        return false;
    };
    let mut price = d.price;
    if w.player(owner).is_bot() {
        price[crate::economy::RES_FOOD as usize] += AI_UPGRADE_MARGIN_FOOD;
        price[crate::economy::RES_GOLD as usize] += AI_UPGRADE_MARGIN_GOLD;
    }
    let bank = w.resources(owner);
    bank.iter()
        .zip(price.iter())
        .all(|(have, need)| have >= need)
}

/// `food := food+500` (unit.script:5776).
pub const AI_UPGRADE_MARGIN_FOOD: i64 = 500;
/// `gold := gold+25` (unit.script:5777).
pub const AI_UPGRADE_MARGIN_GOLD: i64 = 25;

/// `food := food+1100` (`EAI:1476`).
pub const AI_UNIT_UPGRADE_MARGIN_FOOD: i64 = 1100;
/// `gold := gold+150` (`EAI:1478`).
pub const AI_UNIT_UPGRADE_MARGIN_GOLD: i64 = 150;

/// Хватает ли БОТУ на апгрейд УРОВНЯ ЮНИТА.
///
/// `_ai_TryUnitUpgradeEx` (`EAI:1463-1507`) не зовёт
/// `_unit_CanApplyUpgradeCostBySID`, а считает цену сам
/// (`_country_GetUpgradeCostBySID`, `EAI:1472`) и накидывает СВОЮ надбавку,
/// вдвое с лишним большую и УСЛОВНУЮ: `+1100` еды только если строка еды
/// ненулевая (`EAI:1475-1476`), `+150` золота только если ненулевая строка
/// золота (`EAI:1477-1478`). Отсюда отдельная функция: [`can_afford`] —
/// про `_ai_TryUpgrade` (`+500`/`+25` безусловно), эта — про уровни юнитов.
///
/// Сравнение — `not res[X] >= cost[X]` по ВСЕМ шести ресурсам
/// (`EAI:1480-1485`); унарный `not` перед числом читается тождественно
/// (спека `ai-skirmish.md` §3.6), иначе бот не купил бы ни одного уровня.
pub fn can_afford_unit_upgrade(w: &World, owner: u8, def: u16) -> bool {
    let Some(d) = w.upgrade_defs.get(def as usize) else {
        return false;
    };
    let mut price = d.price;
    if w.player(owner).is_bot() {
        let food = &mut price[crate::economy::RES_FOOD as usize];
        if *food > 0 {
            *food += AI_UNIT_UPGRADE_MARGIN_FOOD;
        }
        let gold = &mut price[crate::economy::RES_GOLD as usize];
        if *gold > 0 {
            *gold += AI_UNIT_UPGRADE_MARGIN_GOLD;
        }
    }
    let bank = w.resources(owner);
    bank.iter()
        .zip(price.iter())
        .all(|(have, need)| have >= need)
}

// ---- заказ и отмена -----------------------------------------------------

/// Команда «сделать апгрейд» — `_unit_MakeUpgrade` (unit.script:10225-10347).
/// Берётся ПЕРВАЯ подходящая постройка списка, как в оригинале (он идёт по
/// выделению и выходит по `break` на первой годной, unit.script:10276-10279).
pub(crate) fn make(w: &mut World, buildings: &[BuildingId], def: u16) {
    let Some(d) = w.upgrade_defs.get(def as usize).cloned() else {
        return;
    };
    let Some(bi) = buildings
        .iter()
        .filter_map(|id| w.building(*id).map(|_| id.index as usize))
        .find(|bi| building_accepts(w, *bi, def))
    else {
        return;
    };
    let owner = w.buildings[bi].owner;
    if let Some(order) = start(w, owner, def, &d) {
        w.buildings[bi].upgrade = Some(order);
    }
}

/// Индивидуальное исследование парома (`country.script:3932-3939`).
/// Нация берётся по первому объекту, кандидат ищется с конца списка
/// (unit.script:10233-10279, writeupgrade.inc:29-54).
pub(crate) fn make_unit(w: &mut World, units: &[UnitId], def: u16) {
    let Some(d) = w.upgrade_defs.get(def as usize).cloned() else {
        return;
    };
    let Some(first) = units.first().and_then(|id| w.unit(*id)) else {
        return;
    };
    if d.cid != first.cid || !d.individual || d.itype != upg_type::SINGLE_INSIDE {
        return;
    }
    let owner = first.owner;
    let Some(id) = units.iter().rev().find(|id| {
        w.unit(**id).is_some_and(|u| {
            u.owner == owner
                && u.cid == d.cid
                && u.is_playable()
                && w.class_of(u).is_transport()
                && w.class_of(u).sid == d.place
                && u.upgrade_slot().is_none()
                && d.level == i32::from(u.upg_level) + 2
        })
    }) else {
        return;
    };
    if let Some(order) = start(w, owner, def, &d) {
        let u = &mut w.units[id.index as usize];
        // bDoFirst сдвигает прежний приказ, сохраняя очередь
        // (unit.script:6069,4315-4327). Прибывший Move уже исполнен.
        if matches!(u.order, Order::Move { arrived: true, .. }) {
            crate::orders::finish(u);
        }
        crate::orders::add(u, Order::PerformUpgrade(order), false, true);
    }
}

fn start(w: &mut World, owner: u8, def: u16, d: &UpgradeDef) -> Option<UpgradeOrder> {
    if !access(w, owner, def).is_ok() {
        return None;
    }
    if !can_afford(w, owner, def) {
        return None;
    }
    // `(not inprogress) or bindividual` (unit.script:10298): один и тот же
    // неиндивидуальный апгрейд нельзя качать в двух постройках сразу, а разные
    // шахты — можно.
    if !d.individual && contains_sorted(&w.player(owner).in_progress, &d.sid) {
        return None;
    }
    for (k, amount) in d.price.iter().enumerate() {
        w.add_resource(owner, k as u8, -*amount);
    }
    // `_unit_ApplyUpgradeCostBySID` (unit.script:5811-5830): шахтный апгрейд
    // идёт в `resonmines`, всё прочее — в `resonupgrade`.
    w.stat_mut(owner).add_spent(spend_bucket(d), &d.price, 1);
    let tick = w.tick;
    let p = w.player_mut(owner);
    insert_sorted(&mut p.in_progress, &d.sid);
    p.upgrade_start_ticks.insert(def, tick);
    Some(UpgradeOrder { def, ticks: 0 })
}

/// Корзина статистики апгрейда: `gc_upg_type_single_inside_mine` —
/// `resonmines`, всё остальное — `resonupgrade` (unit.script:5811-5822).
fn spend_bucket(d: &UpgradeDef) -> crate::stats::Spend {
    if d.itype == upg_type::SINGLE_INSIDE_MINE {
        crate::stats::Spend::Mines
    } else {
        crate::stats::Spend::Upgrades
    }
}

/// `_unit_CancelUpgradePerform` (unit.script:5837-5890): приказ снимается,
/// ресурсы возвращаются ЦЕЛИКОМ, прогресс теряется. Зовётся и автоматически —
/// при разрушении или потере постройки (miscext.script:1129-1130).
pub(crate) fn cancel_at(w: &mut World, bi: usize) {
    let Some(order) = w.buildings[bi].upgrade.take() else {
        return;
    };
    let owner = w.buildings[bi].owner;
    refund(w, owner, order.def);
}

/// Локальная отмена обходит выделение с конца, но прерывает только
/// внутренний цикл (unit.script:10280-10292). Остаётся первое совпадение.
pub(crate) fn cancel_unit(w: &mut World, units: &[UnitId], def: u16) {
    let Some(first) = units.first().and_then(|id| w.unit(*id)) else {
        return;
    };
    let owner = first.owner;
    for &id in units {
        let Some(u) = w.unit_mut(id) else { continue };
        if u.owner != owner {
            continue;
        }
        let Some(slot) = u.upgrade_slot() else {
            continue;
        };
        if matches!(crate::orders::slot(u, slot), Order::PerformUpgrade(order) if order.def == def)
        {
            crate::orders::remove(u, slot);
            refund(w, owner, def);
            return;
        }
    }
}

fn refund(w: &mut World, owner: u8, def: u16) {
    let Some(d) = w.upgrade_defs.get(def as usize).cloned() else {
        return;
    };
    for (k, amount) in d.price.iter().enumerate() {
        w.add_resource(owner, k as u8, *amount);
    }
    // Отмена ВЫЧИТАЕТ цену из той же корзины (unit.script:5869-5883) —
    // единственное место статистики со знаком минус, клипа нулём там нет.
    w.stat_mut(owner).add_spent(spend_bucket(&d), &d.price, -1);
    let p = w.player_mut(owner);
    remove_sorted(&mut p.in_progress, &d.sid);
    p.upgrade_start_ticks.remove(&def);
}

/// Команда «отменить апгрейд» в перечисленных постройках.
pub(crate) fn cancel(w: &mut World, buildings: &[BuildingId]) {
    let list: Vec<usize> = buildings
        .iter()
        .filter(|id| w.building(**id).is_some())
        .map(|id| id.index as usize)
        .collect();
    for bi in list {
        cancel_at(w, bi);
    }
}

// ---- тик и применение ---------------------------------------------------

/// Только головной приказ получает прогресс (miscext.script:73-102,358-359).
/// Время исследования считается теми же тиками, что у построек.
pub(crate) fn progress_unit(w: &mut World, ui: usize, mut order: UpgradeOrder) {
    order.ticks += 1;
    if !w.upgrade_defs[order.def as usize].is_done_at(order.ticks) {
        w.units[ui].order = Order::PerformUpgrade(order);
        return;
    }
    crate::orders::finish(&mut w.units[ui]);
    apply_to(w, None, Some(ui), w.units[ui].owner, order.def);
}

/// Фаза апгрейдов: прогресс приказов зданий. Порядок обхода — по возрастанию
/// индекса здания (детерминизм).
pub(crate) fn run(w: &mut World) {
    for bi in 0..w.buildings.len() {
        if !w.buildings[bi].alive || !w.buildings[bi].built {
            continue;
        }
        let Some(mut order) = w.buildings[bi].upgrade else {
            continue;
        };
        order.ticks += 1;
        let done = w
            .upgrade_defs
            .get(order.def as usize)
            .is_some_and(|d| d.is_done_at(order.ticks));
        if !done {
            w.buildings[bi].upgrade = Some(order);
            continue;
        }
        w.buildings[bi].upgrade = None;
        apply(w, Some(bi), w.buildings[bi].owner, order.def);
    }
}

/// `_player_ApplyUpgrade` (player.script:1649-2022). `bi = None` — применение
/// без объекта (настройки карты, player.script:2631-2637): эффект и связи
/// отрабатывают, работа с объектом пропускается.
pub fn apply(w: &mut World, bi: Option<usize>, owner: u8, def: u16) {
    apply_to(w, bi, None, owner, def);
}

fn apply_to(w: &mut World, bi: Option<usize>, ui: Option<usize>, owner: u8, def: u16) {
    let Some(d) = w.upgrade_defs.get(def as usize).cloned() else {
        return;
    };
    // itype = none — оригинал пишет ErrorLog и не делает ничего
    // (player.script:1653, 2021).
    if d.itype == upg_type::NONE {
        return;
    }
    // Параметры эффекта лежат параллельной таблицей; её может не быть вовсе
    // (мир собран без `with_upgrade_effects`) — тогда эффект без целей.
    let e = w
        .upgrade_effects
        .get(def as usize)
        .filter(|e| e.sid == d.sid && e.cid == d.cid)
        .cloned()
        .unwrap_or_default();
    {
        // GetGameTime() в момент применения, до инкремента тика мира
        // (player.script:1699-1703). Повторное применение заменяет время.
        let tick = w.tick;
        let p = w.player_mut(owner);
        if !d.individual {
            insert_sorted(&mut p.done, &d.sid);
            p.upgrade_done_ticks.insert(def, tick);
        }
        remove_sorted(&mut p.in_progress, &d.sid);
        p.upgrade_start_ticks.remove(&def);
    }

    match d.itype {
        // resefficiency: `effect*` и `*perc` дают одно и то же — аддитивную
        // прибавку (player.script:1812-1828), суффикс `perc` обманчив.
        upg_type::EFFECTFOOD | upg_type::EFFECTFOODPERC => {
            add_efficiency(w, owner, crate::economy::RES_FOOD, d.value)
        }
        upg_type::EFFECTWOOD | upg_type::EFFECTWOODPERC => {
            add_efficiency(w, owner, crate::economy::RES_WOOD, d.value)
        }
        upg_type::EFFECTSTONE | upg_type::EFFECTSTONEPERC => {
            add_efficiency(w, owner, crate::economy::RES_STONE, d.value)
        }
        upg_type::FIELDLIFEPERC => {
            let p = w.player_mut(owner);
            p.field_life = p
                .field_life
                .saturating_add(d.value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
        }
        upg_type::GEOLOGY => w.player_mut(owner).geology = true,
        // МОНГОЛЬФЬЕР (player.script:1910-1926): `bballoon := True`, дальше у
        // оригинала идут ЛОКАЛЬНЫЕ вещи — пересчёт тумана у своего игрока,
        // «поделиться шаром с союзником» через `GetPlayerIndexInterfaceIO` и
        // создание объекта-шара `_misc_CreateBalloon` только на
        // сервере/оффлайне. Ни одна из трёх в детерминированное ядро не
        // годится (первые две зависят от того, за кого сидит узел, третья —
        // от роли узла в сети): туман рисует клиент по этому флагу, а сам шар
        // — декорация игрока `gc_playerind_misc`. См. [`crate::PlayerState::balloon`].
        upg_type::BALLOON => w.player_mut(owner).balloon = true,
        upg_type::SINGLE_INSIDE_MINE => {
            // Индивидуальный: вместимость и уровень растут у КОНКРЕТНОГО
            // объекта (player.script:1956-1963).
            if let Some(bi) = bi {
                let add = d.value.clamp(0, i64::from(u32::MAX)) as u32;
                let b = &mut w.buildings[bi];
                b.add_peasant_absorber = b.add_peasant_absorber.saturating_add(add);
                b.upg_level = b.upg_level.saturating_add(1);
            }
        }
        // «Построить ворота» (country.script:3942-3973) — индивидуальный
        // апгрейд СЕГМЕНТА стены: `individual.upglevel` растёт, а
        // `_player_ConstructGates` сносит три клетки и ставит на месте средней
        // ворота (player.script:1974-1982).
        upg_type::SINGLE_BUILDGATE => {
            if let Some(bi) = bi {
                if w.building_classes[w.buildings[bi].class as usize].is_wall() {
                    w.buildings[bi].upg_level = w.buildings[bi].upg_level.saturating_add(1);
                    crate::wall::construct_gates(w, bi);
                }
            }
        }
        // `enableunit` в шиппящейся игре пуст (спека §9.4) — ставится только
        // `done`, что уже сделано выше.
        upg_type::ENABLEUNIT => {}
        // Индивидуальный «в объект»: паром получает мест под груз
        // (player.script:1947-1954).
        upg_type::SINGLE_INSIDE => {
            let add = d.value.clamp(0, i64::from(u32::MAX)) as u32;
            if let Some(ui) = ui {
                let u = &mut w.units[ui];
                u.add_transport = u.add_transport.saturating_add(add);
                u.upg_level = u.upg_level.saturating_add(1);
            } else if let Some(bi) = bi {
                let b = &mut w.buildings[bi];
                b.add_transport = b.add_transport.saturating_add(add);
                b.upg_level = b.upg_level.saturating_add(1);
            }
        }
        // Индивидуальный «скорострельность объекта»: башня
        // (player.script:1965-1972). `attackrate` стартует с 1
        // (unit.script:2729) и складывается с `value/100`, а применяется
        // умножением паузы (unit.script:10761) — у нас это множитель паузы.
        upg_type::SINGLE_ATTPAUSEPERC => {
            if let Some(bi) = bi {
                let b = &mut w.buildings[bi];
                b.attack_rate = b.attack_rate.saturating_add(percent(d.value));
                b.upg_level = b.upg_level.saturating_add(1);
            }
        }
        // Разовое лечение целей из списка (player.script:1878-1895):
        // `hp += maxhp*value/100`, клип по maxhp. Порядок обхода — по индексу.
        upg_type::HEALING => heal(w, owner, &d, &e),
        // Всё прочее правит `gPlayer[pl].objbase[cid][id]` — поклассовые
        // статы игрока (см. [`ObjBaseMod`]).
        _ => apply_class_effect(w, owner, &d, &e),
    }

    for target in d.links {
        enable_link(w, owner, target);
    }
}

/// Связь выставляет enabled и сбрасывает done и timedone
/// (player.script:1986-2000). Связь на себя делает апгрейд повторяемым.
fn enable_link(w: &mut World, owner: u8, target: u16) {
    let Some(t) = w.upgrade_defs.get(target as usize).map(|t| t.sid.clone()) else {
        return;
    };
    let p = w.player_mut(owner);
    if let Err(i) = p.enabled.binary_search(&target) {
        p.enabled.insert(i, target);
    }
    remove_sorted(&mut p.done, &t);
    p.upgrade_done_ticks.remove(&target);
}

// ---- чтение поклассовых статов ------------------------------------------

/// Запись `objbase` игрока для класса, если апгрейды его задевали.
pub fn obj_base(w: &World, owner: u8, key: (bool, u16)) -> Option<&ObjBaseMod> {
    let list = &w.player(owner).obj_base;
    list.binary_search_by_key(&key, |m| m.key())
        .ok()
        .map(|i| &list[i])
}

/// `objbase.maxhp` класса ГЛАЗАМИ игрока (`gc_upg_type_lifeperc`).
pub fn maxhp_of(w: &World, owner: u8, building: bool, class: u16) -> i32 {
    match obj_base(w, owner, (building, class)) {
        Some(m) => m.maxhp,
        None => base_maxhp(w, (building, class)),
    }
}

/// `objbase.shield` класса глазами игрока.
pub fn shield_of(w: &World, owner: u8, building: bool, class: u16) -> i32 {
    match obj_base(w, owner, (building, class)) {
        Some(m) => m.shield,
        None => base_shield(w, (building, class)),
    }
}

/// `objbase.protection[kind]` класса глазами игрока; `kind` — НАША нумерация
/// ([`crate::class`]).
pub fn protection_of(w: &World, owner: u8, building: bool, class: u16, kind: u8) -> i32 {
    match obj_base(w, owner, (building, class)) {
        Some(m) => crate::class::protection_of(&m.protection, kind),
        None => {
            if building {
                w.building_classes
                    .get(class as usize)
                    .map_or(0, |c| crate::class::protection_of(&c.protection, kind))
            } else {
                w.classes
                    .get(class as usize)
                    .map_or(0, |c| crate::class::protection_of(&c.protection, kind))
            }
        }
    }
}

/// `damage = floor((damageinit + damagestatic) * (1 + damagepercent/100))`
/// (player.script:1765, 1783). Порядок обязателен: сначала сложение, потом
/// процент, потом отбрасывание дробной части.
pub fn damage_of(w: &World, owner: u8, building: bool, class: u16, kind: u8, base: i32) -> i32 {
    let Some(m) = obj_base(w, owner, (building, class)) else {
        return base;
    };
    let Some(k) = (kind as usize)
        .checked_sub(0)
        .filter(|k| *k < NUM_DAMAGE_KINDS)
    else {
        return base;
    };
    let sum = Fx::from_num(base.saturating_add(m.damage_static[k]));
    let scaled = sum * (Fx::ONE + percent(i64::from(m.damage_percent[k])));
    scaled.floor().to_num::<i64>().clamp(0, i64::from(i32::MAX)) as i32
}

/// `objbase.price[res]` класса глазами игрока (`gc_upg_type_priceperc`).
///
/// Читают `_unit_GetCostByID` (unit.script:5683-5688) и возврат при отмене
/// (:5962-5967) — то есть ВСЯ цена найма и постройки идёт через эту величину,
/// а не через статы класса.
pub fn price_of(w: &World, owner: u8, building: bool, class: u16) -> [i64; NUM_RESOURCES] {
    match obj_base(w, owner, (building, class)) {
        Some(m) => m.price,
        None => base_price(w, (building, class)),
    }
}

/// База для заказа и возврата по стране верфи (unit.script:5684,5963).
pub(crate) fn unit_price_for_cid(
    w: &World,
    owner: u8,
    cid: u8,
    class: u16,
) -> [i64; NUM_RESOURCES] {
    let p = w.player(owner);
    if cid != p.nation && w.classes[class as usize].sid == "fishboat" {
        return p
            .foreign_unit_prices
            .get(&(cid, class))
            .copied()
            .unwrap_or_else(|| base_price(w, (false, class)));
    }
    price_of(w, owner, false, class)
}

/// `objbase.buildtime` глазами игрока — МНОЖИТЕЛЬ к времени класса
/// (`gc_upg_type_buildtimeperc`, player.script:1845-1848). Читают наём
/// (`deltabuildtime := deltatime/objbase.buildtime`,
/// building.inc/doprogressorders.inc:221) и стройка
/// (`gc_buildtime_progressperhit/objbase.buildtime`,
/// onaclanimationreachedconstruct.inc:27).
pub fn buildtime_scale_of(w: &World, owner: u8, building: bool, class: u16) -> Fx {
    match obj_base(w, owner, (building, class)) {
        Some(m) => m.buildtime_scale,
        None => Fx::ONE,
    }
}

/// Скорость юнита глазами игрока (`gc_upg_type_speedperc`).
///
/// Апгрейд у оригинала правит не скорость, а ИНТЕРВАЛ шага, и правит его
/// ЦЕЛЫМИ миллисекундами:
///
/// ```text
/// objbase.speed := 1/(objbase.speed*(1+value/100))            player.script:1930
/// MoveStepInterval := Floor(MoveStepInterval*objbase.speed)   unit.inc/initial.inc:234
/// ```
///
/// Отсюда +40 % (`<csid>aca.28`, country.script:3639-3640) дают не ×1.4:
/// интервал становится `Floor(25·0.714286) = 17` мс, то есть шаг ускоряется в
/// 25/17 = 1.4706 раза. Фрегат (0.028125 тайла за шаг) идёт после апгрейда
/// 1.654 тайла/с, а не 1.575 — спека `naval.md` §13.2. Округление считает
/// [`interval_gain`].
///
/// **Расхождение, осознанное и оставшееся.** Присваивание оригинала
/// `speed := 1/(speed*(1+v/100))` при ПОВТОРНОМ применении к тому же классу
/// «переворачивается»: 25 % дважды дают 1/(0.8·1.25) = 1, то есть апгрейд
/// откатывает сам себя. У нас множитель копится произведением. В шиппящихся
/// данных разницы нет: `speedperc` есть ровно у одного апгрейда на нацию.
pub fn speed_of(w: &World, owner: u8, class: u16) -> Fx {
    let Some(cl) = w.classes.get(class as usize) else {
        return Fx::ZERO;
    };
    match obj_base(w, owner, (false, class)) {
        Some(m) => cl.speed * interval_gain(m.speed_scale, i64::from(cl.move_step_interval_ms)),
        None => cl.speed,
    }
}

/// Шаг ПОВОРОТА по ходу движения глазами игрока: тот же апгрейд правит и
/// `TurnStepInterval` (`Floor(50·objbase.speed) = 35` мс при +40 %,
/// `units/unit.inc/initial.inc:235-236`), поэтому корабль после апгрейда не
/// только идёт, но и доворачивается быстрее — в 50/35 раза.
///
/// Наш тик 50 мс, дробных шагов у нас нет, поэтому ускорение переносится
/// множителем на градусы за тик — непрерывное приближение к целым шагам
/// оригинала в 35 мс (`docs/design/nk81-naval.md` §5).
pub fn move_turn_step_of(w: &World, owner: u8, class: u16) -> Fx {
    let Some(cl) = w.classes.get(class as usize) else {
        return Fx::ZERO;
    };
    match obj_base(w, owner, (false, class)) {
        Some(m) => {
            cl.move_turn_step * interval_gain(m.speed_scale, crate::class::TURN_STEP_INTERVAL_MS)
        }
        None => cl.move_turn_step,
    }
}

/// Во сколько раз ускоряется шаг, если интервал `interval_ms` умножить на
/// `objbase.speed = 1/scale` и ОКРУГЛИТЬ ВНИЗ до целых миллисекунд
/// (`Floor`, `units/unit.inc/initial.inc:234`, `:236`).
///
/// `scale = 1` — ветка апгрейда вовсе не исполняется (`if (speed>0) and
/// (speed<>1)`, `:231`), гейт возвращает единицу. Ноль в знаменателе
/// невозможен: интервал зажимается единицей.
fn interval_gain(scale: Fx, interval_ms: i64) -> Fx {
    if scale == Fx::ONE || interval_ms <= 0 || scale <= Fx::ZERO {
        return Fx::ONE;
    }
    let scaled = (Fx::from_num(interval_ms) / scale)
        .floor()
        .to_num::<i64>()
        .max(1);
    Fx::from_num(interval_ms) / Fx::from_num(scaled)
}

/// Ствол глазами игрока: `objbase.weapon[i]` (player.script:1850-1876).
///
/// Правятся ровно три поля: `radiusmax`, `dispertion` и `pause`. `radiusmin`,
/// `detectradius*` и `enabled` остаются от `gObjProp` — выбор ствола читает их
/// оттуда, а дальность из `objbase` (unit.script:6347-6357).
fn scale_weapon(m: &ObjBaseMod, wp: &crate::class::WeaponClass) -> crate::class::WeaponClass {
    let mut out = wp.clone();
    out.range_max = wp.range_max * m.attrange_scale;
    out.dispersion = wp.dispersion * m.dispersion_scale;
    let scale = kind_from_gc_slot(wp.kind).map_or(Fx::ONE, |k| m.attpause_scale[k]);
    if scale != Fx::ONE {
        // Пауза у нас — целые тики, у оригинала секунды. Округляем к
        // ближайшему тику тем же правилом, каким пауза пришла из кадров
        // (`classgen::frames_to_ticks`).
        let ticks = round(Fx::from_num(wp.pause_ticks) * scale);
        out.pause_ticks = ticks.clamp(0, i64::from(u16::MAX)) as u16;
    }
    out
}

/// Индекс вида урона ствола в массивах [`ObjBaseMod`] (наша нумерация уже,
/// проверяется только выход за границу).
fn kind_from_gc_slot(kind: u8) -> Option<usize> {
    (usize::from(kind) < NUM_DAMAGE_KINDS).then_some(usize::from(kind))
}

/// Все включённые стволы класса глазами игрока. Без апгрейдов — заимствование,
/// то есть без аллокации в горячем пути боя.
pub fn slots_of<'a>(
    w: &'a World,
    owner: u8,
    class: u16,
) -> std::borrow::Cow<'a, [crate::class::WeaponClass]> {
    let base = w.classes.get(class as usize).map_or(&[][..], |c| c.slots());
    match obj_base(w, owner, (false, class)) {
        Some(m) => std::borrow::Cow::Owned(base.iter().map(|wp| scale_weapon(m, wp)).collect()),
        None => std::borrow::Cow::Borrowed(base),
    }
}

/// Ствол юнита по номеру слота глазами игрока.
pub fn weapon_of(w: &World, owner: u8, class: u16, slot: u8) -> Option<crate::class::WeaponClass> {
    let wp = w.classes.get(class as usize)?.slot(slot)?;
    Some(match obj_base(w, owner, (false, class)) {
        Some(m) => scale_weapon(m, wp),
        None => wp.clone(),
    })
}

/// Ствол здания глазами игрока (у здания он один — `BuildingClass::weapon`).
pub fn building_weapon_of(w: &World, owner: u8, class: u16) -> Option<crate::class::WeaponClass> {
    let wp = w.building_classes.get(class as usize)?.weapon.as_ref()?;
    Some(match obj_base(w, owner, (true, class)) {
        Some(m) => scale_weapon(m, wp),
        None => wp.clone(),
    })
}

/// `_unit_GetMaxAttackRadius` глазами игрока (unit.script:288-311 читает
/// `objbase.weapon[i].radiusmax`, miscext.script:28-29 — то же).
pub fn max_attack_radius_of(w: &World, owner: u8, class: u16) -> Fx {
    let base = w
        .classes
        .get(class as usize)
        .map_or(Fx::ZERO, |c| c.max_attack_radius());
    match obj_base(w, owner, (false, class)) {
        Some(m) => base * m.attrange_scale,
        None => base,
    }
}

/// `value` процентов как доля: `value/100` в Q32.32 без float.
fn percent(value: i64) -> Fx {
    Fx::from_num(value) / Fx::from_num(100)
}

/// `Round(x)` оригинала для Fx: половина — от нуля.
fn round(x: Fx) -> i64 {
    x.round().to_num::<i64>()
}

/// Классы-цели апгрейда: sid из `sarrparam2` → индексы классов ядра.
///
/// У `priceperc` слоты 13..18 держат проценты, а не sid
/// (`player.script:1833-1843`), поэтому список целей режется на 13 слотах.
/// Sid, которого в ядре нет (корабли, часть артиллерии), просто пропускается:
/// у оригинала это `if (id>0)`, то есть тоже «нет объекта — нет эффекта».
fn targets_of(w: &World, d: &UpgradeDef, e: &UpgradeEffect) -> Vec<(bool, u16)> {
    // `for i:=0 to (gc_upgrade_maxarrparam2count-gc_ResCount)-1`
    // (player.script:1836) — ЧЕТЫРНАДЦАТЬ слотов, 0..13. Слот 13 — тот, куда
    // легла бы «еда» процентной части; в шиппящихся данных он всегда пуст,
    // а если бы не был — оригинал попробовал бы прочесть его как sid и не
    // нашёл бы класса. Повторяем границу буквально.
    let limit = if d.itype == upg_type::PRICEPERC {
        14
    } else {
        e.targets.len()
    };
    let mut out = Vec::new();
    for sid in e.targets.iter().take(limit) {
        if sid.is_empty() {
            continue;
        }
        if let Some(i) = w.classes.iter().position(|c| c.sid == *sid) {
            out.push((false, i as u16));
        }
        if let Some(i) = crate::classgen::building_index_for(&w.building_classes, d.cid, sid) {
            out.push((true, i));
        }
    }
    out
}

/// Нетронутая запись `objbase` для класса — копия базовых статов.
///
/// Публична ради тестов и инструментов: по ней отличают «эффект применился»
/// от «завелась пустая запись» (`crates/sim/tests/upgrades.rs`).
pub fn pristine(w: &World, building: bool, class: u16) -> ObjBaseMod {
    let key = (building, class);
    ObjBaseMod {
        class,
        building,
        maxhp: base_maxhp(w, key),
        shield: base_shield(w, key),
        protection: base_protection(w, key),
        price: base_price(w, key),
        damage_static: [0; NUM_DAMAGE_KINDS],
        damage_percent: [0; NUM_DAMAGE_KINDS],
        buildtime_scale: Fx::ONE,
        attpause_scale: [Fx::ONE; NUM_DAMAGE_KINDS],
        attrange_scale: Fx::ONE,
        dispersion_scale: Fx::ONE,
        speed_scale: Fx::ONE,
        fishing: if building {
            Default::default()
        } else {
            w.classes
                .get(class as usize)
                .map_or(Default::default(), |c| c.fishing)
        },
    }
}

/// Убрать запись, если апгрейд её так и не изменил.
///
/// Без этого само ЗАВЕДЕНИЕ записи двигало бы state-hash, и проверка «эффект
/// не мёртв» проходила бы вхолостую — ровно ловушка `costpercent`
/// (`docs/design/harness.md`). Заодно это честно и по существу: апгрейд, не
/// изменивший ни одного стата, не имеет права менять состояние мира.
fn prune_noop(w: &mut World, owner: u8, key: (bool, u16)) {
    let fresh = pristine(w, key.0, key.1);
    let list = &mut w.player_mut(owner).obj_base;
    if let Ok(i) = list.binary_search_by_key(&key, |m| m.key()) {
        if list[i] == fresh {
            list.remove(i);
        }
    }
}

/// Запись `objbase` игрока для класса; заводится копией базовых статов.
fn obj_base_mut(w: &mut World, owner: u8, key: (bool, u16)) -> &mut ObjBaseMod {
    let fresh = pristine(w, key.0, key.1);
    let list = &mut w.player_mut(owner).obj_base;
    let at = match list.binary_search_by_key(&key, |m| m.key()) {
        Ok(i) => i,
        Err(i) => {
            list.insert(i, fresh);
            i
        }
    };
    &mut list[at]
}

fn base_maxhp(w: &World, key: (bool, u16)) -> i32 {
    if key.0 {
        w.building_classes
            .get(key.1 as usize)
            .map_or(0, |c| c.maxhp)
    } else {
        w.classes.get(key.1 as usize).map_or(0, |c| c.maxhp)
    }
}

fn base_shield(w: &World, key: (bool, u16)) -> i32 {
    if key.0 {
        w.building_classes
            .get(key.1 as usize)
            .map_or(0, |c| c.shield)
    } else {
        w.classes.get(key.1 as usize).map_or(0, |c| c.shield)
    }
}

fn base_protection(w: &World, key: (bool, u16)) -> [i32; crate::class::NUM_KINDS] {
    if key.0 {
        w.building_classes
            .get(key.1 as usize)
            .map_or([0; crate::class::NUM_KINDS], |c| c.protection)
    } else {
        w.classes
            .get(key.1 as usize)
            .map_or([0; crate::class::NUM_KINDS], |c| c.protection)
    }
}

/// Цена класса ДО апгрейдов — то, с чего оригинал стартует `objbase.price`.
///
/// Удорожание опциями карты (`cannons = expensive`, `marketdip =
/// expensivemercs`) входит СЮДА, а не в расчёт цены найма, и это не вкусовое
/// решение: `_player_ApplyMapSettings` умножает `objbase.price` один раз на
/// старте матча (player.script:2694-2774), то есть ДО любого `priceperc`.
/// Порядок виден в округлении — `Round(price·koef·(1+pct/100))` против
/// `Round(price·(1+pct/100))·koef` расходятся на единицу уже у пушки.
fn base_price(w: &World, key: (bool, u16)) -> [i64; NUM_RESOURCES] {
    if key.0 {
        return w
            .building_classes
            .get(key.1 as usize)
            .map_or([0; NUM_RESOURCES], |c| c.price);
    }
    let Some(cl) = w.classes.get(key.1 as usize) else {
        return [0; NUM_RESOURCES];
    };
    let koef = crate::production::map_price_koef(w, cl);
    let mut price = cl.price;
    if koef != 1 {
        for slot in &mut price {
            *slot = slot.saturating_mul(koef);
        }
    }
    price
}

/// Эффекты, правящие `gPlayer[pl].objbase[cid][id]` (player.script:1732-1983).
fn apply_class_effect(w: &mut World, owner: u8, d: &UpgradeDef, e: &UpgradeEffect) {
    let keys = targets_of(w, d, e);
    for key in keys {
        apply_one_class(w, owner, d, e, key);
        prune_noop(w, owner, key);
    }
}

fn apply_one_class(w: &mut World, owner: u8, d: &UpgradeDef, e: &UpgradeEffect, key: (bool, u16)) {
    {
        match d.itype {
            // Обе величины округляются независимо после каждого улучшения
            // (player.script:1897–1904), включая уже выпущенные лодки.
            upg_type::FISHINGPERC if !key.0 => {
                let fishing = &mut obj_base_mut(w, owner, key).fishing;
                let scale = Fx::ONE + percent(d.value);
                fishing.capacity = round(Fx::from_num(fishing.capacity) * scale);
                fishing.rate = round(Fx::from_num(fishing.rate) * scale);
            }
            // `maxhp := Round(maxhp*(1+value/100))` (player.script:1748); у
            // ЖИВЫХ объектов текущий hp множится тем же (player.script:1741).
            upg_type::LIFEPERC => {
                let m = obj_base_mut(w, owner, key);
                let scale = Fx::ONE + percent(d.value);
                m.maxhp = round(Fx::from_num(m.maxhp) * scale).clamp(0, i64::from(i32::MAX)) as i32;
                scale_hp(w, owner, key, scale);
            }
            // `damagestatic += Round(value)` для каждого вида из iarrparam1.
            upg_type::DAMAGE => {
                let v = d.value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                let m = obj_base_mut(w, owner, key);
                for k in e.weapon_kinds {
                    if let Some(k) = kind_from_gc(k) {
                        m.damage_static[k as usize] = m.damage_static[k as usize].saturating_add(v);
                    }
                }
            }
            // `damagepercent += Round(value)` (player.script:1780).
            upg_type::DAMAGEPERC => {
                let v = d.value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                let m = obj_base_mut(w, owner, key);
                for k in e.weapon_kinds {
                    if let Some(k) = kind_from_gc(k) {
                        m.damage_percent[k as usize] =
                            m.damage_percent[k as usize].saturating_add(v);
                    }
                }
            }
            // `protection[kind] += Round(value)` (player.script:1790-1800).
            upg_type::PROTECTION => {
                let v = d.value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                let m = obj_base_mut(w, owner, key);
                for k in e.weapon_kinds {
                    let Some(k) = kind_from_gc(k) else { continue };
                    if let Some(slot) = m.protection.get_mut(k as usize) {
                        *slot = slot.saturating_add(v);
                    }
                }
            }
            // `shield += Round(value)` (player.script:1802-1805).
            upg_type::SHIELD => {
                let v = d.value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                obj_base_mut(w, owner, key).shield =
                    obj_base_mut(w, owner, key).shield.saturating_add(v);
            }
            // `price[j] := Round(price[j]*(1+sarrparam2[12+j]/100))`
            // (player.script:1833-1843): проценты — СВОИ на каждый ресурс и
            // лежат строками в слотах 13..18.
            upg_type::PRICEPERC => {
                // В оригинале цикл начинается с j=1 (player.script:1838).
                // Это еда, слот 13. У .7 меняется только цена дерева.
                let price = if is_boat_discount(d) && !key.0 && d.cid != w.player(owner).nation {
                    let base = base_price(w, key);
                    w.player_mut(owner)
                        .foreign_unit_prices
                        .entry((d.cid, key.1))
                        .or_insert(base)
                } else {
                    &mut obj_base_mut(w, owner, key).price
                };
                // В ядре еда имеет индекс 0, поэтому 20 − 7 − 1 + (j + 1) = 13 + j.
                // У .7 пропускаем пустой слот еды, в слоте 14 для дерева стоит −85.
                // dmscript.global:3,789,792–793, player.script:1838–1841, country.script:3513.
                for (j, slot) in price.iter_mut().enumerate().skip(1) {
                    let pct = e
                        .targets
                        .get(13 + j)
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0);
                    let scale = Fx::ONE + percent(pct);
                    *slot = round(Fx::from_num(*slot) * scale).max(0);
                }
            }
            // `buildtime *= (1+value/(100*100000))` (player.script:1845-1848).
            upg_type::BUILDTIMEPERC => {
                let scale = Fx::ONE + Fx::from_num(d.value) / Fx::from_num(10_000_000);
                obj_base_mut(w, owner, key).buildtime_scale *= scale;
            }
            // `pause *= (1+value/100)` — но ТОЛЬКО у стволов вида
            // `iarrparam1[0]` (player.script:1850-1858). Вид один, нулевой:
            // остальные два слота `iarrparam1` этот тип не читает вовсе.
            upg_type::ATTPAUSEPERC => {
                let Some(k) = kind_from_gc(e.weapon_kinds[0]) else {
                    return;
                };
                let scale = Fx::ONE + percent(d.value);
                obj_base_mut(w, owner, key).attpause_scale[k as usize] *= scale;
            }
            // `radiusmax *= (1+value/100)` у КАЖДОГО включённого ствола
            // (player.script:1860-1867). Множитель у всех один и тот же,
            // поэтому поклассового числа достаточно: у нас
            // [`crate::UnitClass::weapons`] и есть список включённых стволов.
            upg_type::ATTRANGEPERC => {
                let scale = Fx::ONE + percent(d.value);
                obj_base_mut(w, owner, key).attrange_scale *= scale;
            }
            // `dispertion *= (1+value/100)`, тоже все включённые
            // (player.script:1869-1876).
            upg_type::ATTDISPERTIONPERC => {
                let scale = Fx::ONE + percent(d.value);
                obj_base_mut(w, owner, key).dispersion_scale *= scale;
            }
            // `objbase.speed := 1/(objbase.speed*(1+value/100))`
            // (player.script:1932): у оригинала это множитель ИНТЕРВАЛА шага,
            // поэтому «быстрее» = меньше. У нас хранится скорость, значит
            // множитель прямой.
            upg_type::SPEEDPERC => {
                let scale = Fx::ONE + percent(d.value);
                obj_base_mut(w, owner, key).speed_scale *= scale;
            }
            _ => {}
        }
    }
}

/// `hp := hp*(1+value/100)` живым объектам класса (player.script:1737-1744).
fn scale_hp(w: &mut World, owner: u8, key: (bool, u16), scale: Fx) {
    if key.0 {
        for bi in 0..w.buildings.len() {
            let b = &w.buildings[bi];
            if b.owner != owner || b.class != key.1 || !b.alive {
                continue;
            }
            let hp = round(Fx::from_num(w.buildings[bi].hp) * scale);
            w.buildings[bi].hp = hp.clamp(0, i64::from(i32::MAX)) as i32;
            // Множитель меньше единицы может увести hp в ноль — пометка
            // кандидата на смерть (кирпич N-P9).
            crate::combat::mark_hurt_building(w, bi);
        }
        return;
    }
    for ui in 0..w.units.len() {
        let u = &w.units[ui];
        if u.owner != owner || u.class != key.1 || !u.alive {
            continue;
        }
        let hp = round(Fx::from_num(w.units[ui].hp) * scale);
        w.units[ui].hp = hp.clamp(0, i64::from(i32::MAX)) as i32;
        crate::combat::mark_hurt_unit(w, ui);
    }
}

/// `gc_upg_type_healing` (player.script:1878-1895): разовое лечение целей.
///
/// Три детали, каждая из которых по отдельности ломает механику:
///
/// 1. `maxhp` берётся из `objbase` ИГРОКА-владельца (player.script:1887), а не
///    из базового класса — иначе после `aca.18` (`lifeperc 50`) лечение
///    считало бы прибавку от старого потолка;
/// 2. есть ГЕЙТ `hp < maxhp` (player.script:1888) — без него `min(max)`
///    ОТНИМАЕТ здоровье у объекта, поднятого `lifeperc` выше базового
///    потолка (пушка 150 → 100);
/// 3. клип — по тому же `maxhp` игрока (player.script:1891-1892).
fn heal(w: &mut World, owner: u8, d: &UpgradeDef, e: &UpgradeEffect) {
    for (building, class) in targets_of(w, d, e) {
        let max = maxhp_of(w, owner, building, class);
        let add = round(Fx::from_num(max) * percent(d.value)).clamp(0, i64::from(i32::MAX)) as i32;
        if building {
            for bi in 0..w.buildings.len() {
                let b = &mut w.buildings[bi];
                if b.owner != owner || b.class != class || !b.alive || b.hp >= max {
                    continue;
                }
                b.hp = b.hp.saturating_add(add).min(max);
            }
        } else {
            for ui in 0..w.units.len() {
                let u = &mut w.units[ui];
                if u.owner != owner || u.class != class || !u.alive || u.hp >= max {
                    continue;
                }
                u.hp = u.hp.saturating_add(add).min(max);
            }
        }
    }
}

fn add_efficiency(w: &mut World, owner: u8, kind: u8, value: i64) {
    let p = w.player_mut(owner);
    if let Some(slot) = p.res_efficiency.get_mut(kind as usize) {
        *slot = slot.saturating_add(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
    }
}
