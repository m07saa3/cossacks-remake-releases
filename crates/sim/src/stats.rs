//! Статистика партии: двенадцать счётчиков `TPlayerStatistics`
//! (classes.script:3445-3468) плюс живой счётчик очков `counter.scores`.
//!
//! Спека — `docs/spec/match-frame-victory.md` §6 (планка **data**, допуск
//! ноль), разбор решений порта — `docs/design/statistics.md`. Пути ссылок —
//! от `D:\SteamLibrary\steamapps\common\Cossacks 3\data\`.
//!
//! # Что это
//!
//! Экран итогов оригинала (`showendgamestatistics.inc:340-636`) показывает
//! ровно то, что копилось всю партию в `gPlayer[pl].stat`: восемь массивов по
//! ресурсам, две матрицы «произведено/потеряно» и два графика. Инкременты
//! стоят НЕ на экране, а внутри механик — там же, где ресурс списывается или
//! объект рождается, — поэтому статистика обязана жить в [`crate::World`]:
//! она часть снапшота и state-hash (CLAUDE.md, п. 4), и на разных узлах
//! обязана совпадать до последней единицы.
//!
//! # Двенадцать полей и где растёт каждое
//!
//! | поле | где растёт в оригинале | у нас |
//! |---|---|---|
//! | `restotal` | доход шахт (player.script:260), сдача ноши крестьянином (unit.script:9569), рыбак (unit.script:11997) | [`crate::mine::process_income`], [`crate::economy`] |
//! | `resonupgrade` | заказ апгрейда, кроме шахтного (unit.script:5824-5829); отмена ВЫЧИТАЕТ (:5878-5883) | [`crate::upgrade`] |
//! | `resonmines` | заказ шахтного апгрейда (unit.script:5814-5819); отмена вычитает (:5869-5874) | [`crate::upgrade`] |
//! | `resonunits` | `_unit_ApplyCostByID`, ветка «не здание» (unit.script:5754-5759) | найм, посев поля |
//! | `resonbuildings` | там же, ветка «здание» (unit.script:5745-5750) | фундамент, стена, редакторская постановка |
//! | `resonlife` | содержание войск (player.script:292, 301) | [`crate::upkeep`], обе ветки |
//! | `resbuy` | сделка на рынке (res.script:335) | [`crate::market::trade`] |
//! | `ressell` | там же (res.script:336) | [`crate::market::trade`] |
//! | `produced[cid][id]` | `_unit_AddObjToPlayerCounters` (unit.script:3814) | [`unit_added`], [`building_added`] |
//! | `killed[cid][id]` | `_unit_RemoveObjFromPlayerCounters` (unit.script:3900) | [`unit_removed`], [`building_removed`] |
//! | `population` | точка `counter.farmused` раз в 5 игровых секунд (nothing.inc:736-738) | [`run`] |
//! | `scores` | точка `counter.scores` там же (nothing.inc:737-739) | [`run`] |
//!
//! Название `killed` обманчиво: локаль зовёт его «Список потерянных воинов»
//! (misc.txt:89) — это СВОИ потери, а не фраги. Инкремент стоит в удалении
//! СВОЕГО объекта из счётчиков (unit.script:3900).
//!
//! # Чего здесь нет и почему
//!
//! * **`resonlife`** — заполнен пакетом «Ядро-2»: обе ветки
//!   `_player_ProcessResourceConsume` (player.script:292 «хватило» пишет
//!   `value`, :301 «не хватило» — весь остаток) стоят в [`crate::upkeep`];
//! * **передача ресурсов союзнику** (readtraderesources.inc:33) — заведена
//!   кирпичом N-K12 в [`crate::ally_trade`] и в `restotal` НЕ идёт ни у кого:
//!   отступление `ally-trade-not-in-restotal` (решение владельца 2026-08-22).
//!   Оригинал начисляет ОТПРАВИТЕЛЮ (`plInd` пакета — тот, кто отдаёт), но
//!   только в СЕТЕВОЙ партии: строка живёт в чтении пакета и в оффлайне не
//!   исполняется. Пути «оффлайн» у нас нет (ADR-0002), поэтому вместо выбора
//!   между двумя половинами оригинала перевод не считается добычей вовсе —
//!   разбор `docs/design/nk12-capture-trade.md` §2;
//! * **расход на выстрел** артиллерии (`shot_cost`) в статистику не идёт: он
//!   списывается мимо `_unit_ApplyCostByID`, и ни одного обращения к `stat.*`
//!   рядом с ним в скриптах нет;
//! * **`TObj.kill`** — личный счётчик фрагов (miscext2.script:463) — в
//!   `TPlayerStatistics` не входит вовсе: это поле ОБЪЕКТА, а не игрока.
//!   Перенесён кирпичом N-K20 — [`crate::world::Unit::kills`],
//!   [`crate::building::Building::kills`], инкремент [`add_kill`]; разбор
//!   гейтов — `docs/design/statistics.md` §12.

