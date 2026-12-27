//! Дальность и поиск: радиус рукопашной, прибавки от высоты (по объекту и по
//! точке), эффективная дальность, часы самопоиска, гейты поиска и регион.

use super::*;

/// `gc_unit_meleeattackradius = 3.5` (dmscript.global:197) в мировых единицах
/// (тайлах) — граница «рукопашное оружие». Бонус дальности от высоты
/// добавляется ТОЛЬКО оружию с `radiusmax > gc_unit_meleeattackradius`
/// (unit.script:8014-8021, 7869-7872); той же величиной движок обнуляет
/// `radiusmin` (см. `classgen::convert_weapon`).
pub(crate) fn melee_radius() -> Fx {
    Fx::from_num(7) / 2
}

/// Прибавка к дальности от разницы высот (`_unit_TryAttack`,
/// unit.script:7855-7860):
///
/// ```text
/// bonusrng := MaxFloat((py-ty)*2, 0)   // артиллерии сразу *4
/// if bonusrng < 0.25 then bonusrng := 0
/// ```
///
/// `py` — высота стрелка, `ty` — цели. Отсечка `0.25` отсекает возню на
/// микроперепадах. Применяется к `radiusmax` в проверке дистанции
/// (`bDistanceFar := dist > radiusmax + rbonus`, unit.script:8033).
pub(crate) fn height_range_bonus(shooter_h: Fx, target_h: Fx, artillery: bool) -> Fx {
    let k = if artillery { 4 } else { 2 };
    let b = ((shooter_h - target_h) * k).max(Fx::ZERO);
    if b < Fx::ONE / 4 {
        Fx::ZERO
    } else {
        b
    }
}

/// Прибавка к РАДИУСУ ПОИСКА от высоты, на которой стоит сам искатель
/// (`unit.script:7268-7273`):
///
/// ```text
/// if maxsearchdist > gc_unit_meleeattackradius then
/// begin
///    goHeight := MaxFloat(GetGameObjectPositionYByHandle(goHnd), 0);
///    maxsearchdist := maxsearchdist + goHeight*2;
/// end
/// ```
///
/// На марше полный поиск проверяет нижний радиус, короткий — верхний
/// (unit.script:5462–5474,7259–7273). Оба берутся до прибавки.
pub(crate) fn search_height_bonus(height: Fx, radius: Fx) -> Fx {
    if radius <= melee_radius() {
        return Fx::ZERO;
    }
    height.max(Fx::ZERO) * 2
}

/// Окно огня выбранного ствола по объекту (unit.script:8011–8035).
/// В отличие от поиска на границе 0,25 с штраф уже снят.
pub(crate) fn effective_range(
    w: &World,
    shooter: usize,
    target: Target,
    target_pos: V2,
    weapon: &crate::class::WeaponClass,
) -> Fx {
    let u = &w.units[shooter];
    let class = w.class_of(u);
    let mut range = weapon.range_max;
    if range > melee_radius() {
        if !class.is_water()
            && u.stand_ticks < STAND_FULL
            && weapon.kind != crate::class::KIND_CANNISTER
            && !(class.usage == 18 && w.is_bot(u.owner))
        // supermortar, unit.script:8017
        {
            let penalty = max_radius_disp() * u.uniqrnd;
            range -= if class.is_artillery() {
                penalty / 2
            } else {
                penalty
            };
        }
        range += height_range_bonus(
            w.map.height_at(u.pos),
            w.map.height_at(target_pos),
            class.is_artillery(),
        );
    }
    if !class.is_water() && !u.walking && u.stand_ticks >= STAND_FULL {
        range += weapon.idle_bonus;
    }
    if let Target::Building(id) = target {
        if w.building(id).is_some_and(|b| {
            w.building_classes[b.class as usize].usage == crate::building::USAGE_WEAKWALL
        }) {
            range += Fx::from_num(36) / 100; // unit.script:8030–8031
        }
    }
    range.max(Fx::ZERO)
}

