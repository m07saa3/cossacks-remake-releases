//! Снос СВОИХ объектов клавишей `Del` (`onshortcut.inc:1106-1139` →
//! `WriteDeath`, `units/global.inc/writedeath.inc:14-77`).
//!
//! Офлайн-ветка разобрана в `frame-cycle.md` §9. Список `deluids` нужен
//! советчику человека (`progresseconomicai.inc:3704,3715`), которого сейчас
//! в ядре нет. На ручной ремонт этот список не влияет.
//!
//! Что оригинал НЕ делает и мы не делаем тоже: не возвращает ресурсы, не
//! спрашивает подтверждения и не трогает чужие объекты — список собирается
//! обходом `GetPlayerGameObjectsCountByHandle(plHnd)` того, кто нажал
//! (`onshortcut.inc:1114`).
//!
//! `Ctrl+Del` (`mode = 1`) не перенесён СОЗНАТЕЛЬНО: у оригинала это ветка
//! разработчика, закрытая гейтом `gint_versionid = gc_versionid_dev` или
//! читом `bCheatPlaceUnits` (`writedeath.inc:28`). Она сносит объект мгновенно
//! и без догорания.

use crate::building::BuildingId;
use crate::building_combat::SLOW_DEATH_HP;
use crate::fx::Fx;
use crate::victory::SLOW_DEATH_RANDOM;
use crate::world::{UnitId, World};

/// Снести выделенное (`WriteDeath`, `mode = 0`).
///
/// Порядок оригинала — ДВА ПРОХОДА по одному и тому же списку
/// (`writedeath.inc:19-21`, комментарий там же: «first pass for random damage
/// building hp to sync dmg through net»):
///
/// * проход 0 — только достроенные здания с `bslowdeath`: тем, у кого
///   `hp > gc_BuildingSlowDeathHP`, срезаем запас до
///   `1999 − floor(RandomExt·300)` (`:57`). Дальше здание догорает само
///   ([`crate::building_combat`], `bld/nothing.inc:456-470`) — сперва горит,
///   потом взрывается; убивать его тут нельзя;
///   объект с `hp <= 1999` не трогаем вовсе — он уже догорает;
/// * проход 1 — всё остальное: здание без `bslowdeath` (и недострой) и юнит
///   получают тег смерти (`:66-68`), а сегмент стены ещё и роняет соседей в
///   радиусе 1.5 тайла (`_misc_DoWallDamage(gc_wall_damage_del)`,
///   `miscext2.script:234-253`).
///
/// Порядок бросков ГПСЧ поэтому такой же, как у оригинала: сперва ВСЕ
/// срезы hp, потом все смерти. Один бросок на здание, и только в первой
/// ветке — как в `miscext.script:1412`, откуда та же формула уже перенесена
/// в [`crate::victory`].
///
/// `owner` — сторона, нажавшая `Del`; чужие объекты из списков молча
/// выбрасываются.
pub(crate) fn run(w: &mut World, owner: u8, units: &[UnitId], buildings: &[BuildingId]) {
    // Del передаёт текущий ключ (onshortcut.inc:1122,1129,1131,1135).
    // WriteDeath сохраняет и возвращает ключ вокруг ОБОИХ проходов
    // (writedeath.inc:15-16,76). В lockstep все участники уже имеют одно
    // состояние на входе в команду. Сохраняем все четыре слова xoshiro.
    let previous_rng = w.rng.clone();

    // Проход 0: срез запаса у догорающих.
    for id in buildings {
        if !slow_death_target(w, owner, *id) {
            continue;
        }
        let i = id.index as usize;
        if w.buildings[i].hp <= SLOW_DEATH_HP {
            continue;
        }
        // `hp := gc_BuildingSlowDeathHP - floor(RandomExt*300)`
        // (`writedeath.inc:57`) — тот же бросок, что у поражения игрока.
        let r = crate::projectile::random_unit(w);
        let cut = (r * Fx::from_num(SLOW_DEATH_RANDOM))
            .floor()
            .to_num::<i32>();
        w.buildings[i].hp = SLOW_DEATH_HP - cut.clamp(0, SLOW_DEATH_RANDOM - 1);
        crate::combat::mark_hurt_building(w, i);
    }

    // Проход 1: всё, что не догорает, умирает сразу.
    for id in buildings {
        if slow_death_target(w, owner, *id) {
            continue;
        }
        if w.building(*id).is_some_and(|b| b.owner == owner) {
            // Стена роняет соседей в радиусе 1.5 тайла
            // (`_misc_DoWallDamage(gc_wall_damage_del)`,
            // `miscext2.script:234-253`). От ветки `kill` она отличается
            // только эффектом смерти, которого в ядре нет, — набор соседей
            // тот же, поэтому берётся общая цепь.
            let wall = w
                .building(*id)
                .and_then(|b| w.building_classes.get(b.class as usize))
                .is_some_and(|c| c.is_wall());
            w.demolish_building(*id);
            if wall {
                crate::building_combat::wall_chain_death(w, *id);
            }
        }
    }
    for id in units {
        // `gc_statetag_essential_none` (`onshortcut.inc:1117`): юнит не в
        // рождении и не в смерти. У нас это «играбелен» — живой и не спрятан
        // внутри здания.
        if w.unit(*id)
            .is_some_and(|u| u.owner == owner && u.is_playable())
        {
            w.kill(*id);
        }
    }
    w.rng = previous_rng;
}

/// Здание, которое `Del` не убивает, а поджигает: достроенное и с
/// `objprop.bslowdeath` (`writedeath.inc:53`).
fn slow_death_target(w: &World, owner: u8, id: BuildingId) -> bool {
    w.building(id).is_some_and(|b| {
        b.owner == owner
            && b.built
            && w.building_classes
                .get(b.class as usize)
                .is_some_and(|c| c.bslowdeath)
    })
}
