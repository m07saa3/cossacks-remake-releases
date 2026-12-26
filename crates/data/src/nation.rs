//! Нации (в оригинале — *country*): пространство имён игровых сущностей.
//!
//! Спека — `docs/spec/nations.md`. Источник чисел — Steam-копия
//! `D:\SteamLibrary\steamapps\common\Cossacks 3`; ссылки `файл:строка` ниже
//! даны от `data\scripts\` (скрипты в cp1251).
//!
//! Модель повторяет оригинал буквально: ростер нации — не таблица, а
//! **последовательность вызовов** `_country_AddMember` под булевыми условиями
//! (`country.script:2610-2909`). Порядок вызова = числовой `id` прототипа
//! (`gObjProp[cid][id]`, `unit.script:429-453`), поэтому транскрипция сделана
//! строка-в-строку, с номером строки оригинала у каждого вызова. Менять
//! порядок нельзя: сдвинется нумерация объектов всей нации.
//!
//! То же самое — для «что где производится» (`fixedproduce` +
//! `accesscontrol`, `country.script:2911-3116`) и лимитов
//! (`unitlock`, `country.script:3118-3129`).
//!
//! Здесь только **статические данные нации**. Изменяемое состояние (какие
//! апгрейды сделаны, что разблокировано) принадлежит игроку и в этот модуль
//! не попадает — см. расхождение по `enableunit` в [`Nation::enabled`].
//!
//! Дерево апгрейдов (`docs/spec/upgrades.md`, `country.script:779-2211`,
//! `3131-3997`) перенесено ЦЕЛИКОМ, но не транскрипцией: числа сняты с
//! оригинала машинно и лежат в `src/upgrades.txt` (см. [`crate::upgrade_table`]).
//!
//! Долг (в этом срезе не реализовано): офицерские строи
//! (`country.script:2215-2567`). Поле под них есть и пусто.

use serde::{Deserialize, Serialize};

// ---- константы --------------------------------------------------------------

/// `gc_MaxCountryCount` (dmscript.global:120).
pub const NUM_COUNTRIES: usize = 24;

/// `gc_MaxCountryCountRelease` (dmscript.global:119): cid < 13 играбельны без
/// проверки DLC.
pub const MAX_COUNTRY_COUNT_RELEASE: u8 = 13;

/// `gc_country_ind_mis` (dmscript.global:735): сценарная нация.
pub const COUNTRY_IND_MIS: u8 = 12;

/// Порядок cid → sid (`country.script:10-33`, продублирован в
/// `country.script:47-71`, `country.script:83-106`, `map.script:162-187`).
/// Порядок обязателен: индекс члена нации — это id прототипа объекта.
pub const COUNTRY_SIDS: [&str; NUM_COUNTRIES] = [
    "aus", "fra", "eng", "spa", "rus", "ukr", "pol", "swe", "pru", "ven", "tur", "alg", "mis",
    "net", "den", "por", "pie", "sax", "bav", "hun", "swi", "sco", "tat", "lit",
];

/// `gc_country_maxmembers` (dmscript.global:708).
pub const MAX_MEMBERS: usize = 80;
/// `gc_country_maxupgradecount` (dmscript.global:709).
pub const MAX_UPGRADES: usize = 320;
/// `gc_country_maxaccesscontrol` (dmscript.global:710).
pub const MAX_ACCESS_CONTROL: usize = MAX_MEMBERS + MAX_UPGRADES;
/// `gc_country_maxaccesscontrolreqs` (dmscript.global:711).
pub const MAX_ACCESS_CONTROL_REQS: usize = 8;
/// `gc_country_maxfixedproduce` (dmscript.global:712).
pub const MAX_FIXED_PRODUCE: usize = 20;
/// `gc_country_fixedproduce_maxcount` (dmscript.global:714).
pub const FIXED_PRODUCE_MAX_COUNT: usize = 24;
/// `gc_country_maxupgradeplace` (dmscript.global:713).
pub const MAX_UPGRADE_PLACE: usize = 20;
/// `gc_country_upgradeplace_maxcount` (dmscript.global:716).
pub const UPGRADE_PLACE_MAX_COUNT: usize = 92;
/// `gc_country_maxofficers` (dmscript.global:717).
pub const MAX_OFFICERS: usize = 25;
/// `gc_country_maxprivatcount` (dmscript.global:721).
pub const MAX_PRIVATE_UPGRADES: usize = 32;
/// `gc_country_maxunitlock` (dmscript.global:722).
pub const MAX_UNIT_LOCK: usize = 8;
/// `gc_country_editorplace_category_count` (dmscript.global:725).
pub const NUM_PALETTE_CATEGORIES: usize = 7;
/// Ресурсов в цене апгрейда: 7, индекс 0 = none (dmscript.global:3, 791-797).
pub const NUM_PRICE_SLOTS: usize = 7;
/// `gc_obj_weapon_kind_*` в `iarrparam1` апгрейда (dmscript.global:788).
pub const NUM_UPGRADE_WEAPON_KINDS: usize = 3;
/// `sarrparam2` апгрейда (dmscript.global:789).
pub const NUM_UPGRADE_TARGETS: usize = 20;

/// Категории палитры редактора, `gc_country_editorplace_category_*`
/// (dmscript.global:726-733). Ключи локали — `showeditorcontrol.inc:31-37`,
/// русские заголовки — `locale/ru/gui.txt:203-216`.
pub mod category {
    /// Не показывать в палитре.
    pub const NONE: i8 = -1;
    pub const INFANTRY: i8 = 0;
    pub const CAVALRY: i8 = 1;
    pub const DIPLOMATIC: i8 = 2;
    pub const ARTILLERY: i8 = 3;
    pub const SHIPS: i8 = 4;
    pub const BUILDINGS: i8 = 5;
    /// Не используется ни одной нацией: вызова `_country_AddMember` с этой
    /// категорией в `country.script:2610-2909` нет.
    pub const MISC: i8 = 6;

    /// Ключ локали заголовка категории (`showeditorcontrol.inc:31-37`).
    pub fn title_key(category: i8) -> Option<&'static str> {
        Some(match category {
            INFANTRY => "gui|placeunits.category.infantry",
            CAVALRY => "gui|placeunits.category.cavalry",
            DIPLOMATIC => "gui|placeunits.category.diplomacy",
            ARTILLERY => "gui|placeunits.category.artillery",
            SHIPS => "gui|placeunits.category.ships",
            BUILDINGS => "gui|placeunits.category.buildings",
            MISC => "gui|placeunits.category.misc",
            _ => return None,
        })
    }
}

/// Роль объекта для ИИ, `gc_ai_unit_*` (dmscript.global:341-398).
/// Ядро её не использует, но это аргумент `_country_AddMember`, и по ней
/// оригинал выбирает стартовые юниты — храним как есть.
pub mod ai_role {
    pub const NONE: u8 = 0;
    pub const PEASANT: u8 = 1;
    pub const BOAT: u8 = 2;
    pub const CENTER: u8 = 3;
    pub const MILL: u8 = 4;
    pub const BA17: u8 = 5;
    pub const BA18: u8 = 6;
    pub const STORE: u8 = 7;
    pub const ACADEMI: u8 = 8;
    pub const STABLE: u8 = 9;
    pub const DIPCENTER: u8 = 10;
    pub const ARTDEPO: u8 = 11;
    pub const MARKET: u8 = 12;
    pub const TOWER: u8 = 13;
    pub const SMITH: u8 = 14;
    pub const TEMPLE: u8 = 15;
    pub const PORT: u8 = 16;
    pub const HOUSE: u8 = 17;
    pub const MINEGOLD: u8 = 18;
    pub const MINEIRON: u8 = 19;
    pub const MINECOAL: u8 = 20;
    pub const OFFICER17: u8 = 21;
    pub const DRUMMER17: u8 = 22;
    pub const INFANTRY17: u8 = 23;
    pub const GRENDIP: u8 = 24;
    pub const MUSK17: u8 = 25;
    pub const REITAR: u8 = 26;
    pub const CUIRASSIER: u8 = 27;
    pub const GRENADIER: u8 = 28;
    pub const MUSK18: u8 = 29;
    pub const CANNON: u8 = 30;
    pub const HOWITZER: u8 = 31;
    pub const MORTAR: u8 = 32;
    pub const COSSACKDIP: u8 = 33;
    pub const ARCHER: u8 = 34;
    pub const DRAGUNDIP: u8 = 35;
    pub const PRIEST: u8 = 36;
    pub const MBARREL: u8 = 37;
    pub const DRAGUN18: u8 = 38;
    pub const FRIGATE: u8 = 39;
    pub const GALLEY: u8 = 40;
    pub const YACHT: u8 = 41;
    pub const LINESHIP: u8 = 42;
    pub const FERRY: u8 = 43;
    pub const UNIQ_INF17: u8 = 44;
    pub const UNIQ_INF18: u8 = 45;
    pub const UNIQ_CAV17: u8 = 46;
    pub const HUSSAR: u8 = 48;
    pub const DRAGOON17: u8 = 49;
    pub const OFFICER18: u8 = 50;
    pub const DRUMMER18: u8 = 51;
    pub const LIGHT_DIP: u8 = 52;
    pub const ROUND_DIP: u8 = 53;
    pub const PIKEMAN18: u8 = 54;

    /// Таблица `суффикс gc_ai_unit_<name> → значение` для резолва аргумента 6
    /// `_country_AddMember` экстрактором (`gsclang`/`editor::nation_env`).
    /// Значение 47 (`drag_cav17`) в `gc_ai_unit_*` отсутствует — его нет.
    pub const ALL: [(&str, u8); 54] = [
        ("none", NONE),
        ("peasant", PEASANT),
        ("boat", BOAT),
        ("center", CENTER),
        ("mill", MILL),
        ("ba17", BA17),
        ("ba18", BA18),
        ("store", STORE),
        ("academi", ACADEMI),
        ("stable", STABLE),
        ("dipcenter", DIPCENTER),
        ("artdepo", ARTDEPO),
        ("market", MARKET),
        ("tower", TOWER),
        ("smith", SMITH),
        ("temple", TEMPLE),
        ("port", PORT),
        ("house", HOUSE),
        ("minegold", MINEGOLD),
        ("mineiron", MINEIRON),
        ("minecoal", MINECOAL),
        ("officer17", OFFICER17),
        ("drummer17", DRUMMER17),
        ("infantry17", INFANTRY17),
        ("grendip", GRENDIP),
        ("musk17", MUSK17),
        ("reitar", REITAR),
        ("cuirassier", CUIRASSIER),
        ("grenadier", GRENADIER),
        ("musk18", MUSK18),
        ("cannon", CANNON),
        ("howitzer", HOWITZER),
        ("mortar", MORTAR),
        ("cossackdip", COSSACKDIP),
        ("archer", ARCHER),
        ("dragundip", DRAGUNDIP),
        ("priest", PRIEST),
        ("mbarrel", MBARREL),
        ("dragun18", DRAGUN18),
        ("frigate", FRIGATE),
        ("galley", GALLEY),
        ("yacht", YACHT),
        ("lineship", LINESHIP),
        ("ferry", FERRY),
        ("uniq_inf17", UNIQ_INF17),
        ("uniq_inf18", UNIQ_INF18),
        ("uniq_cav17", UNIQ_CAV17),
        ("hussar", HUSSAR),
        ("dragoon17", DRAGOON17),
        ("officer18", OFFICER18),
        ("drummer18", DRUMMER18),
        ("light_dip", LIGHT_DIP),
        ("round_dip", ROUND_DIP),
        ("pikeman18", PIKEMAN18),
    ];
}

