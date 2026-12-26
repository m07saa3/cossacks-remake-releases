//! Каданс стейт-машины ОБЪЕКТА — часы, по которым живут гейты
//! `arg_obj.progresstick mod N` (кирпичи N-K63/N-K64, спека
//! `docs/spec/object-state-cadence.md` §10-§13).
//!
//! # Что это за счётчик
//!
//! `arg_obj.progresstick` (`classes.script:37`) — счётчик тактов САМОГО
//! объекта, и таких счётчиков в игре четыре разных (§10.1). Этот — первый:
//! он растёт не кадром и не мировым тиком, а собственным
//! `StateMachineInterval` объекта из `.prop`:
//!
//! | Интервал | Кому | Якорь |
//! |---|---|---|
//! | 25 мс | трём шахтам `eurcoa`/`eurgol`/`euriro` | `eurcoa.prop:46` |
//! | 33 мс | всем остальным зданиям | `refbuilding.prop:171` |
//! | 60 мс | `media = water` ∨ `bartillery` (14 юнитов) | `battleship.prop:43`, `cannon.prop:19` |
//! | 100 мс | всем остальным юнитам | `refunit.prop:169` |
//! | 135 мс | крестьянам (`usage = peasant`) | восемь `pea*.prop`, строка 19 (напр. `peaaus.prop:19`) |
//!
//! Наш тик — 50 мс, поэтому интервал не делит тик нацело: за один тик мира
//! объект делает 0, 1 или 2 такта. Схема — целочисленный накопитель
//! миллисекунд с догоном (§12): `acc += 50; пока acc >= interval { acc -=
//! interval; такт }`. Догон движок НЕ делает (он исполняет состояние не чаще
//! раза за кадр, `FUN_007c4cc8`, `cossacks.c:485266`), но при нормальных 60
//! FPS кадр короче любого интервала и тактов не теряется — то есть догон
//! воспроизводит поведение оригинала, а не отклоняется от него.
//!
//! # Почему счётчик и гейты разнесены по фазам
//!
//! В оригинале тело такта — один вызов на объект, и порядок внутри него
//! жёсткий (§10.3 для здания, §10.4 для юнита): гейты читают ЛОКАЛЬНУЮ копию
//! `progresstick`, снятую в самом начале тела (`b/nothing.inc:12`,
//! `u/nothing.inc:18`), а инкремент — ПОСЛЕДНЕЕ действие тела
//! (`b/nothing.inc:492`, `u/nothing.inc:588`). У нас тело такта размазано по
//! фазам тика мира (`docs/design/m1-core.md`), поэтому та же семантика
//! собирается из двух половин:
//!
//! * [`run`] в начале тика — двигает накопитель и кладёт в `sm_ticks` число
//!   тактов ЭТОГО тика мира; `progress_tick` при этом НЕ меняется и до конца
//!   тика равен «локальной копии» оригинала;
//! * [`commit`] в конце тика — прибавляет `sm_ticks`, то есть выполняет тот
//!   самый последний инкремент.
//!
//! Любой гейт между ними читает `progress_tick` и спрашивает [`gate`]:
//! «открылся ли `mod N` хотя бы на одном из тактов этого тика».
//!
//! Гейтов `progresstick mod N` в игре ровно шесть мест на пять механик (§10.2).
//! У нас перенесены два: `mod 31` — пересчёт `rallytmp` ([`crate::rally`],
//! `bld/nothing.inc:441`) и `mod 3` — сверка регионов маршрута
//! ([`crate::movement`], `unit.inc/nothing.inc:537`). Остальные — долг:
//! `mod 7` (дым руин) живёт в клиенте, `mod 3` «умный поиск» не заведён,
//! `mod 15` (список сетевой синхры) к нашей lockstep-сети не применим.
//! Константа `cProgressCheckCapture = 19` (`bld/nothing.inc:14`) в оригинале
//! ОБЪЯВЛЕНА И НЕ ИСПОЛЬЗУЕТСЯ НИГДЕ — захват идёт по абсолютной метке
//! `lasttimecheckcapture` ([`crate::capture`]); переносить нечего.
//!
//! # Фаза на рождении
//!
//! `obj.progresstick := floor(RandomExt*32)` (`unit.script:2707`) — объекты
//! разносятся по фазе, чтобы дорогая работа гейтов не сваливалась на один
//! такт. Бросок делается ПЕРЕД броском `uniqrnd` (`:2726`) — порядок важен,
//! потому что поток ГПСЧ у нас один ([`crate::rng::Rng`]); решение владельца
//! 2026-09-01 (`docs/port/bricks/N-K64.md`): фаза берётся именно броском,
//! вариант «вывести из индекса, не тратя ГПСЧ» отклонён.