/// **Единственный** предикат «цель ДАЛЬШЕ оружия» — `bDistanceFar`
/// (`unit.script:8033` для боя по объекту, `:7568` для обстрела точки):
///
/// ```text
/// bDistanceFar := dist > (radiusmax + rbonus)
/// ```
///
/// Им обязаны пользоваться все места БОЯ ЮНИТА, которые про эту границу
/// спрашивают: подход ([`crate::movement`], приоритеты 1 и 1б), «идёт ли
/// юнит» (`separation_pass`) и сам удар ([`super::fire`]). Окно дистанции
/// стреляющего ЗДАНИЯ ([`crate::building_combat`]) сюда НЕ входит и живёт
/// своей проверкой: у оригинала это отдельная функция
/// `_unit_BuildingTryAttack` (`unit.script:8456`) со своим `dst` (`:8499`),
/// своим `bDistanceFar` (`:8507`) и прибавкой `bonusrng := (py-ty)*3`
/// (`:8497`), которой у `_unit_TryAttack` нет. Кирпич N-K89: пока
/// движение спрашивало через `len()` (корень с усечением ВНИЗ), а удар —
/// через `len_sq()`, предикаты расходились на 1 ulp, и преследователь
/// зависал в миллиметре СНАРУЖИ окна: движение считало, что дошёл
/// (`sqrt(d²) = radiusmax`), бой — что не дошёл (`d² = radiusmax² + 3` бита).
///
/// Сравнение идёт на квадратах: `sqrt` в Q32.32 усекает вниз и делает
/// проверку по расстоянию НЕСТРОГО шире квадратичной, а расходиться этим двум
/// нельзя. Абсолютная величина расхождения с оригиналом (float) — доли ulp.
pub(crate) fn out_of_max_range(delta: V2, range: Fx) -> bool {
    delta.len_sq() > range * range
}

/// ПЕРИОД самостоятельного поиска врага в наших тиках
/// (`units/unit.inc/nothing.inc:176-177`):
///
/// ```text
/// searchdeltastep := uniqrnd*0.15 + 0.3          // секунды
/// lastsearchenemy := gametime + searchdeltastep
/// ```
///
/// Проверка идёт на тике стейт-машины юнита (100 мс,
/// `objects/ref/refunit.prop:169`), поэтому эффективный период —
/// `ceil(step/0.1)` тиков СМ, то есть 3/4/5 при `step ∈ [0.3, 0.45)`, а в
/// наших тиках (50 мс) — **6/8/10** (`search-enemy.md` §10, §12 п. 1,
/// вариант «в»: честный `uniqrnd` из состояния юнита).
///
/// Доли распределения: `ceil(3 + 1.5·uniqrnd)` даёт 3 только при `uniqrnd = 0`,
/// 4 при `uniqrnd ∈ (0, 2/3]` и 5 при `uniqrnd ∈ (2/3, 1)`.
pub(crate) fn search_period_ticks(uniqrnd: Fx) -> u16 {
    let sm = (Fx::from_num(3) + uniqrnd * 3 / 2).ceil().to_num::<i64>();
    (sm.clamp(3, 5) * 2) as u16
}

/// `lastsearchenemy := gametime + uniqrnd*0.15 + 0.3` (`nothing.inc:177`,
/// `miscext.script:845`) — отложить следующий поиск на полный период.
///
/// Счётчик хранит «сколько тиков ЖДАТЬ», а поиск идёт при нуле, поэтому
/// период `P` записывается как `P − 1`: попытки приходятся на тики
/// `0, P, 2P, …`.
pub(crate) fn set_search_delay(u: &mut crate::world::Unit) {
    u.search_timer = search_period_ticks(u.uniqrnd).saturating_sub(1);
}

