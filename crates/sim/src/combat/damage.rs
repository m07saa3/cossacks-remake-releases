//! Урон: `do_damage` — единственная точка, где меняется hp, вместе со всеми
//! её слагаемыми (щит, броня, бонусы строя, лечение, гейт мирного времени).

use super::*;

/// `gc_obj_usage_fasthorse` (dmscript.global:312) — быстрая конница, которой
/// пуля/стрела на ходу наносит на 5 меньше (miscext2.script:335-337).
const USAGE_FASTHORSE: i64 = 8;

/// Полный `_misc_DoDamage` (miscext2.script:276-558) — ЕДИНСТВЕННАЯ точка
/// нанесения урона в ядре: ею пользуются рукопашная, hitscan-выстрел, прямое
/// попадание снаряда и урон по площади.
///
/// Порядок вычисления перенесён построчно (ветка `bProcessLogic`, у нас она
/// всегда истинна — клиент бой не считает):
///
/// ```text
/// damage := indamage
/// bCanHeadShot     = weapkind ∈ {arrow, bullet} и цель НЕ здание        // 334
/// bFastHorseBullet = bCanHeadShot и usage(цели)=fasthorse и цель ИДЁТ   // 335
/// если bFastHorseBullet:  damage -= 5                                   // 336
/// если цель достроена: damage -= shield иначе damage -= shield div 3    // 339-342
/// если цель в отряде:  damage -= fAddShield(Hold)                       // 347-355
/// если стрелок ЖИВ (goHnd<>0):
///     если стрелок в отряде и weapkind ≠ firearrow: damage += fAddDamage // 421-433
///     damage -= protection[weapkind]                                     // 434
///     bHeadShot = bCanHeadShot и (random<0.05) и не bFastHorseBullet     // 420
///     если bHeadShot: damage += floor(uniqrnd(СТРЕЛКА)*500)              // 436
/// если damage < 1: damage := 1                                          // 439
/// hp цели -= damage                                                     // 440
/// ```
///
/// Важное следствие ветвления: у «ничьего» урона (стрелок погиб, пока летел
/// снаряд) `shield` и защита строя ВЫЧИТАЮТСЯ, а `protection[kind]`, бонус
/// строя и крит — нет. `docs/spec/projectiles.md` §11 утверждает обратное про
/// броню; спека исправлена, разбор — `docs/design/ya2-damage.md` §3.
///
/// `random < 0.05` разыгрывается ровно тогда, когда `bCanHeadShot` истинно и
/// стрелок жив: у Delphi `and` короткозамкнут, поэтому лишних обращений к
/// ГПСЧ оригинал не делает — и мы не делаем, иначе разъедется поток
/// [`crate::rng::Rng`].
pub(crate) fn do_damage(
    w: &mut World,
    attacker: Option<Target>,
    target: Target,
    indamage: i32,
    kind: u8,
) {
    if !w.target_alive(target) {
        return;
    }
    // Мирное время встаёт ПЕРЕД всей арифметикой урона: у оригинала блок
    // `if gbool_peacemode` (miscext2.script:294-326) стои́т до `if not
    // bPeaceSkip`, внутри которого и щиты, и защита, и премия убийце. Значит в
    // «мирной» смерти нет ни брони, ни очков за убийство — только `hp := 0`.
    if w.peace_mode() && !peace_damage(w, attacker, target) {
        return;
    }
    // Ветка СВЯЩЕННИКА (`miscext2.script:371-398`) стои́т до всей арифметики:
    // `damage := indamage` затирает и штраф быстрой коннице, и вычет `shield`,
    // и защиту строя, посчитанные выше по процедуре, — то есть лечение всегда
    // ровно `objbase.weapon[i].damage` ствола.
    if let Some(healer) = attacker
        .filter(|a| w.target_alive(*a))
        .filter(|a| is_priest(w, *a))
    {
        heal(w, healer, target, indamage);
        return;
    }
    let is_building = matches!(target, Target::Building(_));
    let mut damage = indamage;

    let can_headshot = (kind == KIND_ARROW || kind == KIND_BULLET) && !is_building;
    let fast_horse = can_headshot && is_fast_horse_walking(w, target);
    if fast_horse {
        damage -= 5;
    }

    let (shield, built) = target_shield(w, target);
    damage -= if built { shield } else { shield / 3 };
    damage -= target_squad_bonus(w, target, crate::squad::Squad::shield_bonus);

    let attacker = attacker.filter(|a| w.target_alive(*a));
    if let Some(att) = attacker {
        if kind != KIND_FIREARROW {
            damage += target_squad_bonus(w, att, crate::squad::Squad::damage_bonus);
        }
        damage -= target_protection(w, target, kind);
        // Бросок обязан случиться здесь и только здесь — см. док функции.
        let headshot = can_headshot && crate::projectile::random_unit(w) < Fx::ONE / 20;
        if headshot && !fast_horse {
            let uniqrnd = match att {
                Target::Unit(id) => w.unit(id).map_or(Fx::ZERO, |u| u.uniqrnd),
                Target::Building(id) => w.building(id).map_or(Fx::ZERO, |b| b.uniqrnd),
            };
            damage += (uniqrnd * 500).floor().to_num::<i32>();
        }
    }
    if damage < 1 {
        damage = 1;
    }
    apply_hp(w, target, damage);

    // Премия убийце (miscext2.script:443-464) — ровно здесь, за вычитанием
    // урона: `if (hp<=0) then counter.scores += score*2` плюс `score*3` за
    // каждого, кто сидел внутри цели. Смерть при этом ещё не применена (у нас
    // она в [`apply_deaths`], у оригинала — по анимации), поэтому второй удар
    // по уже «нулевому» объекту в том же тике премию УДВОИТ: буквальное
    // поведение оригинала, у которого ветка тоже не защищена флагом.
    // Личный счётчик фрагов бьющего (`TObj(pobj).kill+1`, miscext2.script:463)
    // стоит последней строкой ТОГО ЖЕ блока `if hp<=0` — значит и гейты те же,
    // и «двойное добивание» в одном тике даёт бьющему два фрага, как в
    // оригинале ([`crate::stats::add_kill`]).
    if let Some(att) = attacker {
        if w.target_hp(target) <= 0 {
            if let Some(killer) = w.target_owner(att) {
                crate::stats::kill_bonus(w, killer, target);
            }
            crate::stats::add_kill(w, att);
        }
    }

    // Контратака применяется после фазы смертей (см. [`apply_deaths`]).
    // Вид оружия едет с парой: от него зависит третья альтернатива гейта
    // (`bCanHeadShot`, miscext2.script:334, 484).
    if let (Some(att), Target::Unit(victim)) = (attacker, target) {
        w.scratch.counters.push((att, victim, kind));
    }
}