/// Тип армии ИИ, `gc_ai_armytype_*` (dmscript.global:400-418,
/// `gc_ai_maxarmytypes = 16`). ПРОИЗВОДНОЕ от `usage` объекта — не поле, а
/// функция [`army_type_by_usage`] (`_ai_GetArmyTypeByUsage`, ai.script:489-510).
/// Ядро группирует по нему своих бойцов в армии (`sim.army`).
pub mod army_type {
    /// `gc_ai_armytype_none = -1` — usage не даёт армейского типа.
    pub const NONE: i8 = -1;
    pub const LIGHTINFANTRY: u8 = 0;
    pub const SHOOTINFANTRY: u8 = 1;
    pub const FASTHORSE: u8 = 2;
    pub const HARDHORSE: u8 = 3;
    pub const HORSESHOOTER: u8 = 4;
    pub const CANNON: u8 = 5;
    pub const GRENADIER: u8 = 6;
    pub const PEASANT: u8 = 7;
    /// `weakunit`: usage `weak = 15` не присваивается НИ ОДНОМУ объекту —
    /// тип недостижим (спека `ai-army.md` §6.3).
    pub const WEAKUNIT: u8 = 8;
    pub const SUPERMORTAR: u8 = 9;
    pub const MORTAR: u8 = 10;
    pub const ARCHERINFANTRY: u8 = 11;
    pub const GALLEY: u8 = 12;
    pub const FRIGATE: u8 = 13;
    pub const BATTLESHIP: u8 = 14;
    pub const TRANSPORT: u8 = 15;
    /// `gc_ai_maxarmytypes` (dmscript.global:400).
    pub const MAX: usize = 16;

    /// `TAIConst.armyMinCount[type]` (classes.script:4784-4818) — сколько
    /// юнитов типа нужно, чтобы собрать армию (`defenceStage` не включается,
    /// поэтому `defArmyMinCount` не берётся, спека §6.3).
    pub const ARMY_MIN_COUNT: [u16; MAX] =
        [36, 16, 16, 16, 16, 1, 16, 16, 25, 4, 1, 16, 1, 1, 1, 1];

    /// `TAIConst.armyMaxCount[type]` — потолок армии одного типа.
    pub const ARMY_MAX_COUNT: [u16; MAX] = [
        256, 256, 256, 256, 256, 36, 256, 16, 256, 256, 36, 256, 1, 1, 1, 1,
    ];
}

/// `_ai_GetArmyTypeByUsage(usage)` (ai.script:489-510): тип армии по `usage`
/// объекта. `gc_ai_armytype_none = -1` у всего, что не воюет строем (здания,
/// шахты, стены, рыбак, дипцентр, xebec — он получает usage `frigate`).
/// Числа `usage` — `gc_obj_usage_*` (dmscript.global:307-338).
pub fn army_type_by_usage(usage: i64) -> i8 {
    use army_type as t;
    match usage {
        20 => t::LIGHTINFANTRY as i8,  // lightinfantry
        21 => t::SHOOTINFANTRY as i8,  // shooter
        8 => t::FASTHORSE as i8,       // fasthorse
        22 => t::HARDHORSE as i8,      // hardhorse
        24 => t::HORSESHOOTER as i8,   // horseshooter
        10 => t::CANNON as i8,         // cannon
        11 => t::GRENADIER as i8,      // grenadier
        23 => t::PEASANT as i8,        // peasant
        15 => t::WEAKUNIT as i8,       // weak (недостижим)
        18 => t::SUPERMORTAR as i8,    // supermortar
        9 => t::MORTAR as i8,          // mortar
        30 => t::ARCHERINFANTRY as i8, // archer
        26 => t::GALLEY as i8,         // galley
        25 | 27 => t::FRIGATE as i8,   // frigate, yacht
        14 => t::BATTLESHIP as i8,     // battleship
        29 => t::TRANSPORT as i8,      // transport
        _ => army_type::NONE,
    }
}

/// Биты владения DLC, `gc_lastknowndlc_*` (dmscript.global:1641-1647).
pub mod dlc {
    pub const EARLYBIRD: u8 = 1 << 0;
    pub const DELUXE: u8 = 1 << 1;
    pub const DLC1: u8 = 1 << 2;
    pub const DLC2: u8 = 1 << 3;
    pub const DLC3: u8 = 1 << 4;
    pub const DLC4: u8 = 1 << 5;
    pub const EXP1: u8 = 1 << 6;
    /// Всё куплено.
    pub const ALL: u8 = EARLYBIRD | DELUXE | DLC1 | DLC2 | DLC3 | DLC4 | EXP1;
    /// Ничего не куплено.
    pub const NONE: u8 = 0;
}

/// Флаги наций для условий секции MEMBERS: бит = cid
/// (`_country_IDToBoolean`, `country.script:82-129`).
mod flag {
    pub const AUS: u32 = 1 << 0;
    pub const FRA: u32 = 1 << 1;
    pub const ENG: u32 = 1 << 2;
    pub const SPA: u32 = 1 << 3;
    pub const RUS: u32 = 1 << 4;
    pub const UKR: u32 = 1 << 5;
    pub const POL: u32 = 1 << 6;
    pub const SWE: u32 = 1 << 7;
    pub const PRU: u32 = 1 << 8;
    pub const VEN: u32 = 1 << 9;
    pub const TUR: u32 = 1 << 10;
    pub const ALG: u32 = 1 << 11;
    pub const MIS: u32 = 1 << 12;
    pub const NET: u32 = 1 << 13;
    pub const DEN: u32 = 1 << 14;
    pub const POR: u32 = 1 << 15;
    pub const PIE: u32 = 1 << 16;
    pub const SAX: u32 = 1 << 17;
    pub const BAV: u32 = 1 << 18;
    pub const HUN: u32 = 1 << 19;
    pub const SWI: u32 = 1 << 20;
    pub const SCO: u32 = 1 << 21;
}

// ---- сид ↔ cid ---------------------------------------------------------------

/// cid → sid (`_country_GetSIDByID`, `country.script:7-41`).
pub fn sid_by_cid(cid: u8) -> Option<&'static str> {
    COUNTRY_SIDS.get(usize::from(cid)).copied()
}

/// sid → cid (`_country_GetIDBySID`, `country.script:45-77`).
pub fn cid_by_sid(sid: &str) -> Option<u8> {
    COUNTRY_SIDS.iter().position(|s| *s == sid).map(|i| i as u8)
}

/// «Общее» имя построек нации (`country.script:2646-2652`).
pub fn common_name(cid: u8) -> &'static str {
    match sid_by_cid(cid) {
        Some("rus") | Some("ukr") => "rus",
        Some("tur") | Some("alg") => "tur",
        _ => "eur",
    }
}

/// Мельница нации (`country.script:2860`).
pub fn mill_sid(cid: u8) -> String {
    format!("{}mil", common_name(cid))
}

/// Склад нации (`country.script:2839-2852`).
///
/// Ветка `if (pol) then commonNameStorehouse := 'russto'`
/// (`country.script:2839-2840`) — **мёртвая**: следующий `if` не проходит по
/// spa/por и в `else` (`country.script:2851`) перетирает значение на
/// `commonName+'sto'`. Итог для Польши — `eursto`; воспроизводим оригинал.
pub fn storehouse_sid(cid: u8) -> String {
    match sid_by_cid(cid) {
        Some("spa") | Some("por") => "spasto".to_string(), // country.script:2846
        _ => format!("{}sto", common_name(cid)),           // country.script:2851
    }
}

/// Рынок нации (`country.script:2843-2851`).
pub fn market_sid(cid: u8) -> String {
    match sid_by_cid(cid) {
        Some("spa") | Some("por") => "spamar".to_string(), // country.script:2845
        _ => format!("{}mar", common_name(cid)),           // country.script:2850
    }
}

/// Порт нации (`country.script:2853-2859`).
pub fn port_sid(cid: u8) -> String {
    match sid_by_cid(cid) {
        Some("por") => "porpor".to_string(),     // country.script:2854
        Some("ukr") => "ukrpor".to_string(),     // country.script:2857
        _ => format!("{}por", common_name(cid)), // country.script:2859
    }
}

/// Башня нации (`country.script:2867-2868`); у Украины башни нет.
pub fn tower_sid(cid: u8) -> Option<String> {
    if sid_by_cid(cid) == Some("ukr") {
        None
    } else {
        Some(format!("{}tow", common_name(cid)))
    }
}

// ---- доступность --------------------------------------------------------------

/// Результат `_country_IsCountryAvailable` (`country.script:4227-4279`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Availability {
    pub visible_in_editor: bool,
    pub visible_in_mp: bool,
    pub playable: bool,
}

