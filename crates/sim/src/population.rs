//! Лимит населения: потолок жилых мест игрока и гейт найма `bFarmOk`.
//!
//! Реверс (пути от `data\` Steam-копии; спека — `docs/spec/population-limit.md`):
//!
//! * «население» — это `gPlayer[pl].counter.farmused`, число живых НЕ-зданий
//!   игрока: `farmused += 1` ровно за каждый объект с `bbuilding = False`
//!   (unit.script:3816-3819), без весов. Крестьянин, офицер, барабанщик, пушка
//!   и фрегат стоят по одному месту;
//! * потолок — `gPlayer[pl].farm`, ЧИСТАЯ сумма `objprop.farm` по достроенным
//!   зданиям: базового слагаемого нет (`player.script:114` — `farm := 0`),
//!   дальше только `+=` при достройке (unit.script:3804-3805, вызов из
//!   building.inc/ontagstates.inc:138) и `-=` при потере
//!   (unit.script:3890-3891). Без ратуши и домов потолок равен нулю;
//! * `objprop.farm` ненулевой ровно у четырёх типов зданий (ратуша, дом,
//!   казармы XVII и XVIII в.), все 11 присваиваний лежат в unit.script между
//!   2375 и 2498 — таблица в `crates/sim/tests/population_limit.rs`;
//! * опция карты `gMap.settings.additional.limit` (0..8, по умолчанию 0 —
//!   gui/menu.inc/initmapsettings.inc:27) режет потолок КАЖДОГО игрока:
//!   `Min(farm, gc_mapsettings_limit_N)` (doprogressorders.inc:143-151,
//!   значения — dmscript.global:1090-1097);
//! * гейт строгий: `bFarmOk := (farmused < farm)` (doprogressorders.inc:142).
//!
//! # Гейт стоит на ТИКЕ, а не на заказе
//!
//! Это главное отличие от соседней доступности ([`crate::access`]).
//! `_unit_ProduceUnit` население не смотрит вовсе — во всём `unit.script` нет
//! ни одного чтения `player.farm` или `counter.farmused` кроме их же
//! инкрементов. Значит заказ ставится, ресурсы списываются целиком и **не
//! возвращаются**, а стоит на месте прогресс: `bFarmOk` входит в общее условие
//! `doprogressorders.inc:205`. `progress` при этом остаётся 0, поэтому `bStart`
//! на следующем тике снова True и гейт пересчитывается каждый тик
//! (doprogressorders.inc:139).
//!
//! # `farmused > farm` — легальное состояние
//!
//! Снос дома уменьшает `farm` (unit.script:3890-3891) и больше не делает
//! НИЧЕГО: юниты не гибнут и не дезертируют, `farm` в скриптах только
//! сравнивают. Производство встаёт, индикатор краснеет — и всё
//! (спека §7.5). Поэтому [`used`] и [`cap`] считаются независимо, а клип
//! «сверху» отсутствует.
//!
//! # Осознанные расхождения (docs/design/m4-population-limit.md)
//!
//! 1. Поля пшеницы и корпус строящегося корабля место не занимают
//!    (unit.script:6562, unit.inc/initial.inc:258-260) — в ядре нет ни того,
//!    ни другого, поэтому исключать нечего.
//! 2. Сообщения игроку («You don't have enough dwellings!»,
//!    doprogressorders.inc:181) и индикатор населения — дело клиента; ядро
//!    отдаёт [`cap`] и [`used`].
//! 3. Захват здания (miscext.script:914-919) переносит `farm` между
//!    владельцами; механики захвата в ядре нет, а обе величины считаются
//!    проходом по живым объектам, поэтому переносить нечего.

use crate::world::World;

/// Значения опции карты `limit` 1..8 — `gc_mapsettings_limit_1..8`
/// (dmscript.global:1090-1097). Индекс 0 массива = опция 1.
/// Опция 0 («без лимита») в таблице не участвует: в оригинале это ветка
/// `case`, которая не сработала (doprogressorders.inc:143-151).
pub const MAP_LIMITS: [i64; 8] = [500, 750, 1000, 1500, 2200, 3000, 5000, 8000];

/// `gc_mapsettings_limit_count` (dmscript.global:1098) — сколько ненулевых
/// значений у опции.
pub const MAP_LIMIT_COUNT: u8 = 8;