/// `objprop.bpriest` бьющего (`miscext2.script:362`, `371`, `388`). У зданий
/// флага нет ни у одного (`unit.script:2140-2589`).
pub(crate) fn is_priest(w: &World, t: Target) -> bool {
    match t {
        Target::Unit(id) => w
            .unit(id)
            .is_some_and(|u| w.classes[u.class as usize].bpriest),
        Target::Building(_) => false,
    }
}

/// `objbase.maxhp` цели ГЛАЗАМИ ЕЁ ВЛАДЕЛЬЦА (`gPlayer[TObj(pobj2).pl].objbase
/// [...].maxhp`, `miscext2.script:375`, `unit.script:4929`, `7842`): потолок
/// растят апгрейды `lifeperc`, и у каждого игрока он свой.
pub(crate) fn target_maxhp(w: &World, t: Target) -> i32 {
    match t {
        Target::Unit(id) => w
            .unit(id)
            .map_or(0, |u| crate::upgrade::maxhp_of(w, u.owner, false, u.class)),
        Target::Building(id) => w
            .building(id)
            .map_or(0, |b| crate::upgrade::maxhp_of(w, b.owner, true, b.class)),
    }
}

/// Цель ГОДИТСЯ священнику: НЕ враг и `hp < maxhp` — та же пара условий стои́т и
/// в ячейке автопоиска (`unit.script:4927-4936`), и на входе в атаку
/// (`unit.script:7842`).
pub(crate) fn heal_target_ok(w: &World, healer_owner: u8, t: Target) -> bool {
    w.target_owner(t).is_some_and(|owner| {
        !w.is_enemy(healer_owner, owner) && w.target_hp(t) < target_maxhp(w, t)
    })
}