/// Доступность нации при заданном наборе DLC (`country.script:4227-4279`).
///
/// Оригинал дополнительно смотрит на `_net_IsReplay` и
/// `gRecordGeneratorVersion`: для sax/bav/por/hun/pie/swi условие содержит
/// `or (not _net_IsReplay)` (`country.script:4247, 4253, 4259`), то есть в
/// живой игре они доступны всегда, независимо от DLC. Реплеи оригинала мы не
/// проигрываем, поэтому зафиксирована ветка живой игры (`_net_IsReplay =
/// False`) — как и предложено в `docs/spec/nations.md` §12.7.
/// Единственная нация с реальным гейтом — Шотландия: там `and`, а не `or`
/// (`country.script:4265`).
///
/// `tat`/`lit` в `case` не перечислены — остаются недоступными
/// (`country.script:4244-4270`), см. `docs/design/m4-nations.md`.
pub fn availability(cid: u8, dlcs: u8) -> Availability {
    let mut a = Availability::default();
    // country.script:4233
    let Some(sid) = sid_by_cid(cid) else {
        return a;
    };
    if cid == COUNTRY_IND_MIS {
        // country.script:4235-4236: только редактор, играть нельзя.
        a.visible_in_editor = true;
        return a;
    }
    if cid < MAX_COUNTRY_COUNT_RELEASE {
        a.playable = true; // country.script:4239-4240
    } else {
        match sid {
            "net" | "den" => a.playable = true, // country.script:4245
            // country.script:4246-4263: ветка `not _net_IsReplay`.
            "sax" | "bav" | "por" | "hun" | "pie" | "swi" => a.playable = true,
            // country.script:4264-4269: exp1 обязателен.
            "sco" => {
                if dlcs & dlc::EXP1 != 0 {
                    a.playable = true;
                } else {
                    a.visible_in_mp = true;
                }
            }
            // tat, lit — в case не перечислены.
            _ => {}
        }
    }
    if a.playable {
        // country.script:4272-4276
        a.visible_in_editor = true;
        a.visible_in_mp = true;
    }
    a
}

// ---- структуры данных ----------------------------------------------------------

/// Член нации: одна запись `country.members[ind]` плюс то, что вызов
/// `_country_AddMember` разложил по другим массивам (`country.script:326-337`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// Имя прототипа; индекс в [`Nation::members`] = id объекта.
    pub sid: String,
    /// `gc_ai_unit_*` (dmscript.global:341-398).
    pub airole: u8,
    /// Присутствие sid в плоском `country.enabled` (`country.script:332-333`):
    /// разрешено ли производство. У члена с `enabled = false` объект можно
    /// поставить в редакторе, но не построить/нанять.
    pub enabled: bool,
    /// Категория палитры редактора, [`category`]; `-1` — не показывать.
    pub category: i8,
    /// Приоритет внутри категории (больше — левее/выше).
    pub priority: i16,
}

/// Запись палитры редактора: `country.editorplace[category][i]`
/// (`country.script:303-322`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaletteEntry {
    pub sid: String,
    pub priority: i16,
}

/// Продукт производителя: иконка в сетке панели производства.
/// `(x, y)` — прямые координаты клетки (`showunitcontrol.inc:1223-1224`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProduceSlot {
    pub sid: String,
    pub x: u8,
    pub y: u8,
}

/// `country.fixedproduce[i]` (`dmscript.global:1856-1864`): «в здании/у юнита
/// `producer` производится вот это».
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixedProduce {
    pub producer: String,
    pub build: Vec<ProduceSlot>,
}

/// `country.accesscontrol[i]` (`dmscript.global:1866-1869`): требования к
/// производству объекта/выполнению апгрейда. До 8 требований
/// ([`MAX_ACCESS_CONTROL_REQS`]), из `fixedproduce`-обёртки приходит до трёх
/// (`country.script:519-521`).
///
/// Требование — sid члена нации (должен быть построен ≥1,
/// `player.script:396`) или sid апгрейда (должен быть `done`,
/// `player.script:427`). Требование, которого нет ни там, ни там, оригинал
/// логирует и **считает выполненным** (`player.script:437-440`) — так у
/// Шотландии работает несуществующий `scocen.1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessControl {
    pub sid: String,
    pub req: Vec<String>,
}

/// `country.unitlock[i]` (`country.script:552-561`): лимит на количество.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitLock {
    pub sid: String,
    pub lock_sid: String,
    pub count: u32,
}

/// Типы эффекта апгрейда `gc_upg_type_*` (`dmscript.global:737-764`).
/// Перечислены ВСЕ, даже те, чей эффект ядро пока не применяет: тип — часть
/// данных нации, а не список возможностей ядра.
pub mod upg_type {
    pub const NONE: u8 = 0;
    pub const LIFEPERC: u8 = 1;
    pub const DAMAGE: u8 = 2;
    pub const DAMAGEPERC: u8 = 3;
    pub const PROTECTION: u8 = 4;
    pub const SHIELD: u8 = 5;
    pub const ENABLEUNIT: u8 = 6;
    pub const EFFECTFOOD: u8 = 7;
    pub const EFFECTFOODPERC: u8 = 8;
    pub const EFFECTWOOD: u8 = 9;
    pub const EFFECTWOODPERC: u8 = 10;
    pub const EFFECTSTONE: u8 = 11;
    pub const EFFECTSTONEPERC: u8 = 12;
    pub const PRICEPERC: u8 = 13;
    pub const BUILDTIMEPERC: u8 = 14;
    pub const ATTPAUSEPERC: u8 = 15;
    pub const ATTRANGEPERC: u8 = 16;
    pub const ATTDISPERTIONPERC: u8 = 17;
    pub const HEALING: u8 = 18;
    pub const FISHINGPERC: u8 = 19;
    pub const GEOLOGY: u8 = 20;
    pub const BALLOON: u8 = 21;
    pub const SPEEDPERC: u8 = 22;
    pub const FIELDLIFEPERC: u8 = 23;
    pub const SINGLE_INSIDE: u8 = 24;
    pub const SINGLE_INSIDE_MINE: u8 = 25;
    pub const SINGLE_ATTPAUSEPERC: u8 = 26;
    pub const SINGLE_BUILDGATE: u8 = 27;
}

/// `TCountryUpgrade` (`dmscript.global:1828-1852`), заполняется
/// `_country_SetUpgrade` (`country.script:619-652`).
///
/// Дерево перенесено ЦЕЛИКОМ — и глобальная часть (`country.script:3434-3997`),
/// и юнитские паки (`:779-2211`): у Австрии 255 записей, всего по 24 нациям
/// 4637. Источник — [`crate::upgrade_table`].
///
/// Какие типы эффекта ядро умеет ПРИМЕНИТЬ — вопрос `sim::upgrade`, а не
/// данных: тип и величина здесь есть у всех записей.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upgrade {
    /// sid апгрейда; часть до первой точки — sid здания-«места»
    /// (`country.script:661-663`, комментарий `country.script:3132`).
    pub id: String,
    pub level: i32,
    /// `gc_upg_tooltiptype_*` (dmscript.global:766-774).
    pub tooltip_type: u8,
    /// `gc_upg_type_*` (dmscript.global:737-764).
    pub itype: u8,
    pub value: i64,
    pub enabled: bool,
    /// Аргумент `time` — кадры оригинала по 1/32 с
    /// (`_misc_FramesToTime`, `misc.script:470-474`).
    pub time_frames: i64,
    pub x: u8,
    pub y: u8,
    /// Индексы `gc_resource_type_*`, 0 = none (dmscript.global:791-797).
    pub price: [i64; NUM_PRICE_SLOTS],
    /// `iarrparam1`: виды оружия (dmscript.global:788).
    pub iarrparam1: [i32; NUM_UPGRADE_WEAPON_KINDS],
    /// `sarrparam2`: цели эффекта (dmscript.global:789).
    pub sarrparam2: Vec<String>,
    /// `bindividual`: апгрейд выполняется каждым экземпляром здания отдельно
    /// (`player.script:1699-1703`).
    pub individual: bool,
}

/// `country.upgradeplace[i]` (`country.script:565-597`): апгрейды одного
/// здания (панель постройки).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradePlace {
    pub building_sid: String,
    pub upgrades: Vec<String>,
}

/// Пара `upgradelinks` (`country.script:715-731`): выполнение `from`
/// открывает `to`; пустой `to` — обрыв цепочки (`country.script:3748`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeLink {
    pub from: String,
    pub to: String,
}

/// `country.officers[i]` (`dmscript.global:1876-1881`): офицерский строй.
/// Пусто в этом срезе — `country.script:2215-2567` не переносился.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficerFormation {
    pub officer_sid: String,
    pub drummer_sid: String,
    pub units: Vec<String>,
    pub formations: Vec<String>,
}

/// Нация целиком — то, что `_country_Init` (`country.script:2571-3999`)
/// собирает в `gCountry[cid]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nation {
    pub cid: u8,
    pub sid: String,
    /// Ростер; индекс = id прототипа, `members[0].sid == "null"`.
    pub members: Vec<Member>,
    /// Плоский `country.enabled` в порядке добавления
    /// (`country.script:272-283`).
    ///
    /// **Расхождение с оригиналом (сознательное).** В оригинале эффект
    /// апгрейда `enableunit` дописывает сюда, в **глобальные** данные нации
    /// (`player.script:1807-1811`), из-за чего разблокировка юнита одним
    /// игроком видна всем игрокам этой нации. У нас этот список —
    /// неизменяемый справочник, а разблокировка обязана быть состоянием
    /// игрока: глобальный флаг, взводимый любым игроком, размазывает
    /// детерминизм по порядку прихода команд и несовместим с lockstep.
    /// Подробности — `docs/design/m4-nations.md`.
    pub enabled: Vec<String>,
    /// Палитра редактора по категориям (`country.script:303-322`); порядок
    /// внутри категории — порядок объявления, отрисовка — [`Nation::palette_ordered`].
    pub editor_palette: [Vec<PaletteEntry>; NUM_PALETTE_CATEGORIES],
    /// «Что где производится» (`country.script:2911-3116`).
    pub fixed_produce: Vec<FixedProduce>,
    /// Требования (`country.script:496-529`).
    pub access_control: Vec<AccessControl>,
    /// Лимиты по количеству (`country.script:3118-3129`).
    pub unit_lock: Vec<UnitLock>,
    /// Дерево апгрейдов (`docs/spec/upgrades.md`), порядок = порядок вызовов.
    pub upgrades: Vec<Upgrade>,
    /// Группировка апгрейдов по зданию-панели.
    pub upgrade_places: Vec<UpgradePlace>,
    /// Связи «выполнил — открылся».
    pub upgrade_links: Vec<UpgradeLink>,
    /// «Личные» апгрейды (`country.script:733-755`), поведения не задают.
    pub private_upgrades: Vec<String>,
    /// Долг: офицерские строи (`country.script:2215-2567`).
    pub officers: Vec<OfficerFormation>,
}

impl Nation {
    /// sid → id прототипа. Неизвестное имя даёт 0 — слот `null`
    /// (`_unit_ConvertObjSIDToID`, `unit.script:441-451`).
    pub fn id_of(&self, sid: &str) -> u16 {
        self.members
            .iter()
            .position(|m| m.sid == sid)
            .unwrap_or(0)
            .min(u16::MAX as usize) as u16
    }

