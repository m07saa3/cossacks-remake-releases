//! Апгрейды бота — `_ai_MakeUpgrades` (`EAI:2383-2675`), кирпич N-K34.
//!
//! Сокращения ссылок те же, что в спеке `docs/spec/ai-skirmish.md`:
//! `EAI` = `data/scripts/units/global.inc/progresseconomicai.inc`,
//! `AIL` = `data/scripts/lib/ai.script`, `G` = `data/scripts/dmscript.global`.
//!
//! # Два вида апгрейда, две разные цены
//!
//! * **апгрейд нации** (`_ai_TryUpgrade`, `EAI:1436-1461`) — `food140`,
//!   `century`, `armor1`, порох…; sid собирается [`ai_upgrade_sid`], цена
//!   проверяется `_unit_CanApplyUpgradeCostBySID` с БЕЗУСЛОВНОЙ надбавкой
//!   бота `+500` еды и `+25` золота ([`crate::upgrade::can_afford`]);
//! * **уровень юнита** (`_ai_TryUnitUpgrade`, `EAI:1509-1561`) — атака/защита
//!   пикинёра, пушки, мушкетёра; sid собирается [`unit_upgrade_ladder`], цена
//!   считается на месте с УСЛОВНОЙ надбавкой `+1100` еды и `+150` золота
//!   ([`crate::upgrade::can_afford_unit_upgrade`]).
//!
//! Перепутать их нельзя: у первой лестницы имя вида `ausaca.4`, у второй —
//! `ausbar.pikeman.1.3`, и обе собираются из кусков. На такой сборке уже
//! спотыкался N-K33, поэтому на каждую формулу sid здесь есть тест НА ДАННЫЕ
//! (`nation_upgrade_sids_resolve_for_every_nation`,
//! `unit_upgrade_ladders_resolve_on_real_data`).
//!
//! # Чего здесь нет
//!
//! * **ветка советника** (`not bai`): `EAI:2415-2425` и `EAI:2650-2673` —
//!   это подсказки человеку, а не действия ИИ (спека §3.5);
//! * **апгрейды башен** `_ai_ProgressTowersUpgrades` (`EAI:3636-3686`) —
//!   отдельный кирпич N-K54;
//! * **апгрейды шахт** `_ai_ProgressMinesUpgrades` (`EAI:1035-1060`) —
//!   долг N-K33.
//!
//! Разбор и расхождения — `docs/design/nk34-ai-upgrades.md`.

use crate::ai::{bot_flag, Idea};
use crate::ai_eco::{
    nation_is_europe, time_from_start, try_building, Enum, RoleTable, CID_ALG, CID_AUS, CID_DEN,
    CID_ENG, CID_FRA, CID_POL, CID_PRU, CID_RUS, CID_SCO, CID_TUR, CID_UKR,
};
use crate::world::World;
use data::nation::ai_role;

/// Базовые sid апгрейдов нации (`gc_ai_upg_sid_*`, `G:554-598`).
///
/// Это СУФФИКСЫ, а не готовые sid: полный собирает [`ai_upgrade_sid`].
pub(crate) mod upg {
    /// `G:554` — «хлеб +40 %», академия.
    pub const WHEAD1: &str = "aca.1";
    /// `G:555`.
    pub const WHEAD2: &str = "aca.2";
    /// `G:556`.
    pub const WHEAD3: &str = "aca.3";
    /// `G:557` — «поля».
    pub const FEELDS: &str = "aca.4";
    /// `G:558`.
    pub const FISH: &str = "aca.5";
    /// `G:559`.
    pub const FRIGATE: &str = "aca.6";
    /// `G:560`.
    pub const BOATS: &str = "aca.7";
    /// `G:561`.
    pub const WOOD: &str = "aca.8";
    /// `G:562`.
    pub const BRICKS1: &str = "aca.9";
    /// `G:563`.
    pub const BUILDERS: &str = "aca.10";
    /// `G:564`.
    pub const FORT: &str = "aca.11";
    /// `G:565`.
    pub const POWDER10: &str = "aca.12";
    /// `G:566`.
    pub const POWDER15: &str = "aca.13";
    /// `G:567`.
    pub const POWDER20: &str = "aca.14";
    /// `G:568`.
    pub const POWDER30: &str = "aca.15";
    /// `G:569`.
    pub const ART5: &str = "aca.16";
    /// `G:570`.
    pub const ART10: &str = "aca.17";
    /// `G:571`.
    pub const ARTLIFE: &str = "aca.18";
    /// `G:573`.
    pub const ACCURENCY1: &str = "aca.20";
    /// `G:576`.
    pub const STONE100: &str = "aca.23";
    /// `G:577`.
    pub const STONE200: &str = "aca.24";
    /// `G:581`.
    pub const SHIPSPEED: &str = "aca.28";
    /// `G:582`.
    pub const BATTLESHIP: &str = "aca.29";
    /// `G:583`.
    pub const SHIPBUILD: &str = "aca.30";
    /// `G:584`.
    pub const QUICKSHOT1: &str = "aca.31";
    /// `G:585`.
    pub const CHEAPMUSK: &str = "aca.32";
    /// `G:586`.
    pub const QUICKSHOT2: &str = "aca.33";
    /// `G:587`.
    pub const ARMOR1: &str = "aca.34";
    /// `G:588`.
    pub const BAGINET: &str = "aca.35";
    /// `G:589`.
    pub const NEWSTEEL: &str = "aca.36";
    /// `G:590` — жатка, кузница.
    pub const REAPER: &str = "bla.1";
    /// `G:591`.
    pub const BRICKS2: &str = "bla.2";
    /// `G:592`.
    pub const HORSE: &str = "bla.3";
    /// `G:593`.
    pub const INF18: &str = "bla.4";
    /// `G:594`.
    pub const HORSESWORDS: &str = "bla.5";
    /// `G:595`.
    pub const ARMOR2: &str = "bla.6";
    /// `G:596` — «еда +140 %», мельница. Гейт всего найма (`EAI:3170`) и
    /// шахтных строк лестницы (`_ai_BuildMines`, `EAI:354-355`).
    pub const FOOD140: &str = "mil.1";
    /// `G:597`.
    pub const FOOD250: &str = "mil.2";
    /// `G:598` — переход в XVIII век.
    pub const CENTURY: &str = "cen.1";
}

/// `gc_player_difficulty_easy` (`G:782`).
const DIFFICULTY_EASY: i8 = 0;
/// `gc_player_difficulty_normal` (`G:783`).
const DIFFICULTY_NORMAL: i8 = 1;

/// `gc_ai_maxupgradelevel` (`G:461`). Лестница уровней юнита заполняется
/// циклом `for i := 1 to gc_ai_maxupgradelevel-1` (`AIL:260`), то есть
/// уровней максимум СЕМЬ и нумерация с ЕДИНИЦЫ.
const MAX_UPGRADE_LEVEL: usize = 8;

// ---- апгрейды нации (`_ai_TryUpgrade`) ------------------------------------

/// `_ai_TryUpgrade` (`EAI:1436-1461`), ветка бота: апгрейд ещё не в работе и
/// не сделан, доступ разрешён, цена по карману (с надбавкой бота +500 еды и
/// +25 золота, [`crate::upgrade::can_afford`]) — тогда `_unit_MakeUpgrade` по
/// зданиям бота.
pub(crate) fn try_upgrade(w: &mut World, bot: u8, suffix: &str) {
    let cid = w.player(bot).nation;
    // sid апгрейда — имя нации + суффикс ([`ai_upgrade_sid`]).
    let sid = ai_upgrade_sid(cid, suffix);
    let Some(def) = crate::upgrade::def_index(&w.upgrade_defs, cid, &sid) else {
        return;
    };
    // `_ai_IsUpgradeInProgressOrDone` (`EAI:1441`).
    if w.player(bot).in_progress.contains(&sid) || upgrade_done(w, bot, suffix) {
        return;
    }
    if !crate::upgrade::access(w, bot, def).is_ok() {
        return;
    }
    if !crate::upgrade::can_afford(w, bot, def) {
        return;
    }
    // `_ai_SelectBuildingsWithId` отбирает здания-панель этого апгрейда; у нас
    // тот же отбор делает сам [`crate::upgrade::make`] (`building_accepts`).
    let list = crate::ai::bot_buildings(w, bot);
    crate::upgrade::make(w, &list, def);
}

/// `_ai_UpgradeIsDoneById` (`EAI:344-348`) по СУФФИКСУ апгрейда.
pub(crate) fn upgrade_done(w: &World, bot: u8, suffix: &str) -> bool {
    upgrade_done_cid(w, bot, w.player(bot).nation, suffix)
}

/// То же с ЯВНОЙ нацией: у оригинала третий аргумент `cid` берётся от
/// объекта, а не от игрока (`EAI:3660` передаёт `TObj(pobj).cid`). Совпадают
/// они всегда, кроме захваченного здания чужой нации.
pub(crate) fn upgrade_done_cid(w: &World, bot: u8, cid: u8, suffix: &str) -> bool {
    let sid = ai_upgrade_sid(cid, suffix);
    w.player(bot).done.contains(&sid)
}

/// `_ai_GetUpgradeSID` (`AIL:329-337`): `sid := nationname + baseid`, где имя
/// нации берётся ОБЩЕЕ (`_ai_GetCommonNationName(cid, ..., isCommon = true)`)
/// РОВНО для двух базовых sid — `mil.1` и `mil.2` (`AIL:332-333`), а всем
/// остальным достаётся собственный sid нации.
///
/// Отсюда `eurmil.1` / `rusmil.1` / `turmil.1` — голого `mil.1` в данных нет
/// вовсе, — но при этом `ausaca.4`, `auscen.1`, `ausbla.3`: «общего» `euraca.4`
/// не существует ни у одной нации. Ветка `century` в списке общих ЗАКОММЕНЧЕНА
/// (`AIL:332`), и это видно по данным: у Австрии лежит `auscen.1`.
///
/// `_ai_GetCommonNationName(..., isCommon = true)` (`AIL:156-162`) — это
/// `rus`/`tur`/`eur` из `country.script:2646-2652` ПЛЮС отдельная ветка
/// `mis -> "mis"`, которой в общем имени построек нет. Наёмничьей нации
/// (`cid_mis = 12`) мельницы не положено и `mismil.1` в данных не существует,
/// так что ветка холостая, — но воспроизводим её буквально, чтобы sid собирался
/// той же формулой, что в оригинале.
pub(crate) fn ai_upgrade_sid(cid: u8, suffix: &str) -> String {
    let common = suffix == upg::FOOD140 || suffix == upg::FOOD250;
    let name = if !common {
        // `_country_GetSIDByID` (`AIL:126`). Нация вне ростера в партию не
        // попадает; на всякий случай общее имя как раньше.
        data::nation::sid_by_cid(cid).unwrap_or_else(|| data::nation::common_name(cid))
    } else if cid == data::nation::COUNTRY_IND_MIS {
        "mis"
    } else {
        data::nation::common_name(cid)
    };
    format!("{name}{suffix}")
}

