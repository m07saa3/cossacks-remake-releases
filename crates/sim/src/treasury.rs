//! Казна двойная: `setres` копится, `res` догоняет (`WriteRes`).
//!
//! Спека — `docs/spec/frame-cycle.md` §3.6 и §4 (строка «период `WriteRes` /
//! `WriteLanSyncData`»), разбор порта — `docs/design/m5-economy-frame.md` §9.
//! Пути ссылок — от `D:\SteamLibrary\steamapps\common\Cossacks 3\data\`.
//!
//! # Почему копий две
//!
//! У оригинала на казну три числа: `setres`, `res` и `lanres`
//! (`classes.script:3680`), и все три хранятся инвертированными (`not amount`,
//! `res.script:64`) — дешёвая защита от поиска числа в памяти. Поведение несут
//! только первые два:
//!
//! * приход и расход идут в `setres` (`res.script:43`);
//! * при расходе (`amount<0`) тут же меняется и `res` (`res.script:44-45`);
//! * `res` догоняет `setres` целиком в состоянии `WriteRes`
//!   (`writeres.inc:87-91`), и делается это ВНЕ сетевого гейта — то есть и в
//!   одиночной игре;
//! * все проверки «хватает ли» читают `res` (`misc.script:766-792`,
//!   `unit.script:5711-5716`, `player.script:290`).
//!
//! Наружу выходит асимметрия: **добытое становится тратимым с задержкой, а
//! потраченное списывается мгновенно**. `lanres` — снимок для сетевой дельты
//! (`writeres.inc:17`, `:83`), поведения не несёт, и у нас его нет.
//!
//! # Период
//!
//! Глобальный такт зовёт `WriteRes`, когда с прошлого раза прошло больше 0.1 с
//! РЕАЛЬНОГО времени (`GetCurrentTime`, `progress/progress.inc/nothing.inc:
//! 697-702`), а на паузе — немедленно из самого начисления
//! (`res.script:47-55`). Реального времени в lockstep нет; решением владельца
//! (2026-09-02, `docs/port/bricks/N-R11.md`) все периоды реального времени §7
//! спеки переводятся в тики по тику 50 мс, то есть 0.1 с = 2 тика. Паузы у
//! ядра тоже нет — пауза живёт снаружи и тиков не производит, — поэтому
//! немедленная ветка паузы сводится к общему правилу.

use crate::world::World;

/// Период `WriteRes` — 0.1 с реального времени (`nothing.inc:698`) при тике
/// 50 мс: `0.1 / 0.05 = 2` тика (спека `frame-cycle.md` §4).
pub const WRITE_RES_PERIOD_TICKS: u64 = 2;