/// Применение лечения (`_misc_DoDamage`, ветка `bpriest`,
/// `miscext2.script:388-398`):
///
/// ```text
/// damage := indamage            // сырой урон ствола, без protection и строя
/// hp := hp + damage
/// если hp >= maxhp:
///     hp := maxhp
///     SetSTO(0); RemoveOrder(0); TagStates(execute_none|move_idle|action_none)
/// ```
///
/// Последние три вызова — это «священник сам закончил приказ и встал»: у нас
/// `chase := None` плюс снятие приказа №0 ([`crate::orders::remove`]).
///
/// Тревоги (`_misc_DoAlarm`, `:362-367`) в ядре нет вовсе — это событие GUI.
/// Контратаки тоже нет: гейт `:480` требует, чтобы цель была ВРАГОМ бьющего, а
/// священник по определению бьёт не-врага, поэтому пара в `scratch.counters`
/// не кладётся.
fn heal(w: &mut World, healer: Target, target: Target, indamage: i32) {
    let max = target_maxhp(w, target);
    let hp = w.target_hp(target).saturating_add(indamage);
    let full = hp >= max;
    let hp = if full { max } else { hp };
    // Цель жива — это проверено на входе в [`do_damage`].
    match target {
        Target::Unit(id) => w.units[id.index as usize].hp = hp,
        Target::Building(id) => w.buildings[id.index as usize].hp = hp,
    }
    super::mark_hurt(w, target);
    if !full {
        return;
    }
    if let Target::Unit(id) = healer {
        let i = id.index as usize;
        w.units[i].chase = None;
        crate::orders::remove(&mut w.units[i], 0);
    }
}

fn is_fast_horse_walking(w: &World, target: Target) -> bool {
    match target {
        Target::Unit(id) => w
            .unit(id)
            .is_some_and(|u| w.classes[u.class as usize].usage == USAGE_FASTHORSE && u.walking),
        Target::Building(_) => false,
    }
}

/// `objbase.shield` цели и `TObj.bbuilt` (у юнита всегда «достроен»).
///
/// Читается ЧЕРЕЗ `objbase` владельца ([`crate::upgrade::shield_of`]): броню
/// растят апгрейды академии и кузницы (`aca.9`, `aca.11`, `aca.34`, `bla.2`,
/// `bla.6`), и у каждого игрока она своя.
fn target_shield(w: &World, target: Target) -> (i32, bool) {
    match target {
        Target::Unit(id) => w.unit(id).map_or((0, true), |u| {
            (crate::upgrade::shield_of(w, u.owner, false, u.class), true)
        }),
        Target::Building(id) => w.building(id).map_or((0, true), |b| {
            (
                crate::upgrade::shield_of(w, b.owner, true, b.class),
                b.built,
            )
        }),
    }
}

/// Урон ствола глазами владельца стрелка.
pub(super) fn shooter_damage(
    w: &World,
    shooter: Target,
    owner: u8,
    wp: &crate::class::WeaponClass,
) -> i32 {
    let (building, class) = match shooter {
        Target::Unit(id) => match w.unit(id) {
            Some(u) => (false, u.class),
            None => return wp.damage,
        },
        Target::Building(id) => match w.building(id) {
            Some(b) => (true, b.class),
            None => return wp.damage,
        },
    };
    crate::upgrade::damage_of(w, owner, building, class, wp.kind, wp.damage)
}

/// Защита цели по виду урона — тоже через `objbase` владельца: ветка 2
/// юнитских паков (`bar.<member>.2.*`) это ровно она.
fn target_protection(w: &World, target: Target, kind: u8) -> i32 {
    match target {
        Target::Unit(id) => w.unit(id).map_or(0, |u| {
            crate::upgrade::protection_of(w, u.owner, false, u.class, kind)
        }),
        // У зданий `SetObjBaseProtection` не вызывается ни разу — массив
        // нулевой (unit.script:2140-2589). Читаем его всё равно: класс мог
        // приехать из редактора с ненулевым.
        Target::Building(id) => w.building(id).map_or(0, |b| {
            crate::upgrade::protection_of(w, b.owner, true, b.class, kind)
        }),
    }
}

/// Бонус строя цели/стрелка; у здания отряда нет.
fn target_squad_bonus(w: &World, target: Target, f: fn(&crate::squad::Squad) -> i32) -> i32 {
    let Target::Unit(id) = target else { return 0 };
    w.unit(id).and_then(|u| u.squad).map_or(0, |s| {
        let sq = &w.squads[s as usize];
        if sq.alive {
            f(sq)
        } else {
            0
        }
    })
}

