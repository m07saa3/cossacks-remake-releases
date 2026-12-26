//! Содержание армии: непрерывный отток ресурсов из казны, голод и бунт.
//!
//! Спека — `docs/spec/consume-famine.md` (надстройка над `docs/spec/upkeep.md`),
//! разбор решений порта — `docs/design/m5-economy-frame.md` §1. Пути ссылок — от
//! `D:\SteamLibrary\steamapps\common\Cossacks 3\data\`.
//!
//! # Два контура, разнесённых по стейт-машинам оригинала
//!
//! **Половина А — казна** ([`run`]): раз в прогресс-тик игрока с казны
//! списывается `resconsume[i]` по накопителю (`_player_ProcessResourceConsume`,
//! player.script:270-322). Не хватило на целую единицу — забирается остаток и
//! взводится флаг: еда → `bfamine`, золото → `brebellion`. Флаги гаснут в конце
//! того же вызова, как только в казне снова что-то есть.
//!
//! **Половина Б — юниты** ([`rolls`]): на тике стейт-машины юнита (100 мс,
//! крестьянин 135 мс, артиллерия/корабли 60 мс) юнит смотрит на флаги СВОЕГО
//! игрока и бросает кубик — при `bfamine` умереть на месте (nothing.inc:449-486),
//! при `brebellion` и `bmercenary` перейти к слоту 11 (nothing.inc:487-506).
//!
//! # Число обращений к ГПСЧ критично (решение владельца 2026-08-12)
//!
//! В lockstep расходятся не проценты, а ПОТОК случайных чисел: все узлы тянут
//! из `World::rng` один поток. Оригинал в онлайне при easy/normal делает ДВА
//! броска подряд (nothing.inc:482), что развело бы офлайн- и онлайн-реплеи
//! одного матча. Поэтому у нас ВСЕГДА один бросок на проверку смерти, порог по
//! сложности 50/12/5 из 32768 (`coverage/improvements.ron/famine-single-rng-roll`).
//!
//! # Почему песочница не голодает
//!
//! Обе половины — часть прогресс-тика игрока, а он в редакторе не исполняется
//! (гейт progress.inc:54). Поэтому [`run`] и [`rolls`] выходят первой строкой в
//! [`MatchStage::Sandbox`] — ровно как [`crate::victory`]. Весь корпус золотых
//! реплеев — песочница, так что содержание их траекторий не касается.

use crate::class::NUM_RESOURCES;
use crate::economy::{RES_FOOD, RES_GOLD};
use crate::player::MERCENARY;
use crate::world::{MatchStage, UnitId, World, MAX_PLAYERS};

/// `gc_obj_foodperunit = 30` (dmscript.global:808) — база еды на каждого юнита
/// без `bnohungry` (unit.script:3820-3821).
pub const FOOD_PER_UNIT: i64 = 30;

/// `speed = 20000` знаменателя расхода (player.script:282). При `mult = 100`
/// (player.script:281) целый знаменатель накопителя — 2 000 000.
const CONSUME_DEN: i64 = 20_000 * 100;

/// `resconsume * gc_time_to_frames * Δt * mult` при Δt = 1/TICK_RATE:
/// `32 * 100 / 20 = 160` за наш тик — тот же множитель, что у дохода.
const PER_TICK: i64 = 32 * 100 / crate::TICK_RATE as i64;

/// `gc_c1rand_to_random = 32768` (dmscript.global:176) — диапазон
/// `_misc_RandomInt = floor(random*32768)` (misc.script:494-498).
const RNG_RANGE: u64 = 32_768;

// ---- Половина А: казна ----------------------------------------------------