/// Состояние `WriteRes` в части, которая работает и в одиночной игре:
/// `res[j] := setres[j]` по всем игрокам и всем видам ресурса
/// (`writeres.inc:87-91`). Гейт вызова — `nothing.inc:698`.
///
/// В глобальном такте оригинала блок стоит между концом перемирия
/// (`nothing.inc:658-695`) и семплированием графиков (`:716-743`) — у нас,
/// соответственно, между [`crate::victory`] и [`crate::stats`] (спека §3.2,
/// пункты 17-19).
pub fn run(w: &mut World) {
    // Первый такт партии у оригинала попадает в гейт всегда:
    // `gfloat_lan_lastsyncrestime` стартует нулём, а `GetCurrentTime` нулём не
    // бывает, значит разность заведомо больше 0.1. Отсюда фаза тиков 0, 2, 4…
    if !w.tick.is_multiple_of(WRITE_RES_PERIOD_TICKS) {
        return;
    }
    w.write_res();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class::NUM_RESOURCES;
    use crate::economy::{RES_FOOD, RES_GOLD};
    use crate::map::Map;

    fn world() -> World {
        World::new(1, Map::open(32, 32), Vec::new())
    }

    /// `res.script:43` — приход ложится только в накопитель; тратимая казна
    /// его не видит, пока не сработает `WriteRes`.
    #[test]
    fn income_lands_in_the_accumulator_only() {
        let mut w = world();
        w.add_resource(0, RES_FOOD, 100);
        assert_eq!(w.resources(0)[RES_FOOD as usize], 0, "res не шевельнулся");
        assert_eq!(
            w.pending_resources(0)[RES_FOOD as usize],
            100,
            "setres принял приход"
        );
    }

    /// `res.script:44-45` — расход виден в обеих копиях сразу.
    #[test]
    fn spending_hits_both_copies_at_once() {
        let mut w = world();
        w.set_resources(0, [500; NUM_RESOURCES]);
        w.add_resource(0, RES_GOLD, -200);
        assert_eq!(w.resources(0)[RES_GOLD as usize], 300);
        assert_eq!(w.pending_resources(0)[RES_GOLD as usize], 300);
    }

    /// `res.script:41` — `amount = 0` не делает ничего вовсе.
    #[test]
    fn zero_amount_changes_nothing() {
        let mut w = world();
        w.set_resources(0, [7; NUM_RESOURCES]);
        w.add_resource(0, RES_FOOD, 0);
        assert_eq!(w.resources(0)[RES_FOOD as usize], 7);
        assert_eq!(w.pending_resources(0)[RES_FOOD as usize], 7);
    }

    /// `writeres.inc:87-91` — догон копирует накопитель целиком, по всем
    /// игрокам и всем шести видам ресурса.
    #[test]
    fn catch_up_copies_every_player_and_kind() {
        let mut w = world();
        w.add_resource(0, RES_FOOD, 10);
        w.add_resource(3, RES_GOLD, 20);
        w.write_res();
        assert_eq!(w.resources(0)[RES_FOOD as usize], 10);
        assert_eq!(w.resources(3)[RES_GOLD as usize], 20);
    }

    /// Период — 2 тика (`nothing.inc:698` + решение владельца 2026-09-02):
    /// фаза срабатывает на чётных тиках и молчит на нечётных.
    #[test]
    fn period_is_two_ticks() {
        let mut w = world();
        w.add_resource(0, RES_FOOD, 5);
        w.tick = 1;
        run(&mut w);
        assert_eq!(w.resources(0)[RES_FOOD as usize], 0, "нечётный тик молчит");
        w.tick = 2;
        run(&mut w);
        assert_eq!(w.resources(0)[RES_FOOD as usize], 5, "чётный тик догоняет");
    }

    /// Тик мира целиком: приход, доставшийся нечётному тику, ждёт чётного.
    /// Фаза стои́т внутри тика, поэтому «через тик» — это ровно один
    /// дополнительный `step`.
    #[test]
    fn income_of_an_odd_tick_waits_for_the_next_catch_up() {
        let mut w = world();
        w.tick = 1;
        w.add_resource(0, RES_FOOD, 5);
        w.step(&[]);
        assert_eq!(w.resources(0)[RES_FOOD as usize], 0, "тик 1 догона не даёт");
        w.step(&[]);
        assert_eq!(w.resources(0)[RES_FOOD as usize], 5, "тик 2 догоняет");
    }

    /// Стартовая раздача (`initmapgen.inc:169-171`) кладёт число сразу в обе
    /// копии: задержки на старте партии нет.
    #[test]
    fn start_resources_are_spendable_at_once() {
        let mut w = world();
        w.set_resources(2, [1000; NUM_RESOURCES]);
        assert_eq!(w.resources(2), [1000; NUM_RESOURCES]);
        assert_eq!(w.pending_resources(2), [1000; NUM_RESOURCES]);
    }

    /// Догон не умеет уменьшать: расход уже снят с обеих копий, поэтому
    /// `setres` никогда не ниже `res` и `WriteRes` только добавляет.
    #[test]
    fn catch_up_never_gives_back_what_was_spent() {
        let mut w = world();
        w.set_resources(0, [100; NUM_RESOURCES]);
        w.add_resource(0, RES_GOLD, -40);
        w.write_res();
        assert_eq!(
            w.resources(0)[RES_GOLD as usize],
            60,
            "потраченное не вернулось"
        );
    }
}