/// Правило урона в МИРНОЕ ВРЕМЯ (`_misc_DoDamage`, miscext2.script:294-326).
/// Возвращает `true`, если урон должен пройти по обычным правилам
/// (`bPeaceSkip := False`), и `false` — если удар уже «разрешён» территорией.
///
/// ```text
/// bPeaceSkip := True                                  // урона нет вовсе
/// if стрелок есть:
///     my  = _unit_IsOnEnemyTerritory(стрелок)         // он на ЧУЖОЙ земле
///     trg = _unit_IsOnEnemyTerritory(цель)
///     not my and not trg -> hp(стрелка) := 0          // выстрел через границу
///     my and trg         -> bPeaceSkip := False       // обе стороны в гостях
///     my and not trg     -> hp(стрелка) := 0          // чужак стреляет по хозяину
///     not my and trg     -> hp(ЦЕЛИ)    := 0          // хозяин бьёт чужака
/// ```
///
/// Три следствия, которые легко принять за баг (спека §2.4в):
///
/// 1. «оба дома» — это выстрел ЧЕРЕЗ ГРАНИЦУ, и умирает СТРЕЛЯЮЩИЙ;
/// 2. зашедший на чужую землю умирает от одного попадания, каким бы ни было
///    его hp, — так работает «защита периметра» в перемирие;
/// 3. правило не смотрит на союзность вовсе: лечение и дружественный огонь
///    убивают стрелка ровно так же (спека §8.5).
///
/// «Стрелка нет» (снаряд пережил хозяина, урон окружения) — `pobj = nil`,
/// весь блок пропускается, `bPeaceSkip` остаётся `True`: урона нет.
fn peace_damage(w: &mut World, attacker: Option<Target>, target: Target) -> bool {
    // Мира БЕЗ территорий у оригинала не бывает: `FillOwnerMap` зовётся всегда
    // и без стартовых точек оставляет всю решётку `owner = −1`
    // (dogenerate.inc:1377). Пустая сетка = вся карта ничейная, значит оба
    // «в гостях» и ниже сработает ветка `myEnemy and trgEnemy` — обычный урон
    // (miscext2.script:311-312). Прежний срез «урона нет вовсе» снят (N-K24).
    let Some(att) = attacker.filter(|a| w.target_alive(*a)) else {
        return false;
    };
    let foreign = |w: &World, t: Target| {
        w.target_owner(t)
            .zip(w.target_pos(t))
            .is_some_and(|(owner, pos)| w.on_foreign_territory(owner, pos))
    };
    let my_enemy = foreign(w, att);
    let trg_enemy = foreign(w, target);
    match (my_enemy, trg_enemy) {
        (true, true) => return true,
        // Гибнет стрелок: и когда оба дома (через границу), и когда он сам в
        // гостях. `bSkipOnDeath := True` — «смерть без эффектов», у нас смерть
        // всё равно применяет [`apply_deaths`].
        (false, false) | (true, false) => kill_hp(w, att),
        (false, true) => kill_hp(w, target),
    }
    false
}

/// `TObj(pObj).hp := 0` — «мирная» смерть без арифметики урона.
fn kill_hp(w: &mut World, target: Target) {
    match target {
        Target::Unit(id) => w.units[id.index as usize].hp = 0,
        Target::Building(id) => w.buildings[id.index as usize].hp = 0,
    }
    super::mark_hurt(w, target);
}

