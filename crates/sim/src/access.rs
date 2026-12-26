//! Доступность найма и постройки: единая проверка оригинала
//! `_player_CheckAccessControlRequirements` (player.script:326-449).
//!
//! Реверс (пути от `data\` Steam-копии; спека — `docs/spec/population-limit.md`
//! §6 и `docs/spec/unit-production.md` §8):
//!
//! * коды результата `gc_result_checkaccesscontrolreq_*`
//!   (dmscript.global:1008-1013): 0 ok, 1 lockcount, 2 artlimit,
//!   3 noprerequisit, 4 notenabled, 5 hide;
//! * порядок проверок в оригинале строгий: сначала «разрешён ли объект нации»
//!   (`bEnabled`, player.script:349), затем `unitlock` (player.script:363-371),
//!   затем лимит артиллерии (player.script:375-376) и только потом список
//!   требований (player.script:382-441);
//! * `unitlock` — секция UNIT LOCK нации (country.script:3118-3129), в
//!   шиппящейся игре ровно две записи: `<csid>dip` = 1 (country.script:3123) и
//!   `ferry` = 10 (country.script:3129). Считается `counter.all`, то есть
//!   ВМЕСТЕ с недостроенными зданиями (unit.script:3844-3850);
//! * лимит артиллерии: `artlimit[i]` набирается из достроенных артдепо
//!   (`objprop.artdepo` = 5/5/10/3, unit.script:2441-2444, `bartdepo := True`
//!   там же :2445; сложение — unit.script:3826-3830), `artcount[artind]` —
//!   живая артиллерия игрока (unit.script:3832-3833). Индексы `artind` —
//!   `gc_obj_artind_*` (dmscript.global:449-453), `framegun` делит слот 3 с
//!   `multicannon` (unit.script:1852);
//! * требование — либо член нации (нужен ДОСТРОЕННЫЙ экземпляр:
//!   `counter.built[cid][reqid] > 0`, player.script:396), либо апгрейд
//!   (`upgstate[cid][ind].done`, player.script:427).
//!
//! # Заказ принимается только при `ok`
//!
//! Панель на разные коды реагирует по-разному: `notenabled`, `lockcount` и
//! `hide` иконку не рисуют вовсе (showunitcontrol.inc:1213-1214, а уже
//! нарисованную удаляют — :1399-1404), прочие отказы её затемняют
//! (showunitcontrol.inc:1385-1390). Но это **косметика**: обработчик клика
//! проверяет доступность ещё раз и ставит заказ только при `ok`
//! (eventunitcontrol.inc:531-532), поэтому затемнённая иконка кликабельна
//! физически, а толку от клика нет. Правый клик (отмена) проверку обходит —
//! [`crate::production::cancel`] тоже негейтована.
//!
//! Гейт `bArtOk` в тике производства (doprogressorders.inc:154-169, 205) — про
//! другое: он ловит лимит, упавший УЖЕ ПОСЛЕ постановки заказа (снесли
//! артдепо; пакетный заказ сам выбрал лимит рождёнными пушками).
//!
//! # Осознанные расхождения (docs/design/m4-access-control.md)
//!
//! 1. ~~Требование-апгрейд, которого нет в дереве нации, считается
//!    невыполненным~~ — ИСПРАВЛЕНО в пакете Я3. Оригинал такое требование
//!    логирует и считает ВЫПОЛНЕННЫМ (`else ErrorLog(...)`,
//!    player.script:439-440: `Result` не меняется), и мы теперь тоже:
//!    [`crate::classgen`] отдаёт ПУСТОЕ требование, если sid не найден ни в
//!    ростере нации, ни в её дереве апгрейдов. Требований-апгрейдов в данных
//!    четыре — `<csid>cen.1`, `aca.6`, `aca.19`, `aca.29`; в наше дерево
//!    доехал только первый, и без этой ветки органка (`aca.29`) стала бы
//!    невыбираемой навсегда, как только фильтр `classgen` впустил артиллерию.
//! 2. Требование, чей класс не доехал до ядра, пропускается — это ветка
//!    `if (reqid>0)` оригинала (player.script:394-398: при `reqid = 0`
//!    требование не проверяется).
//! 3. `objbase.bproduceenabled` (настройки карты и сценарные триггеры,
//!    player.script:2704-2769, scenario.script:2529-2530) не переносится:
//!    настроек карты в ядре нет. Из двух сомножителей `bEnabled`
//!    (player.script:349) остался только членский флаг `enabled`.

use crate::class::UnitClass;
use crate::world::World;
use serde::{Deserialize, Serialize};