/// Ищет ли юнит цели сам в состоянии `order` — таблица `bOrderAllowSearch`
/// (`units/unit.inc/nothing.inc:185-232`).
pub(super) fn seeks(order: Order) -> bool {
    match order {
        Order::Idle => true,
        Order::Move {
            attack,
            arrived,
            runaway,
            ..
        } => !runaway && (attack || arrived),
        // `attackobj`: с `progress = default` (автозахват) юнит продолжает
        // искать, с `locktarget` (приказ игрока) — нет (nothing.inc:200-201).
        Order::Attack { lock, .. } => !lock,
        // Занятый добычей крестьянин целей не ищет: в оригинале приказ
        // gainres держит своё состояние, а бой начинается только по внешнему
        // приказу (см. docs/design/m4-economy.md).
        Order::Gather { .. } | Order::Fishing { .. } => false,
        // Строитель тоже занят своим приказом: `_unit_TryBuild` держит
        // состояние крестьянина целиком (unit.script:9401-9531).
        Order::Build { .. } => false,
        // Идущий в шахту — тем более: приказ `gotomine` ведёт его до входа
        // (miscext.script:361-391).
        Order::GoInside { .. } => false,
        // Посадка на паром — та же ветка диспетчера, что `gotomine`
        // (`gc_obj_order_type_gotomine, gc_obj_order_type_gototransport :`,
        // miscext.script:361), в таблице `bOrderAllowSearch` не названа.
        // «Выпустить» — приказ парома, у которого оружия нет; коридор с
        // аппарели — как выход из ворот, но юнит в нём не играбелен, и
        // практического следствия у значения нет.
        Order::GoTransport { .. } | Order::ExitUnits { .. } | Order::PerformUpgrade(_) => false,
        Order::LeaveTransport { .. } => true,
        // Обстрел точки в таблице `bOrderAllowSearch` НЕ НАЗВАН вовсе
        // (`case ordertype of` перечисляет none/move/attackobj/guard/
        // leavebuilding, `nothing.inc:186-192`), поэтому у живого игрока флаг
        // остаётся ложным: пушка, которой велели бить по точке, врагов не
        // ищет. Ветки, где он всё-таки взводится, к нам не относятся — это
        // артиллерия КОМПЬЮТЕРНОГО игрока (`:227-228`, ветка `bai`) и
        // сценарный режим `bScenarioSmartArt` (`:244`).
        Order::AttackPoint { .. } => false,
        // Выход из ворот — в таблице ДА, вместе с охраной: `if bOrderLeave or
        // bOrderGuard then bOrderAllowSearch := True` (`nothing.inc:206-207`),
        // и `bOrderLeave` заполняет тот же `case ordertype` на `:186-192`.
        // Практического следствия у этого нет: пока юнит в коридоре, он не
        // играбелен ([`Unit::is_playable`]), и [`crate::combat::acquire`]
        // проходит мимо него первым же условием. Транскрибируется как есть.
        Order::LeaveBuilding { .. } => true,
        // Охрана — «искать врага можно»: `if bOrderLeave or bOrderGuard then
        // bOrderAllowSearch := True` (`units/unit.inc/nothing.inc:206-207`;
        // сам флаг `bOrderGuard` заполняет `case ordertype` на `:186-192`).
        // Рукопашнику при этом радиус режется до 2.5 ([`guard_search_radius`],
        // unit.script:5473-5474).
        //
        // Тонкость на будущее: строка `:207` живёт в ветке «не ИИ». У бота
        // охрана из таблицы ВЫЧЕРКНУТА (`:236` — закомментирована), и
        // разрешение приходит другим путём — `(squad < 0) or bart`
        // (`:227-228`). Практической разницы почти нет (одиночный юнит бота
        // ищет и так), но если ИИ начнёт выдавать охрану отрядам, разница
        // станет наблюдаемой.
        Order::Guard { .. } => true,
    }
}

/// `gc_gameplay_meleeguardmaxsearchdist = 2.5` (dmscript.global:215) — радиус
/// поиска цели у рукопашника В СТОЙКЕ GUARD (`_unit_SearchVictimOnProgress`,
/// unit.script:5473-5474). Стрелка кэп не касается (гейт `minattackradius < 3.5`).
pub(crate) fn guard_search_radius() -> Fx {
    Fx::from_num(5) / 2
}