// ---- уровни юнитов (`_ai_TryUnitUpgrade`) ---------------------------------

/// Здание-панель уровней юнита (`_ai_FillUnitUpgradeList`, `AIL:300-325`).
///
/// Роли `gc_ai_unit_uniq_cav18` (`AIL:315`) у нас в [`ai_role`] нет: значение
/// 47 в таблице `data::nation::ai_role::ALL` не занято, а `_ai_MakeUpgrades`
/// этой роли не касается — уровни ей качает только советник (`EAI:2663`).
fn unit_upgrade_place(cid: u8, role: u8) -> Option<&'static str> {
    Some(match role {
        // `AIL:300-303`, `AIL:312`.
        ai_role::OFFICER17
        | ai_role::DRUMMER17
        | ai_role::INFANTRY17
        | ai_role::MUSK17
        | ai_role::UNIQ_INF17 => "bar",
        // `AIL:304-305`, `AIL:310`, `AIL:314-317`.
        ai_role::REITAR
        | ai_role::CUIRASSIER
        | ai_role::DRAGUN18
        | ai_role::UNIQ_CAV17
        | ai_role::HUSSAR
        | ai_role::DRAGOON17 => "sta",
        // `AIL:306-307`, `AIL:313`, `AIL:325`.
        ai_role::GRENADIER | ai_role::MUSK18 | ai_role::UNIQ_INF18 | ai_role::PIKEMAN18 => "ba2",
        // `AIL:308-309`.
        ai_role::CANNON | ai_role::HOWITZER => "art",
        // `AIL:321-324`: у Шотландии лучник качается в казарме XVIII.
        ai_role::ARCHER => {
            if cid == CID_SCO {
                "ba2"
            } else {
                "bar"
            }
        }
        _ => return None,
    })
}

/// `TAiUnitUpgrade.attackupgradeid`/`defenceupgradeid`
/// (`classes.script:2290-2291`) — массив на `gc_ai_maxupgradelevel` ячеек и
/// счётчик заполненных.
///
/// **Ячейки вне `1..=count` — пусто, и это НАМЕРЕННО.** Массив в оригинале
/// нулевой, заполняется он с ЕДИНИЦЫ (`AIL:260`), а индекс 0 в
/// `gCountry[cid].upgrade[]` занят апгрейдом-пустышкой: самым первым вызовом
/// `_country_Init` заводит `_country_AddUpgrade(country, 'null', 0, …none…)`
/// с комментарием `// NULL ID (empty)` (`country.script:3430-3431`) — раньше,
/// чем `century18` (`country.script:3438`) и чем уровни юнитов
/// (`_country_InitUnitsUpgrades`, вызов `country.script:3975`). Пустышка и
/// есть сентинел «не найдено»: `_country_GetUpgradeIndexByUpgradeID` при
/// неудачном поиске возвращает `0` (`country.script:378`), на что и опирается
/// гейт `if (upgid>0)` в `AIL:264`.
///
/// Поэтому чтение такой ячейки в оригинале холостое: `sid = 'null'`, цена вся
/// нулевая, `_ai_GetBuildingIdByBaseSID` (`EAI:1062-1077`) берёт
/// `SubStr(sid, 4, 3)`, ни одна ветка `case` не срабатывает, и
/// `_ai_SelectBuildingsWithId` (`EAI:615-632`) отдаёт пустой список —
/// `_unit_MakeUpgrade` не вызывается вовсе (`EAI:1489`). У нас пустая ячейка
/// = `None`, поведение тождественно.
struct UnitLadder {
    ids: [Option<u16>; MAX_UPGRADE_LEVEL],
    /// `attackupgrade`/`defenceupgrade`.
    count: i32,
}

/// Лестница уровней юнита (`_ai_FillUnitUpgradeListAddItem`, `AIL:247-292`):
/// `sid := csid + place + '.' + usid + '.' + node + '.' + level`, уровни
/// подряд с 1, обрыв на первом ненайденном.
///
/// `node`: 1 — атака (`AIL:260-274`), 2 — защита (`AIL:276-290`).
fn unit_upgrade_ladder(w: &World, cid: u8, roles: &RoleTable, role: u8, node: u8) -> UnitLadder {
    let mut lad = UnitLadder {
        ids: [None; MAX_UPGRADE_LEVEL],
        count: 0,
    };
    // `aiunit[cid][airole] = -1` — члена с такой ролью у нации нет, лестница
    // не заполняется вовсе (`AIL:249-250`).
    let (Some(place), Some(class)) = (unit_upgrade_place(cid, role), roles.unit_of(role)) else {
        return lad;
    };
    let Some(csid) = data::nation::sid_by_cid(cid) else {
        return lad;
    };
    let usid = w.classes[class as usize].sid.clone();
    for level in 1..MAX_UPGRADE_LEVEL {
        let sid = format!("{csid}{place}.{usid}.{node}.{level}");
        // У оригинала гейт `upgid > 0` (`AIL:264`), а не `<> -1`: нулевой
        // индекс — это апгрейд-пустышка `'null'` (`country.script:3431`), то
        // есть «не найдено». У нас «не найдено» — это `None`.
        match crate::upgrade::def_index(&w.upgrade_defs, cid, &sid) {
            Some(def) => {
                lad.ids[level] = Some(def);
                lad.count += 1;
            }
            None => break,
        }
    }
    lad
}

/// `_ai_GetUnitCurrentUpgLevel` (`AIL:2081-2104`): высший СДЕЛАННЫЙ уровень
/// (в работе не считается), 0 — ни одного.
///
/// Цикл идёт `for i := attackupgrade downto 0`, то есть нулевую ячейку тоже
/// смотрит, но там пустышка `'null'` — сделанной она не бывает, и ответ
/// остаётся `Result := 0` (`AIL:2084`), «ни одного уровня».
pub(crate) fn unit_current_upg_level(
    w: &World,
    bot: u8,
    roles: &RoleTable,
    role: u8,
    node: u8,
) -> i32 {
    let cid = w.player(bot).nation;
    let lad = unit_upgrade_ladder(w, cid, roles, role, node);
    for i in (0..=lad.count as usize).rev() {
        let Some(def) = lad.ids[i] else { continue };
        if w.player(bot)
            .done
            .contains(&w.upgrade_defs[def as usize].sid)
        {
            return i as i32;
        }
    }
    0
}

/// `_ai_TryUnitUpgrade` (`EAI:1509-1561`): найти высший уже взятый уровень и
/// заказать следующий, если он ниже `maxlevel`.
///
/// Три особенности оригинала, воспроизведённые буквально:
///
/// 1. `maxlevel > 0` — гейт на входе (`EAI:1512`), поэтому `Min(maxLevelAtt, 2)`
///    на «Лёгком» (`maxLevelAtt = 1`) даёт уровень 1, а не молчаливый ноль;
/// 2. поиск текущего уровня идёт `for i := attackupgrade-1 downto 0`
///    (`EAI:1521`, `EAI:1540`), то есть ВЕРХНИЙ уровень лестницы текущим не
///    считается никогда; на наблюдаемое это не влияет — заказ этого уровня
///    гасит `_ai_IsUpgradeInProgressOrDone`;
/// 3. **потолок берётся из АТАКУЮЩЕЙ лестницы даже для защитной** (`EAI:1549`
///    читает `attackupgrade` в ветке `node = 2`). У мушкетёра XVII атака имеет
///    3 уровня, а защита 6 (`ausbar.musketeeraus.*`), так что баг реален; в
///    `_ai_MakeUpgrades` он невидим, потому что защиту мушкетёра просят с
///    `maxlevel = 3` (`EAI:2615`).
///
/// Следствие пункта 3 у роли с ПУСТОЙ лестницей (`count = 0`): проверка
/// `-1 < 0` всё равно проходит, и заказывается ячейка №1. У оригинала там
/// пустышка `'null'` (`country.script:3431`), и заказ уходит вхолостую —
/// подробности в [`UnitLadder`]. Случай не абстрактный: `gc_ai_unit_archer` у
/// всех наций, кроме Алжира и Турции, указывает на дипломатического лучника
/// (`country.script:2789-2791`), уровней у которого нет вовсе, а `EAI:2628`
/// эту ветку зовёт.
fn try_unit_upgrade(w: &mut World, bot: u8, roles: &RoleTable, role: u8, node: u8, maxlevel: i32) {
    // `if (bai or bprocesshuman) and (maxlevel>0)` (`EAI:1512`).
    if maxlevel <= 0 {
        return;
    }
    let cid = w.player(bot).nation;
    // Пункт 3 шапки: потолок — длина ВСЕГДА атакующей лестницы.
    let attack = unit_upgrade_ladder(w, cid, roles, role, 1);
    let bound = attack.count;
    let lad = if node == 1 {
        attack
    } else {
        unit_upgrade_ladder(w, cid, roles, role, node)
    };
    let mut current: i32 = -1;
    for i in (0..lad.count as usize).rev() {
        let Some(def) = lad.ids[i] else { continue };
        if in_progress_or_done(w, bot, def) {
            current = i as i32;
            break;
        }
    }
    if current >= bound || current >= maxlevel {
        return;
    }
    // `if (currentlevel=-1) then currentlevel := 1 else currentlevel+1`
    // (`EAI:1532`, `EAI:1552`) — нумерация уровней с единицы.
    let next = if current == -1 { 1 } else { current + 1 } as usize;
    let Some(def) = lad.ids.get(next).copied().flatten() else {
        return;
    };
    try_unit_upgrade_ex(w, bot, def);
}

/// `_ai_TryUnitUpgradeEx` (`EAI:1463-1507`), ветка бота.
fn try_unit_upgrade_ex(w: &mut World, bot: u8, def: u16) {
    if in_progress_or_done(w, bot, def) {
        return;
    }
    if !crate::upgrade::access(w, bot, def).is_ok() {
        return;
    }
    if !crate::upgrade::can_afford_unit_upgrade(w, bot, def) {
        return;
    }
    let list = crate::ai::bot_buildings(w, bot);
    crate::upgrade::make(w, &list, def);
}