    /// id прототипа → sid; вне ростера — пустая строка.
    pub fn sid_of(&self, id: u16) -> &str {
        self.members
            .get(usize::from(id))
            .map(|m| m.sid.as_str())
            .unwrap_or("")
    }

    /// `_country_IsCountryMember` (`country.script:341-358`): пустое имя —
    /// не член.
    pub fn is_member(&self, sid: &str) -> bool {
        !sid.is_empty() && self.members.iter().any(|m| m.sid == sid)
    }

    pub fn member(&self, sid: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.sid == sid)
    }

    /// `_country_GetEnabledIndexBySID(...) > -1` (`country.script:285-299`,
    /// проверка производства — `player.script:349`).
    pub fn is_enabled(&self, sid: &str) -> bool {
        self.enabled.iter().any(|s| s == sid)
    }

    /// Палитра категории в порядке объявления.
    pub fn palette(&self, category: i8) -> &[PaletteEntry] {
        if (0..NUM_PALETTE_CATEGORIES as i8).contains(&category) {
            &self.editor_palette[category as usize]
        } else {
            &[]
        }
    }

    /// Палитра категории в порядке отрисовки: по убыванию приоритета, при
    /// равном — по возрастанию индекса объявления
    /// (`showeditorcontrol.inc:170-195`).
    pub fn palette_ordered(&self, category: i8) -> Vec<&PaletteEntry> {
        let mut v: Vec<&PaletteEntry> = self.palette(category).iter().collect();
        // Стабильная сортировка сохраняет порядок объявления при равенстве.
        v.sort_by_key(|e| std::cmp::Reverse(e.priority));
        v
    }

    /// Что производит объект `producer`.
    pub fn produce_of(&self, producer: &str) -> Option<&FixedProduce> {
        self.fixed_produce.iter().find(|f| f.producer == producer)
    }

    /// Требования к производству объекта / выполнению апгрейда.
    pub fn requirements(&self, sid: &str) -> &[String] {
        self.access_control
            .iter()
            .find(|a| a.sid == sid)
            .map(|a| a.req.as_slice())
            .unwrap_or(&[])
    }

    /// Лимит на количество объекта, если он задан.
    pub fn lock_of(&self, sid: &str) -> Option<&UnitLock> {
        self.unit_lock.iter().find(|l| l.sid == sid)
    }

    pub fn availability(&self, dlcs: u8) -> Availability {
        availability(self.cid, dlcs)
    }

    pub fn common_name(&self) -> &'static str {
        common_name(self.cid)
    }
    pub fn mill(&self) -> String {
        mill_sid(self.cid)
    }
    pub fn storehouse(&self) -> String {
        storehouse_sid(self.cid)
    }
    pub fn market(&self) -> String {
        market_sid(self.cid)
    }
    pub fn port(&self) -> String {
        port_sid(self.cid)
    }
    pub fn tower(&self) -> Option<String> {
        tower_sid(self.cid)
    }
}

// ---- сборка ---------------------------------------------------------------------

/// Накопитель `_country_Init`: повторяет побочные эффекты
/// `_country_AddMember` (`country.script:326-337`).
struct Builder {
    cid: u8,
    members: Vec<Member>,
    enabled: Vec<String>,
    palette: [Vec<PaletteEntry>; NUM_PALETTE_CATEGORIES],
    fixed_produce: Vec<FixedProduce>,
    access_control: Vec<AccessControl>,
    unit_lock: Vec<UnitLock>,
    upgrades: Vec<Upgrade>,
    upgrade_places: Vec<UpgradePlace>,
    upgrade_links: Vec<UpgradeLink>,
    private_upgrades: Vec<String>,
}

impl Builder {
    fn new(cid: u8) -> Self {
        Builder {
            cid,
            members: Vec::new(),
            enabled: Vec::new(),
            palette: Default::default(),
            fixed_produce: Vec::new(),
            access_control: Vec::new(),
            unit_lock: Vec::new(),
            upgrades: Vec::new(),
            upgrade_places: Vec::new(),
            upgrade_links: Vec::new(),
            private_upgrades: Vec::new(),
        }
    }

    /// `_country_AddMember` (`country.script:326-337`).
    fn add(&mut self, sid: &str, enabled: bool, category: i8, priority: i16, airole: u8) {
        debug_assert!(
            self.members.len() < MAX_MEMBERS,
            "members[out of bounds] (country.script:328-329)"
        );
        self.members.push(Member {
            sid: sid.to_string(),
            airole,
            enabled,
            category,
            priority,
        });
        if enabled {
            // _country_AddEnabled: дубликаты не создаются (country.script:277).
            if !self.enabled.iter().any(|s| s == sid) {
                self.enabled.push(sid.to_string());
            }
        }
        if category != category::NONE {
            // _country_AddMemberEditorPlace (country.script:303-322).
            self.palette[category as usize].push(PaletteEntry {
                sid: sid.to_string(),
                priority,
            });
        }
    }

    /// Вызов `_country_AddMember` под условием `if (...) then`.
    fn add_if(&mut self, cond: bool, sid: &str, enabled: bool, category: i8, pri: i16, role: u8) {
        if cond {
            self.add(sid, enabled, category, pri, role);
        }
    }

    fn is_member(&self, sid: &str) -> bool {
        !sid.is_empty() && self.members.iter().any(|m| m.sid == sid)
    }

    /// `_country_AddFixedProduceWithAccessControl` (`country.script:510-529`):
    /// запись появляется, только если членами нации являются и производитель,
    /// и продукт (`country.script:512`); пустые требования пропускаются
    /// (`country.script:519-521`).
    fn produce(&mut self, producer: &str, product: &str, x: u8, y: u8, reqs: &[&str]) {
        if !self.is_member(producer) || !self.is_member(product) {
            return;
        }
        match self
            .fixed_produce
            .iter_mut()
            .find(|f| f.producer == producer)
        {
            Some(f) => f.build.push(ProduceSlot {
                sid: product.to_string(),
                x,
                y,
            }),
            None => {
                debug_assert!(self.fixed_produce.len() < MAX_FIXED_PRODUCE);
                self.fixed_produce.push(FixedProduce {
                    producer: producer.to_string(),
                    build: vec![ProduceSlot {
                        sid: product.to_string(),
                        x,
                        y,
                    }],
                });
            }
        }
        // _country_AddAccessControl: счётчик требований локальный и стартует
        // с нуля на каждый вызов — повторный вызов для того же продукта
        // перезаписывает требования с начала (country.script:515-527).
        let reqs: Vec<String> = reqs
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| r.to_string())
            .collect();
        if reqs.is_empty() {
            return;
        }
        debug_assert!(reqs.len() <= MAX_ACCESS_CONTROL_REQS);
        match self.access_control.iter_mut().find(|a| a.sid == product) {
            Some(a) => {
                for (i, r) in reqs.into_iter().enumerate() {
                    if i < a.req.len() {
                        a.req[i] = r;
                    } else {
                        a.req.push(r);
                    }
                }
            }
            None => {
                debug_assert!(self.access_control.len() < MAX_ACCESS_CONTROL);
                self.access_control.push(AccessControl {
                    sid: product.to_string(),
                    req: reqs,
                });
            }
        }
    }

    // ---- апгрейды ------------------------------------------------------

    /// Готовая запись апгрейда из сгенерированной таблицы
    /// ([`crate::upgrade_table`]): регистрация в панели постройки и в
    /// `accesscontrol` — как в `_country_AddUpgrade` (`country.script:661-667`)
    /// и `_country_AddUpgradeWithAccessControl` (`:702-709`).
    ///
    /// Ручных конструкторов апгрейда здесь больше нет: числа берутся
    /// машинно, а не транскрипцией (см. блок UPGRADES в [`nation`]).
    fn upgrade_record(&mut self, u: Upgrade, reqs: Vec<String>) {
        debug_assert!(self.upgrades.len() < MAX_UPGRADES);
        let id = u.id.clone();
        let place = id.split('.').next().unwrap_or(&id).to_string();
        self.upgrades.push(u);
        match self
            .upgrade_places
            .iter_mut()
            .find(|p| p.building_sid == place)
        {
            Some(p) => p.upgrades.push(id.clone()),
            None => {
                debug_assert!(self.upgrade_places.len() < MAX_UPGRADE_PLACE);
                self.upgrade_places.push(UpgradePlace {
                    building_sid: place,
                    upgrades: vec![id.clone()],
                });
            }
        }
        if reqs.is_empty() {
            return;
        }
        debug_assert!(reqs.len() <= MAX_ACCESS_CONTROL_REQS);
        match self.access_control.iter_mut().find(|a| a.sid == id) {
            Some(a) => a.req = reqs,
            None => self
                .access_control
                .push(AccessControl { sid: id, req: reqs }),
        }
    }

    /// `_country_AddUnitLock` (`country.script:550-561`).
    fn lock(&mut self, sid: &str, lock_sid: &str, count: u32) {
        if self.is_member(sid) && self.is_member(lock_sid) {
            debug_assert!(self.unit_lock.len() < MAX_UNIT_LOCK);
            self.unit_lock.push(UnitLock {
                sid: sid.to_string(),
                lock_sid: lock_sid.to_string(),
                count,
            });
        }
    }

    fn finish(self) -> Nation {
        Nation {
            cid: self.cid,
            sid: COUNTRY_SIDS[usize::from(self.cid)].to_string(),
            members: self.members,
            enabled: self.enabled,
            editor_palette: self.palette,
            fixed_produce: self.fixed_produce,
            access_control: self.access_control,
            unit_lock: self.unit_lock,
            upgrades: self.upgrades,
            upgrade_places: self.upgrade_places,
            upgrade_links: self.upgrade_links,
            private_upgrades: self.private_upgrades,
            officers: Vec::new(),
        }
    }
}

/// Все 24 нации в порядке cid.
pub fn all() -> Vec<Nation> {
    (0..NUM_COUNTRIES as u8).map(build).collect()
}