/// Дополнительный потолок опции карты, `None` — опция 0 («без лимита»,
/// gui/menu.inc/initmapsettings.inc:27). Значение вне 0..8 трактуется как 0:
/// в оригинале лишняя ветка `case` просто не срабатывает.
pub fn map_limit(option: u8) -> Option<i64> {
    if option == 0 || option > MAP_LIMIT_COUNT {
        return None;
    }
    Some(MAP_LIMITS[option as usize - 1])
}

/// `gPlayer[pl].farm` — сумма `objprop.farm` по ДОСТРОЕННЫМ зданиям игрока
/// (unit.script:3804-3805; фундамент не считается — `built` растёт только при
/// достройке, unit.script:3800 + building.inc/ontagstates.inc:134-138).
///
/// Считается проходом по зданиям, а не отдельным полем состояния: второй
/// источник истины в снапшоте хуже пересчёта (тот же приём, что у
/// [`crate::access::art_limit`]).
pub fn farm(w: &World, owner: u8) -> i64 {
    w.buildings
        .iter()
        .filter(|b| b.alive && b.built && b.owner == owner)
        .filter_map(|b| w.building_classes.get(b.class as usize))
        .map(|bc| i64::from(bc.farm))
        .sum()
}

/// `gPlayer[pl].counter.farmused` — живые не-здания игрока, по одному месту за
/// штуку (unit.script:3816-3819). В ядре не-здания — это ровно [`World::units`]:
/// поля пшеницы принадлежат игроку `gc_playerind_env` (unit.script:6562), а
/// корпуса строящегося корабля у нас нет вовсе.
pub fn used(w: &World, owner: u8) -> i64 {
    // Живые юниты игрока и есть `farmused`; счёт идёт через производный
    // счётчик [`World::alive_by_owner`] (кирпич N-P5), который держится
    // дельтой на рождении и смерти, а без собранного кэша честно проходит по
    // списку — результат тот же.
    w.alive_by_owner(owner) as i64
}

/// `gPlayer[pl].farm` ВСЕХ игроков за ОДИН проход по зданиям (кирпич N-P8) —
/// то же, что [`farm`] по слоту, но без обхода списка на каждый вопрос.
///
/// Список зданий (`alive`/`built`/`owner`/`class`) фаза производства не
/// меняет: она рождает ЮНИТОВ и правит очереди. Поэтому таблица, снятая в
/// начале фазы, действительна до её конца. А вот [`used`] поднять из цикла
/// НЕЛЬЗЯ: каждое рождение внутри фазы двигает его на единицу, и гейт обязан
/// это видеть.
pub(crate) fn farm_all(w: &World) -> [i64; crate::world::MAX_PLAYERS] {
    let mut out = [0i64; crate::world::MAX_PLAYERS];
    for b in w.buildings.iter().filter(|b| b.alive && b.built) {
        let Some(slot) = out.get_mut(b.owner as usize) else {
            continue;
        };
        let Some(bc) = w.building_classes.get(b.class as usize) else {
            continue;
        };
        *slot += i64::from(bc.farm);
    }
    out
}

/// Эффективный потолок игрока: `farm`, при опции карты — `Min(farm, limit)`
/// (doprogressorders.inc:142-151). Опция режет КАЖДОГО игрока по отдельности,
/// а не карту целиком.
pub fn cap(w: &World, owner: u8) -> i64 {
    cap_of(w, farm(w, owner))
}

/// Тот же потолок по УЖЕ ПОСЧИТАННОМУ `farm` ([`farm_all`]).
pub(crate) fn cap_of(w: &World, farm: i64) -> i64 {
    match map_limit(w.population_limit()) {
        Some(l) => farm.min(l),
        None => farm,
    }
}

/// Гейт `bFarmOk` тика производства (doprogressorders.inc:142, 205). Строгое
/// `<`: при `farmused = farm` производство УЖЕ заблокировано.
pub fn ok(w: &World, owner: u8) -> bool {
    used(w, owner) < cap(w, owner)
}

/// Тот же гейт по УЖЕ ПОСЧИТАННОМУ `farm` игрока ([`farm_all`]).
pub(crate) fn ok_with_farm(w: &World, owner: u8, farm: i64) -> bool {
    used(w, owner) < cap_of(w, farm)
}