/// `_ai_IsUpgradeInProgressOrDone` (`EAI:1429-1434`).
fn in_progress_or_done(w: &World, bot: u8, def: u16) -> bool {
    let sid = &w.upgrade_defs[def as usize].sid;
    let p = w.player(bot);
    p.done.contains(sid) || p.in_progress.contains(sid)
}

// ---- «характер» решает, кем воевать (`EAI:358-397`) -----------------------

/// `_ai_GetInf17Unit` (`EAI:358-366`).
///
/// Единственная роль, зависящая от `bIsWaterMap`: у Алжира уникальная пехота
/// берётся и по флагу, и просто на водной карте, у Австрии с Турцией —
/// наоборот, только на НЕводной.
pub(crate) fn inf17_unit(cid: u8, flags: u16, water: bool) -> u8 {
    let uniq = flags & (1 << bot_flag::UNIQ_INF17) != 0;
    // `EAI:361-365` — две ветки `if/else`, обе с одним и тем же результатом:
    // Алжир по «флагу ИЛИ воде», Австрия с Турцией по «флагу И НЕ воде».
    let take_uniq = (cid == CID_ALG && (uniq || water))
        || ((cid == CID_AUS || cid == CID_TUR) && uniq && !water);
    if take_uniq {
        ai_role::UNIQ_INF17
    } else {
        ai_role::INFANTRY17
    }
}

/// `_ai_GetCav17Unit` (`EAI:368-375`). Порядок веток важен: уникальная конница
/// перекрывает драгун, а не наоборот.
pub(crate) fn cav17_unit(cid: u8, flags: u16) -> u8 {
    let mut r = ai_role::REITAR;
    if nation_is_europe(cid) && flags & (1 << bot_flag::DRAG_CAV17) != 0 {
        r = ai_role::DRAGOON17;
    }
    if matches!(cid, CID_UKR | CID_AUS | CID_POL | CID_RUS | CID_TUR)
        && flags & (1 << bot_flag::UNIQ_CAV17) != 0
    {
        r = ai_role::UNIQ_CAV17;
    }
    r
}

/// `_ai_GetInf18Unit` (`EAI:377-386`). Пруссия последней строкой возвращается
/// к мушкетёру, чем бы ни выпал «характер».
pub(crate) fn inf18_unit(cid: u8, flags: u16) -> u8 {
    let mut r = ai_role::MUSK18;
    if flags & (1 << bot_flag::GRENADIER) != 0 {
        r = ai_role::GRENADIER;
    }
    if matches!(cid, CID_AUS | CID_FRA | CID_ENG | CID_SCO)
        && flags & (1 << bot_flag::UNIQ_INF18) != 0
    {
        r = ai_role::UNIQ_INF18;
    }
    if cid == CID_PRU {
        r = ai_role::MUSK18;
    }
    r
}

/// `_ai_GetCav18Unit` (`EAI:388-397`). Гусар перекрывает кирасира; Пруссия —
/// всегда гусар; Польша при рейтарах XVII и «конном» характере остаётся на
/// рейтарах и в XVIII веке.
pub(crate) fn cav18_unit(cid: u8, flags: u16) -> u8 {
    let hussar = flags & (1 << bot_flag::HUSSAR) != 0;
    let cuirassiers = flags & (1 << bot_flag::CUIRASSIERS) != 0;
    let mut r = ai_role::DRAGUN18;
    if cuirassiers {
        r = ai_role::CUIRASSIER;
    }
    if hussar {
        r = ai_role::HUSSAR;
    }
    if cid == CID_PRU {
        r = ai_role::HUSSAR;
    }
    if cid == CID_POL && cav17_unit(cid, flags) == ai_role::REITAR && (hussar || cuirassiers) {
        r = ai_role::REITAR;
    }
    r
}

// ---- вспомогательное ------------------------------------------------------

/// `_ai_DoArmor` (`EAI:318-321`): броню качают все, кроме Украины, Турции,
/// Алжира, Шотландии и Польши (Польша — в XVIII веке, `EAI:2484`).
fn do_armor(cid: u8) -> bool {
    !matches!(cid, CID_UKR | CID_TUR | CID_ALG | CID_SCO | CID_POL)
}

/// `maxLevelAtt`/`maxLevelDef` по сложности (`EAI:2396-2407`): «Лёгкий» 1/2,
/// «Нормальный» 2/3, выше — 7/7.
pub(crate) fn max_levels(difficulty: i8) -> (i32, i32) {
    match difficulty {
        DIFFICULTY_EASY => (1, 2),
        DIFFICULTY_NORMAL => (2, 3),
        _ => (7, 7),
    }
}

/// `_ai_GetCountProduced` (`EAI:399-406`): `stat.produced[cid][unitid]`, ноль
/// при `aiunit = -1`.
fn produced(w: &World, bot: u8, roles: &RoleTable, role: u8) -> i32 {
    match roles.unit_of(role) {
        Some(class) => w.player(bot).stat().produced_unit(class) as i32,
        None => 0,
    }
}

/// `_ai_TestPowderUpgradeCondition` (`EAI:413-438`).
///
/// Присваивания идут КАСКАДОМ, без `else`: последняя сработавшая ветка
/// побеждает, поэтому Пруссия и Дания (`EAI:435-436`) затирают всё
/// предыдущее, а европейская ветка целиком перекрывает украинскую и турецкую
/// (пересечься они не могут — `_ai_NationIsEurope` их исключает).
fn test_powder_condition(w: &World, bot: u8, roles: &RoleTable, st: &Enum, flags: u16) -> bool {
    let cid = w.player(bot).nation;
    let lvl = |role: u8| unit_current_upg_level(w, bot, roles, role, 1);
    let mut r = false;
    if cid == CID_UKR {
        r = lvl(ai_role::MUSK17) >= 5;
    }
    if cid == CID_TUR || cid == CID_SCO {
        r = lvl(ai_role::MUSK17) >= 3 && st.count(ai_role::MUSK17) >= 50;
    }
    if nation_is_europe(cid) && upgrade_done(w, bot, upg::CENTURY) {
        let inf18 = inf18_unit(cid, flags);
        let cav18 = cav18_unit(cid, flags);
        let uniq = inf18 == ai_role::UNIQ_INF18;
        let dragun = cav18 == ai_role::DRAGUN18;
        if uniq && dragun {
            r = lvl(ai_role::UNIQ_INF18) >= 6 && lvl(ai_role::DRAGUN18) >= 6;
        }
        if !uniq && dragun {
            r = lvl(ai_role::DRAGUN18) >= 6;
        }
        if uniq && !dragun {
            r = lvl(ai_role::UNIQ_INF18) >= 6;
        }
        if !uniq && !dragun {
            r = st.count(ai_role::BA18) >= 3;
        }
        if cid == CID_PRU || cid == CID_DEN {
            r = st.count(ai_role::BA18) >= 2;
        }
    }
    r
}

// ---- сам заход ------------------------------------------------------------