fn apply_hp(w: &mut World, target: Target, damage: i32) {
    match target {
        Target::Unit(id) => w.units[id.index as usize].hp -= damage,
        Target::Building(id) => w.buildings[id.index as usize].hp -= damage,
    }
    super::mark_hurt(w, target);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Партия с перемирием и двумя территориями: 48×48 тайлов = 12×12 ячеек,
    /// точки в ячейках (1,5) и (10,5) — граница между ячейками 5 и 6, то есть
    /// по `x = 24`.
    fn peace_world() -> World {
        let mut w = World::new(
            1,
            crate::map::Map::open(48, 48),
            crate::scenario::m1_classes(),
        );
        w.start_match(&[0, 1]);
        w.set_peacetime_option(1); // 10 минут
        w.fill_territory(&[
            (crate::fx::V2::from_int(6, 22), 0),
            (crate::fx::V2::from_int(42, 22), 1),
        ]);
        assert!(w.peace_mode() && !w.territory().is_empty());
        w
    }

    fn at(x: i64, y: i64) -> crate::fx::V2 {
        crate::fx::V2::new(Fx::from_num(x) / 2, Fx::from_num(y))
    }

    /// Правило урона в мирное время, все четыре ветки одним тестом
    /// (`_misc_DoDamage`, miscext2.script:305-322; спека `match-options.md`
    /// §10.4). Урон наносится напрямую: до трёх из четырёх веток автопоиск не
    /// доводит — он гейтится ячейкой и до чужой земли не достаёт.
    #[test]
    fn peace_damage_rule_has_four_branches() {
        let cls = crate::scenario::CLASS_PIKEMAN;
        let hit = |w: &mut World, a: UnitId, b: UnitId| {
            do_damage(
                w,
                Some(Target::Unit(a)),
                Target::Unit(b),
                10,
                crate::class::KIND_PIKE,
            );
        };
        // Проверяем саму разметку: 23.5 — земля игрока 0, 24.5 — игрока 1.
        let w = peace_world();
        assert_eq!(w.territory().owner_at(at(47, 22)), Some(0));
        assert_eq!(w.territory().owner_at(at(49, 22)), Some(1));

        // (1) Оба дома — выстрел ЧЕРЕЗ ГРАНИЦУ: умирает СТРЕЛЯЮЩИЙ.
        let mut w = peace_world();
        let a = w.spawn(0, cls, at(47, 22));
        let b = w.spawn(1, cls, at(49, 22));
        let full = w.unit(b).unwrap().hp;
        hit(&mut w, a, b);
        assert_eq!(w.unit(a).unwrap().hp, 0, "стрелявший через границу гибнет");
        assert_eq!(w.unit(b).unwrap().hp, full, "цель у себя дома цела");

        // (2) Оба на чужой земле — обычный урон.
        let mut w = peace_world();
        let a = w.spawn(0, cls, at(49, 22));
        let b = w.spawn(1, cls, at(47, 22));
        let full = w.unit(b).unwrap().hp;
        hit(&mut w, a, b);
        assert_eq!(w.unit(a).unwrap().hp, full, "стрелок жив");
        assert!(
            w.unit(b).unwrap().hp < full && w.unit(b).unwrap().hp > 0,
            "урон прошёл по обычным правилам"
        );

        // (3) Стрелок в гостях, цель дома — умирает стрелок.
        let mut w = peace_world();
        let a = w.spawn(0, cls, at(49, 22));
        let b = w.spawn(1, cls, at(51, 22));
        let full = w.unit(b).unwrap().hp;
        hit(&mut w, a, b);
        assert_eq!(w.unit(a).unwrap().hp, 0);
        assert_eq!(w.unit(b).unwrap().hp, full);

        // (4) Хозяин бьёт зашедшего — цель гибнет с одного попадания, каким бы
        // ни было её hp («защита периметра»).
        let mut w = peace_world();
        let a = w.spawn(0, cls, at(47, 22));
        let b = w.spawn(1, cls, at(45, 22));
        let full = w.unit(a).unwrap().hp;
        hit(&mut w, a, b);
        assert_eq!(w.unit(b).unwrap().hp, 0, "чужак умирает мгновенно");
        assert_eq!(w.unit(a).unwrap().hp, full);
    }

    /// Урон без стрелка (снаряд пережил хозяина, урон окружения) в мирное
    /// время не проходит вовсе: `pobj = nil` → `bPeaceSkip` остаётся `True`
    /// (miscext2.script:297-301).
    #[test]
    fn peace_damage_without_an_attacker_does_nothing() {
        let mut w = peace_world();
        let b = w.spawn(1, crate::scenario::CLASS_PIKEMAN, at(49, 22));
        let full = w.unit(b).unwrap().hp;
        do_damage(&mut w, None, Target::Unit(b), 10, crate::class::KIND_PIKE);
        assert_eq!(w.unit(b).unwrap().hp, full);
    }

    /// Правило не смотрит на союзность: дружественный огонь по своей земле
    /// убивает СТРЕЛКА (спека §8.5).
    #[test]
    fn friendly_fire_at_home_kills_the_shooter() {
        let mut w = peace_world();
        let cls = crate::scenario::CLASS_PIKEMAN;
        let a = w.spawn(0, cls, at(45, 22));
        let b = w.spawn(0, cls, at(47, 22));
        let full = w.unit(b).unwrap().hp;
        do_damage(
            &mut w,
            Some(Target::Unit(a)),
            Target::Unit(b),
            10,
            crate::class::KIND_PIKE,
        );
        assert_eq!(w.unit(a).unwrap().hp, 0);
        assert_eq!(w.unit(b).unwrap().hp, full);
    }

    // ---- N-K20: личный счётчик фрагов `TObj.kill` -------------------------
    //
    // Гейты инкремента (miscext2.script:443-463) разобраны в
    // [`crate::stats::add_kill`]; здесь каждый из них пиннится отдельно.

    /// Мир без перемирия: `do_damage` зовётся напрямую, ветка `bPeaceSkip`
    /// закрыта.
    fn kill_world() -> World {
        World::new(
            1,
            crate::map::Map::open(32, 32),
            crate::scenario::m1_classes(),
        )
    }

    fn pos(x: i32, y: i32) -> crate::fx::V2 {
        crate::fx::V2::from_int(x, y)
    }

    /// Простейшее здание-цель: 100 hp, без `bslowdeath` и без цены —
    /// чтобы тест мерял счётчик, а не догорание башни.
    fn hut() -> crate::building::BuildingClass {
        crate::building::BuildingClass::simple("hut", 100, crate::building::Footprint::rect(2, 2))
    }

    /// Один добивающий удар — пика (без броска на хедшот), урон заведомо
    /// больше hp.
    fn finish(w: &mut World, att: Option<Target>, trg: Target) {
        do_damage(w, att, trg, 10_000, crate::class::KIND_PIKE);
    }

    /// Базовый случай: `TObj(pobj).kill+1` растёт у БЬЮЩЕГО и только у него
    /// (miscext2.script:463).
    #[test]
    fn kill_counter_grows_on_the_striker_only() {
        let mut w = kill_world();
        let cls = crate::scenario::CLASS_PIKEMAN;
        let a = w.spawn(0, cls, pos(4, 4));
        let bystander = w.spawn(0, cls, pos(6, 4));
        let victim = w.spawn(1, cls, pos(5, 4));
        assert_eq!(w.unit(a).unwrap().kills, 0, "рождается с нулём (:2686)");

        finish(&mut w, Some(Target::Unit(a)), Target::Unit(victim));
        assert!(w.target_hp(Target::Unit(victim)) <= 0);
        assert_eq!(w.unit(a).unwrap().kills, 1);
        assert_eq!(w.unit(bystander).unwrap().kills, 0, "соседу не идёт");
        // Счётчик переживает фазу смертей (он у убийцы, а не у трупа).
        apply_deaths(&mut w);
        assert_eq!(w.unit(a).unwrap().kills, 1);
    }

    /// Гейта «враг ли цель» в оригинале НЕТ: инкремент стоит в ветке урона,
    /// куда дружественный огонь заходит наравне с чужим
    /// (miscext2.script:443-463 — ни `enemyPlMask`, ни `myplmask`).
    #[test]
    fn kill_counter_has_no_friend_or_foe_gate() {
        let mut w = kill_world();
        let cls = crate::scenario::CLASS_PIKEMAN;
        let a = w.spawn(0, cls, pos(4, 4));
        let mate = w.spawn(0, cls, pos(5, 4));
        finish(&mut w, Some(Target::Unit(a)), Target::Unit(mate));
        assert_eq!(
            w.unit(a).unwrap().kills,
            1,
            "свой же убитый — такой же фраг"
        );
    }

    /// Гейта `bbuilding` тоже нет: цель берётся одним `_unit_GetTObj`
    /// (miscext2.script:280), поэтому снесённое здание — фраг.
    #[test]
    fn kill_counter_counts_a_destroyed_building() {
        let mut w = kill_world().with_building_classes(vec![hut()]);
        let a = w.spawn(1, crate::scenario::CLASS_PIKEMAN, pos(4, 4));
        let hut = w.place_building(0, 0, pos(10, 10)).unwrap();
        finish(&mut w, Some(Target::Unit(a)), Target::Building(hut));
        assert!(w.target_hp(Target::Building(hut)) <= 0);
        assert_eq!(w.unit(a).unwrap().kills, 1);
    }

    /// Счётчик есть и У ЗДАНИЯ: в оригинале это один и тот же `TObj`, и башня
    /// копит фраги наравне со стрелком (miscext2.script:463 не смотрит, кто
    /// бьёт).
    #[test]
    fn a_tower_keeps_its_own_kill_counter() {
        let mut w = kill_world().with_building_classes(vec![crate::scenario::m1_tower_class()]);
        w.set_resources(0, [10_000; crate::class::NUM_RESOURCES]);
        let tower = w.place_building(0, 0, pos(10, 10)).unwrap();
        let victim = w.spawn(1, crate::scenario::CLASS_PIKEMAN, pos(4, 4));
        finish(&mut w, Some(Target::Building(tower)), Target::Unit(victim));
        assert_eq!(w.building(tower).unwrap().kills, 1);
        assert_eq!(w.target_kills(Target::Building(tower)), 1);
    }

    /// Убийство БЕЗ бьющего не засчитывается никому: гейт `pobj<>nil`
    /// (miscext2.script:358). Так приходит снаряд, чей хозяин уже погиб
    /// (`TProj.owner` у нас гаснет в [`crate::projectile`]), и урон
    /// окружения.
    #[test]
    fn a_kill_without_a_striker_is_credited_to_nobody() {
        let mut w = kill_world();
        let cls = crate::scenario::CLASS_PIKEMAN;
        let victim = w.spawn(1, cls, pos(5, 4));
        let _witness = w.spawn(0, cls, pos(4, 4));
        finish(&mut w, None, Target::Unit(victim));
        assert!(w.target_hp(Target::Unit(victim)) <= 0);
        assert!(w.units.iter().all(|u| u.kills == 0));
    }

    /// Смерть МИМО `_misc_DoDamage` (голод, бунт, снос, цепная смерть стены)
    /// счётчик не трогает: инкремент живёт только в процедуре урона.
    #[test]
    fn a_death_outside_do_damage_is_not_a_frag() {
        let mut w = kill_world();
        let cls = crate::scenario::CLASS_PIKEMAN;
        let a = w.spawn(0, cls, pos(4, 4));
        let victim = w.spawn(1, cls, pos(5, 4));
        // «Голодная» смерть: hp обнуляет [`crate::upkeep`] напрямую.
        w.unit_mut(victim).unwrap().hp = 0;
        apply_deaths(&mut w);
        assert!(w.unit(victim).is_none(), "юнит умер");
        assert_eq!(w.unit(a).unwrap().kills, 0, "убийцы у голода нет");
    }

    /// ДВА добивающих удара в одном тике дают ДВА фрага: ветка `if hp<=0`
    /// оригинала не защищена флагом «уже мёртв», а смерть применяется позже
    /// (у нас — в [`apply_deaths`], у оригинала — по анимации). Буквальный
    /// повтор; та же особенность у премии очков [`crate::stats::kill_bonus`].
    #[test]
    fn two_finishing_blows_in_one_tick_count_twice() {
        let mut w = kill_world();
        let cls = crate::scenario::CLASS_PIKEMAN;
        let a = w.spawn(0, cls, pos(4, 4));
        let victim = w.spawn(1, cls, pos(5, 4));
        finish(&mut w, Some(Target::Unit(a)), Target::Unit(victim));
        finish(&mut w, Some(Target::Unit(a)), Target::Unit(victim));
        assert_eq!(w.unit(a).unwrap().kills, 2);
    }

    /// Священник фраг не получает никогда: его ветка (`bpriest`,
    /// miscext2.script:388-398) уходит из процедуры ЛЕЧЕНИЕМ, до строки :463
    /// не доходя.
    #[test]
    fn a_priest_never_gets_a_frag() {
        let mut w = kill_world();
        let cls = crate::scenario::CLASS_PIKEMAN;
        w.classes[cls as usize].bpriest = true;
        let healer = w.spawn(0, cls, pos(4, 4));
        let patient = w.spawn(0, cls, pos(5, 4));
        w.unit_mut(patient).unwrap().hp = 1;
        finish(&mut w, Some(Target::Unit(healer)), Target::Unit(patient));
        assert!(w.unit(patient).unwrap().hp > 1, "это было лечение");
        assert_eq!(w.unit(healer).unwrap().kills, 0);
    }
}
