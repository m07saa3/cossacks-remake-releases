//! Руины: стадии смерти здания и занятость клеток (кирпич N-R1-d).
//!
//! Спека — `docs/spec/revision-lib-sweep.md` §4.3, контекст —
//! `docs/spec/building-combat.md` §7.2-7.4; разбор решений —
//! `docs/design/nr1d-ruins.md`.
//!
//! В оригинале смерть здания не убирает объект с карты: тег смерти запускает
//! ЦЕПОЧКУ отложенных состояний, и клетки маски коллизии освобождаются только
//! в её конце.
//!
//! ```text
//! units/building.inc/settagstates.inc:32-53   тег death у НЕ стены
//!    iOldEssential = birth (недострой):        :34-40
//!       visual_stage_1, DeathStage2 через gc_building_deathtime_1 = 30 с
//!    иначе (достроенное):                      :42-52
//!       visual_stage_0, DeathStage1 через gc_building_deathtime_0 = 30 с,
//!       у шахты (usage = mine) вдвое            :47-49
//! units/building.inc/deathstage1.inc:4-11     visual_stage_1,
//!       DeathStage2 через gc_building_deathtime_1 = 30 с, шахте снова вдвое
//! units/building.inc/deathstage2.inc:15       GameObjectRequestToDestroy →
//!       _misc_PrepareDestroyGameObject (ondestroy.inc:11) снимает коллизию
//! ```
//!
//! Константы: `gc_building_deathtime_0 = 30`, `gc_building_deathtime_1 = 30`
//! (dmscript.global:183-184). Итого достроенное здание держит клетки 60 с
//! (1200 тиков), шахта — 120 с (2400), недострой — 30 с (600).
//!
//! Стена и ворота (`objprop.bwall`, unit.script:2264, 2298) руин не оставляют:
//! `_misc_PrepareDestroyGameObject` вызывается у них в ТИК СМЕРТИ
//! (units/building.inc/ontagstates.inc:313-320), а `DelayDestroy` через
//! `gc_unit_deathtime_3 = 4 с` (:334, dmscript.global:190) убирает уже
//! непроходимый и невидимый объект. Дыра в стене проходима сразу, поэтому в
//! ядре у стены нет руины вовсе — [`crate::World::demolish_building`]
//! освобождает её клетки на месте.
//!
//! Чего руина НЕ делает: она не цель и не объект владельца.
//! `SetGameObjectMyPlayableObject(False)` (ontagstates.inc:86) и
//! `_unit_DestroyObj` (miscext2.script:4205-4266: `bdead := True`, снятие со
//! скан-сетки, вычет из счётчиков игрока) отрабатывают в тик смерти. У нас это
//! ровно то, что уже делает `demolish_building`: слот здания освобождается
//! сразу, руина живёт отдельным списком и знает только якорь, класс и стадию.

use serde::{Deserialize, Serialize};

use crate::building::USAGE_MINE;
use crate::fx::V2;
use crate::world::World;

/// `gc_building_deathtime_0` (dmscript.global:183) — секунды до `DeathStage1`.
pub const DEATHTIME_0_SEC: u32 = 30;
/// `gc_building_deathtime_1` (dmscript.global:184) — секунды до `DeathStage2`.
pub const DEATHTIME_1_SEC: u32 = 30;
/// `gc_unit_deathtime_3` (dmscript.global:190) — через столько секунд после
/// смерти сегмент стены УНИЧТОЖАЕТСЯ движком. В ядре константа не
/// используется, и клиентского долга за ней НЕТ: в тик смерти сегмент и
/// теряет коллизию (ontagstates.inc:318-320), и становится НЕВИДИМЫМ
/// (:323) — `DelayDestroy` убирает уже невидимый объект. Немедленный
/// despawn стены у нас правилен; четырёхсекундного видимого трупа стены в
/// оригинале не существует (поправка судьи N-R1-d2 2026-09-03).
pub const WALL_DEATHTIME_SEC: u32 = 4;

/// Длительность стадии `visual_stage_0` в тиках (шахте — вдвое).
pub const STAGE_0_TICKS: u32 = DEATHTIME_0_SEC * crate::TICK_RATE;
/// Длительность стадии `visual_stage_1` в тиках (шахте — вдвое, но ТОЛЬКО
/// когда здание было достроено: у недостроя ветка settagstates.inc:39 берёт
/// `gc_building_deathtime_1` без множителя).
pub const STAGE_1_TICKS: u32 = DEATHTIME_1_SEC * crate::TICK_RATE;

/// Стадия `visual_stage_0` — меш `<sid>_death1` (ontagstates.inc:269-274).
pub const STAGE_RUBBLE_0: u8 = 0;
/// Стадия `visual_stage_1` — меш `<sid>_death2`.
pub const STAGE_RUBBLE_1: u8 = 1;