/// `gc_MaxArtilleryType` (dmscript.global:127).
pub const NUM_ARTILLERY_TYPES: usize = 4;

/// `gc_obj_artind_none` (dmscript.global:449) — объект не артиллерия.
pub const ARTIND_NONE: i8 = -1;

/// Результат `_player_CheckAccessControlRequirements`
/// (dmscript.global:1008-1013). `hide` (= 5) не переносится: он ставится
/// только сценарным триггером (player.script:429-430), сценариев в ядре нет.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Ok,
    /// Достигнут `unitlock` (player.script:371). Панель иконку УБИРАЕТ.
    LockCount,
    /// Достигнут лимит артиллерии (player.script:376). Панель иконку затемняет.
    ArtLimit,
    /// Не выполнено требование-здание или требование-апгрейд
    /// (player.script:398, 432).
    NoPrerequisite,
    /// Объект не разрешён нации (player.script:448).
    NotEnabled,
}

impl Access {
    /// Код оригинала (dmscript.global:1008-1013) — для логов и клиента.
    pub fn code(self) -> u8 {
        match self {
            Access::Ok => 0,
            Access::LockCount => 1,
            Access::ArtLimit => 2,
            Access::NoPrerequisite => 3,
            Access::NotEnabled => 4,
        }
    }

    pub fn is_ok(self) -> bool {
        self == Access::Ok
    }

    /// Можно ли ПОСТАВИТЬ заказ найма. Обработчик клика по иконке требует
    /// строго `ok` (eventunitcontrol.inc:531-532):
    ///
    /// ```text
    /// if (not bLeftButton) or (_player_CheckAccessControlRequirements(...)=ok) then
    ///    _unit_ProduceUnit(plHnd, gSelectedObjects, ..., amount, bLeftButton, True, True);
    /// ```
    ///
    /// `bLeftButton = True` — это постановка заказа, и она идёт только при
    /// `ok`; правый клик (ОТМЕНА) проверку обходит, поэтому
    /// [`crate::production::cancel`] доступность не спрашивает.
    ///
    /// Затемнение иконки при `artlimit`/`noprerequisit`
    /// (showunitcontrol.inc:1385-1390) — косметика: кликнуть можно, толку нет.
    /// Гейт `bArtOk` в тике (doprogressorders.inc:167, 205) нужен для другого
    /// случая — когда лимит упал УЖЕ ПОСЛЕ постановки заказа (снесли артдепо
    /// или пакетный заказ сам выбрал лимит рождёнными пушками).
    pub fn allows_order(self) -> bool {
        self == Access::Ok
    }
}

/// Одна ячейка `accesscontrol[i].req[j]` (`_country_AddAccessControl`,
/// country.script:496-509), уже разрешённая в индексы классов ядра.
///
/// Список альтернатив, а не один класс, — потому что здание может быть общим
/// для нескольких наций (`eursto`, `eurpor`, `eurmil`: `country.script:2839-2863`),
/// а требование у него национальное (`<csid>cen`). Класс в ядре при этом один,
/// поэтому в требование складываются ратуши всех наций, которые этим зданием
/// пользуются: у игрока может быть ратуша только своей нации, так что «хотя бы
/// одна из перечисленных» — это ровно `counter.built[cid][reqid] > 0` оригинала.
///
/// Пустое требование считается выполненным: так ведёт себя ветка `reqid > 0`
/// оригинала (player.script:394-398).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirement {
    /// Индексы в [`World::building_classes`]: нужен ДОСТРОЕННЫЙ экземпляр.
    pub buildings: Vec<u16>,
    /// Индексы в [`World::classes`]: нужен живой экземпляр (`counter.built`
    /// растёт и у юнитов, unit.script:3800).
    pub units: Vec<u16>,
    /// sid апгрейдов: нужен `done` (player.script:427).
    pub upgrades: Vec<String>,
}

impl Requirement {
    /// Требование-здание.
    pub fn building(class: u16) -> Requirement {
        Requirement {
            buildings: vec![class],
            ..Default::default()
        }
    }

    /// Требование-юнит.
    pub fn unit(class: u16) -> Requirement {
        Requirement {
            units: vec![class],
            ..Default::default()
        }
    }

    /// Требование-апгрейд.
    pub fn upgrade(sid: &str) -> Requirement {
        Requirement {
            upgrades: vec![sid.to_string()],
            ..Default::default()
        }
    }

    /// Ни одной альтернативы — требование не проверяется (player.script:394).
    pub fn is_empty(&self) -> bool {
        self.buildings.is_empty() && self.units.is_empty() && self.upgrades.is_empty()
    }