/// Предел ПОГОНИ рукопашника в стойке GUARD: `2.5·1.5 = 3.75` тайла
/// (`searchradius := min(searchradius, 2.5*1.5)`, unit.script:8085-8086).
pub(crate) fn guard_chase_radius() -> Fx {
    Fx::from_num(15) / 4
}

/// Регион-гейт выбора цели (`_unit_SearchEnemyInCell`, unit.script:4886-4889):
///
/// ```text
/// bFlag := (не melee) and dist <= maxRad + max((goY − trgY)·2, 0)   // 4886
/// годна, если  _unit_GetRegion(trg) = мой регион  ИЛИ  bFlag        // 4889
/// ```
///
/// То есть РУКОПАШНИК (`maxRad <= 3.5`) берёт цель ТОЛЬКО в своём регионе
/// топологии — за стеной/водой цель недостижима и не выбирается; СТРЕЛОК берёт
/// цель и в другом регионе, если достаёт оружием (стреляет через стену).
/// Правило «неизвестный регион ⇒ тот же» — [`Topology::same_region`]
/// (`_unit_SameRegionExt`, unit.script:263-268).
pub(super) fn region_reachable(
    w: &World,
    i: usize,
    topo: &Topology,
    my_region: Option<u16>,
    is_melee: bool,
    wrange: Fx,
    tpos: V2,
) -> bool {
    if Topology::same_region(my_region, topo.region_at(tpos)) {
        return true;
    }
    if is_melee {
        return false;
    }
    // У региона своя проверка (unit.script:4889), без бонуса idle.
    let u = &w.units[i];
    let r = wrange - max_radius_disp() * u.uniqrnd
        + ((w.map.height_at(u.pos) - w.map.height_at(tpos)) * 2).max(Fx::ZERO);
    let r = r.max(Fx::ZERO);
    (tpos - w.units[i].pos).len_sq() <= r * r
}

/// Прибавка к дальности от высоты В ОБСТРЕЛЕ ТОЧКИ:
/// `bonusrng := MaxFloat((py − dstHeight)·2, 0)` (`unit.script:7552`, та же
/// формула в выборе ствола `:6339`). От боя по объекту ([`height_range_bonus`])
/// отличается ДВУМЯ вещами, и обе — буквальность оригинала: артиллерии здесь
/// НЕ учетверяют (`:7856-7859` против `:7552`) и отсечки `bonusrng < 0.25`
/// (`:7860`) в этой ветке нет.
///
/// `dstHeight` — высота ЗЕМЛИ (или воды) в точке приказа (`:7548-7550`), а не
/// цели: цели у приказа нет.
pub(crate) fn point_height_bonus(shooter_h: Fx, point_h: Fx) -> Fx {
    ((shooter_h - point_h) * 2).max(Fx::ZERO)
}

/// Тот же перепад высот, но БЕЗ клипа — для ВЫБОРА СТВОЛА.
///
/// `_unit_GetWeaponToAttackIndexByPoint` считает бонус САМА и без `MaxFloat`:
/// `bonusrng := (py − dstHeight)*2` (`unit.script:6339`) — тогда как
/// дистанционные гейты `_unit_TryAttackPoint` берут клипованную величину
/// (`:7552`). Разница наблюдаема при стрельбе ВВЕРХ: отрицательный бонус
/// сужает окна детекта (`:6354`) и огня (`:6356`), у пушки разрывает стык
/// картечи и ядра, и в получившейся дыре ствол не выбирается — приказ
/// снимается (`:7740-7746`).
pub(crate) fn point_select_bonus(shooter_h: Fx, point_h: Fx) -> Fx {
    (shooter_h - point_h) * 2
}

/// `standtime >= 0.25` с — «юнит уже отстоялся» (`unit.script:7563`); в наших
/// тиках по 1/20 с это пять тиков, они же потолок счётчика
/// [`crate::world::Unit::stand_ticks`].
pub const STAND_FULL: u8 = 5;