/// Руина — след умершего здания, который ещё держит клетки футпринта.
///
/// Живёт отдельным списком [`World::ruins`], а не мёртвым слотом здания:
/// в оригинале объект в этот момент уже `bdead`, снят со скан-сетки и вычтен
/// из счётчиков игрока, то есть от здания у него осталась только геометрия.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ruin {
    /// Владелец покойника — клиенту для цвета обломков, ядру не нужен.
    pub owner: u8,
    /// Индекс в `World::building_classes`: по нему берётся футпринт.
    pub class: u16,
    /// Якорная клетка полутайловой сетки — та же, что была у здания.
    pub anchor: (i32, i32),
    /// Визуальная стадия: [`STAGE_RUBBLE_0`] или [`STAGE_RUBBLE_1`].
    pub stage: u8,
    /// Тик, НА КОТОРОМ стадия заканчивается: `World::tick >= until` —
    /// сработал отложенный переход (`DeathStage1`/`DeathStage2`).
    pub until: u64,
    /// Была ли постройка достроена, то есть прошла ли руина первую стадию.
    /// Ядром не читается — поле для клиента и для отладки: множитель шахты
    /// [`run`] выводит из перехода стадии, а не отсюда.
    pub built: bool,
}

impl Ruin {
    /// Центр якорной полуклетки — та же точка, что [`crate::Building::pos`].
    pub fn pos(&self) -> V2 {
        crate::map::half_cell_center(self.anchor.0, self.anchor.1)
    }
}

/// Множитель времени стадии: шахта (`usage = gc_obj_usage_mine`) лежит вдвое
/// дольше (settagstates.inc:47-49, deathstage1.inc:8-9).
fn mine_factor(w: &World, class: u16) -> u32 {
    match w.building_classes.get(class as usize) {
        Some(bc) if bc.usage == USAGE_MINE => 2,
        _ => 1,
    }
}

/// Сколько тиков руина класса `class` держит клетки, если здание умерло
/// достроенным (`built`) или фундаментом.
pub fn total_ticks(w: &World, class: u16, built: bool) -> u32 {
    if w.building_classes
        .get(class as usize)
        .is_some_and(|bc| bc.is_wall())
    {
        return 0;
    }
    let k = mine_factor(w, class);
    if built {
        (STAGE_0_TICKS + STAGE_1_TICKS) * k
    } else {
        // Недострой: сразу visual_stage_1 и DeathStage2 через
        // gc_building_deathtime_1 БЕЗ удвоения (settagstates.inc:39).
        STAGE_1_TICKS
    }
}

/// Завести руину на месте умершего здания. Зовётся из
/// [`World::demolish_building`] ПОСЛЕ того, как прочитаны поля покойника, и
/// только для не-стен: клетки при этом НЕ освобождаются.
pub(crate) fn spawn(w: &mut World, owner: u8, class: u16, anchor: (i32, i32), built: bool) {
    let (stage, ticks) = if built {
        (STAGE_RUBBLE_0, STAGE_0_TICKS * mine_factor(w, class))
    } else {
        (STAGE_RUBBLE_1, STAGE_1_TICKS)
    };
    let until = w.tick + u64::from(ticks);
    w.push_ruin(Ruin {
        owner,
        class,
        anchor,
        stage,
        until,
        built,
    });
}

/// Фаза тика: отложенные переходы `DeathStage1`/`DeathStage2`.
///
/// Стои́т сразу за [`crate::building_combat::run`]: в оригинале это таймеры
/// стейт-машины САМОГО здания, то есть та же фаза, что догорание и выстрел
/// башни. Здание, умершее в этом тике, свою руину здесь не двигает: `until`
/// отсчитан от текущего `World::tick`.
pub(crate) fn run(w: &mut World) {
    if w.ruins.is_empty() {
        return;
    }
    let tick = w.tick;
    // Освобождённые клетки собираются отдельно: занятость снимается уже после
    // прохода, чтобы порядок обхода списка не влиял на результат.
    let mut freed: Vec<(u16, (i32, i32))> = Vec::new();
    let mut i = 0;
    while i < w.ruins.len() {
        if w.ruins[i].until > tick {
            i += 1;
            continue;
        }
        if w.ruins[i].stage == STAGE_RUBBLE_0 {
            // DeathStage1 (deathstage1.inc:5-11).
            let k = mine_factor(w, w.ruins[i].class);
            let r = &mut w.ruins[i];
            r.stage = STAGE_RUBBLE_1;
            r.until = tick + u64::from(STAGE_1_TICKS * k);
            i += 1;
        } else {
            // DeathStage2 (deathstage2.inc:15) — объект исчезает, клетки
            // маски освобождаются.
            let r = w.ruins.remove(i);
            freed.push((r.class, r.anchor));
        }
    }
    for (class, anchor) in freed {
        w.free_ruin_footprint(class, anchor);
    }
}