/// `_ai_MakeUpgrades` (`EAI:2383-2675`), ветка бота.
///
/// Зовётся из `_ai_MainConstructionIdeasScript` (`EAI:3168`) сразу после
/// `_ai_BuildHouses` и до найма, поэтому заказы зданий XVIII века
/// (`EAI:2553-2565`) попадают в ТУ ЖЕ очередь идей, что и лестница застройки.
///
/// Унарного `not` перед числом (спека §3.6) в теле процедуры нет ни одного:
/// все `not` здесь булевы (`not bai`, `_ai_NationIsEurope`). Единственное
/// место ловушки в этом кирпиче — проверка цены уровня юнита
/// (`EAI:1480-1485`), см. [`crate::upgrade::can_afford_unit_upgrade`].
pub(crate) fn make_upgrades(
    w: &mut World,
    bot: u8,
    roles: &RoleTable,
    st: &Enum,
    ideas: &mut Vec<Idea>,
) {
    let cid = w.player(bot).nation;
    let opts = w.map_options();
    let millions = opts.millions();
    let water = opts.water_map();
    let difficulty = w.player(bot).difficulty();
    let flags = w.player(bot).ai().flags;
    // `EAI:2386-2387`: на «Миллионах» первым делом дешёвая стройка.
    if millions {
        try_upgrade(w, bot, upg::BUILDERS);
    }
    // `EAI:2389` — БЕЗУСЛОВНО первым: на `food140` висит гейт всего найма
    // (`EAI:3170`) и шахтных строк лестницы (`EAI:355`).
    try_upgrade(w, bot, upg::FOOD140);
    // `EAI:2391-2392`.
    if st.count(ai_role::BA17) >= 1 && upgrade_done(w, bot, upg::FOOD140) {
        try_upgrade(w, bot, upg::REAPER);
    }
    // `EAI:2394` — «пикинёр» бота: обычная пехота XVII или уникальная.
    let pikeman = inf17_unit(cid, flags, water);
    let (max_att, max_def) = max_levels(difficulty);

    // `EAI:2410` — вся ресурсная лестница под академией.
    if st.count(ai_role::ACADEMI) > 0 {
        // `EAI:2412`.
        try_upgrade(w, bot, upg::WHEAD1);
        // `EAI:2413` `if not bai` — ветка советника; бот идёт в `else`
        // (`EAI:2428-2448`).
        let att = unit_current_upg_level(w, bot, roles, pikeman, 1);
        let def = unit_current_upg_level(w, bot, roles, pikeman, 2);
        // `EAI:2429`: `(A and B) or (cid=cid_ukr)` — `and` связывает крепче
        // `or`. Обе половины сравниваются с `Min(3, maxLevelAtt)`: защита
        // тоже с АТАКУЮЩИМ потолком, это не описка переноса.
        if (att >= max_att.min(3) && def >= max_att.min(3)) || cid == CID_UKR {
            try_upgrade(w, bot, upg::FEELDS);
            try_upgrade(w, bot, upg::WOOD);
            try_upgrade(w, bot, upg::HORSE);
        }
        if upgrade_done(w, bot, upg::HORSE) {
            // `EAI:2437-2438`.
            if difficulty > DIFFICULTY_EASY {
                try_upgrade(w, bot, upg::HORSESWORDS);
            }
            // `EAI:2439-2443`.
            if st.count(ai_role::BA17) >= 2 {
                try_upgrade(w, bot, upg::STONE200);
                try_upgrade(w, bot, upg::STONE100);
            }
        } else if nation_is_europe(cid) && st.count(ai_role::BA17) >= 2 {
            // `EAI:2446-2447`.
            try_upgrade(w, bot, upg::STONE100);
        }

        // `EAI:2450`: `bai and ((diff>easy and (horse and ukr)) or (cid<>ukr))`.
        // Скобок вокруг `or` нет, `and` крепче — значит НЕ-Украина проходит
        // сюда на любой сложности, а Украина ждёт коней и сложность выше
        // «Лёгкой».
        if (difficulty > DIFFICULTY_EASY && upgrade_done(w, bot, upg::HORSE) && cid == CID_UKR)
            || cid != CID_UKR
        {
            if difficulty > DIFFICULTY_NORMAL {
                try_upgrade(w, bot, upg::BRICKS1); // `EAI:2452-2453`
            }
            try_upgrade(w, bot, upg::BRICKS2); // `EAI:2454`
        }

        // `EAI:2457-2461`: третий хлеб — только следом за вторым и только
        // Европе с Украиной.
        if upgrade_done(w, bot, upg::WHEAD2) && (nation_is_europe(cid) || cid == CID_UKR) {
            try_upgrade(w, bot, upg::WHEAD3);
        } else {
            try_upgrade(w, bot, upg::WHEAD2);
        }
        // `EAI:2462-2468`: Турции и Алжиру второй хлеб пробуется ЕЩЁ РАЗ (в
        // ветке выше они попали в `else` и уже его просили — повтор холостой),
        // а третий открывает дипцентр при трёх ратушах.
        if cid == CID_TUR || cid == CID_ALG {
            try_upgrade(w, bot, upg::WHEAD2);
            if st.count(ai_role::DIPCENTER) > 0 && st.count(ai_role::CENTER) >= 3 {
                try_upgrade(w, bot, upg::WHEAD3);
            }
        }

        // `EAI:2473-2474`.
        if difficulty > DIFFICULTY_EASY && cid != CID_UKR {
            try_upgrade(w, bot, upg::FORT);
        }
        // `EAI:2476-2477`.
        let musk18_att = unit_current_upg_level(w, bot, roles, ai_role::MUSK18, 1);
        let gren_att = unit_current_upg_level(w, bot, roles, ai_role::GRENADIER, 1);
        if (musk18_att >= 6 || gren_att >= 6) && st.count(ai_role::BA18) > 4 {
            try_upgrade(w, bot, upg::NEWSTEEL);
        }
        // `EAI:2479-2485`.
        if difficulty > DIFFICULTY_EASY && upgrade_done(w, bot, upg::HORSE) && do_armor(cid) {
            try_upgrade(w, bot, upg::ARMOR1);
        }
        if difficulty > DIFFICULTY_EASY && cid == CID_POL && st.count(ai_role::BA18) >= 1 {
            try_upgrade(w, bot, upg::ARMOR1);
        }
        // `EAI:2488-2500`: артиллерийские апгрейды академии от пяти стволов.
        if difficulty > DIFFICULTY_EASY
            && st.count(ai_role::CANNON) + st.count(ai_role::HOWITZER) >= 5
        {
            try_upgrade(w, bot, upg::ACCURENCY1);
            try_upgrade(w, bot, upg::ARTLIFE);
            if upgrade_done(w, bot, upg::CENTURY)
                || cid == CID_UKR
                || cid == CID_TUR
                || cid == CID_ALG
            {
                // `EAI:2496-2498`: `art5` только ПОСЛЕ `art10`.
                if upgrade_done(w, bot, upg::ART10) {
                    try_upgrade(w, bot, upg::ART5);
                } else {
                    try_upgrade(w, bot, upg::ART10);
                }
            }
        }
    }

    // `EAI:2503-2518`: защита пушек и гаубиц до 2-го уровня. Ветки «не
    // Украина» и «Украина» (`EAI:2507`, `EAI:2513`) отличаются у оригинала
    // только повтором проверки коней, уже сделанной строкой выше, — значит
    // условие одно: артдепо есть.
    if upgrade_done(w, bot, upg::HORSE)
        && (upgrade_done(w, bot, upg::STONE200) || upgrade_done(w, bot, upg::STONE100))
        && st.count(ai_role::ARTDEPO) > 0
    {
        try_unit_upgrade(w, bot, roles, ai_role::HOWITZER, 2, 2);
        try_unit_upgrade(w, bot, roles, ai_role::CANNON, 2, 2);
    }

    // `EAI:2538-2539`.
    if cid == CID_UKR || cid == CID_SCO {
        try_upgrade(w, bot, upg::FOOD250);
    }
    // `EAI:2542-2543`: второй заход на `fort` — уже БЕЗ гейта сложности и
    // нации, то есть на «Лёгком» и за Украину крепость всё равно берётся.
    try_upgrade(w, bot, upg::FORT);

    // `EAI:2546-2575`: XVIII век. Шотландия входит сюда БЕЗ `century` — века
    // у неё нет вовсе (`scocen.1` в данных отсутствует).
    let centercount = st.count(ai_role::CENTER);
    if (upgrade_done(w, bot, upg::CENTURY) || cid == CID_SCO) && centercount >= 2 {
        try_upgrade(w, bot, upg::FOOD250);
        try_upgrade(w, bot, upg::CHEAPMUSK);
        // `EAI:2551-2566`: «fix for millions res» — после 25-й минуты цель
        // одна и та же для всех, до неё Шотландия строит меньше казарм.
        let (ba18, stable) = if time_from_start(w, bot) > 25 {
            (10, 10)
        } else if cid == CID_SCO {
            (4, 7)
        } else {
            (5, 7)
        };
        try_building(w, bot, roles, st, ideas, ai_role::BA18, ba18);
        try_building(w, bot, roles, st, ideas, ai_role::STABLE, stable);
        try_upgrade(w, bot, upg::BUILDERS); // `EAI:2567`
        if st.count(ai_role::BA18) > 2 {
            try_upgrade(w, bot, upg::ARMOR2); // `EAI:2571`
            try_upgrade(w, bot, upg::BAGINET); // `EAI:2572`
        }
        try_upgrade(w, bot, upg::INF18); // `EAI:2574`
    }
    // `EAI:2576-2577`: сам переход в XVIII век — при двух ратушах.
    if st.count(ai_role::CENTER) >= 2 {
        try_upgrade(w, bot, upg::CENTURY);
    }

    // `EAI:2579-2588`: порох берётся СВЕРХУ ВНИЗ по уже сделанным ступеням,
    // а `powder30` пробуется каждый раз — это и есть первая ступень.
    if test_powder_condition(w, bot, roles, st, flags) {
        if upgrade_done(w, bot, upg::POWDER15) {
            try_upgrade(w, bot, upg::POWDER10);
        }
        if upgrade_done(w, bot, upg::POWDER20) {
            try_upgrade(w, bot, upg::POWDER15);
        }
        if upgrade_done(w, bot, upg::POWDER30) {
            try_upgrade(w, bot, upg::POWDER20);
        }
        try_upgrade(w, bot, upg::POWDER30);
    }

    // `EAI:2591-2595`: первые два уровня пикинёра — от 10 ПРОИЗВЕДЁННЫХ.
    if st.count(ai_role::BA17) >= 1 && produced(w, bot, roles, pikeman) > 10 {
        try_unit_upgrade(w, bot, roles, pikeman, 1, max_att.min(2));
        try_unit_upgrade(w, bot, roles, pikeman, 2, max_def.min(2));
    }
    // `EAI:2596-2611`: дальше — от 40 ЖИВЫХ пикинёров (Турция и Алжир от 20),
    // и потолок зависит от того, есть ли офицеры.
    let testcount = if cid == CID_ALG || cid == CID_TUR {
        20
    } else {
        40
    };
    if st.count(pikeman) >= testcount && cid != CID_UKR {
        if produced(w, bot, roles, ai_role::OFFICER17) > 1 {
            try_unit_upgrade(w, bot, roles, pikeman, 1, max_att);
            try_unit_upgrade(w, bot, roles, pikeman, 2, max_def);
        } else {
            try_unit_upgrade(w, bot, roles, pikeman, 1, max_att.min(3));
            try_unit_upgrade(w, bot, roles, pikeman, 2, max_def.min(3));
        }
    }
    // `EAI:2612-2616`: мушкетёр XVII — от 20 живых, а на «Миллионах» сразу.
    // Потолки 4 и 3 ЗАШИТЫ и сложности не слушают.
    if (st.count(ai_role::MUSK17) > 20 && cid != CID_UKR) || millions {
        try_unit_upgrade(w, bot, roles, ai_role::MUSK17, 1, 4);
        try_unit_upgrade(w, bot, roles, ai_role::MUSK17, 2, 3);
    }
    // `EAI:2618-2623`: скорострельность — от 20 ПРОИЗВЕДЁННЫХ стрелков любого
    // из четырёх видов.
    if produced(w, bot, roles, ai_role::MUSK17) > 20
        || produced(w, bot, roles, ai_role::MUSK18) > 20
        || produced(w, bot, roles, ai_role::DRAGOON17) > 20
        || produced(w, bot, roles, ai_role::DRAGUN18) > 20
    {
        try_upgrade(w, bot, upg::QUICKSHOT1);
        try_upgrade(w, bot, upg::QUICKSHOT2);
    }
    // `EAI:2625-2630`: лучник качается только после пикинёра и только атаку
    // («защита слишком дорогая», комментарий `EAI:2629`).
    if produced(w, bot, roles, ai_role::ARCHER) > 35 {
        let att = unit_current_upg_level(w, bot, roles, pikeman, 1);
        let def = unit_current_upg_level(w, bot, roles, pikeman, 2);
        if att >= max_att.min(3) && def >= max_att.min(3) {
            try_unit_upgrade(w, bot, roles, ai_role::ARCHER, 1, max_att);
        }
    }
    // `EAI:2632-2649`: порт. Два одинаковых `if` подряд — так в оригинале.
    if st.count(ai_role::PORT) >= 1 {
        try_upgrade(w, bot, upg::SHIPBUILD);
        if st.count(ai_role::ARTDEPO) >= 4 {
            try_upgrade(w, bot, upg::SHIPSPEED);
        }
        if st.count(ai_role::ARTDEPO) >= 3 {
            try_upgrade(w, bot, upg::FRIGATE);
            try_upgrade(w, bot, upg::BATTLESHIP);
        }
    }
    if st.count(ai_role::PORT) >= 1 {
        try_upgrade(w, bot, upg::BOATS);
        if produced(w, bot, roles, ai_role::BOAT) > 20 {
            try_upgrade(w, bot, upg::FISH);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_eco::{enumerate, role_table};
    use crate::building::{BuildingClass, Footprint};
    use crate::class::NUM_RESOURCES;
    use crate::fx::{Fx, V2};
    use crate::map::Map;
    use crate::world::World;

    /// Все базовые sid, которые просит `_ai_MakeUpgrades`.
    const ALL_SUFFIXES: [&str; 39] = [
        upg::WHEAD1,
        upg::WHEAD2,
        upg::WHEAD3,
        upg::FEELDS,
        upg::FISH,
        upg::FRIGATE,
        upg::BOATS,
        upg::WOOD,
        upg::BRICKS1,
        upg::BUILDERS,
        upg::FORT,
        upg::POWDER10,
        upg::POWDER15,
        upg::POWDER20,
        upg::POWDER30,
        upg::ART5,
        upg::ART10,
        upg::ARTLIFE,
        upg::ACCURENCY1,
        upg::STONE100,
        upg::STONE200,
        upg::SHIPSPEED,
        upg::BATTLESHIP,
        upg::SHIPBUILD,
        upg::QUICKSHOT1,
        upg::CHEAPMUSK,
        upg::QUICKSHOT2,
        upg::ARMOR1,
        upg::BAGINET,
        upg::NEWSTEEL,
        upg::REAPER,
        upg::BRICKS2,
        upg::HORSE,
        upg::INF18,
        upg::HORSESWORDS,
        upg::ARMOR2,
        upg::FOOD140,
        upg::FOOD250,
        upg::CENTURY,
    ];

    /// **Тест на ДАННЫЕ.** `_ai_GetUpgradeSID` (`AIL:329-337`) собирает sid из
    /// имени нации и базового sid, и общее имя (`eur`/`rus`/`tur`) положено
    /// РОВНО двум базовым — `mil.1` и `mil.2`. Ошибись формулой — и апгрейд не
    /// найдётся ни разу за партию, молча (ровно так провалился N-K33).
    ///
    /// Здесь пиньнуется полная картина по РЕАЛЬНОМУ реестру: у 19 наций
    /// резолвятся ВСЕ 39 базовых sid, а у четырёх без XVIII века набор
    /// отсутствующих известен поимённо.
    #[test]
    fn nation_upgrade_sids_resolve_for_every_nation() {
        let defs = crate::classgen::build_upgrades(&[], &[]);
        // Нация → базовые sid, которых у неё в данных нет.
        let known_gaps: [(&str, &[&str]); 4] = [
            (
                "ukr",
                &[
                    "aca.6", "aca.11", "aca.29", "aca.32", "aca.34", "aca.35", "aca.36", "bla.4",
                    "bla.6", "cen.1",
                ],
            ),
            (
                "tur",
                &["aca.32", "aca.35", "aca.36", "bla.4", "mil.2", "cen.1"],
            ),
            (
                "alg",
                &[
                    "aca.12", "aca.13", "aca.14", "aca.15", "aca.31", "aca.32", "aca.33", "aca.34",
                    "aca.35", "aca.36", "bla.4", "bla.6", "mil.2", "cen.1",
                ],
            ),
            (
                "sco",
                &[
                    "aca.32", "aca.34", "aca.35", "aca.36", "bla.4", "bla.6", "cen.1",
                ],
            ),
        ];
        for cid in 0..data::nation::NUM_COUNTRIES as u8 {
            // Наёмничья нация слот лобби не играет (`mismil.1` нет ни у нас,
            // ни у оригинала).
            if cid == data::nation::COUNTRY_IND_MIS {
                continue;
            }
            let csid = data::nation::sid_by_cid(cid).expect("нация в ростере");
            let expected_gaps: Vec<&str> = known_gaps
                .iter()
                .find(|(n, _)| *n == csid)
                .map_or_else(Vec::new, |(_, g)| g.to_vec());
            let mut gaps: Vec<&str> = Vec::new();
            for suffix in ALL_SUFFIXES {
                let sid = ai_upgrade_sid(cid, suffix);
                if crate::upgrade::def_index(&defs, cid, &sid).is_none() {
                    gaps.push(suffix);
                }
            }
            assert_eq!(gaps, expected_gaps, "нация {csid}: не тот набор дыр");
        }
        // Формула именно такая, а не «всегда общее имя»: `euraca.1` нет.
        assert_eq!(ai_upgrade_sid(0, upg::WHEAD1), "ausaca.1");
        assert_eq!(ai_upgrade_sid(0, upg::CENTURY), "auscen.1");
        assert_eq!(ai_upgrade_sid(0, upg::FOOD140), "eurmil.1");
        assert_eq!(ai_upgrade_sid(5, upg::FOOD250), "rusmil.2");
        assert!(
            crate::upgrade::def_index(&defs, 0, "euraca.1").is_none(),
            "`aca.*` общего имени не имеет — иначе формула была бы другой"
        );
    }

    /// **Тест на ДАННЫЕ.** Лестница уровней юнита (`AIL:247-292`) собирается
    /// как `csid + place + '.' + usid + '.' + node + '.' + level`. Проверяем по
    /// реальному реестру, что она непуста у КАЖДОЙ нации для всех ролей, к
    /// которым `_ai_MakeUpgrades` вообще обращается.
    #[test]
    fn unit_upgrade_ladders_resolve_on_real_data() {
        let mut empty: Vec<String> = Vec::new();
        let mut archer_has_ladder: Vec<&str> = Vec::new();
        for cid in 0..data::nation::NUM_COUNTRIES as u8 {
            if cid == data::nation::COUNTRY_IND_MIS {
                continue;
            }
            let w = ladder_world(cid);
            let roles = role_table(&w, cid);
            let csid = data::nation::sid_by_cid(cid).unwrap();
            for role in [
                ai_role::INFANTRY17,
                ai_role::MUSK17,
                ai_role::CANNON,
                ai_role::HOWITZER,
            ] {
                // Роль есть у нации — значит и лестница должна быть.
                if roles.unit_of(role).is_none() {
                    continue;
                }
                for node in [1u8, 2] {
                    if unit_upgrade_ladder(&w, cid, &roles, role, node).count == 0 {
                        empty.push(format!("{csid} role {role} node {node}"));
                    }
                }
            }
            if unit_upgrade_ladder(&w, cid, &roles, ai_role::ARCHER, 1).count > 0 {
                archer_has_ladder.push(csid);
            }
        }
        assert!(empty.is_empty(), "пустые лестницы уровней: {empty:?}");
        // Лучник — ровно две нации: у остальных `aiunit[archer]` смотрит на
        // ДИПЛОМАТИЧЕСКОГО лучника (`country.script:2791`), а у него уровней
        // нет: заказ там уходит в пустышку `'null'` (`EAI:1521-1532`,
        // `country.script:3431`) и не делает ничего.
        assert_eq!(archer_has_ladder, vec!["tur", "alg"]);

        // Пин на конкретных числах Австрии: пикинёр 6 уровней атаки и защиты,
        // мушкетёр XVII — 3 атаки против 6 защиты (та самая асимметрия, из-за
        // которой потолок `_ai_TryUnitUpgrade` берётся из атакующей лестницы).
        let w = ladder_world(0);
        let roles = role_table(&w, 0);
        let lad = |role, node| unit_upgrade_ladder(&w, 0, &roles, role, node);
        assert_eq!(lad(ai_role::INFANTRY17, 1).count, 6);
        assert_eq!(lad(ai_role::INFANTRY17, 2).count, 6);
        assert_eq!(lad(ai_role::MUSK17, 1).count, 3);
        assert_eq!(lad(ai_role::MUSK17, 2).count, 6);
        // И сами sid — как в оригинале, а не «похожие».
        let sid = |def: Option<u16>| w.upgrade_defs[def.unwrap() as usize].sid.clone();
        assert_eq!(
            sid(lad(ai_role::INFANTRY17, 1).ids[1]),
            "ausbar.pikeman.1.1"
        );
        assert_eq!(sid(lad(ai_role::CANNON, 2).ids[1]), "ausart.cannon.2.1");
        // Нулевая ячейка ПУСТА: у оригинала там апгрейд-пустышка `'null'`
        // (`country.script:3431`), заказ которой холостой.
        assert!(lad(ai_role::INFANTRY17, 1).ids[0].is_none());
        assert!(lad(ai_role::ARCHER, 1).ids[1].is_none());
    }

    /// **Тест на ДАННЫЕ.** Потолок `_ai_TryUnitUpgrade` берётся из АТАКУЮЩЕЙ
    /// лестницы даже в защитной ветке (`EAI:1549`). Если бы защитная лестница
    /// где-то была КОРОЧЕ атакующей, оригинал полез бы за её конец и прочитал
    /// пустую ячейку. Проверяем, что таких мест в данных нет.
    #[test]
    fn defence_ladder_is_never_shorter_than_attack() {
        let mut bad: Vec<String> = Vec::new();
        for cid in 0..data::nation::NUM_COUNTRIES as u8 {
            if cid == data::nation::COUNTRY_IND_MIS {
                continue;
            }
            let w = ladder_world(cid);
            let roles = role_table(&w, cid);
            for role in 0..55u8 {
                if unit_upgrade_place(cid, role).is_none() || roles.unit_of(role).is_none() {
                    continue;
                }
                let att = unit_upgrade_ladder(&w, cid, &roles, role, 1).count;
                let def = unit_upgrade_ladder(&w, cid, &roles, role, 2).count;
                if def < att {
                    let csid = data::nation::sid_by_cid(cid).unwrap();
                    bad.push(format!("{csid} role {role}: атака {att} защита {def}"));
                }
            }
        }
        assert!(bad.is_empty(), "защита короче атаки: {bad:?}");
    }

    /// `maxLevelAtt`/`maxLevelDef` (`EAI:2396-2407`).
    #[test]
    fn max_levels_follow_difficulty() {
        assert_eq!(max_levels(0), (1, 2), "«Лёгкий»");
        assert_eq!(max_levels(1), (2, 3), "«Нормальный»");
        assert_eq!(max_levels(2), (7, 7), "«Трудный»");
        assert_eq!(max_levels(3), (7, 7));
        assert_eq!(max_levels(4), (7, 7), "человек: impossible");
        assert_eq!(max_levels(-1), (7, 7), "«Пусто» — тот же потолок");
    }

    /// `_ai_GetInf17Unit` (`EAI:358-366`): вода читается ТОЛЬКО здесь.
    #[test]
    fn inf17_unit_reads_the_flag_and_the_water() {
        let uniq = 1 << bot_flag::UNIQ_INF17;
        // Алжир: флаг ИЛИ вода.
        assert_eq!(inf17_unit(CID_ALG, 0, false), ai_role::INFANTRY17);
        assert_eq!(inf17_unit(CID_ALG, uniq, false), ai_role::UNIQ_INF17);
        assert_eq!(inf17_unit(CID_ALG, 0, true), ai_role::UNIQ_INF17);
        // Австрия и Турция: флаг И НЕ вода.
        assert_eq!(inf17_unit(CID_AUS, uniq, false), ai_role::UNIQ_INF17);
        assert_eq!(inf17_unit(CID_AUS, uniq, true), ai_role::INFANTRY17);
        assert_eq!(inf17_unit(CID_TUR, uniq, false), ai_role::UNIQ_INF17);
        assert_eq!(inf17_unit(CID_TUR, 0, false), ai_role::INFANTRY17);
        // Остальным уникальная пехота XVII не положена вовсе.
        assert_eq!(inf17_unit(CID_FRA, uniq, true), ai_role::INFANTRY17);
        assert_eq!(inf17_unit(CID_UKR, uniq, false), ai_role::INFANTRY17);
    }

    /// `_ai_GetCav17Unit` (`EAI:368-375`): уникальная конница перекрывает
    /// драгун, а не наоборот.
    #[test]
    fn cav17_unit_prefers_the_unique_over_dragoons() {
        let drag = 1 << bot_flag::DRAG_CAV17;
        let uniq = 1 << bot_flag::UNIQ_CAV17;
        assert_eq!(cav17_unit(CID_AUS, 0), ai_role::REITAR);
        assert_eq!(cav17_unit(CID_AUS, drag), ai_role::DRAGOON17);
        assert_eq!(cav17_unit(CID_AUS, uniq), ai_role::UNIQ_CAV17);
        assert_eq!(
            cav17_unit(CID_AUS, drag | uniq),
            ai_role::UNIQ_CAV17,
            "вторая строка затирает первую"
        );
        // Драгуны — только Европе (`_ai_NationIsEurope`).
        assert_eq!(cav17_unit(CID_UKR, drag), ai_role::REITAR);
        assert_eq!(cav17_unit(CID_UKR, uniq), ai_role::UNIQ_CAV17);
        // Уникальная — только пяти нациям списка.
        assert_eq!(cav17_unit(CID_ENG, uniq), ai_role::REITAR);
    }

    /// `_ai_GetInf18Unit` (`EAI:377-386`): Пруссия возвращается к мушкетёру
    /// последней строкой, чем бы ни выпал характер.
    #[test]
    fn inf18_unit_ends_with_prussia() {
        let gren = 1 << bot_flag::GRENADIER;
        let uniq = 1 << bot_flag::UNIQ_INF18;
        assert_eq!(inf18_unit(CID_AUS, 0), ai_role::MUSK18);
        assert_eq!(inf18_unit(CID_AUS, gren), ai_role::GRENADIER);
        assert_eq!(inf18_unit(CID_AUS, uniq), ai_role::UNIQ_INF18);
        assert_eq!(inf18_unit(CID_AUS, gren | uniq), ai_role::UNIQ_INF18);
        assert_eq!(inf18_unit(CID_SCO, uniq), ai_role::UNIQ_INF18);
        assert_eq!(inf18_unit(CID_RUS, uniq), ai_role::MUSK18, "не из четвёрки");
        assert_eq!(inf18_unit(CID_PRU, gren | uniq), ai_role::MUSK18);
    }

    /// `_ai_GetCav18Unit` (`EAI:388-397`).
    #[test]
    fn cav18_unit_has_a_polish_exception() {
        let hus = 1 << bot_flag::HUSSAR;
        let cui = 1 << bot_flag::CUIRASSIERS;
        assert_eq!(cav18_unit(CID_AUS, 0), ai_role::DRAGUN18);
        assert_eq!(cav18_unit(CID_AUS, cui), ai_role::CUIRASSIER);
        assert_eq!(cav18_unit(CID_AUS, hus), ai_role::HUSSAR);
        assert_eq!(cav18_unit(CID_PRU, 0), ai_role::HUSSAR);
        // Польша: конница XVII осталась рейтарами (флагов XVII нет), а флаг
        // XVIII есть — значит и в XVIII веке рейтары.
        assert_eq!(cav18_unit(CID_POL, hus), ai_role::REITAR);
        assert_eq!(cav18_unit(CID_POL, cui), ai_role::REITAR);
        assert_eq!(cav18_unit(CID_POL, 0), ai_role::DRAGUN18, "без флага — нет");
        // А если Польша взяла уникальную конницу XVII — исключение не срабатывает.
        assert_eq!(
            cav18_unit(CID_POL, hus | (1 << bot_flag::UNIQ_CAV17)),
            ai_role::HUSSAR
        );
    }

    /// `_ai_DoArmor` (`EAI:318-321`).
    #[test]
    fn armor_skips_five_nations() {
        assert!(do_armor(CID_AUS));
        assert!(do_armor(CID_PRU));
        for cid in [CID_UKR, CID_TUR, CID_ALG, CID_SCO, CID_POL] {
            assert!(!do_armor(cid), "нация {cid} брони XVII не качает");
        }
    }

    // ---- продуктовые тесты (РЕАЛЬНЫЕ данные, настоящий заход) -------------

    /// Юниты нации как классы ядра, отсортированные по sid (иначе двоичный
    /// поиск [`crate::classgen::class_index`] промахивается).
    fn nation_unit_classes(cid: u8) -> Vec<crate::class::UnitClass> {
        let nation = data::nation::build(cid);
        let base = crate::scenario::m1_classes()[0].clone();
        let mut classes: Vec<crate::class::UnitClass> = nation
            .members
            .iter()
            .skip(1)
            .map(|m| {
                let mut c = base.clone();
                c.sid = m.sid.clone();
                c
            })
            .collect();
        classes.sort_by(|a, b| a.sid.cmp(&b.sid));
        classes.dedup_by(|a, b| a.sid == b.sid);
        classes
    }

    /// Мир только ради таблицы ролей и реестра апгрейдов: юниты нации как
    /// классы, зданий нет.
    fn ladder_world(cid: u8) -> World {
        let mut w = World::new(2, Map::open(32, 32), nation_unit_classes(cid));
        w.upgrade_defs = crate::classgen::build_upgrades(&[], &[]);
        w.start_match(&[cid, 0]);
        w
    }

    /// Бот Австрии со зданиями `bld` (sid, штук), полной казной и сложностью
    /// «Трудный». Юниты нации заведены классами, но на карте их нет.
    fn bot_world(bld: &[(&str, usize)]) -> World {
        let mut w = World::new(7, Map::open(160, 160), nation_unit_classes(0));
        // И [`crate::classgen::building_index_for`], и [`crate::classgen::class_index`]
        // — двоичный поиск: списки классов обязаны быть отсортированы по sid.
        let mut bld: Vec<(&str, usize)> = bld.to_vec();
        bld.sort_by_key(|(sid, _)| *sid);
        w.building_classes = bld
            .iter()
            .map(|(sid, _)| {
                let mut c = BuildingClass::simple(sid, 1000, Footprint::rect(2, 2));
                c.price = [0; NUM_RESOURCES];
                c
            })
            .collect();
        w.upgrade_defs = crate::classgen::build_upgrades(&w.building_classes, &[]);
        w.start_match(&[0, 1]);
        w.player_mut(0).bot = true;
        w.player_mut(0).difficulty = 2; // «Трудный»: maxLevelAtt = 7
        w.set_resources(0, [10_000_000; NUM_RESOURCES]);
        let mut x = 10i64;
        for (class, (_, count)) in bld.iter().enumerate() {
            for _ in 0..*count {
                let pos = V2::new(Fx::from_num(x), Fx::from_num(10));
                let id = crate::construction::construct_at(&mut w, 0, class as u16, pos, &[], true)
                    .expect("здание встало");
                w.buildings[id.index as usize].built = true;
                x += 6;
            }
        }
        w.player_mut(0).ai.center_found = true;
        w
    }

    /// `n` живых пикинёров бота и `n + 1` в счётчике произведённых: два разных
    /// гейта `_ai_MakeUpgrades` (`EAI:2591` смотрит на произведённых,
    /// `EAI:2599` — на живых).
    fn spawn_pikemen(w: &mut World, n: i64) {
        let roles = role_table(w, 0);
        let class = roles.unit_of(ai_role::INFANTRY17).expect("пикинёр есть");
        for i in 0..n {
            let pos = V2::new(Fx::from_num(60 + i % 20), Fx::from_num(60 + i / 20));
            w.spawn(0, class, pos);
        }
        w.player_mut(0)
            .stat
            .produced_units
            .insert(class, n as u32 + 1);
    }

    /// Один заход `_ai_MakeUpgrades` с окружением, как в `_ai_ProgressAI`.
    fn one_pass(w: &mut World) -> Vec<Idea> {
        let st = enumerate(w, 0);
        let roles = role_table(w, 0);
        let mut ideas: Vec<Idea> = Vec::new();
        make_upgrades(w, 0, &roles, &st, &mut ideas);
        ideas
    }

    /// `n` заходов подряд; всё заказанное МГНОВЕННО достраивается, чтобы
    /// лестница шла дальше. Возвращает `(номер захода, sid)`.
    ///
    /// Внутри одного захода порядок вызовов наблюдать нельзя: заказы висят на
    /// РАЗНЫХ зданиях и снимаются обходом зданий. Наблюдаемо — на каком заходе
    /// апгрейд появился, и этого хватает: гейты вида «после `century`»
    /// разносят покупки по разным заходам.
    fn run_passes(w: &mut World, n: usize) -> Vec<(usize, String)> {
        let mut ordered: Vec<(usize, String)> = Vec::new();
        for pass in 0..n {
            one_pass(w);
            for bi in 0..w.buildings.len() {
                let Some(order) = w.buildings[bi].upgrade.take() else {
                    continue;
                };
                ordered.push((pass, w.upgrade_defs[order.def as usize].sid.clone()));
                crate::upgrade::apply(w, Some(bi), 0, order.def);
            }
        }
        ordered
    }

    /// Только sid'ы, без номеров заходов.
    fn sids(ordered: &[(usize, String)]) -> Vec<&str> {
        ordered.iter().map(|(_, s)| s.as_str()).collect()
    }

    /// Заход, на котором апгрейд заказан.
    fn pass_of(ordered: &[(usize, String)], sid: &str) -> usize {
        ordered
            .iter()
            .find(|(_, s)| s == sid)
            .unwrap_or_else(|| panic!("{sid} не куплен: {:?}", sids(ordered)))
            .0
    }

    /// **Тест на ДАННЫЕ и на продукт.** Бот Австрии с мельницей, академией,
    /// кузницей и двумя казармами реально покупает лестницу `_ai_MakeUpgrades`
    /// — каждый sid здесь собран формулой [`ai_upgrade_sid`], и если формула
    /// или порядок сломаются, апгрейд из списка просто не появится.
    #[test]
    fn bot_buys_the_economy_ladder_in_real_passes() {
        let mut w = bot_world(&[
            ("eurmil", 1),
            ("ausaca", 1),
            ("ausbla", 1),
            ("ausbar", 2),
            ("auscen", 2),
        ]);
        // 40 живых и 41 произведённый пикинёр: без них `EAI:2429` не пускает
        // к `feelds`/`wood`/`horse` (нужны 3-й уровень атаки И защиты, а он
        // берётся только с 40 пикинёров, `EAI:2599`).
        spawn_pikemen(&mut w, 40);
        let ordered = run_passes(&mut w, 40);
        for want in [
            "eurmil.1",  // food140     (`EAI:2389`)
            "ausbla.1",  // reaper      (`EAI:2392`)
            "ausaca.1",  // whead1      (`EAI:2412`)
            "ausaca.4",  // feelds      (`EAI:2431`)
            "ausaca.8",  // wood        (`EAI:2432`)
            "ausbla.3",  // horse       (`EAI:2433`)
            "ausbla.5",  // horseswords (`EAI:2438`)
            "ausaca.24", // stone200    (`EAI:2441`)
            "ausaca.23", // stone100    (`EAI:2442`)
            "ausaca.9",  // bricks1     (`EAI:2453`)
            "ausbla.2",  // bricks2     (`EAI:2454`)
            "ausaca.2",  // whead2      (`EAI:2461`)
            "ausaca.3",  // whead3      (`EAI:2459`)
            "ausaca.11", // fort        (`EAI:2474`, `EAI:2543`)
            "ausaca.34", // armor1      (`EAI:2482`)
            "auscen.1",  // century     (`EAI:2577`)
            "eurmil.2",  // food250     (`EAI:2549`)
            "ausaca.32", // cheapmusk   (`EAI:2550`)
            "ausaca.10", // builders    (`EAI:2567`)
            "ausbla.4",  // inf18       (`EAI:2574`)
        ] {
            assert!(
                sids(&ordered).contains(&want),
                "{want} не куплен; куплено: {:?}",
                sids(&ordered)
            );
        }
        // Кирпич не трогает башни и шахты — их апгрейдов тут быть не должно.
        assert!(
            !sids(&ordered)
                .iter()
                .any(|s| s.contains("gol.") || s.contains("tow")),
            "шахты и башни — чужие кирпичи: {:?}",
            sids(&ordered)
        );
    }

    /// Порядок вех: `food140` первым, `century` — только при ДВУХ ратушах, а
    /// лестница XVIII века (`food250`, `cheapmusk`, `inf18`) — строго после
    /// `century`.
    #[test]
    fn food140_comes_first_and_the_18th_century_comes_after_century() {
        let mut w = bot_world(&[
            ("eurmil", 1),
            ("ausaca", 1),
            ("ausbla", 1),
            ("ausbar", 2),
            ("auscen", 2),
        ]);
        let ordered = run_passes(&mut w, 24);
        let at = |sid: &str| pass_of(&ordered, sid);
        // `food140` безусловен и первой строкой — значит уходит в мельницу на
        // САМОМ ПЕРВОМ заходе, до любого гейта.
        assert_eq!(at("eurmil.1"), 0, "food140 — на первом же заходе");
        // А жатка ждёт, пока `food140` СДЕЛАН, — значит не раньше второго.
        assert!(at("ausbla.1") > 0, "жатка ждёт готового food140");
        assert!(at("auscen.1") < at("eurmil.2"), "food250 после century");
        assert!(at("auscen.1") < at("ausaca.32"), "cheapmusk после century");
        assert!(at("auscen.1") < at("ausbla.4"), "inf18 после century");
    }

    /// `EAI:2576-2577`: с ОДНОЙ ратушей перехода в XVIII век нет, а без него
    /// нет и всей лестницы XVIII века.
    #[test]
    fn century_needs_two_town_halls() {
        let mut w = bot_world(&[
            ("eurmil", 1),
            ("ausaca", 1),
            ("ausbla", 1),
            ("ausbar", 2),
            ("auscen", 1),
        ]);
        let ordered = run_passes(&mut w, 24);
        assert!(
            !sids(&ordered).contains(&"auscen.1"),
            "одной ратуши мало: {:?}",
            sids(&ordered)
        );
        assert!(!sids(&ordered).contains(&"eurmil.2"), "и food250 тоже нет");
        // При этом ранняя лестница идёт как ни в чём не бывало.
        assert!(sids(&ordered).contains(&"ausaca.1"));
    }

    /// `EAI:2410`: без академии не покупается НИ ОДИН её апгрейд, но мельница
    /// и кузница работают.
    #[test]
    fn without_an_academy_nothing_from_the_academy_is_bought() {
        let mut w = bot_world(&[("eurmil", 1), ("ausbla", 1), ("ausbar", 2), ("auscen", 2)]);
        let ordered = run_passes(&mut w, 16);
        assert!(
            !sids(&ordered).iter().any(|s| s.starts_with("ausaca.")),
            "академии нет — её апгрейдов быть не может: {:?}",
            sids(&ordered)
        );
        assert!(
            sids(&ordered).contains(&"eurmil.1"),
            "food140 не под академией"
        );
        assert!(sids(&ordered).contains(&"ausbla.1"), "жатка тоже");
    }

    /// `EAI:2391-2392`: жатка требует казарму XVII И сделанный `food140`.
    #[test]
    fn reaper_waits_for_food140_and_a_barracks() {
        // Без казармы жатки нет, хотя кузница стоит.
        let mut w = bot_world(&[("eurmil", 1), ("ausbla", 1)]);
        let ordered = run_passes(&mut w, 8);
        assert!(sids(&ordered).contains(&"eurmil.1"));
        assert!(
            !sids(&ordered).contains(&"ausbla.1"),
            "без казармы XVII жатки нет: {:?}",
            sids(&ordered)
        );
        // С казармой — есть, и строго ПОСЛЕ food140.
        let mut w = bot_world(&[("eurmil", 1), ("ausbla", 1), ("ausbar", 1)]);
        let ordered = run_passes(&mut w, 8);
        let food = pass_of(&ordered, "eurmil.1");
        let reaper = pass_of(&ordered, "ausbla.1");
        assert!(food < reaper, "жатка после food140: {:?}", sids(&ordered));
    }

    /// `EAI:2452-2453`: `bricks1` — только выше «Нормального», `bricks2` — на
    /// любой сложности (у не-Украины скобки `EAI:2450` пропускают её всегда).
    #[test]
    fn bricks1_needs_hard_difficulty_but_bricks2_does_not() {
        for (difficulty, want_bricks1) in [(0i8, false), (1, false), (2, true)] {
            let mut w = bot_world(&[("eurmil", 1), ("ausaca", 1), ("ausbla", 1), ("ausbar", 2)]);
            w.player_mut(0).difficulty = difficulty;
            let ordered = run_passes(&mut w, 20);
            assert_eq!(
                sids(&ordered).contains(&"ausaca.9"),
                want_bricks1,
                "bricks1 на сложности {difficulty}: {:?}",
                sids(&ordered)
            );
            assert!(
                sids(&ordered).contains(&"ausbla.2"),
                "bricks2 берётся на любой сложности: {:?}",
                sids(&ordered)
            );
        }
    }

    /// `EAI:2473-2474` против `EAI:2542-2543`: первый заход на `fort` гейтится
    /// сложностью, второй — нет, поэтому крепость берётся и на «Лёгком».
    #[test]
    fn fort_is_bought_even_on_easy_by_the_second_call() {
        let mut w = bot_world(&[("eurmil", 1), ("ausaca", 1), ("ausbar", 1)]);
        w.player_mut(0).difficulty = 0;
        let ordered = run_passes(&mut w, 16);
        assert!(
            sids(&ordered).contains(&"ausaca.11"),
            "второй вызов `fort` без гейта сложности: {:?}",
            sids(&ordered)
        );
    }

    /// `EAI:2386-2387`: на «Миллионах» `builders` идёт САМОЙ ПЕРВОЙ строкой,
    /// раньше `food140` и раньше академической лестницы. Видно это по одной
    /// академии: на первом заходе она уходит под тот апгрейд, который
    /// попросили раньше.
    ///
    /// Опция читается из настроек партии, а не зашита в код.
    #[test]
    fn millions_buy_builders_before_the_academy_ladder() {
        let mut w = bot_world(&[("eurmil", 1), ("ausaca", 1)]);
        let normal = run_passes(&mut w, 4);
        assert_eq!(
            first_pass_academy(&normal),
            Some("ausaca.1"),
            "обычные ресурсы: академия начинает с whead1: {:?}",
            sids(&normal)
        );

        let mut w = bot_world(&[("eurmil", 1), ("ausaca", 1)]);
        let mut o = w.map_options();
        o.resource_start = crate::start::RESOURCE_START_MILLIONS;
        w.set_map_options(o);
        let ordered = run_passes(&mut w, 4);
        assert_eq!(
            first_pass_academy(&ordered),
            Some("ausaca.10"),
            "«Миллионы»: академия начинает с builders: {:?}",
            sids(&ordered)
        );
    }

    /// Что академия взяла на ПЕРВОМ заходе.
    fn first_pass_academy(ordered: &[(usize, String)]) -> Option<&str> {
        ordered
            .iter()
            .find(|(pass, sid)| *pass == 0 && sid.starts_with("ausaca."))
            .map(|(_, sid)| sid.as_str())
    }

    /// `EAI:2612`: уровни мушкетёра XVII берутся от 20 живых мушкетёров ИЛИ
    /// сразу, если `resourcestart = millions`. Потолки 4 и 3 зашиты в код и
    /// сложности не слушают.
    #[test]
    fn millions_buy_musketeer_levels_without_a_single_musketeer() {
        let mut w = bot_world(&[("eurmil", 1), ("ausbar", 1)]);
        let ordered = run_passes(&mut w, 10);
        assert!(
            !sids(&ordered)
                .iter()
                .any(|s| s.starts_with("ausbar.musketeeraus.")),
            "мушкетёров нет — уровней нет: {:?}",
            sids(&ordered)
        );

        let mut w = bot_world(&[("eurmil", 1), ("ausbar", 1)]);
        let mut o = w.map_options();
        o.resource_start = crate::start::RESOURCE_START_MILLIONS;
        w.set_map_options(o);
        let ordered = run_passes(&mut w, 10);
        // Атака до 4-го, но вся лестница атаки — 3 уровня; защита до 3-го.
        assert_eq!(
            sids(&ordered)
                .iter()
                .filter(|s| s.starts_with("ausbar.musketeeraus.1."))
                .count(),
            3,
            "атака мушкетёра — вся лестница (3 уровня): {:?}",
            sids(&ordered)
        );
        assert_eq!(
            sids(&ordered)
                .iter()
                .filter(|s| s.starts_with("ausbar.musketeeraus.2."))
                .count(),
            3,
            "защита упирается в потолок 3: {:?}",
            sids(&ordered)
        );
    }

    /// `EAI:2591-2609`: уровни пикинёра — по одному за заход, снизу вверх, с
    /// потолком по сложности (`Min(maxLevelAtt, 2)` до 40 пикинёров).
    #[test]
    fn pikeman_levels_climb_one_step_per_pass_and_stop_at_the_cap() {
        let mut w = bot_world(&[("eurmil", 1), ("ausbar", 1), ("ausbla", 1)]);
        // 11 произведённых пикинёров — гейт `EAI:2591`.
        let roles = role_table(&w, 0);
        let pike = roles.unit_of(ai_role::INFANTRY17).expect("пикинёр есть");
        w.player_mut(0).stat.produced_units.insert(pike, 11);
        let ordered = run_passes(&mut w, 8);
        let levels: Vec<&str> = sids(&ordered)
            .into_iter()
            .filter(|s| s.starts_with("ausbar.pikeman."))
            .collect();
        assert_eq!(
            levels,
            vec![
                "ausbar.pikeman.1.1",
                "ausbar.pikeman.1.2",
                "ausbar.pikeman.2.1",
                "ausbar.pikeman.2.2",
            ],
            "снизу вверх и ровно до Min(maxLevel, 2): {:?}",
            sids(&ordered)
        );
    }

    /// «Лёгкий» (`maxLevelAtt = 1`, `maxLevelDef = 2`): атака пикинёра
    /// останавливается на первом уровне, защита — на втором (`EAI:2399-2401`).
    #[test]
    fn easy_difficulty_caps_pikeman_at_one_attack_level() {
        let mut w = bot_world(&[("eurmil", 1), ("ausbar", 1), ("ausbla", 1)]);
        w.player_mut(0).difficulty = 0;
        let roles = role_table(&w, 0);
        let pike = roles.unit_of(ai_role::INFANTRY17).expect("пикинёр есть");
        w.player_mut(0).stat.produced_units.insert(pike, 11);
        let ordered = run_passes(&mut w, 8);
        let levels: Vec<&str> = sids(&ordered)
            .into_iter()
            .filter(|s| s.starts_with("ausbar.pikeman."))
            .collect();
        assert_eq!(
            levels,
            vec![
                "ausbar.pikeman.1.1",
                "ausbar.pikeman.2.1",
                "ausbar.pikeman.2.2",
            ],
            "атака 1, защита 2: {:?}",
            sids(&ordered)
        );
    }

    /// У лучника Австрии лестницы уровней нет вовсе: `aiunit[cid][archer]`
    /// смотрит на ДИПЛОМАТИЧЕСКОГО лучника (`country.script:2789-2791`:
    /// `archerdip`; исключения — Алжир, у него роль обнулена, и Турция с
    /// `archertur`, `country.script:2898`), а `ausbar.archerdip.1.1` в данных
    /// не существует.
    ///
    /// `_ai_TryUnitUpgrade` (`EAI:2628`) на пустой лестнице всё равно проходит
    /// проверку `-1 < attackupgrade(0)` и заказывает ячейку №1 — но там у
    /// оригинала апгрейд-пустышка `'null'` (`country.script:3430-3431`), и ход
    /// холостой: `_ai_GetBuildingIdByBaseSID` (`EAI:1062-1077`) не находит
    /// ветку `case`, `_ai_SelectBuildingsWithId` отдаёт пустой список,
    /// `_unit_MakeUpgrade` не зовётся (`EAI:1489`).
    ///
    /// Проверяем именно ЭТО: при ОДНОЙ ратуше переход в XVIII век не
    /// покупается — ветка лучника ничего не приносит. (Круг 1 читал нулевую
    /// ячейку как «первый апгрейд нации» и пиннил обратное; разбор —
    /// `docs/design/nk34-ai-upgrades.md` §6.1.)
    #[test]
    fn an_archer_without_a_ladder_buys_nothing() {
        let mut w = bot_world(&[
            ("eurmil", 1),
            ("ausaca", 1),
            ("ausbla", 1),
            ("ausbar", 1),
            ("auscen", 1),
        ]);
        // Пикинёр должен дойти до 3-го уровня атаки И защиты (`EAI:2627`), а
        // для этого нужны 40 живых пикинёров (`EAI:2599`).
        spawn_pikemen(&mut w, 40);
        // 36 произведённых лучников — гейт `EAI:2625`.
        let roles = role_table(&w, 0);
        let archer = roles
            .unit_of(ai_role::ARCHER)
            .expect("дипломатический лучник есть");
        assert_eq!(
            w.classes[archer as usize].sid, "archerdip",
            "роль лучника у Австрии — дипломатический"
        );
        w.player_mut(0).stat.produced_units.insert(archer, 36);
        let ordered = run_passes(&mut w, 30);
        // Гейт `EAI:2627` пройден — иначе тест не о том.
        let roles = role_table(&w, 0);
        assert!(
            unit_current_upg_level(&w, 0, &roles, ai_role::INFANTRY17, 1) >= 3
                && unit_current_upg_level(&w, 0, &roles, ai_role::INFANTRY17, 2) >= 3,
            "пикинёр должен дорасти до 3/3: {:?}",
            sids(&ordered)
        );
        assert!(
            !sids(&ordered).contains(&"auscen.1"),
            "одна ратуша — века нет, пустая лестница лучника его не приносит: {:?}",
            sids(&ordered)
        );
        assert!(
            !sids(&ordered).iter().any(|s| s.contains("archerdip")),
            "уровней у дипломатического лучника не бывает: {:?}",
            sids(&ordered)
        );
    }

    /// Надбавка бота к цене УРОВНЯ ЮНИТА — своя: `+1100` еды и `+150` золота
    /// (`EAI:1475-1478`), и только к ненулевым строкам цены.
    #[test]
    fn a_poor_bot_cannot_buy_a_unit_level() {
        let mut w = bot_world(&[("eurmil", 1), ("ausbar", 1), ("ausbla", 1)]);
        let roles = role_table(&w, 0);
        let pike = roles.unit_of(ai_role::INFANTRY17).expect("пикинёр есть");
        w.player_mut(0).stat.produced_units.insert(pike, 11);
        let def = crate::upgrade::def_index(&w.upgrade_defs, 0, "ausbar.pikeman.1.1")
            .expect("уровень есть");
        let price = w.upgrade_defs[def as usize].price;
        assert!(price[crate::economy::RES_FOOD as usize] > 0);
        assert!(price[crate::economy::RES_GOLD as usize] > 0);

        // Ровно цена + надбавка `_ai_TryUpgrade` (+500/+25) — уровню юнита мало.
        let mut lean = price;
        lean[crate::economy::RES_FOOD as usize] += 500;
        lean[crate::economy::RES_GOLD as usize] += 25;
        w.set_resources(0, lean);
        one_pass(&mut w);
        assert!(
            w.buildings.iter().all(|b| b.upgrade.is_none()),
            "уровню юнита нужна надбавка +1100/+150, а не +500/+25"
        );

        let mut rich = price;
        rich[crate::economy::RES_FOOD as usize] += 1100;
        rich[crate::economy::RES_GOLD as usize] += 150;
        w.set_resources(0, rich);
        one_pass(&mut w);
        assert!(
            w.buildings.iter().any(|b| b.upgrade.is_some()),
            "с надбавкой уровень заказан"
        );
    }

    /// `EAI:2553-2565`: XVIII век заказывает КАЗАРМЫ И СТОЙЛА — это идеи
    /// стройки, а не апгрейды, и уходят они в ту же очередь, что лестница
    /// застройки.
    #[test]
    fn the_18th_century_orders_barracks_and_stables_as_ideas() {
        let mut w = bot_world(&[
            ("eurmil", 1),
            ("ausaca", 1),
            ("ausbla", 1),
            ("ausbar", 2),
            ("auscen", 2),
            ("ausba2", 1),
            ("aussta", 1),
        ]);
        run_passes(&mut w, 24);
        assert!(
            upgrade_done(&w, 0, upg::CENTURY),
            "век взят — иначе тест не о том"
        );
        let ideas = one_pass(&mut w);
        let roles = role_table(&w, 0);
        let ba18 = roles.building_of(ai_role::BA18).expect("казарма XVIII");
        let stable = roles.building_of(ai_role::STABLE).expect("стойло");
        assert!(
            ideas.iter().any(|i| i.class == ba18 && i.building),
            "казарма XVIII в идеях: {ideas:?}"
        );
        assert!(
            ideas.iter().any(|i| i.class == stable && i.building),
            "стойло в идеях: {ideas:?}"
        );
    }

    /// `_ai_TestPowderUpgradeCondition` (`EAI:413-438`): без XVIII века порох
    /// не берётся никем из Европы, а с ним нужен 6-й уровень атаки драгуна.
    #[test]
    fn powder_needs_the_18th_century_in_europe() {
        let mut w = bot_world(&[("eurmil", 1), ("ausaca", 1), ("ausbar", 2), ("ausbla", 1)]);
        let st = enumerate(&w, 0);
        let roles = role_table(&w, 0);
        assert!(
            !test_powder_condition(&w, 0, &roles, &st, 0),
            "без `century` пороха нет"
        );
        let def = crate::upgrade::def_index(&w.upgrade_defs, 0, "auscen.1").expect("век есть");
        crate::upgrade::apply(&mut w, None, 0, def);
        let st = enumerate(&w, 0);
        assert!(
            !test_powder_condition(&w, 0, &roles, &st, 0),
            "драгун не прокачан — пороха всё ещё нет"
        );
        // Ветка Пруссии и Дании (`EAI:435-436`) читает только число казарм
        // XVIII: у них пехота — мушкетёр, конница — гусар.
        assert_eq!(inf18_unit(CID_PRU, 0), ai_role::MUSK18);
        assert_eq!(cav18_unit(CID_PRU, 0), ai_role::HUSSAR);
    }
}