/// Одна нация — `_country_Init(cid)` (`country.script:2571-3999`), секции
/// MEMBERS / FIXED PRODUCE / UNIT LOCK.
///
/// # Panics
/// Если `cid >= NUM_COUNTRIES`.
pub fn build(cid: u8) -> Nation {
    assert!(
        usize::from(cid) < NUM_COUNTRIES,
        "cid вне [0, {NUM_COUNTRIES})"
    );
    use ai_role as ai;
    use category::{
        ARTILLERY as ART, BUILDINGS as BLD, CAVALRY as CAV, DIPLOMATIC as DIP, INFANTRY as INF,
        NONE as NOCAT, SHIPS as SHIP,
    };
    use flag::*;

    let csid = COUNTRY_SIDS[usize::from(cid)];
    let flags = 1u32 << cid;
    let has = |m: &[u32]| m.iter().any(|f| flags & f != 0);
    let mut b = Builder::new(cid);

    // ---- MEMBERS (country.script:2608-2909) --------------------------------
    b.add("null", false, NOCAT, 0, ai::NONE); // country.script:2610

    if has(&[MIS]) {
        // country.script:2612-2637: сценарная нация — отдельный короткий набор.
        b.add("peaaus", true, INF, 32, ai::PEASANT); // 2614
        b.add("misdonkey", true, INF, 0, ai::NONE); // 2615
        b.add("misflagman", true, INF, 0, ai::NONE); // 2616
        b.add("misgeneral", true, INF, 0, ai::NONE); // 2617
        b.add("mistrader", true, INF, 0, ai::NONE); // 2618
        b.add("misblg", true, BLD, 15, ai::NONE); // 2619
        b.add("misblg2", true, BLD, 15, ai::NONE); // 2620
        b.add("miscauldron", true, BLD, 15, ai::NONE); // 2621
        b.add("mischest1", true, BLD, 15, ai::NONE); // 2622
        b.add("mischest2", true, BLD, 15, ai::NONE); // 2623
        b.add("miswel1", true, BLD, 15, ai::NONE); // 2624
        b.add("miswel2", true, BLD, 15, ai::NONE); // 2625
        b.add("miswel3", true, BLD, 15, ai::NONE); // 2626
        b.add("misyurt", true, BLD, 15, ai::NONE); // 2627
        b.add("mistent", true, BLD, 15, ai::NONE); // 2628
        b.add("miscommandcenter", true, BLD, 15, ai::NONE); // 2629

        // country.script:2631-2637: единственный fixedproduce нации mis.
        b.produce("peaaus", "misblg", 6, 0, &[]); // 2635
        b.produce("peaaus", "misblg2", 7, 0, &[]); // 2636
        return b.finish();
    }

    // country.script:2641-2644: имена, используемые как требования.
    let century18 = format!("{csid}cen.1");
    let enable_frigate = format!("{csid}aca.6");
    let enable_battleship = format!("{csid}aca.29");
    let enable_multicannon = format!("{csid}aca.19");

    // peasants (country.script:2654-2662)
    b.add_if(
        has(&[AUS, PRU, BAV, SAX, SWI]),
        "peaaus",
        true,
        INF,
        32,
        ai::PEASANT,
    ); // 2655
    b.add_if(has(&[UKR]), "peaukr", true, INF, 32, ai::PEASANT); // 2656
    b.add_if(has(&[RUS]), "pearus", true, INF, 32, ai::PEASANT); // 2657
    b.add_if(has(&[POL, HUN]), "peapol", true, INF, 32, ai::PEASANT); // 2658
    b.add_if(
        has(&[SPA, VEN, POR, PIE]),
        "peaspa",
        true,
        INF,
        32,
        ai::PEASANT,
    ); // 2659
    b.add_if(has(&[TUR, ALG]), "peatur", true, INF, 32, ai::PEASANT); // 2660
    b.add_if(
        has(&[FRA, ENG, SWE, DEN, NET]),
        "peaeng",
        true,
        INF,
        32,
        ai::PEASANT,
    ); // 2661
    b.add_if(has(&[SCO]), "peasco", true, INF, 32, ai::PEASANT); // 2662

    // infantry / melee (country.script:2664-2687)
    b.add_if(has(&[POL]), "pikemanpol", true, INF, 31, ai::INFANTRY17); // 2666
    b.add_if(has(&[RUS]), "pikemanrus", true, INF, 31, ai::INFANTRY17); // 2667
    if has(&[TUR]) {
        b.add("pikemantur", true, INF, 31, ai::INFANTRY17); // 2670
        b.add("lightinfantry", true, INF, 30, ai::UNIQ_INF17); // 2671
    }
    if has(&[ALG]) {
        // country.script:2673: у Алжира роли ИИ переставлены местами.
        b.add("pikemantur", true, INF, 31, ai::UNIQ_INF17); // 2675
        b.add("lightinfantry", true, INF, 30, ai::INFANTRY17); // 2676
    }
    if has(&[AUS]) {
        b.add("pikeman", true, INF, 31, ai::INFANTRY17); // 2680
        b.add("roundshier", true, INF, 30, ai::UNIQ_INF17); // 2681
    }
    b.add_if(has(&[SCO]), "pikemansco", true, INF, 31, ai::INFANTRY17); // 2684
    b.add_if(
        has(&[FRA, ENG, SPA, SWE, PRU, VEN, DEN, NET, BAV, SAX, HUN, PIE]),
        "pikeman",
        !has(&[SPA]), // enabled = (not spa)
        INF,
        31,
        ai::INFANTRY17,
    ); // 2685
    b.add_if(has(&[POR]), "pikemanpor", true, INF, 31, ai::INFANTRY17); // 2686
    b.add_if(has(&[SWI]), "pikemanswi", true, INF, 31, ai::INFANTRY17); // 2687

    // 18 century melee (country.script:2688-2690)
    b.add_if(has(&[SWE]), "pikeman18swe", true, INF, 24, ai::PIKEMAN18); // 2689
    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, RUS, POL, PRU, VEN, DEN, NET, BAV, SAX, POR, HUN, PIE, SWI,
        ]),
        "pikeman18",
        true,
        INF,
        24,
        ai::PIKEMAN18,
    ); // 2690

    // shooters (country.script:2691-2702)
    b.add_if(has(&[POL]), "musketeerpol", true, INF, 28, ai::MUSK17); // 2692
    b.add_if(has(&[RUS]), "strelet", true, INF, 28, ai::MUSK17); // 2693
    b.add_if(has(&[AUS]), "musketeeraus", true, INF, 28, ai::MUSK17); // 2694
    b.add_if(has(&[SPA]), "musketeerspa", true, INF, 28, ai::MUSK17); // 2695
    b.add_if(has(&[UKR]), "serdiuk", true, INF, 28, ai::MUSK17); // 2696
    b.add_if(has(&[TUR]), "jannisary", true, INF, 28, ai::MUSK17); // 2697
    b.add_if(has(&[ALG]), "archer", true, INF, 28, ai::ARCHER); // 2698
    b.add_if(has(&[NET]), "musketeernet", true, INF, 28, ai::MUSK17); // 2699
    b.add_if(
        has(&[FRA, ENG, SWE, PRU, VEN, DEN, BAV, SAX, POR, PIE, SWI]),
        "musketeer",
        true,
        INF,
        28,
        ai::MUSK17,
    ); // 2700
    b.add_if(has(&[SCO]), "musketeersco", true, INF, 28, ai::MUSK17); // 2701
    b.add_if(has(&[HUN]), "gauduk", true, INF, 28, ai::MUSK17); // 2702

    // scotland castle specials (country.script:2703-2705)
    b.add_if(has(&[SCO]), "archersco", true, INF, 28, ai::MUSK18); // 2704
    b.add_if(has(&[SCO]), "swordsmansco", true, INF, 28, ai::UNIQ_INF18); // 2705

    // 18 century musketeers (country.script:2706-2711)
    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, RUS, POL, SWE, VEN, NET, POR, HUN, PIE, SWI,
        ]),
        "musketeer18",
        true,
        INF,
        22,
        ai::MUSK18,
    ); // 2707
    b.add_if(has(&[PRU]), "musketeer18pru", true, INF, 22, ai::MUSK18); // 2708
    b.add_if(has(&[DEN]), "musketeer18den", true, INF, 22, ai::MUSK18); // 2709
    b.add_if(has(&[BAV]), "musketeer18bav", true, INF, 22, ai::MUSK18); // 2710
    b.add_if(has(&[SAX]), "musketeer18sax", true, INF, 22, ai::MUSK18); // 2711

    // 18 century shooters (country.script:2712-2718)
    b.add_if(has(&[AUS]), "pandur", true, INF, 23, ai::UNIQ_INF18); // 2713
    b.add_if(has(&[FRA]), "chasseur", true, INF, 23, ai::UNIQ_INF18); // 2714
    b.add_if(has(&[ENG]), "highlander", true, INF, 23, ai::UNIQ_INF18); // 2715
    b.add_if(has(&[POR]), "jagerpor", true, INF, 23, ai::UNIQ_INF18); // 2716
    b.add_if(has(&[SWI]), "jagerswi", true, INF, 23, ai::UNIQ_INF18); // 2717
    b.add_if(has(&[HUN]), "pandurhun", true, INF, 23, ai::UNIQ_INF18); // 2718

    // 18 century grenadiers (country.script:2719-2724)
    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, RUS, POL, SWE, PRU, VEN, NET, POR, PIE, SWI,
        ]),
        "grenadier",
        !has(&[PRU]), // enabled = (not pru)
        INF,
        21,
        ai::GRENADIER,
    ); // 2720
    b.add_if(has(&[DEN]), "grenadierden", true, INF, 22, ai::GRENADIER); // 2721
    b.add_if(has(&[BAV]), "grenadierbav", true, INF, 22, ai::GRENADIER); // 2722
    b.add_if(has(&[SAX]), "grenadiersax", true, INF, 22, ai::GRENADIER); // 2723
    b.add_if(has(&[HUN]), "grenadierhun", true, INF, 22, ai::GRENADIER); // 2724

    // support (country.script:2725-2744)
    b.add_if(has(&[RUS]), "officerrus", true, INF, 26, ai::OFFICER17); // 2726
    b.add_if(has(&[TUR, ALG]), "officertur", true, INF, 26, ai::OFFICER17); // 2727
    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, POL, SWE, PRU, VEN, DEN, NET, BAV, SAX, POR, HUN, PIE, SWI,
        ]),
        "officer",
        true,
        INF,
        26,
        ai::OFFICER17,
    ); // 2728
    b.add_if(has(&[SCO]), "officersco", true, INF, 26, ai::OFFICER17); // 2729

    b.add_if(has(&[RUS]), "drummerrus", true, INF, 25, ai::DRUMMER17); // 2731
    b.add_if(has(&[TUR, ALG]), "drummertur", true, INF, 25, ai::DRUMMER17); // 2732
    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, POL, SWE, PRU, VEN, DEN, NET, BAV, SAX, POR, HUN, PIE, SWI,
        ]),
        "drummer",
        true,
        INF,
        25,
        ai::DRUMMER17,
    ); // 2733
       // Волынщик Шотландии — барабанщик XVII в. (у Англии он же ниже, XVIII в.).
    b.add_if(has(&[SCO]), "bagpiper", true, INF, 25, ai::DRUMMER17); // 2734

    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, POL, SWE, PRU, VEN, RUS, DEN, NET, BAV, SAX, POR, HUN, PIE, SWI,
        ]),
        "officer18",
        true,
        INF,
        20,
        ai::OFFICER18,
    ); // 2736

    b.add_if(has(&[ENG]), "bagpiper", true, INF, 19, ai::DRUMMER18); // 2738
    b.add_if(
        has(&[
            AUS, FRA, SPA, POL, SWE, PRU, VEN, RUS, DEN, NET, BAV, SAX, POR, HUN, PIE, SWI,
        ]),
        "drummer18",
        true,
        INF,
        19,
        ai::DRUMMER18,
    ); // 2739

    b.add_if(has(&[RUS, UKR]), "pope", true, INF, 16, ai::PRIEST); // 2741
    b.add_if(has(&[TUR, ALG]), "mullah", true, INF, 16, ai::PRIEST); // 2742
    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, POL, SWE, PRU, VEN, DEN, NET, BAV, SAX, SCO, POR, HUN, SWI,
        ]),
        "priest",
        true,
        INF,
        16,
        ai::PRIEST,
    ); // 2743
    b.add_if(has(&[PIE]), "padre", true, INF, 16, ai::PRIEST); // 2744

    // cavalry / light (country.script:2745-2754)
    b.add_if(has(&[UKR]), "cossacksich", true, CAV, 30, ai::UNIQ_CAV17); // 2747
    b.add_if(has(&[POL]), "wingedhussar", true, CAV, 32, ai::REITAR); // 2748
    b.add_if(has(&[AUS]), "croat", true, CAV, 30, ai::UNIQ_CAV17); // 2749
    b.add_if(has(&[SCO]), "raidersco", true, CAV, 30, ai::UNIQ_CAV17); // 2750
    b.add_if(has(&[HUN]), "hussarhun", true, CAV, 30, ai::UNIQ_CAV17); // 2751
    b.add_if(has(&[PRU]), "hussarpru", true, CAV, 19, ai::HUSSAR); // 2752
    b.add_if(has(&[SWI]), "hussarswi", true, CAV, 19, ai::HUSSAR); // 2753
    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, RUS, POL, SWE, VEN, DEN, NET, BAV, SAX, POR, PIE,
        ]),
        "hussar",
        true,
        CAV,
        19,
        ai::HUSSAR,
    ); // 2754

    // cavalry / heavy (country.script:2756-2775)
    b.add_if(has(&[SWE]), "reiterswe", true, CAV, 32, ai::REITAR); // 2757
    b.add_if(has(&[POL]), "reiterpol", true, CAV, 32, ai::UNIQ_CAV17); // 2758
    b.add_if(has(&[SAX]), "guardcavalrysax", true, CAV, 32, ai::REITAR); // 2759
    if has(&[UKR]) {
        b.add("cossackregister", true, CAV, 31, ai::REITAR); // 2762
        b.add("hetman", true, CAV, 20, ai::NONE); // 2763
    }
    if has(&[RUS]) {
        b.add("cossackdon", true, CAV, 31, ai::UNIQ_CAV17); // 2767
        b.add("vityaz", true, CAV, 32, ai::REITAR); // 2768
    }
    b.add_if(has(&[TUR]), "spakh", true, CAV, 31, ai::REITAR); // 2770
    b.add_if(has(&[ALG]), "mameluke", true, CAV, 31, ai::REITAR); // 2771
    b.add_if(has(&[SCO]), "lancersco", true, CAV, 31, ai::REITAR); // 2772
    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, PRU, VEN, DEN, NET, BAV, SAX, POR, HUN, PIE, SWI,
        ]),
        "reiter",
        true,
        CAV,
        32,
        ai::REITAR,
    ); // 2773

    b.add_if(
        has(&[
            AUS, FRA, ENG, SPA, RUS, POL, SWE, PRU, VEN, DEN, NET, BAV, SAX, POR, HUN, PIE, SWI,
        ]),
        "cuirassier",
        !has(&[SAX]), // enabled = (not sax)
        CAV,
        20,
        ai::CUIRASSIER,
    ); // 2775

    // cavalry / shooters (country.script:2776-2784)
    b.add_if(has(&[FRA]), "kingmusketeer", true, CAV, 29, ai::UNIQ_CAV17); // 2777
    b.add_if(
        has(&[
            AUS, ENG, SPA, POL, SWE, PRU, VEN, FRA, DEN, NET, BAV, SAX, POR, HUN, PIE, SWI,
        ]),
        "dragoon",
        !has(&[POL]), // enabled = (not pol)
        CAV,
        29,
        ai::DRAGOON17,
    ); // 2778
    b.add_if(has(&[TUR]), "tatar", true, CAV, 29, ai::UNIQ_CAV17); // 2779

    b.add_if(has(&[FRA]), "dragoon18fra", true, CAV, 18, ai::DRAGUN18); // 2781
    b.add_if(has(&[NET]), "dragoon18net", true, CAV, 18, ai::DRAGUN18); // 2782
    b.add_if(has(&[PIE]), "dragoon18pie", true, CAV, 18, ai::DRAGUN18); // 2783
    b.add_if(
        has(&[
            AUS, ENG, SPA, RUS, POL, SWE, PRU, VEN, DEN, BAV, SAX, POR, SWI,
        ]),
        "dragoon18",
        true,
        CAV,
        18,
        ai::DRAGUN18,
    ); // 2784

    // diplomatic (country.script:2785-2793) — есть у всех 23 не-mis наций
    b.add("lightinfantrydip", true, DIP, 32, ai::LIGHT_DIP); // 2786
    b.add("roundshierdip", true, DIP, 31, ai::ROUND_DIP); // 2787
    b.add("grenadierdip", true, DIP, 30, ai::GRENDIP); // 2788

    // country.script:2789-2790: у Алжира роль ИИ обнулена.
    let archerdip_role = if has(&[ALG]) { ai::NONE } else { ai::ARCHER };
    b.add("archerdip", true, DIP, 29, archerdip_role); // 2791
    b.add("cossacksichdip", true, DIP, 28, ai::COSSACKDIP); // 2792
    b.add("dragoon18dip", true, DIP, 27, ai::DRAGUNDIP); // 2793

    // ships (country.script:2794-2812)
    b.add("fishboat", true, SHIP, 32, ai::BOAT); // 2795
    b.add("ferry", true, SHIP, 31, ai::FERRY); // 2796
    b.add_if(!has(&[SCO]), "galley", true, SHIP, 29, ai::GALLEY); // 2797
    if has(&[
        AUS, FRA, ENG, SPA, RUS, POL, SWE, PRU, VEN, DEN, NET, BAV, SAX, SCO, POR, HUN, PIE, SWI,
    ]) {
        b.add("yacht", true, SHIP, 30, ai::YACHT); // 2801
        b.add("frigate", true, SHIP, 28, ai::FRIGATE); // 2802
    }
    if has(&[TUR]) {
        b.add("yachttur", true, SHIP, 30, ai::YACHT); // 2806
        b.add("xebec", true, SHIP, 28, ai::FRIGATE); // 2807
    }
    b.add_if(has(&[ALG]), "xebec", true, SHIP, 28, ai::FRIGATE); // 2810
    b.add_if(!has(&[UKR]), "battleship", true, SHIP, 27, ai::LINESHIP); // 2812

    // artillery (country.script:2813-2820)
    b.add("cannon", true, ART, 32, ai::CANNON); // 2814
    b.add("howitzer", true, ART, 31, ai::HOWITZER); // 2815
    b.add("mortar", true, ART, 30, ai::MORTAR); // 2816
    b.add_if(
        !has(&[TUR, ALG, UKR, SCO]),
        "multicannon",
        true,
        ART,
        29,
        ai::MBARREL,
    ); // 2818
    b.add_if(has(&[SCO]), "framegun", true, ART, 29, ai::MBARREL); // 2820

    // buildings (country.script:2822-2833)
    b.add(&format!("{csid}cen"), true, BLD, 18, ai::CENTER); // 2823
    b.add(&format!("{csid}hou"), true, BLD, 32, ai::HOUSE); // 2824
    b.add(&format!("{csid}bla"), true, BLD, 24, ai::SMITH); // 2825
    b.add(&format!("{csid}sta"), true, BLD, 23, ai::STABLE); // 2826
    b.add(&format!("{csid}tem"), true, BLD, 28, ai::TEMPLE); // 2827
    b.add(&format!("{csid}aca"), true, BLD, 21, ai::ACADEMI); // 2828
    b.add(&format!("{csid}dip"), true, BLD, 20, ai::DIPCENTER); // 2829
    b.add(&format!("{csid}bar"), true, BLD, 25, ai::BA17); // 2830
    b.add(&format!("{csid}art"), true, BLD, 22, ai::ARTDEPO); // 2831
    b.add_if(
        !has(&[TUR, ALG, UKR]),
        &format!("{csid}ba2"),
        true,
        BLD,
        19,
        ai::BA18,
    ); // 2833

    // common (country.script:2835-2886)
    let mill = mill_sid(cid);
    let storehouse = storehouse_sid(cid);
    let market = market_sid(cid);
    let port = port_sid(cid);
    b.add(&mill, true, BLD, 31, ai::MILL); // 2860
    b.add(&storehouse, true, BLD, 30, ai::STORE); // 2861
    b.add(&market, true, BLD, 26, ai::MARKET); // 2862
    b.add(&port, true, BLD, 27, ai::PORT); // 2863
    b.add("eurgol", true, BLD, 29, ai::MINEGOLD); // 2864
    b.add("euriro", true, NOCAT, 0, ai::MINEIRON); // 2865
    b.add("eurcoa", true, NOCAT, 0, ai::MINECOAL); // 2866
    if let Some(tower) = tower_sid(cid) {
        b.add(&tower, true, BLD, 15, ai::TOWER); // 2868
    }

    b.add("ukrwwa", true, BLD, 17, ai::NONE); // 2870
    b.add("ukrwga", true, NOCAT, 0, ai::NONE); // 2871
    if !has(&[UKR, TUR, ALG, RUS]) {
        b.add("eurswa", true, BLD, 16, ai::NONE); // 2874
        b.add("eursga", true, NOCAT, 0, ai::NONE); // 2875
    }
    if has(&[TUR, ALG]) {
        b.add("turswa", true, BLD, 16, ai::NONE); // 2879
        b.add("tursga", true, NOCAT, 0, ai::NONE); // 2880
    }
    if has(&[RUS]) {
        b.add("russwa", true, BLD, 16, ai::NONE); // 2884
        b.add("russga", true, NOCAT, 0, ai::NONE); // 2885
    }

    // misc (country.script:2888-2890)
    b.add("field", true, NOCAT, 0, ai::NONE); // 2889
    b.add("unitbox", false, NOCAT, 0, ai::NONE); // 2890 — тестовый, никогда не enabled

    // «new units to preserve indexation put here» (country.script:2892)
    b.add_if(has(&[UKR]), "chaika", true, SHIP, 28, ai::FRIGATE); // 2894

    // early-bird (country.script:2896-2901)
    b.add_if(has(&[TUR]), "archertur", true, INF, 26, ai::ARCHER); // 2898
    b.add("lightcavalry", has(&[HUN]), CAV, 25, ai::UNIQ_CAV17); // 2899 — enabled=(hun)
    b.add("archerturdip", true, DIP, 26, ai::NONE); // 2900
    b.add("lightcavalrydip", true, DIP, 25, ai::NONE); // 2901

    // «new units for already released nations goes here» (country.script:2902)
    b.add_if(has(&[POL]), "dragoonpol", true, CAV, 29, ai::UNIQ_CAV17); // 2904
    b.add_if(has(&[SWE]), "hackapell", true, CAV, 30, ai::UNIQ_CAV17); // 2906
    b.add_if(has(&[PRU]), "grenadierpru", true, INF, 21, ai::GRENADIER); // 2907
    b.add_if(has(&[SPA]), "pikemanspa", true, INF, 31, ai::INFANTRY17); // 2908
    b.add_if(has(&[TUR]), "sipahi", true, CAV, 31, ai::UNIQ_CAV17); // 2909

    // ---- FIXED PRODUCE (country.script:2911-3116) --------------------------
    // Список пишется одинаковым для всех наций и фильтруется по членству
    // (country.script:512), поэтому шаблон один.

    // крестьянин: постройки, сетка 6x3 (country.script:2913-2951).
    // Для tat/lit ни одно условие не сработало и `member` остаётся пустым
    // (country.script:2914) — блок целиком пропускается.
    let peasant = match () {
        _ if has(&[AUS, PRU, BAV, SAX, SWI]) => "peaaus", // 2915
        _ if has(&[UKR]) => "peaukr",                     // 2916
        _ if has(&[RUS]) => "pearus",                     // 2917
        _ if has(&[POL, HUN]) => "peapol",                // 2918
        _ if has(&[SPA, VEN, POR, PIE]) => "peaspa",      // 2919
        _ if has(&[TUR, ALG]) => "peatur",                // 2920
        _ if has(&[FRA, ENG, SWE, DEN, NET]) => "peaeng", // 2921
        _ if has(&[SCO]) => "peasco",                     // 2922
        _ => "",
    };
    let cen = format!("{csid}cen");
    let hou = format!("{csid}hou");
    let bla = format!("{csid}bla");
    let sta = format!("{csid}sta");
    let tem = format!("{csid}tem");
    let aca = format!("{csid}aca");
    let dip = format!("{csid}dip");
    let bar = format!("{csid}bar");
    let ba2 = format!("{csid}ba2");
    let art = format!("{csid}art");
    b.produce(peasant, &cen, 2, 2, &[]); // 2926
    b.produce(peasant, &hou, 0, 0, &[&cen]); // 2927
    b.produce(peasant, &bla, 2, 1, &[&cen]); // 2928
    b.produce(peasant, &sta, 3, 1, &[&bla]); // 2929
    b.produce(peasant, &tem, 4, 0, &[&cen]); // 2930
    b.produce(peasant, &aca, 5, 1, &[&bar]); // 2931
    b.produce(peasant, &dip, 0, 2, &[&aca]); // 2932
    b.produce(peasant, &bar, 1, 1, &[&bla]); // 2933

    // country.script:2934-2937: у Шотландии казарма XVIII в. открывается
    // кузницей, а не эпохой — у неё апгрейда `scocen.1` нет (см. §7 спеки).
    if has(&[SCO]) {
        b.produce(peasant, &ba2, 1, 2, &[&bla]); // 2935
    } else {
        b.produce(peasant, &ba2, 1, 2, &[&century18]); // 2937
    }
    b.produce(peasant, &art, 4, 1, &[&aca]); // 2938
    b.produce(peasant, &mill, 1, 0, &[]); // 2939
    b.produce(peasant, &storehouse, 2, 0, &[&cen]); // 2940
    b.produce(peasant, &market, 0, 1, &[&mill, &storehouse]); // 2941
    if let Some(tower) = tower_sid(cid) {
        b.produce(peasant, &tower, 5, 2, &[&storehouse]); // 2942
    }
    b.produce(peasant, &port, 5, 0, &[&market]); // 2943
    b.produce(peasant, "eurgol", 3, 0, &[]); // 2944

    // country.script:2945-2946: euriro/eurcoa закомментированы — шахты железа
    // и угля напрямую не строятся.
    b.produce(peasant, "ukrwwa", 3, 2, &[&storehouse]); // 2947
    b.produce(peasant, "eurswa", 4, 2, &[&storehouse]); // 2948
    b.produce(peasant, "turswa", 4, 2, &[&storehouse]); // 2949
    b.produce(peasant, "russwa", 4, 2, &[&storehouse]); // 2950

    // ратуша: крестьяне (country.script:2953-2963)
    b.produce(&cen, "peaaus", 0, 0, &[]); // 2956
    b.produce(&cen, "peaeng", 0, 0, &[]); // 2957
    b.produce(&cen, "peaspa", 0, 0, &[]); // 2958
    b.produce(&cen, "peapol", 0, 0, &[]); // 2959
    b.produce(&cen, "pearus", 0, 0, &[]); // 2960
    b.produce(&cen, "peaukr", 0, 0, &[]); // 2961
    b.produce(&cen, "peatur", 0, 0, &[]); // 2962
    b.produce(&cen, "peasco", 0, 0, &[]); // 2963

    // конюшня (country.script:2965-2999)
    b.produce(&sta, "reiter", 0, 0, &[&bla]); // 2968
    b.produce(&sta, "reiterswe", 0, 0, &[&bla]); // 2969
    b.produce(&sta, "vityaz", 0, 0, &[&bla]); // 2970
    b.produce(&sta, "wingedhussar", 0, 0, &[&bla]); // 2971
    b.produce(&sta, "cossacksich", 0, 0, &[]); // 2972
    b.produce(&sta, "spakh", 0, 0, &[]); // 2973
    b.produce(&sta, "mameluke", 0, 0, &[]); // 2974
    b.produce(&sta, "croat", 1, 0, &[&bla]); // 2975
    b.produce(&sta, "reiterpol", 1, 0, &[&bla]); // 2976
    b.produce(&sta, "cossackregister", 2, 0, &[&bla]); // 2977
    b.produce(&sta, "dragoon", 2, 0, &[&bla]); // 2978
    b.produce(&sta, "kingmusketeer", 1, 0, &[&bla]); // 2979
    b.produce(&sta, "tatar", 2, 0, &[]); // 2980
    b.produce(&sta, "cossackdon", 2, 0, &[]); // 2981
    b.produce(&sta, "cuirassier", 3, 0, &[&bla, &century18]); // 2982
    b.produce(&sta, "hussar", 4, 0, &[&bla, &century18]); // 2983
    b.produce(&sta, "hussarpru", 4, 0, &[&bla, &century18]); // 2984
    b.produce(&sta, "hetman", 4, 0, &[]); // 2985
    b.produce(&sta, "dragoon18", 5, 0, &[&bla, &century18]); // 2986
    b.produce(&sta, "dragoon18fra", 5, 0, &[&bla, &century18]); // 2987
    b.produce(&sta, "dragoonpol", 2, 0, &[&bla]); // 2988
    b.produce(&sta, "dragoon18net", 5, 0, &[&bla, &century18]); // 2989
    b.produce(&sta, "dragoon18pie", 5, 0, &[&bla, &century18]); // 2990
    b.produce(&sta, "hackapell", 1, 0, &[&bla]); // 2991
    b.produce(&sta, "guardcavalrysax", 3, 0, &[&bla, &century18]); // 2992
    b.produce(&sta, "raidersco", 0, 0, &[&bla]); // 2993
    b.produce(&sta, "lancersco", 2, 0, &[&bla]); // 2994
    b.produce(&sta, "hussarhun", 1, 0, &[&bla]); // 2995
    b.produce(&sta, "hussarswi", 4, 0, &[&bla, &century18]); // 2996
    b.produce(&sta, "sipahi", 4, 0, &[&bla]); // 2997
    if has(&[HUN]) {
        b.produce(&sta, "lightcavalry", 5, 0, &[&bla, &century18]); // 2999
    }

    // храм (country.script:3001-3007)
    b.produce(&tem, "priest", 0, 0, &[]); // 3004
    b.produce(&tem, "pope", 0, 0, &[]); // 3005
    b.produce(&tem, "mullah", 0, 0, &[]); // 3006
    b.produce(&tem, "padre", 0, 0, &[]); // 3007

    // дипцентр (country.script:3009-3022); bEarlyBird всегда True
    // (country.script:2575), поэтому две early-bird записи есть всегда.
    b.produce(&dip, "roundshierdip", 0, 0, &[&cen, &aca]); // 3012
    b.produce(&dip, "lightinfantrydip", 1, 0, &[&cen, &aca]); // 3013
    b.produce(&dip, "archerdip", 2, 0, &[&cen, &aca]); // 3014
    b.produce(&dip, "grenadierdip", 3, 0, &[&cen, &aca]); // 3015
    b.produce(&dip, "cossacksichdip", 4, 0, &[&cen, &aca]); // 3016
    b.produce(&dip, "dragoon18dip", 5, 0, &[&cen, &aca]); // 3017
    b.produce(&dip, "lightcavalrydip", 5, 1, &[&cen, &aca]); // 3020
    b.produce(&dip, "archerturdip", 2, 1, &[&cen, &aca]); // 3021

    // казарма XVII в. (country.script:3024-3056)
    b.produce(&bar, "pikeman", 0, 0, &[&bla]); // 3027
    b.produce(&bar, "pikemanpol", 0, 0, &[&bla]); // 3028
    b.produce(&bar, "pikemantur", 0, 0, &[&bla]); // 3029
    b.produce(&bar, "pikemanrus", 0, 0, &[&bla]); // 3030
    b.produce(&bar, "pikemansco", 0, 0, &[&bla]); // 3031
    b.produce(&bar, "pikemanspa", 0, 0, &[&bla]); // 3032
    b.produce(&bar, "pikemanpor", 0, 0, &[&bla]); // 3033
    b.produce(&bar, "pikemanswi", 0, 0, &[&bla]); // 3034
    b.produce(&bar, "roundshier", 1, 0, &[&bla]); // 3035
    b.produce(&bar, "lightinfantry", 1, 0, &[]); // 3036
    b.produce(&bar, "musketeer", 2, 0, &[&bla]); // 3037
    b.produce(&bar, "musketeeraus", 2, 0, &[&bla]); // 3038
    b.produce(&bar, "musketeerpol", 2, 0, &[&bla]); // 3039
    b.produce(&bar, "musketeerspa", 2, 0, &[&bla]); // 3040
    b.produce(&bar, "musketeersco", 2, 0, &[&bla]); // 3041
    b.produce(&bar, "strelet", 2, 0, &[&bla]); // 3042
    b.produce(&bar, "serdiuk", 0, 0, &[]); // 3043
    b.produce(&bar, "jannisary", 2, 0, &[&bla]); // 3044
    b.produce(&bar, "gauduk", 2, 0, &[&bla]); // 3045
    b.produce(&bar, "archer", 2, 0, &[]); // 3046
    b.produce(&bar, "drummer", 4, 0, &[&aca]); // 3047
    b.produce(&bar, "drummerrus", 4, 0, &[&aca]); // 3048
    b.produce(&bar, "drummertur", 4, 0, &[&aca]); // 3049
    if has(&[SCO]) {
        b.produce(&bar, "bagpiper", 4, 0, &[&aca]); // 3050
    }
    b.produce(&bar, "officer", 5, 0, &[&aca]); // 3051
    b.produce(&bar, "officerrus", 5, 0, &[&aca]); // 3052
    b.produce(&bar, "officertur", 5, 0, &[&aca]); // 3053
    b.produce(&bar, "officersco", 5, 0, &[&aca]); // 3054
    b.produce(&bar, "musketeernet", 2, 0, &[&bla]); // 3055
    b.produce(&bar, "archertur", 3, 0, &[&bla]); // 3056

    // казарма XVIII в. (country.script:3058-3089)
    b.produce(&ba2, "pikeman18", 0, 0, &[]); // 3063
    b.produce(&ba2, "pikeman18swe", 0, 0, &[]); // 3064
    b.produce(&ba2, "pandur", 1, 0, &[&bla]); // 3065
    b.produce(&ba2, "chasseur", 1, 0, &[&bla]); // 3066
    b.produce(&ba2, "highlander", 1, 0, &[&bla]); // 3067
    b.produce(&ba2, "jagerpor", 1, 0, &[&bla]); // 3068
    b.produce(&ba2, "jagerswi", 1, 0, &[&bla]); // 3069
    b.produce(&ba2, "pandurhun", 1, 0, &[&bla]); // 3070
    b.produce(&ba2, "musketeer18", 2, 0, &[&bla]); // 3071
    b.produce(&ba2, "musketeer18pru", 2, 0, &[&bla]); // 3072
    b.produce(&ba2, "grenadier", 3, 0, &[&bla]); // 3073
    b.produce(&ba2, "drummer18", 4, 0, &[&aca]); // 3074
    if !has(&[SCO]) {
        b.produce(&ba2, "bagpiper", 4, 0, &[&aca]); // 3075
    }
    b.produce(&ba2, "officer18", 5, 0, &[&aca]); // 3076
    b.produce(&ba2, "musketeer18den", 2, 0, &[&bla]); // 3077
    b.produce(&ba2, "grenadierden", 3, 0, &[&bla]); // 3078
    b.produce(&ba2, "grenadierpru", 3, 0, &[&bla]); // 3079
    b.produce(&ba2, "musketeer18bav", 2, 0, &[&bla]); // 3080
    b.produce(&ba2, "musketeer18sax", 2, 0, &[&bla]); // 3081
    b.produce(&ba2, "grenadierbav", 3, 0, &[&bla]); // 3082
    b.produce(&ba2, "grenadiersax", 3, 0, &[&bla]); // 3083
    b.produce(&ba2, "grenadierhun", 3, 0, &[&bla]); // 3084
    b.produce(&ba2, "archersco", 2, 0, &[&bla]); // 3086
    b.produce(&ba2, "swordsmansco", 0, 0, &[&bla]); // 3087

    // артдепо (country.script:3091-3098)
    b.produce(&art, "cannon", 0, 0, &[&bla]); // 3094
    b.produce(&art, "howitzer", 2, 0, &[&bla]); // 3095
    b.produce(&art, "mortar", 3, 0, &[&bla]); // 3096
    b.produce(&art, "multicannon", 4, 0, &[&bla, &enable_multicannon]); // 3097
    b.produce(&art, "framegun", 4, 0, &[&bla]); // 3098

    // порт (country.script:3100-3111)
    b.produce(&port, "fishboat", 0, 0, &[]); // 3103
    b.produce(&port, "yacht", 1, 0, &[&art]); // 3104
    b.produce(&port, "yachttur", 1, 0, &[&art]); // 3105
    b.produce(&port, "ferry", 2, 0, &[&art]); // 3106
    b.produce(&port, "galley", 4, 0, &[&art]); // 3107
    b.produce(&port, "frigate", 5, 0, &[&art, &enable_frigate]); // 3108
    b.produce(&port, "chaika", 5, 0, &[&art]); // 3109
    b.produce(&port, "xebec", 5, 0, &[&art, &enable_frigate]); // 3110
    b.produce(&port, "battleship", 6, 0, &[&art, &enable_battleship]); // 3111

    // мельница (country.script:3113-3116)
    b.produce(&mill, "field", 0, 0, &[]); // 3116

    // ---- UNIT LOCK (country.script:3118-3129) ------------------------------
    b.lock(&dip, &dip, 1); // 3123 — дипцентр один
    b.lock("ferry", "ferry", 10); // 3129 — паромов не больше десяти

    // ---- UPGRADES: всё дерево (country.script:779-2211, 3434-3997) ---------
    // Числа не переписаны руками, а сняты с оригинала машинно и лежат в
    // `src/upgrades.txt` (`cargo run -p spec-extractor -- --upgrades`):
    // 4637 записей на 24 нации — столько в код не транскрибируешь без
    // опечаток (спека `upgrades.md` §8: «нельзя выписать в документ целиком
    // без риска опечаток»).
    //
    // Порядок записей и связей — порядок вызовов оригинала, то есть индекс в
    // `gCountry[cid].upgrade` минус сторожевой слот `null`
    // (`country.script:3431`); он значим для `_country_GetUpgradeIndexBy*`.
    let tree = crate::upgrade_table::load(cid);
    for (u, reqs) in tree.upgrades.into_iter().zip(tree.reqs) {
        b.upgrade_record(u, reqs);
    }
    b.upgrade_links = tree.links;
    b.private_upgrades = tree.private;

    b.finish()
}