    /// Выполнено ли у игрока.
    pub fn met(&self, w: &World, owner: u8) -> bool {
        if self.is_empty() {
            return true;
        }
        self.buildings
            .iter()
            .any(|c| built_buildings(w, owner, *c) > 0)
            || self.units.iter().any(|c| alive_units(w, owner, *c) > 0)
            || self.upgrades.iter().any(|s| w.has_upgrade(owner, s))
    }

    /// Слить альтернативы другой нации (см. док структуры).
    pub fn merge(&mut self, other: &Requirement) {
        for c in &other.buildings {
            if !self.buildings.contains(c) {
                self.buildings.push(*c);
            }
        }
        for c in &other.units {
            if !self.units.contains(c) {
                self.units.push(*c);
            }
        }
        for s in &other.upgrades {
            if !self.upgrades.contains(s) {
                self.upgrades.push(s.clone());
            }
        }
    }
}

// ---- счётчики игрока ---------------------------------------------------

/// Живые экземпляры класса у игрока по всем нациям для общих требований.
/// Для лимита найма нужен отдельный счётчик по cid здания (player.script:368).
pub fn alive_units(w: &World, owner: u8, class: u16) -> i64 {
    // Производный счётчик по игроку и классу (кирпич N-P8): дельта на
    // рождении, смерти и смене хозяина, честный проход — только пока кэш не
    // собран. Требования доступности спрашивают это по нескольку раз на каждое
    // рождение, а список юнитов в поздней партии — десятки тысяч.
    w.alive_by_class(owner, class)
}

/// `counter.all[cid][id]` для здания: ВСЕ живые, включая фундаменты — счётчик
/// растёт уже при закладке (building.inc/initial.inc:194, unit.script:3844).
/// Именно поэтому `unitlock` не даёт заложить второй дипцентр.
pub fn all_buildings(w: &World, owner: u8, class: u16) -> i64 {
    w.buildings
        .iter()
        .filter(|b| b.alive && b.owner == owner && b.class == class)
        .count() as i64
}

/// `counter.built[cid][id]` для здания: только ДОСТРОЕННЫЕ
/// (building.inc/ontagstates.inc:134-138, unit.script:3800).
pub fn built_buildings(w: &World, owner: u8, class: u16) -> i64 {
    w.buildings
        .iter()
        .filter(|b| b.alive && b.built && b.owner == owner && b.class == class)
        .count() as i64
}

// ---- артиллерия --------------------------------------------------------

/// `gPlayer[pl].artlimit[ind]` — сумма `objprop.artdepo[ind]` по ДОСТРОЕННЫМ
/// артдепо игрока (unit.script:3826-3830). Без артдепо лимит нулевой, и
/// артиллерию нанять нельзя вовсе.
pub fn art_limit(w: &World, owner: u8, ind: usize) -> i64 {
    if ind >= NUM_ARTILLERY_TYPES {
        return 0;
    }
    w.buildings
        .iter()
        .filter(|b| b.alive && b.built && b.owner == owner)
        .filter_map(|b| w.building_classes.get(b.class as usize))
        .map(|bc| i64::from(bc.artdepo[ind]))
        .sum()
}

/// `gPlayer[pl].artcount[ind]` — живая артиллерия игрока этого типа
/// (unit.script:3832-3833).
pub fn art_count(w: &World, owner: u8, ind: usize) -> i64 {
    if ind >= NUM_ARTILLERY_TYPES {
        return 0;
    }
    // Производный счётчик по игроку (кирпич N-P5): дельта на рождении и
    // смерти, полный проход — только пока кэш не собран.
    w.art_count_cached(owner, ind)
}

/// `artlimit[ind]` ВСЕХ игроков за один проход по зданиям (кирпич N-P8) —
/// то же, что [`art_limit`] по слоту, но без обхода списка на каждый вопрос.
///
/// Список зданий (`alive`/`built`/`owner`/`class`) фаза производства не
/// меняет: она рождает ЮНИТОВ и правит очереди. Поэтому таблица, снятая в
/// начале фазы, действительна до её конца.
pub(crate) fn art_limits_all(w: &World) -> [[i64; NUM_ARTILLERY_TYPES]; crate::world::MAX_PLAYERS] {
    let mut out = [[0i64; NUM_ARTILLERY_TYPES]; crate::world::MAX_PLAYERS];
    for b in w.buildings.iter().filter(|b| b.alive && b.built) {
        let Some(slot) = out.get_mut(b.owner as usize) else {
            continue;
        };
        let Some(bc) = w.building_classes.get(b.class as usize) else {
            continue;
        };
        for (cell, add) in slot.iter_mut().zip(bc.artdepo.iter()) {
            *cell += i64::from(*add);
        }
    }
    out
}