/// `resconsume[i]` игрока — сумма `consume` по живым объектам плюс
/// `gc_obj_foodperunit` за каждого живого не-`nohungry` не-здание. НЕ поле
/// состояния: считается проходом, как `mine::income` и `population::farm`
/// (спека §7.2).
///
/// Учитываются все ЖИВЫЕ юниты, в том числе сидящие в шахте: счётчик набирается
/// по факту существования объекта (unit.script:3809-3821), а не активности.
/// Здания — только ДОСТРОЕННЫЕ (гейт `bbuilt`, unit.script:3798).
pub fn consume(w: &World, owner: u8) -> [i64; NUM_RESOURCES] {
    consume_all(w)
        .get(owner as usize)
        .copied()
        .unwrap_or([0i64; NUM_RESOURCES])
}

/// `resconsume[i]` ВСЕХ игроков сразу (кирпич N-P8). До него [`run`] звал
/// [`consume`] по игроку — то есть проходил весь список юнитов одиннадцать раз
/// за тик, по разу на слот.
///
/// Юниты берутся из derived-счётчика `counter.resconsume`
/// ([`World::consume_units`]) — того самого, который оригинал ведёт дельтой в
/// `_unit_AddObjToPlayerCounters` / `_unit_RemoveObjFromPlayerCounters`
/// (unit.script:3810, :3821 и :3896, :3907); пока кэш не собран (свежий мир,
/// копия наблюдателя, мир из снапшота), счётчик честно считается проходом —
/// ответ тот же. Здания складываются проходом: их сотни, а `built`/`owner`
/// у них меняются мимо этих двух хуков.
///
/// Сумма целых от порядка слагаемых не зависит (float в ядре запрещён), поэтому
/// результат побитово тот же, что у прежнего одиночного [`consume`]. Слот
/// наёмников считается наравне с прочими: его отбрасывает сам [`run`]
/// (progress.inc:144), а публичный [`consume`] обязан отвечать за любой слот.
pub(crate) fn consume_all(w: &World) -> [[i64; NUM_RESOURCES]; MAX_PLAYERS] {
    let mut out = w.consume_units();
    for b in w.buildings.iter().filter(|b| b.alive && b.built) {
        let Some(slot) = out.get_mut(b.owner as usize) else {
            continue;
        };
        let Some(bc) = w.building_classes.get(b.class as usize) else {
            continue;
        };
        for (cell, add) in slot.iter_mut().zip(bc.consume.iter()) {
            *cell += *add;
        }
    }
    out
}