use crate::world::World;

/// Длина нашего тика мира в миллисекундах игрового времени.
pub const WORLD_STEP_MS: u16 = 1000 / crate::TICK_RATE as u16;

/// `StateMachineInterval` обычного здания (`refbuilding.prop:171`), мс.
pub const BUILDING_INTERVAL_MS: u16 = 33;

/// `StateMachineInterval` шахты (`eurcoa.prop:46`, те же 25 у `eurgol` и
/// `euriro`), мс. Признак — ровно `usage = gc_obj_usage_mine`: единственная
/// ветка скриптов, ставящая этим трём sid базовые настройки, зовёт
/// `SetObjBuildingBaseSettings(objprop, True, 500, gc_obj_usage_mine)`
/// (`unit.script:2311-2312`).
pub const MINE_INTERVAL_MS: u16 = 25;

/// Модуль фазы рождения: `progresstick := floor(RandomExt*32)`
/// (`unit.script:2707`) — фаза лежит в [0, 31].
pub const PHASE_MOD: u64 = 32;

/// Интервал такта ЗДАНИЯ по его `usage`.
pub fn building_interval_ms(usage: i64) -> u16 {
    if usage == crate::building::USAGE_MINE {
        MINE_INTERVAL_MS
    } else {
        BUILDING_INTERVAL_MS
    }
}

/// Фаза такта при рождении объекта — ОДИН бросок ГПСЧ, как
/// `floor(RandomExt*32)` (`unit.script:2707`).
///
/// Зовётся ПЕРВЫМ из бросков спавна: в оригинале `progresstick` присваивается
/// раньше `uniqrnd` (`:2726`), а у нас поток ГПСЧ один и порядок бросков —
/// часть состояния.
pub(crate) fn birth_phase(w: &mut World) -> u32 {
    w.rng.range(PHASE_MOD) as u32
}

/// Сколько тактов объекта укладывается в один тик мира: накопитель с догоном.
///
/// Возвращает число тактов и оставляет в `acc` остаток. Интервал 0 —
/// «состояние не исполняется вовсе» (`refenv.prop:172`, природа), тактов нет.
fn advance(acc: &mut u16, interval: u16) -> u8 {
    if interval == 0 {
        return 0;
    }
    let mut a = *acc + WORLD_STEP_MS;
    let mut ticks = 0u8;
    while a >= interval {
        a -= interval;
        ticks += 1;
    }
    *acc = a;
    ticks
}

/// Открылся ли гейт `progresstick mod n = 0` хотя бы на одном из тактов,
/// сделанных объектом за этот тик мира.
///
/// `progress_tick` — значение НА НАЧАЛО тика мира (та самая локальная копия
/// оригинала), `ticks` — сколько тактов объект делает в этом тике.
pub fn gate(progress_tick: u32, ticks: u8, n: u32) -> bool {
    debug_assert!(n > 0);
    (0..u32::from(ticks)).any(|j| progress_tick.wrapping_add(j).is_multiple_of(n))
}

/// Начало тика мира: раздать каждому живому объекту число тактов.
///
/// Стои́т ДО всех фаз, читающих гейты (`movement`, `rally`, `upkeep::rolls`).
/// `progress_tick` здесь не трогается — его двигает [`commit`] в самом конце
/// тика, ровно как последний оператор тела в оригинале.
pub(crate) fn run(w: &mut World) {
    for i in 0..w.units.len() {
        if !w.units[i].alive {
            w.units[i].sm_ticks = 0;
            continue;
        }
        let interval = w
            .classes
            .get(w.units[i].class as usize)
            .map_or(100, |c| c.sm_interval_ms);
        let mut acc = w.units[i].sm_acc;
        let ticks = advance(&mut acc, interval);
        w.units[i].sm_acc = acc;
        w.units[i].sm_ticks = ticks;
    }
    for i in 0..w.buildings.len() {
        if !w.buildings[i].alive {
            w.buildings[i].sm_ticks = 0;
            continue;
        }
        let interval = w
            .building_classes
            .get(w.buildings[i].class as usize)
            .map_or(BUILDING_INTERVAL_MS, |c| building_interval_ms(c.usage));
        let mut acc = w.buildings[i].sm_acc;
        let ticks = advance(&mut acc, interval);
        w.buildings[i].sm_acc = acc;
        w.buildings[i].sm_ticks = ticks;
    }
}