/// `gc_obj_maxattackradiusdisp = 3` (`dmscript.global:116`) — на столько
/// тайлов (умноженных на личный `uniqrnd`) укорачивается дальность юнита,
/// который только что двигался (`unit.script:7564-7565`).
///
/// В обстреле точки штраф ПОЛНЫЙ: деления пополам артиллерии, как в бою по
/// объекту (`:8020-8022`), в этой ветке нет.
pub(crate) fn max_radius_disp() -> Fx {
    Fx::from_num(3)
}

/// Полная дальность ствола до точки (`unit.script:7561-7568`):
///
/// ```text
/// if radiusmax > gc_unit_meleeattackradius then                    // :7562
///    rbonus := bonusrng
///    if standtime < 0.25 then                                      // :7563
///       radiusmax := radiusmax - gc_obj_maxattackradiusdisp*uniqrnd // :7565
/// bDistanceFar := dist > radiusmax + rbonus                        // :7568
/// ```
///
/// И прибавка высоты, и штраф «только что двигался» достаются только стволу
/// дальше `gc_unit_meleeattackradius` — оба живут под одним `if`.
///
/// Высота точки — `RayCastWater` ([`Map::surface_height_at`], `:7550-7551`):
/// над водой в дело идёт гладь, а не дно.
pub(crate) fn point_range(w: &World, i: usize, point: V2, range_max: Fx) -> Fx {
    if range_max <= melee_radius() {
        return range_max;
    }
    let mut rmax = range_max;
    if w.units[i].stand_ticks < STAND_FULL {
        rmax -= max_radius_disp() * w.units[i].uniqrnd;
    }
    rmax + point_height_bonus(
        w.map.height_at(w.units[i].pos),
        w.map.surface_height_at(point),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(n: i64, d: i64) -> Fx {
        Fx::from_num(n) / d
    }

    /// §5.5 спеки terrain.md: `bonusrng = max((py-ty)*2, 0)`, артиллерии `*4`,
    /// отсечка `< 0.25` (unit.script:7855-7860).
    #[test]
    fn height_range_bonus_matches_script() {
        let py = fx(2, 1);
        let ty = fx(1, 2);
        // (2.0 - 0.5) * 2 = 3.0 тайла
        assert_eq!(height_range_bonus(py, ty, false), Fx::from_num(3));
        // артиллерии сразу *4 → 6.0
        assert_eq!(height_range_bonus(py, ty, true), Fx::from_num(6));
        // Стрелок НИЖЕ цели прибавки не получает (MaxFloat(.., 0)).
        assert_eq!(height_range_bonus(ty, py, false), Fx::ZERO);
        // Отсечка: (py-ty) = 0.1 → 0.2 < 0.25 → ноль.
        assert_eq!(
            height_range_bonus(fx(1, 10), Fx::ZERO, false),
            Fx::ZERO,
            "прибавка меньше 0.25 обнуляется"
        );
        // Ровно на отсечке 0.25 прибавка остаётся (условие строгое `<`).
        assert_eq!(height_range_bonus(fx(1, 8), Fx::ZERO, false), fx(1, 4));
        // Артиллерии тот же перепад 0.1 уже даёт 0.4 — отсечку берёт.
        // (0.1 в Q32.32 не точна, поэтому сравниваем с тем же выражением.)
        assert_eq!(height_range_bonus(fx(1, 10), Fx::ZERO, true), fx(1, 10) * 4);
    }

    /// Период самопоиска: `ceil((uniqrnd·0.15 + 0.3)/0.1)` тиков стейт-машины,
    /// то есть 3/4/5 по 100 мс = **6/8/10** наших тиков
    /// (`units/unit.inc/nothing.inc:176`, `search-enemy.md` §10).
    #[test]
    fn search_period_is_six_eight_or_ten_ticks() {
        assert_eq!(search_period_ticks(Fx::ZERO), 6, "uniqrnd = 0 → 0.3 с");
        // 0 < uniqrnd <= 2/3 → step ∈ (0.3, 0.4] → 4 тика СМ.
        assert_eq!(search_period_ticks(fx(1, 100)), 8);
        assert_eq!(search_period_ticks(fx(1, 2)), 8);
        assert_eq!(search_period_ticks(fx(2, 3)), 8, "ровно 0.4 с — ещё 4");
        // 2/3 < uniqrnd < 1 → step ∈ (0.4, 0.45) → 5 тиков СМ.
        assert_eq!(search_period_ticks(fx(7, 10)), 10);
        assert_eq!(search_period_ticks(fx(99, 100)), 10);
    }

    /// Кирпич N-K89: ловушка, из-за которой преследователь висел на кромке
    /// окна. Расстояние `radiusmax + 1 ulp` по оси — это ВНЕ окна, но корень
    /// в Q32.32 усекает вниз и `len()` возвращает ровно `radiusmax`. Пока
    /// движение спрашивало корнем, а удар — квадратом, юнит стоял снаружи и
    /// не бил. Предикат обязан быть один, и это [`out_of_max_range`].
    #[test]
    fn the_root_lies_on_the_edge_of_the_window() {
        // Пика: `radiusmax = 100` px = 1.875 тайла — аргумент
        // `SetObjBaseWeapon` (сигнатура unit.script:520) в строке пикинёра
        // unit.script:632.
        let rmax = Fx::from_num(15) / 8;
        let delta = V2::new(rmax + Fx::from_bits(1), Fx::ZERO);
        assert_eq!(
            delta.len(),
            rmax,
            "корень усекает вниз: 1.875+1ulp читается как ровно 1.875"
        );
        assert!(
            delta.len_sq() > rmax * rmax,
            "а квадрат честно говорит, что цель снаружи окна"
        );
        assert!(
            out_of_max_range(delta, rmax),
            "общий предикат обязан отвечать как удар: снаружи"
        );
        // Ровно на границе — внутри (`bDistanceFar := dist > radiusmax`, строгое).
        assert!(!out_of_max_range(V2::new(rmax, Fx::ZERO), rmax));
    }

    /// Рукопашке прибавки нет никогда (`radiusmax <= gc_unit_meleeattackradius`,
    /// unit.script:8014-8021), дальнобойному — есть.
    #[test]
    fn melee_never_gets_height_bonus() {
        use crate::map::Map;
        use crate::scenario;
        use crate::world::World;

        // Плато высотой 2 в левой половине карты (вершины до x = 8).
        let mut map = Map::open(16, 16);
        for vy in 0..=16 {
            for vx in 0..=8 {
                map.set_height(vx, vy, Fx::from_num(2));
            }
        }
        let mut w = World::new(1, map, scenario::m1_classes());
        let pike = w.classes[scenario::CLASS_PIKEMAN as usize]
            .weapon
            .clone()
            .unwrap();
        let musket = w.classes[scenario::CLASS_MUSKETEER as usize]
            .weapon
            .clone()
            .unwrap();
        assert!(pike.range_max <= melee_radius(), "пика — рукопашное оружие");
        assert!(musket.range_max > melee_radius(), "мушкет — дальнобойное");

        // Оба стоят на плато (высота 2), цель — внизу (высота 0).
        let on_hill = V2::new(Fx::from_num(4), Fx::from_num(8));
        let below = V2::new(Fx::from_num(14), Fx::from_num(8));
        let p = w.spawn(0, scenario::CLASS_PIKEMAN, on_hill);
        let m = w.spawn(0, scenario::CLASS_MUSKETEER, on_hill);
        let target = w.spawn(1, scenario::CLASS_PIKEMAN, below).into();
        w.units[m.index as usize].uniqrnd = Fx::ZERO;
        assert_eq!(w.map.height_at(on_hill), Fx::from_num(2));
        assert_eq!(w.map.height_at(below), Fx::ZERO);
        assert_eq!(
            effective_range(&w, p.index as usize, target, below, &pike),
            pike.range_max,
            "рукопашка прибавки не получает"
        );
        assert_eq!(
            effective_range(&w, m.index as usize, target, below, &musket),
            musket.range_max + Fx::from_num(4),
            "мушкету прибавка (2-0)*2 = 4 тайла"
        );
    }
}
