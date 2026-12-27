//! Боёвка: выбор целей (скан решётки в detect-радиусе), атака, урон, смерти.
//!
//! Место в тике (порядок фиксирован, см. docs/design/m1-core.md):
//! `acquire` — ДО движения (movement ведёт юнита к `chase` и останавливает
//! на range_max оружия), `attack` — ПОСЛЕ движения. Все решения принимаются
//! по возрастанию индекса юнита; выбор «ближайшего» — минимум по паре
//! (dist², индекс), поэтому порядок обхода решётки на результат не влияет.
//!
//! Референсные правила (отчёты R2/R4/R5 по скриптам оригинала):
//! - урон = max(1, damage + бонус_строя_атакующего − защита_строя_цели −
//!   protection[kind]) — плоское целочисленное вычитание (miscext2.script);
//! - standground (bstandground): цели ищутся не дальше своего оружия,
//!   погони нет;
//! - отрядная дисциплина (squad.script): пока отряд не aggressive, его члены
//!   не гонятся за врагом; стоящий отряд ищет цели полным радиусом (успех
//!   включает aggressive), идущий — только в радиусе оружия;
//! - контратака (miscext2.script:479-496): обстрелянная жертва без своей
//!   цели (idle/attack-move/arrived) отвечает обидчику. У нас — со
//!   следующего тика (применение после фазы смертей), чтобы ответ не
//!   зависел от порядка индексов внутри тика.
//!
//! Файл — только фасад: сами механики лежат в подмодулях [`damage`] (урон),
//! [`range`] (дальность и гейты поиска), [`acquire`] (выбор цели) с
//! [`priest`] (ветка священника), [`fire`] (удар и выстрел) и [`deaths`]
//! (смерти и контратаки). Дробление механическое (N-T2), поведение то же.

use crate::class::{KIND_ARROW, KIND_BULLET, KIND_FIREARROW};
use crate::fx::{Fx, V2};
use crate::map::Map;
use crate::topology::Topology;
use crate::world::{Order, Stance, Target, UnitId, World};

pub(crate) mod acquire;
pub(crate) mod damage;
pub(crate) mod deaths;
pub(crate) mod fire;
mod march;
pub(crate) mod priest;
pub(crate) mod range;
mod ships;

// Фасад: пути `crate::combat::*`, которыми ядро пользовалось до дробления,
// сохранены реэкспортом — ни один вызывающий файл править не пришлось.
pub(crate) use acquire::acquire;
pub(crate) use damage::{do_damage, heal_target_ok, target_maxhp};
pub(crate) use deaths::{apply_deaths, mark_hurt, mark_hurt_building, mark_hurt_unit};
pub(crate) use fire::{attack, epsilon_angle, shoot, shoot_point};
pub(crate) use range::{
    effective_range, guard_chase_radius, guard_search_radius, height_range_bonus, melee_radius,
    out_of_max_range, point_range, point_select_bonus, search_height_bonus, set_search_delay,
};

/// Действующий сухопутный клип атаки завершает цикл до нового решения о
/// движении (unit.script:7834–7835,8332–8345; miscext.script:317–330).
/// Приказ, прервавший действие, уже очистил attack_state через orders.
pub(crate) fn attack_clip_blocks_move(w: &World, i: usize) -> bool {
    let u = &w.units[i];
    !w.class_of(u).is_water()
        && u.clip_ticks != 0
        && u.attack_state.is_some()
        && (u.chase.is_some_and(|t| w.target_playable(t))
            || matches!(u.order, Order::AttackPoint { .. }))
}

/// ЗАЩЁЛКА ТЕГА СОСТОЯНИЯ: [`crate::world::Unit::prev_weapon_tag`] получает
/// тег группы `weapon`, с которым юнит прожил предыдущий тик.
///
/// Это наш `GetGameObjectMyPrevStatesTag` — `oldState` движка
/// (`units/unit.inc/ontagstates.inc:204`), по которому `OnTagStates` выбирает
/// запись контроллера анимации: в `.acl` запись ищется по ПАРЕ (откуда,
/// куда), и часть пар в файле отсутствует. Единственный читатель — вход в
/// атаку ([`fire`], кирпич N-K31).
///
/// Первая фаза тика, ДО команд. Порядок обязателен: приказ `attackobj` и
/// приказ «обстрел точки» берут оружие в руки в том же такте, в котором юнит
/// может войти в атаку (`weapontag := wtag` вместе с `actiontag :=
/// gc_statetag_action_attack`, `unit.script:8332-8336`), поэтому «предыдущим»
/// обязан остаться тег ДО приказа — иначе замах пропадал бы у любого приказа
/// атаки.
///
/// Мёртвые слоты латчатся вместе со всеми: поле у них не читается, а ветвь
/// стоила бы дороже записи.
pub(crate) fn latch_state_tags(w: &mut World) {
    for u in &mut w.units {
        // `weapon_none` против `weapon_0/1/2` (unit.script:10927-10956):
        // номер слота значим только когда оружие В РУКАХ.
        u.prev_weapon_tag = u.weapon_ready.then_some(u.weapon_slot);
    }
}