/// Конец тика мира: `progresstick := progresstick + 1` за каждый такт
/// (`b/nothing.inc:492`, `u/nothing.inc:588`).
///
/// Мёртвый объект инкремента не получает: у оригинала весь такт пропускается
/// вместе с инкрементом (`bdead`, `b/nothing.inc:293`, `u/nothing.inc:115`).
pub(crate) fn commit(w: &mut World) {
    for u in &mut w.units {
        if u.alive {
            u.progress_tick = u.progress_tick.wrapping_add(u32::from(u.sm_ticks));
        }
    }
    for b in &mut w.buildings {
        if b.alive {
            b.progress_tick = b.progress_tick.wrapping_add(u32::from(b.sm_ticks));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Догон: 50 мс тика мира против 33 мс такта здания дают чередование
    /// 1-2-1-2..., а против 25 мс шахты — ровно два такта каждый тик.
    #[test]
    fn accumulator_catches_up() {
        let mut acc = 0u16;
        let seq: Vec<u8> = (0..6).map(|_| advance(&mut acc, 33)).collect();
        assert_eq!(seq, vec![1, 2, 1, 2, 1, 2], "33 мс: 1.515 такта на тик");
        let mut acc = 0u16;
        let seq: Vec<u8> = (0..4).map(|_| advance(&mut acc, 25)).collect();
        assert_eq!(seq, vec![2, 2, 2, 2], "25 мс: ровно два такта на тик");
        let mut acc = 0u16;
        let seq: Vec<u8> = (0..4).map(|_| advance(&mut acc, 100)).collect();
        assert_eq!(seq, vec![0, 1, 0, 1], "100 мс: такт через тик");
        let mut acc = 0u16;
        let seq: Vec<u8> = (0..6).map(|_| advance(&mut acc, 60)).collect();
        assert_eq!(seq, vec![0, 1, 1, 1, 1, 1], "60 мс: 0.83 такта на тик");
    }

    /// Интервал 0 (`refenv.prop:172`) — состояние не исполняется вовсе.
    #[test]
    fn zero_interval_never_ticks() {
        let mut acc = 0u16;
        assert_eq!(advance(&mut acc, 0), 0);
        assert_eq!(acc, 0);
    }

    /// Гейт видит ВСЕ такты тика мира, а не только первый: здание с фазой 30
    /// и двумя тактами обязано поймать `mod 31` на втором.
    #[test]
    fn gate_sees_every_tick_of_the_world_step() {
        assert!(!gate(30, 1, 31), "первый такт даёт 30 — гейт закрыт");
        assert!(gate(30, 2, 31), "второй такт даёт 31 — гейт открыт");
        assert!(gate(0, 1, 31), "фаза 0 открывает гейт на первом же такте");
        assert!(!gate(1, 1, 3));
        assert!(gate(2, 2, 3), "такты 2 и 3 — второй кратен трём");
    }

    /// Тактов нет — гейт закрыт при любой фазе.
    #[test]
    fn no_ticks_no_gate() {
        for phase in 0..64 {
            assert!(!gate(phase, 0, 3));
        }
    }

    /// Шахта тикает вдвое чаще обычного здания (`eurcoa.prop:46` против
    /// `refbuilding.prop:171`).
    #[test]
    fn mine_interval_comes_from_usage() {
        assert_eq!(
            building_interval_ms(crate::building::USAGE_MINE),
            MINE_INTERVAL_MS
        );
        assert_eq!(building_interval_ms(0), BUILDING_INTERVAL_MS);
        assert_eq!(
            building_interval_ms(crate::building::USAGE_CENTER),
            BUILDING_INTERVAL_MS
        );
    }
}