use crate::class::NUM_RESOURCES;
use crate::world::{World, MAX_PLAYERS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// ---- Числа оригинала ------------------------------------------------------

/// Шаг графиков `population`/`scores`: `cInterval = 5` игровых секунд
/// (nothing.inc:719) = 100 тиков при 20 Гц. Частота ПРОВЕРКИ
/// (`gc_progress_TimeProgressStatistics = 0.2` с, dmscript.global:1495) на
/// результат не влияет: 100 делится на 4 нацело, а «догон пачкой»
/// (nothing.inc:727-728) при фиксированном тике недостижим — время не прыгает.
pub const SAMPLE_PERIOD: u64 = 5 * crate::TICK_RATE as u64;

/// Слот-наёмник в семплирование не входит: `for i:=0 to gc_MaxPlayerCount-2`
/// с комментарием «no need to count mercenary player» (nothing.inc:721).
pub const SAMPLED_PLAYERS: usize = MAX_PLAYERS - 1;

/// `scoremodifier` появления: захваченный объект даёт впятеро
/// (unit.script:3836-3841).
pub const SCORE_ADD_CAPTURED: i64 = 5;
/// Обычное появление — коэффициент 1 (unit.script:3840).
pub const SCORE_ADD: i64 = 1;
/// Потеря захваченного врагом — впятеро (unit.script:3940-3943).
pub const SCORE_LOSS_CAPTURED: i64 = 5;
/// Обычная потеря — вдвое (unit.script:3948).
pub const SCORE_LOSS: i64 = 2;
/// Потеря наёмника В БУНТ — `scoremodifier = 3` (unit.script:3945-3946).
/// Ветка стала достижимой с пакетом «Ядро-2»: наёмники уходят к слоту 11
/// ([`crate::upkeep`]).
pub const SCORE_LOSS_REBEL: i64 = 3;
/// Премия убийце за чужой объект: `+score*2` (miscext2.script:445).
pub const SCORE_KILL_BONUS: i64 = 2;
/// Премия убийце за КАЖДОГО, кто сидел внутри цели: `+score*3`
/// (miscext2.script:458).
pub const SCORE_KILL_INSIDE_BONUS: i64 = 3;

// ---- Состояние ------------------------------------------------------------

/// Куда идёт списанная цена — четыре «корзины» оригинала
/// (`_unit_ApplyCostByID`, unit.script:5743-5760; `_unit_ApplyUpgradeCostBySID`,
/// :5811-5830).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spend {
    /// `resonunits` — всё, что НЕ здание (unit.script:5754).
    Units,
    /// `resonbuildings` — `gObjProp[cid][id].bbuilding` (unit.script:5745).
    Buildings,
    /// `resonupgrade` — апгрейд, кроме шахтного (unit.script:5824).
    Upgrades,
    /// `resonmines` — `itype = gc_upg_type_single_inside_mine` (unit.script:5814).
    Mines,
}