/// Половина А: списание содержания и флаги голода/бунта для всех игроков.
///
/// Целочисленная транскрипция `_player_ProcessResourceConsume`
/// (player.script:270-322), близнец [`crate::mine::process_income`] с другим
/// знаменателем (2 000 000 вместо 25 000).
pub(crate) fn run(w: &mut World) {
    if w.stage() == MatchStage::Sandbox {
        return;
    }
    // Оба агрегата — одним проходом на всех игроков (кирпич N-P8). Поднять их
    // из цикла можно потому, что тело цикла меняет ТОЛЬКО казну, флаги и
    // статистику игрока, а ни `resconsume`, ни `resincome` от казны не зависят:
    // они считаются по живым объектам и сидящим в шахтах, а ни тех, ни других
    // фаза содержания не трогает (голодные смерти — уже в [`rolls`], фазой позже).
    let consume_by_player = consume_all(w);
    let income_by_player = crate::mine::income_all(w);
    for owner in 0..MAX_PLAYERS as u8 {
        // Слоту 11 расход не считается (progress.inc:144).
        if owner == MERCENARY {
            continue;
        }
        let consume = consume_by_player[owner as usize];
        // Доход нужен ровно для предиката бунта (306-309) — считаем один раз.
        let income_gold = income_by_player[owner as usize][RES_GOLD as usize];
        for k in 0..NUM_RESOURCES {
            // `if (resconsume>0)` — нулевой расход остаток не двигает (:279).
            if consume[k] <= 0 {
                continue;
            }
            let bank = w.player(owner).consume_remains[k] + PER_TICK * consume[k];
            let value = bank / CONSUME_DEN;
            w.player_mut(owner).consume_remains[k] = bank % CONSUME_DEN;
            if value == 0 {
                continue;
            }
            let have = w.resources(owner)[k];
            if have >= value {
                // Хватило: списать value, снять флаг (292-296).
                w.add_resource(owner, k as u8, -value);
                w.stat_mut(owner).add_on_life(k as u8, value);
                if k == RES_FOOD as usize {
                    w.player_mut(owner).famine = false;
                } else if k == RES_GOLD as usize {
                    w.player_mut(owner).rebellion = false;
                }
            } else {
                // Не хватило: забрать ВЕСЬ остаток, взвести флаг (301-309).
                if have > 0 {
                    w.add_resource(owner, k as u8, -have);
                    w.stat_mut(owner).add_on_life(k as u8, have);
                }
                if k == RES_FOOD as usize {
                    w.player_mut(owner).famine = true;
                } else if k == RES_GOLD as usize {
                    // `brebellion := (resconsume[gold] > resincome[gold])`
                    // (306-309) — сравнение несоизмеримых величин, ошибка
                    // оригинала, переносится дословно (спека §4.3, п. 3).
                    w.player_mut(owner).rebellion = consume[RES_GOLD as usize] > income_gold;
                }
            }
        }
        // Безусловный хвост (318-321): пороги гашения АСИММЕТРИЧНЫ — бунт
        // снимается при `res[gold] >= 2`, голод при `res[food] > 0`.
        let res = w.resources(owner);
        let p = w.player_mut(owner);
        if p.rebellion && (res[RES_GOLD as usize] >= 2 || consume[RES_GOLD as usize] <= 0) {
            p.rebellion = false;
        }
        if p.famine && (res[RES_FOOD as usize] > 0 || consume[RES_FOOD as usize] <= 0) {
            p.famine = false;
        }
    }
}

// ---- Половина Б: броски по юнитам ------------------------------------------

/// Порог голодной смерти из 32768 по сложности (nothing.inc:482, ветка «онлайн»
/// НЕ заведена — решение владельца). `None` — сложность `none` (-1): не умирает.
fn famine_threshold(difficulty: i8) -> Option<u64> {
    match difficulty {
        d if d >= 2 => Some(50),
        1 => Some(12),
        0 => Some(5),
        _ => None,
    }
}

/// Порог ухода наёмника из 32768 по сложности (nothing.inc:492). `None` —
/// сложность `none` (-1): не дезертирует.
fn rebellion_threshold(difficulty: i8) -> Option<u64> {
    match difficulty {
        d if d >= 2 => Some(6000),
        1 => Some(200),
        0 => Some(100),
        _ => None,
    }
}

/// Половина Б: на каждом ТАКТЕ стейт-машины юнита — бросок голода (потом
/// бунта) по флагам ЕГО игрока.
///
/// Сам каданс живёт в [`crate::cadence`] (кирпич N-K63): накопитель и число
/// тактов этого тика мира выставлены до начала фаз, здесь читается только
/// готовое `sm_ticks`. Обход — по индексу `w.units` (детерминизм). Число
/// обращений к [`crate::rng::Rng`] на юнита за тик — по таблице спеки §5.4:
/// один бросок на такт при взведённом флаге и сложности != -1.
pub(crate) fn rolls(w: &mut World) {
    if w.stage() == MatchStage::Sandbox {
        return;
    }
    let famine_on = w.famine_option();
    for i in 0..w.units.len() {
        if !w.units[i].alive {
            continue;
        }
        // Каданс двигает `cadence::run` в начале тика (общие часы объекта,
        // кирпич N-K63); голод и бунт гейтом `mod N` не ограничены и идут на
        // КАЖДОМ такте — бросок только при взведённом флаге.
        let ticks = w.units[i].sm_ticks;
        for _ in 0..ticks {
            if roll_unit(w, i, famine_on) {
                break; // юнит погиб — дальнейшие броски бессмысленны
            }
        }
    }
}