#[cfg(test)]
mod ai_tests {
    use super::{ai_role, army_type, army_type_by_usage as aty};

    /// `_ai_GetArmyTypeByUsage` (ai.script:489-510): пехота, конница,
    /// артиллерия и корабли получают свой тип, всё прочее — `none`.
    #[test]
    fn army_type_by_usage_table() {
        assert_eq!(aty(20), army_type::LIGHTINFANTRY as i8);
        assert_eq!(aty(21), army_type::SHOOTINFANTRY as i8);
        assert_eq!(aty(8), army_type::FASTHORSE as i8);
        assert_eq!(aty(22), army_type::HARDHORSE as i8);
        assert_eq!(aty(24), army_type::HORSESHOOTER as i8);
        assert_eq!(aty(10), army_type::CANNON as i8);
        assert_eq!(aty(11), army_type::GRENADIER as i8);
        assert_eq!(aty(23), army_type::PEASANT as i8);
        assert_eq!(aty(18), army_type::SUPERMORTAR as i8);
        assert_eq!(aty(9), army_type::MORTAR as i8);
        assert_eq!(aty(30), army_type::ARCHERINFANTRY as i8);
        assert_eq!(aty(25), army_type::FRIGATE as i8);
        assert_eq!(
            aty(27),
            army_type::FRIGATE as i8,
            "yacht делит тип с фрегатом"
        );
        assert_eq!(aty(14), army_type::BATTLESHIP as i8);
        assert_eq!(aty(29), army_type::TRANSPORT as i8);
        // здание/шахта/none → нет армейского типа
        assert_eq!(aty(0), army_type::NONE);
        assert_eq!(aty(28), army_type::NONE, "xebec недостижим как usage");
    }