/// `TPlayerStatistics` (classes.script:3445-3468) целиком.
///
/// Отличие представления: у оригинала `produced`/`killed` — плотные матрицы
/// `[24][80]` по (нация, id объекта), у нас — разрежённые [`BTreeMap`] по
/// индексу класса, и ОТДЕЛЬНО для юнитов и зданий, потому что в ядре это два
/// разных массива ([`World::classes`] и [`World::building_classes`]).
/// `BTreeMap`, а не `HashMap`: порядок обхода обязан быть детерминированным
/// (CLAUDE.md, п. 2).
///
/// [`World::classes`]: crate::World::classes
/// [`World::building_classes`]: crate::World::building_classes
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Statistics {
    /// «Всего добыто ресурсов» (misc.txt:69).
    pub res_total: [i64; NUM_RESOURCES],
    /// «Потрачено на улучшения» (misc.txt:73).
    pub res_on_upgrade: [i64; NUM_RESOURCES],
    /// «Потрачено на улучшение шахт» (misc.txt:75).
    pub res_on_mines: [i64; NUM_RESOURCES],
    /// «Потрачено на производство воинов» (misc.txt:77).
    pub res_on_units: [i64; NUM_RESOURCES],
    /// «Потрачено на здания» (misc.txt:79).
    pub res_on_buildings: [i64; NUM_RESOURCES],
    /// «Потрачено на содержание воинов» (misc.txt:81). Растёт в
    /// [`crate::upkeep`] (`resonlife[i] += value`, player.script:292, 301)
    /// с появлением контура содержания (пакет «Ядро-2»).
    pub res_on_life: [i64; NUM_RESOURCES],
    /// «Приобретено на рынке» (misc.txt:83).
    pub res_buy: [i64; NUM_RESOURCES],
    /// «Продано на рынке» (misc.txt:85).
    pub res_sell: [i64; NUM_RESOURCES],
    /// `produced[cid][id]` для ЮНИТОВ: индекс класса → сколько родилось.
    pub produced_units: BTreeMap<u16, u32>,
    /// `produced[cid][id]` для ЗДАНИЙ: только достроенные (гейт `bbuilt`,
    /// unit.script:3798).
    pub produced_buildings: BTreeMap<u16, u32>,
    /// `killed[cid][id]` для юнитов — СВОИ потери, а не фраги.
    pub killed_units: BTreeMap<u16, u32>,
    /// `killed[cid][id]` для зданий (только достроенных).
    pub killed_buildings: BTreeMap<u16, u32>,
    /// График «Население и улучшения»: точка `n` — `counter.farmused` в момент
    /// `5n` игровых секунд (nothing.inc:736-738).
    pub population: Vec<i64>,
    /// График «Очки»: точка `n` — `counter.scores` в тот же момент
    /// (nothing.inc:737-739).
    pub score_points: Vec<i64>,
}

impl Statistics {
    /// Прибавить цену в корзину (`sign = 1`) либо вычесть при отмене
    /// (`sign = -1`, unit.script:5869-5883). Клипа нулём тут нет — и в
    /// оригинале его нет тоже (спека §10.13: статистика умеет уходить вниз).
    pub(crate) fn add_spent(&mut self, bucket: Spend, price: &[i64; NUM_RESOURCES], sign: i64) {
        let slot = match bucket {
            Spend::Units => &mut self.res_on_units,
            Spend::Buildings => &mut self.res_on_buildings,
            Spend::Upgrades => &mut self.res_on_upgrade,
            Spend::Mines => &mut self.res_on_mines,
        };
        for (have, add) in slot.iter_mut().zip(price.iter()) {
            *have = have.saturating_add(add.saturating_mul(sign));
        }
    }

    /// `stat.restotal[i] += value` (player.script:260, unit.script:9569).
    pub(crate) fn add_total(&mut self, kind: u8, amount: i64) {
        if let Some(slot) = self.res_total.get_mut(kind as usize) {
            *slot = slot.saturating_add(amount);
        }
    }

    /// `stat.resonlife[i] += value` (player.script:292, 301) — списанное на
    /// содержание. Прибавляется и когда ресурса хватило, и когда забрали
    /// остаток (оба места оригинала). Заполняет [`crate::upkeep`].
    pub(crate) fn add_on_life(&mut self, kind: u8, amount: i64) {
        if let Some(slot) = self.res_on_life.get_mut(kind as usize) {
            *slot = slot.saturating_add(amount);
        }
    }