/// Один бросок стейт-машины юнита `i`: сперва голод (nothing.inc:450), затем
/// бунт (:487). Возвращает `true`, если юнит погиб (голод) — тогда цикл
/// переполнений обрывается.
fn roll_unit(w: &mut World, i: usize, famine_on: bool) -> bool {
    let owner = w.units[i].owner;
    // Сложность — СЛОТОВАЯ (`gPlayer[i].difficulty`, initmapgen.inc:131-133):
    // у бота его уровень из лобби, у человека сложность матча. До задачи П23
    // она была одна на партию, поэтому в мире без ботов пороги те же.
    let difficulty = w.player(owner).difficulty();
    let famine_thr = famine_threshold(difficulty);
    let rebel_thr = rebellion_threshold(difficulty);
    // `bplayable` = юнит НЕ спрятан внутри здания (nothing.inc:126, спека §5.1).
    if w.units[i].is_inside() {
        return false;
    }
    let class = w.units[i].class as usize;
    let (nohungry, mercenary) = w
        .classes
        .get(class)
        .map_or((true, false), |c| (c.nohungry, c.mercenary));

    // Голод: `gProfile.bFamine and bfamine and not bnohungry` (nothing.inc:450-454).
    if famine_on && !nohungry && w.player(owner).famine {
        if let Some(thr) = famine_thr {
            if w.rng.range(RNG_RANGE) < thr {
                // `_unit_SetTagStates(essential_death)` — обычная мгновенная
                // смерть (nothing.inc:483).
                let id = UnitId {
                    index: i as u32,
                    generation: w.units[i].generation,
                };
                w.kill(id);
                return true;
            }
        }
    }

    // Бунт: `brebellion and bmercenary and (plInd<>11)` (nothing.inc:487).
    if mercenary && owner != MERCENARY && w.player(owner).rebellion {
        if let Some(thr) = rebel_thr {
            if w.rng.range(RNG_RANGE) < thr {
                rebel(w, i);
            }
        }
    }
    false
}

/// Наёмник уходит к слоту 11 (`_misc_ChangePlayer(myHnd,
/// GetPlayerHandleByIndex(11), False, False, True)`, nothing.inc:494-495).
///
/// В отличие от захвата ([`crate::capture`]), тут НЕТ `_unit_Stop`: приказы
/// снимаются, КРОМЕ `move` (miscext.script:908-910). Очки старого хозяина
/// падают на `score*3` (scoremodifier = 3, unit.script:3944-3947), очки слота
/// 11 растут по обычному «захвату». Население у нас держится дельтой
/// (`stats::unit_rebelled`/`stats::unit_added`, [`crate::stats`], кирпич
/// N-P5) — «перенести» = пара снять/поставить плюс смена `owner`;
/// `resconsume` по-прежнему считается проходом по живым объектам, для него
/// довольно сменить `owner`.
fn rebel(w: &mut World, i: usize) {
    // `_misc_ChangePlayer:914` зовёт `_unit_RemoveObjFromPlayerCounters`, а тот
    // ВЫНИМАЕТ ЮНИТА ИЗ ОТРЯДА старого хозяина и распускает опустевший отряд
    // (unit.script:3909-3925) — та же процедура, что при захвате
    // ([`crate::capture`]). Без неё дезертир остался бы в строю бывшего
    // владельца, продолжая занимать клетку маски.
    crate::capture::leave_squad(w, i);
    let (old_owner, cid, class) = (w.units[i].owner, w.units[i].cid, w.units[i].class);
    crate::stats::unit_rebelled(w, old_owner, cid, class);
    crate::stats::unit_added(w, MERCENARY, cid, class, true);
    let u = &mut w.units[i];
    u.owner = MERCENARY;
    // Приказы кроме `move` снимаются (miscext.script:908-910).
    crate::orders::keep_move_only(u);
    u.chase = None;
    u.stand_ground = false;
}