    /// Пороги формирования/потолка (classes.script:4784-4818): пикинёр 36/256,
    /// пушка 1/36, крестьянин 16/16.
    #[test]
    fn army_count_thresholds() {
        let li = army_type::LIGHTINFANTRY as usize;
        assert_eq!(army_type::ARMY_MIN_COUNT[li], 36);
        assert_eq!(army_type::ARMY_MAX_COUNT[li], 256);
        let can = army_type::CANNON as usize;
        assert_eq!(
            (
                army_type::ARMY_MIN_COUNT[can],
                army_type::ARMY_MAX_COUNT[can]
            ),
            (1, 36)
        );
        let pea = army_type::PEASANT as usize;
        assert_eq!(
            (
                army_type::ARMY_MIN_COUNT[pea],
                army_type::ARMY_MAX_COUNT[pea]
            ),
            (16, 16)
        );
    }

    /// Таблица имён ролей резолвит `gc_ai_unit_*` без дублей значений.
    #[test]
    fn ai_role_names_unique() {
        assert_eq!(ai_role::ALL.len(), 54);
        for (name, id) in ai_role::ALL {
            let same: Vec<_> = ai_role::ALL.iter().filter(|(_, v)| *v == id).collect();
            assert_eq!(same.len(), 1, "значение {id} ({name}) встречается дважды");
        }
        assert_eq!(
            ai_role::ALL
                .iter()
                .find(|(n, _)| *n == "infantry17")
                .map(|(_, v)| *v),
            Some(ai_role::INFANTRY17)
        );
    }
}