    /// `stat.resbuy[buyres] += buyamount; stat.ressell[sellres] += sellamount`
    /// (res.script:335-336).
    pub(crate) fn add_trade(&mut self, sell: u8, buy: u8, sell_amount: i64, buy_amount: i64) {
        if let Some(slot) = self.res_buy.get_mut(buy as usize) {
            *slot = slot.saturating_add(buy_amount);
        }
        if let Some(slot) = self.res_sell.get_mut(sell as usize) {
            *slot = slot.saturating_add(sell_amount);
        }
    }

    /// Сколько экземпляров класса юнита произведено.
    pub fn produced_unit(&self, class: u16) -> u32 {
        self.produced_units.get(&class).copied().unwrap_or(0)
    }

    /// Сколько экземпляров класса юнита потеряно.
    pub fn killed_unit(&self, class: u16) -> u32 {
        self.killed_units.get(&class).copied().unwrap_or(0)
    }

    pub fn produced_building(&self, class: u16) -> u32 {
        self.produced_buildings.get(&class).copied().unwrap_or(0)
    }

    pub fn killed_building(&self, class: u16) -> u32 {
        self.killed_buildings.get(&class).copied().unwrap_or(0)
    }

    /// Всего произведено объектов (юниты + здания) — то, чем экран итогов
    /// подписывает список.
    pub fn produced_total(&self) -> u64 {
        let u: u64 = self.produced_units.values().map(|v| u64::from(*v)).sum();
        let b: u64 = self
            .produced_buildings
            .values()
            .map(|v| u64::from(*v))
            .sum();
        u + b
    }

    /// Всего потеряно объектов.
    pub fn killed_total(&self) -> u64 {
        let u: u64 = self.killed_units.values().map(|v| u64::from(*v)).sum();
        let b: u64 = self.killed_buildings.values().map(|v| u64::from(*v)).sum();
        u + b
    }
}

fn bump(map: &mut BTreeMap<u16, u32>, class: u16) {
    let slot = map.entry(class).or_insert(0);
    *slot = slot.saturating_add(1);
}

// ---- Появление и потеря объекта -------------------------------------------

/// `_unit_AddObjToPlayerCounters` (unit.script:3787-3865) в части статистики:
/// `produced` (гейт `not bcaptured and not bcustom`, :3813) и `counter.scores`
/// (:3836-3841). Прочие счётчики оригинала (`farm`, `resconsume`, `artlimit`)
/// у нас считаются проходом по живым объектам и полями не являются
/// (`farmused` и `artcount` — дельта в [`crate::world::World`], `Scratch::counts`).
pub(crate) fn unit_added(w: &mut World, owner: u8, cid: u8, class: u16, captured: bool) {
    // Производные счётчики игрока (кирпич N-P5): `farmused` и `artcount`
    // правятся дельтой ровно там, где оригинал зовёт
    // `_unit_AddObjToPlayerCounters` (unit.script:3816-3833).
    w.counts_add(owner, cid, class);
    let score = w.classes.get(class as usize).map_or(0, |c| c.score);
    let p = w.player_mut(owner);
    if !captured {
        bump(&mut p.stat.produced_units, class);
    }
    add_score(
        w,
        owner,
        score
            * if captured {
                SCORE_ADD_CAPTURED
            } else {
                SCORE_ADD
            },
    );
}

/// `_unit_RemoveObjFromPlayerCounters` (unit.script:3869-3951): `killed`
/// (гейт `not bcaptured`, :3899) и `counter.scores` со знаком минус
/// (:3940-3950), с клипом нулём снизу.
pub(crate) fn unit_removed(w: &mut World, owner: u8, cid: u8, class: u16, captured: bool) {
    w.counts_remove(owner, cid, class);
    let score = w.classes.get(class as usize).map_or(0, |c| c.score);
    let p = w.player_mut(owner);
    if !captured {
        bump(&mut p.stat.killed_units, class);
    }
    add_score(
        w,
        owner,
        -score
            * if captured {
                SCORE_LOSS_CAPTURED
            } else {
                SCORE_LOSS
            },
    );
}