/// Гейт `bArtOk` тика производства (doprogressorders.inc:154-169): не
/// артиллерия — всегда True; артиллерия — `artcount < artlimit`.
pub fn art_ok(w: &World, owner: u8, class: u16) -> bool {
    art_ok_with(w, owner, class, &art_limits_all(w))
}

/// Тот же гейт по УЖЕ СНЯТОЙ таблице лимитов ([`art_limits_all`]): счётчик
/// артиллерии остаётся живым (рождение внутри фазы его двигает), а лимит
/// берётся из таблицы.
pub(crate) fn art_ok_with(
    w: &World,
    owner: u8,
    class: u16,
    limits: &[[i64; NUM_ARTILLERY_TYPES]; crate::world::MAX_PLAYERS],
) -> bool {
    let Some(c) = w.classes.get(class as usize) else {
        return true;
    };
    let Some(ind) = artind_of(c) else {
        return true;
    };
    let limit = limits
        .get(owner as usize)
        .and_then(|a| a.get(ind))
        .copied()
        .unwrap_or(0);
    art_count(w, owner, ind) < limit
}

/// Индекс лимита артиллерии класса, None — не артиллерия.
fn artind_of(c: &UnitClass) -> Option<usize> {
    (c.artind >= 0 && (c.artind as usize) < NUM_ARTILLERY_TYPES).then_some(c.artind as usize)
}

// ---- проверка ----------------------------------------------------------

/// `_player_CheckAccessControlRequirements` для НАЙМА юнита класса `class` в
/// здании с индексом `bi` (player.script:326-449).
pub(crate) fn check_produce_at(w: &World, bi: usize, class: u16) -> Access {
    let Some(b) = w.buildings.get(bi) else {
        return Access::NotEnabled;
    };
    let owner = b.owner;
    let Some(bc) = w.building_classes.get(b.class as usize) else {
        return Access::NotEnabled;
    };
    // Класса нет в таблице найма здания — производить его здесь нечем
    // (`fixedproduce`, country.script:2911-3116).
    let Some(entry) = bc.production_for(b.cid).iter().find(|e| e.class == class) else {
        return Access::NotEnabled;
    };
    // bEnabled: членский флаг нации (player.script:349, 448).
    if !entry.enabled {
        return Access::NotEnabled;
    }
    let Some(cl) = w.classes.get(class as usize) else {
        return Access::NotEnabled;
    };
    // unitlock: gPlayer[pl].counter.all[cid][lockid] (player.script:363–371).
    if cl.unit_lock > 0 && w.alive_by_cid(owner, b.cid, class) >= i64::from(cl.unit_lock) {
        return Access::LockCount;
    }
    // Лимит артиллерии (player.script:375-376).
    if !art_ok(w, owner, class) {
        return Access::ArtLimit;
    }
    // Требования (player.script:382-441).
    if entry.requirements.iter().any(|r| !r.met(w, owner)) {
        return Access::NoPrerequisite;
    }
    Access::Ok
}

/// Публичная обёртка для клиента: рисовать иконку найма или нет.
/// Клиент обязан спрашивать ЯДРО, а не считать доступность сам — иначе панель
/// разъедется с решением симуляции (то же правило, что у превью постройки,
/// [`World::can_place_building`]).
pub fn produce_access(w: &World, building: crate::building::BuildingId, class: u16) -> Access {
    match w.building(building) {
        Some(_) => check_produce_at(w, building.index as usize, class),
        None => Access::NotEnabled,
    }
}

/// `_player_CheckAccessControlRequirements` для ПОСТРОЙКИ здания класса
/// `class` — та же функция на серверной ветке приёма приказа «строить»
/// (readconstruct.inc:34, 54-56). Артиллерийского лимита у зданий нет, флага
/// `enabled` у построек нации — тоже (country.script:2823-2886: все здания
/// добавлены с `enabled = True`).
pub fn construct_access(w: &World, owner: u8, class: u16) -> Access {
    let Some(bc) = w.building_classes.get(class as usize) else {
        return Access::NotEnabled;
    };
    // unitlock считает и фундаменты: заложив дипцентр, второй не заложить
    // (player.script:368, unit.script:3844).
    if bc.unit_lock > 0 && all_buildings(w, owner, class) >= i64::from(bc.unit_lock) {
        return Access::LockCount;
    }
    if bc.requirements.iter().any(|r| !r.met(w, owner)) {
        return Access::NoPrerequisite;
    }
    Access::Ok
}