/// То же для ДОСТРОЕННОГО здания. Недострой в статистику не попадает вовсе:
/// внешний гейт требует `(not bbuilding) or bbuilt or (bcaptured and bbuilt)`
/// (unit.script:3798, 3884) — спека §10.15.
pub(crate) fn building_added(w: &mut World, owner: u8, class: u16, captured: bool) {
    let score = w
        .building_classes
        .get(class as usize)
        .map_or(0, |c| c.score);
    let p = w.player_mut(owner);
    if !captured {
        bump(&mut p.stat.produced_buildings, class);
    }
    add_score(
        w,
        owner,
        score
            * if captured {
                SCORE_ADD_CAPTURED
            } else {
                SCORE_ADD
            },
    );
}

pub(crate) fn building_removed(w: &mut World, owner: u8, class: u16, captured: bool) {
    let score = w
        .building_classes
        .get(class as usize)
        .map_or(0, |c| c.score);
    let p = w.player_mut(owner);
    if !captured {
        bump(&mut p.stat.killed_buildings, class);
    }
    add_score(
        w,
        owner,
        -score
            * if captured {
                SCORE_LOSS_CAPTURED
            } else {
                SCORE_LOSS
            },
    );
}

/// `_unit_RemoveObjFromPlayerCounters` для наёмника, УХОДЯЩЕГО В БУНТ
/// (`scoremodifier = 3`, unit.script:3944-3947): `killed` НЕ растёт (гейт
/// `not bcaptured`, :3899 — переход считается захватом), очки старого хозяина
/// падают на `score*3` с клипом нулём. Отдельно от [`unit_removed`], потому что
/// у той коэффициент только 2 или 5.
pub(crate) fn unit_rebelled(w: &mut World, old_owner: u8, cid: u8, class: u16) {
    // Бунт — это тоже `_unit_RemoveObjFromPlayerCounters` (unit.script:3944),
    // просто с другим множителем очков: для счётчиков живых и артиллерии он
    // ничем не отличается от захвата, и парный `unit_added(MERCENARY, …)`
    // стои́т строкой ниже в [`crate::upkeep`].
    w.counts_remove(old_owner, cid, class);
    let score = w.classes.get(class as usize).map_or(0, |c| c.score);
    add_score(w, old_owner, -score * SCORE_LOSS_REBEL);
}

/// `gPlayer[pl].counter.scores` с клипом нулём снизу (unit.script:3949-3950).
/// Клип стоит ТОЛЬКО в ветке потери, но он же и единственная ветка со знаком
/// минус, поэтому вынесен сюда.
pub(crate) fn add_score(w: &mut World, owner: u8, delta: i64) {
    let p = w.player_mut(owner);
    p.scores = p.scores.saturating_add(delta).max(0);
}

/// Премия убийце (`_misc_DoDamage`, miscext2.script:443-464): `+score*2` за
/// добитую цель и `+score*3` за каждого, кто сидел внутри неё.
///
/// Зовётся ИЗ [`crate::combat::do_damage`] в тот момент, когда hp цели ушло в
/// ноль, — как в оригинале, где проверка `if hp<=0` стоит прямо за вычитанием
/// урона. Смерть при этом ещё не применена: у нас она случится в
/// `combat::apply_deaths`, у оригинала — по анимации.
pub(crate) fn kill_bonus(w: &mut World, killer: u8, target: crate::world::Target) {
    let (score, inside): (i64, i64) = match target {
        crate::world::Target::Unit(id) => {
            let s = w.unit(id).map_or(0, |u| w.classes[u.class as usize].score);
            (s, 0)
        }
        crate::world::Target::Building(id) => {
            let Some(b) = w.building(id) else { return };
            let s = w.building_classes[b.class as usize].score;
            // «Каждый, кто сидел внутри» — список `gc_argunit_inside`
            // (miscext2.script:447-461); у нас это `Building::inside`.
            let inside: i64 = b
                .inside
                .iter()
                .filter_map(|u| w.unit(*u))
                .map(|u| w.classes[u.class as usize].score)
                .sum();
            (s, inside)
        }
    };
    add_score(
        w,
        killer,
        score * SCORE_KILL_BONUS + inside * SCORE_KILL_INSIDE_BONUS,
    );
}

/// Личный счётчик фрагов БЬЮЩЕГО: `TObj(pobj).kill := TObj(pobj).kill+1`
/// (`_misc_DoDamage`, miscext2.script:463).
///
/// Строка стоит ВНУТРИ того же `if (TObj(pobj2).hp<=0)`, что и премия
/// [`kill_bonus`] (:445), последней строкой блока — значит гейты у них ОДНИ И
/// ТЕ ЖЕ, и звать их надо вместе:
///
/// * бьющий есть (`goHnd<>0` и `pobj<>nil`, :356-358) — снаряд без хозяина не
///   засчитывается никому;
/// * бьющий НЕ СВЯЩЕННИК (`not TObjProp(pobjprop).bpriest`, :388): ветка
///   лечения уходит раньше и до инкремента не доходит;
/// * hp цели ушло в ноль ИМЕННО ЭТИМ ударом (:443).
///
/// Чего в гейтах НЕТ — прочитано по телу процедуры, а не додумано:
///
/// * **ни слова про враждебность** — дружественный огонь и добивание своего же
///   раненого дают фраг так же, как убийство врага;
/// * **ни слова про `bbuilding`** — снесённое здание тоже фраг: цель `pobj2`
///   берётся одним `_unit_GetTObj` (:280), и башня-убийца копит счётчик
///   наравне со стрелком;
/// * **ни слова про то, жив ли сам бьющий**: проверка его собственной смерти
///   (`TObj(pobj).hp<=0`, :512) стоит ПОЗЖЕ инкремента.
///
/// Смерти МИМО `_misc_DoDamage` не засчитываются никому вовсе: голод и бунт
/// ([`crate::upkeep`]), цепная смерть стены, снос и захват идут мимо процедуры
/// урона. Осколки — засчитываются: `_misc_DoRoundDamage` зовёт
/// `_misc_DoDamage(owner, ...)` на каждую жертву разлёта (miscext2.script:595)
/// — но только на ЮНИТОВ вокруг цели: сам стрелок (`owner<>dmgHnd`, :583),
/// ЗДАНИЯ (`not TObjProp(pobjprop).bbuilding`, :589) и ПРЯМАЯ цель
/// (`trg<>dmgHnd`, :593) из разлёта исключены — по прямой цели фраг идёт
/// обычным путём, от прямого удара снаряда.
///
/// Расхождение порта (`docs/design/statistics.md` §12): у оригинала `pobj<>nil`
/// — это «объект ещё не убран из мира», то есть труп в анимации смерти фраг
/// ещё получает; у нас слот освобождается в тот же тик
/// ([`crate::combat::apply_deaths`]), и снаряд погибшего стрелка приходит с
/// `owner = None` ([`crate::projectile`]). Наблюдаемого расхождения нет:
/// в ОБЩЕЙ ветке панели счётчик трупа не показывается (гейт `hp>0 and not
/// bdead`, showunitcontrol.inc:370), а ОТРЯДНАЯ сумма (:341-347) таких гейтов
/// НЕ имеет — у оригинала умирающий член отряда в сумму входит, пока
/// идёт анимация смерти. Это окно нам всё равно недоступно: анимации
/// смерти в симе нет вовсе.
pub(crate) fn add_kill(w: &mut World, killer: crate::world::Target) {
    // Насыщение вместо переполнения: у оригинала `Integer` без защиты, у нас
    // `u16` (спека §7). 65535 фрагов одним объектом недостижимы.
    match killer {
        crate::world::Target::Unit(id) => {
            if let Some(u) = w.unit_mut(id) {
                u.kills = u.kills.saturating_add(1);
            }
        }
        crate::world::Target::Building(id) => {
            if let Some(b) = w.building_mut(id) {
                b.kills = b.kills.saturating_add(1);
            }
        }
    }
}

// ---- Фаза тика: графики ---------------------------------------------------

/// Семплирование графиков (nothing.inc:715-743) — раз в 100 тиков, слотам
/// 0..10.
///
/// Номер точки жёстко привязан ко времени: точка `n` соответствует моменту
/// `5n` игровых секунд, поэтому проверка — простое `tick % 100 == 0`, а не
/// «прошло ли 100 тиков с прошлой точки». Догон пачкой (`enum`,
/// nothing.inc:727-734) при фиксированном тике недостижим и не перенесён:
/// он существует ради рывков реального времени, которых в lockstep нет.
///
/// **Гейта по рамке матча нет и в оригинале**: блок стоит в ГЛОБАЛЬНОМ
/// прогрессе за одним условием «не на паузе» (nothing.inc:75), то есть графики
/// копятся и в редакторе. Поэтому фаза исполняется и в
/// [`crate::MatchStage::Sandbox`].
pub(crate) fn run(w: &mut World) {
    if !w.tick.is_multiple_of(SAMPLE_PERIOD) {
        return;
    }
    // `counter.farmused` всех слотов ОДНИМ проходом. Смысл тот же, что у
    // [`crate::population::used`] (живые юниты игрока), но без одиннадцати
    // проходов по всему массиву: на карте с двадцатью тысячами юнитов это
    // разница между 220 000 и 20 000 итераций на семпле.
    let mut used = [0i64; SAMPLED_PLAYERS];
    for u in &w.units {
        if !u.alive {
            continue;
        }
        // Слот вне 0..SAMPLED_PLAYERS (наёмник и служебные) не семплируется —
        // `for i:=0 to gc_MaxPlayerCount-2` (nothing.inc:721).
        if let Some(slot) = used.get_mut(u.owner as usize) {
            *slot += 1;
        }
    }
    for (owner, popul) in used.iter().enumerate() {
        let score = w.player(owner as u8).scores();
        let p = w.player_mut(owner as u8);
        p.stat.population.push(*popul);
        p.stat.score_points.push(score);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Шаг графика — 5 игровых секунд (nothing.inc:719) = 100 тиков.
    #[test]
    fn sample_period_is_five_game_seconds() {
        assert_eq!(SAMPLE_PERIOD, 100);
        // Частота проверки (0.2 с = 4 тика) делит шаг нацело — значит точки
        // ложатся ровно на кратные 100 тики, как у оригинала.
        assert!(SAMPLE_PERIOD.is_multiple_of(4));
    }

    /// Наёмник (слот 11) в семплировании не участвует (nothing.inc:721).
    #[test]
    fn mercenary_slot_is_not_sampled() {
        assert_eq!(SAMPLED_PLAYERS, 11);
    }

    /// Корзины расходов независимы, а отмена вычитает (unit.script:5869-5883).
    #[test]
    fn spend_buckets_are_independent_and_signed() {
        let mut s = Statistics::default();
        let price = [1, 2, 3, 4, 5, 6];
        s.add_spent(Spend::Upgrades, &price, 1);
        s.add_spent(Spend::Mines, &price, 1);
        s.add_spent(Spend::Upgrades, &price, -1);
        assert_eq!(s.res_on_upgrade, [0; NUM_RESOURCES], "отмена вычла цену");
        assert_eq!(s.res_on_mines, price, "шахтная корзина не тронута");
        assert_eq!(s.res_on_units, [0; NUM_RESOURCES]);
        assert_eq!(s.res_on_buildings, [0; NUM_RESOURCES]);
    }

    /// Отмена умеет уводить счётчик НИЖЕ нуля: клипа в оригинале нет
    /// (спека §10.13), в отличие от `counter.scores`.
    #[test]
    fn cancel_can_drive_the_counter_negative() {
        let mut s = Statistics::default();
        s.add_spent(Spend::Upgrades, &[0, 0, 0, 100, 0, 0], -1);
        assert_eq!(s.res_on_upgrade[3], -100);
    }
}
