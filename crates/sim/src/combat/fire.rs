//! Удар и выстрел: фаза `attack`, обстрел точки, наведение, плата за выстрел
//! (золото и боеприпас) и порождение снаряда.
//!
//! ДВА СЧЁТЧИКА ВМЕСТО ОДНОГО (кирпич N-K138): пауза ствола
//! ([`crate::world::Unit::cooldown`] = `TObj.attackdelay`) и текущий клип без
//! ударов ([`crate::world::Unit::clip_ticks`]) тикают независимо, а удар
//! разрешён, когда клип доигран И пауза пройдена либо ствол рукопашный
//! (`bAttackPauseOk`, `unit.script:8181`).
//!
//! ЧЕГО ЗДЕСЬ НЕТ, названо прямо:
//!
//! * у ДАЛЬНОБОЙНОГО ствола клип входа начинается только ПОСЛЕ паузы, то есть
//!   складывается с ней. Это буква оригинала, а не упрощение: с недошедшей
//!   паузой ветка `:8321-8330` ставит `actiontag := action_none`, юнит
//!   выходит из состояния атаки и ждёт стоя, а запись перехода выбирается уже
//!   при смене тега. Проза спеки `weapon-swap.md` §3.5 обещает max и для
//!   стрелка (гренадёр «мушкет → граната»); по коду это не так, и мы идём за
//!   кодом;
//! * `attackdelay` рукопашного удара (в данных ноль, `unit.script:10786`)
//!   у нас не обнуляется, а держит длину цикла: клиент ловит момент удара
//!   ростом `cooldown` (`client/src/logic/anim.rs:837`). Из-за этого мушкетёр
//!   XVIII века, ткнувший штыком, ждёт конца ЦИКЛА ШТЫКА, прежде чем начать
//!   `trans01` к мушкету; в оригинале он начал бы сразу. Долг, цена — до
//!   двух десятков тиков в редкой развилке «отбился штыком и снова стреляет»;
//!   разбор — `docs/design/nk29-k30-attack-tempo.md` §7;
//! * у зданий счётчик по-прежнему один ([`crate::building::Building::cooldown`]):
//!   клипов `trans*`/`prepare*` в их `.acl` нет, складываться нечему.

use super::damage::shooter_damage;
use super::*;

/// Удары, кулдауны, применение урона, смерти, контратаки.
///
/// Порядок детерминирован и зафиксирован:
/// 1. Один проход по возрастанию индекса. Пауза ствола и счётчик клипа тикают
///    вниз (saturating) у ВСЕХ живых — независимо друг от друга (N-K138).
///    Юнит с валидной целью (generation-проверка), дистанцией в
///    [range_min, range_max] (сравнение квадратов, без sqrt), доигранным
///    клипом и пройденной паузой (`bAttackPauseOk`, `unit.script:8181`)
///    наносит `max(1, damage + бонус_строя − защита_строя − prot[kind])`;
///    hp цели меняется СРАЗУ. Юнит, получивший смертельный урон раньше по
///    проходу, в этот же тик ещё бьёт: он умирает только в фазе смертей —
///    «одновременный» размен внутри тика (осознанное отличие от мгновенной
///    смерти оригинала, см. m1-core.md).
/// 2. Фаза смертей: ПОСЛЕ полного прохода урона все hp <= 0 собираются и
///    убиваются по возрастанию индекса — free-list детерминирован.
/// 3. Контратаки: выжившие обстрелянные без своей цели получают chase на
///    обидчика (ответ — со следующего тика).
///
/// Ranged-юнит ближе range_min не стреляет (стоит; погоню не включает —
/// chase сохраняется, movement к цели в пределах range_max не двигает).
/// Владельца цели повторно не проверяем: его гарантировал `acquire`,
/// а owner юнита неизменен в течение жизни слота.
pub(crate) fn attack(w: &mut World) {
    // Скан-сетка для гейтов дружественного огня (кирпич N-R1-f) строится
    // ЛЕНИВО — в первый выстрел ядром или картечью по АВТО-цели. Мир без
    // артиллерии (весь корпус голденов, кроме башни) её не платит вовсе, а
    // построенная один раз держится до конца фазы: позиции в фазе атаки уже
    // осели, а смерти применяются ниже, в `apply_deaths`.
    let mut sg = std::mem::take(&mut w.scratch.scan_grid);
    let mut sg_ready = false;
    for i in 0..w.units.len() {
        if !w.units[i].is_playable() {
            continue;
        }
        w.units[i].cooldown = w.units[i].cooldown.saturating_sub(1);
        // ПАУЗА И КЛИП ТЕКУТ ПАРАЛЛЕЛЬНО (кирпич N-K138): `attackdelay`
        // уменьшается игровым временем в обработчике «ничего не делаю»
        // (`attackdelay := attackdelay - deltatime`,
        // `units/unit.inc/nothing.inc:87-92`) независимо от того, что играет
        // анимация. Поэтому оба счётчика тикают в одном проходе, и задержка
        // до удара = max(остаток паузы, остаток клипа), а не сумма.
        w.units[i].clip_ticks = w.units[i].clip_ticks.saturating_sub(1);
        w.units[i].clip_after_strike &= w.units[i].clip_ticks != 0;
        // Юнит ИДЁТ — его тег `move_walk`, ACL-состояние `walk*`, и вход в
        // атаку будет ЗАНОВО отыгрывать замах: запись `attack0 From walk`
        // (`infantry.acl:595-627`) — тот же `prepare0`, что и из `idle`.
        if w.units[i].walking {
            w.units[i].attack_state = None;
        }
        // КЛИП БЕЗ УДАРОВ ДОИГРЫВАЕТСЯ ЦЕЛИКОМ: тело `_unit_TryAttack`
        // исполняется либо когда юнит не атакует, либо по концу анимационного
        // цикла (`unit.script:7834-7835`), а до тех пор ни удара, ни смены
        // ствола нет (спека `weapon-swap.md` §8 п. 7). Пауза ствола гейтом
        // здесь НЕ стои́т — она спрашивается ниже, когда известен ствол
        // ([`attack_pause_ok`], `unit.script:8181`).
        if w.units[i].clip_ticks != 0 {
            continue;
        }
        // Обстрел точки: цели нет, стреляем в землю (`_unit_TryAttackPoint`,
        // ветка `res := 0`, unit.script:7726-7736). Ствол уже выбран
        // `attack_point_order` в фазе `acquire`.
        if let Order::AttackPoint { point } = w.units[i].order {
            attack_point(w, i, point);
            continue;
        }
        let Some(tid) = w.units[i].chase else {
            // Цели нет — юнит вышел из состояния атаки (`action_none`).
            w.units[i].attack_state = None;
            continue;
        };
        // Стреляет ВЫБРАННЫЙ ствол (`combat::select_slots`), а не «главный»:
        // урон, вид, пауза, разброс, снаряд и расход — всё из него
        // (`onaclanimationreachedattack.inc:16-28`).
        let slot = w.units[i].weapon_slot;
        let Some(wp) = crate::upgrade::weapon_of(w, w.units[i].owner, w.units[i].class, slot)
        else {
            continue;
        };
        let Some(target_pos) = w.target_pos(tid) else {
            continue;
        };
        let rmax = effective_range(w, i, tid, target_pos, &wp);
        let my_pos = w.units[i].pos;
        let delta = target_pos - my_pos;
        let d2 = delta.len_sq();
        if d2 < wp.range_min * wp.range_min || out_of_max_range(delta, rmax) {
            // Цель вне окна дальности — состояние атаки не держится.
            w.units[i].attack_state = None;
            continue;
        }
        // Поворот корпуса ИСПОЛНЯЕТСЯ КАЖДЫЙ ТИК, НЕЗАВИСИМО ОТ ПАУЗЫ СТВОЛА
        // (кирпич N-K141): в оригинале ветка `bTurn` (`unit.script:8306`,
        // `weapontag := wtag` на `:8310`) стои́т ДО ветки паузы (`:8321`), и
        // весь блок доворота `:8260-8318` исполняется при недошедшей паузе.
        // Раньше гейт `attack_pause_ok` стоял ДО [`aim_at`] и складывал время
        // доворота с перезарядкой вместо того, чтобы идти во время неё.
        let turning = !aim_at(w, i, target_pos);
        // `bAttackPauseOk := melee or attackdelay=0` (`unit.script:8181`) —
        // спрашивается только здесь, ПОСЛЕ доворота, а не до него.
        let pause_ok = attack_pause_ok(&w.units[i], &wp);
        // Ресурсы — ПРОВЕРКА без списания (`bEnoughRes`, unit.script:8181-8224,
        // и золотой гейт `bturnoff`, :8185). `bEnoughRes := True` по умолчанию
        // (`:8182`) и пересчитывается СО ШТРАФНОЙ ПАУЗОЙ только внутри
        // `if (bAttackPauseOk)` (`:8183`): с недошедшей паузой ни ресурс, ни
        // золото в этот тик не спрашиваются и штраф не ставится. Сам расход
        // списывается только у состоявшегося выстрела (`_unit_ApplyWeaponCost`
        // живёт в кадре анимации, onaclanimationreachedattack.inc:25-28).
        let enough = !pause_ok || enough_res_for_shot(w, i, &wp);
        if !enough {
            // После prepare другой стрелок уже мог израсходовать порох.
            // unit.script:8321–8324 снимает action_attack при отказе.
            // Принятый удар оставляет паузу; непринятый замах прекращается.
            crate::orders::interrupt_attack(&mut w.units[i]);
        }
        // Гейты «свои на линии огня» (unit.script:8262-8270, кирпич N-R1-f).
        // Условие `if (bTurn) or (bAttackPauseOk and bEnoughRes and ...)`
        // (:8261) значит, что отказ случается ещё ДО окончания доворота:
        // пушка бросает цель, даже не довернув ствол.
        if turning || (pause_ok && enough) {
            let lock = matches!(w.units[i].order, Order::Attack { lock: true, .. });
            if crate::friendlyfire::needs_bodies(&wp, lock) && !sg_ready {
                sg.rebuild(&w.map, &w.units, &w.buildings);
                sg_ready = true;
            }
            if !crate::friendlyfire::unit_shot_allowed(w, &sg, i, &wp, target_pos, turning) {
                refuse_shot(w, i);
                continue;
            }
        }
        // `:8321` — недошедшая пауза (или нехватка ресурсов) гасит удар ПОСЛЕ
        // доворота, а не до него.
        if turning || !pause_ok || !enough {
            continue;
        }
        // ЗАМАХ (кирпич N-K30): вход в состояние `attackN` — отдельная запись
        // контроллера БЕЗ `actExecuteState` (`infantry.acl:408-441`), поэтому
        // первый удар отстоит от входа в контакт на длину `prepare{N}`. Стои́т
        // ПОСЛЕ гейтов: у оригинала теги атаки взводятся в `else`-ветке
        // (`unit.script:8332-8336`), до которой отказавший не доходит.
        if enter_attack(w, i, slot, &wp) {
            continue;
        }
        if crate::terrain_fire::unit_blocked(w, i, slot, &wp, target_pos, false) {
            refuse_shot(w, i);
            continue;
        }
        // unit.inc/ontagstates.inc:746–774. У корабля второй луч идёт
        // к точке тега атаки. Если он закрыт, бросок высоты уже сделан,
        // но ни расхода, ни разброса, ни выпуска снаряда ещё нет.
        let aim = if w.class_of(&w.units[i]).is_water()
            && wp.weapon_type != crate::weapon::WEAPON_NONE
            && !crate::terrain_fire::immediate(w, &wp)
        {
            let (end, height) = crate::building_combat::shot_end(w, Some(tid), target_pos);
            if crate::friendlyfire::checks_line(w, &wp)
                && crate::ray::obstacle_in_ray(
                    w,
                    w.units[i].owner,
                    None,
                    Some(i as u32),
                    my_pos,
                    end,
                )
                .is_some()
            {
                refuse_shot(w, i);
                continue;
            }
            (end, Some(height))
        } else {
            (target_pos, None)
        };
        apply_weapon_cost(w, i, &wp);
        let me = Target::Unit(UnitId {
            index: i as u32,
            generation: w.units[i].generation,
        });
        let owner = w.units[i].owner;
        shoot(w, me, owner, &wp, my_pos, aim, tid);
        apply_attack_pause(w, i, &wp, true);
    }
    w.scratch.scan_grid = sg;
    apply_deaths(w);
}

/// Ветка отказа `_unit_TryAttack` (`unit.script:8271-8302`) — цена гейтов
/// «свои на линии огня»:
///
/// ```text
/// res := targetnotvalid;  теги idle/none                          // :8272-8275
/// if ordertype = attackobj then _unit_RemoveOrder(curOrder)        // :8276-8277
/// newSTO := 0                                                      // :8278
/// attackdelay    := MaxFloat(attackdelay, 1)                       // :8280
/// attackmaxdelay := MaxFloat(attackmaxdelay, 1)                    // :8281
/// ```
///
/// **Ни ресурсов, ни перезарядки отказ не тратит**: `_unit_ApplyWeaponCost`
/// и `_unit_ApplyAttackPause` в этой ветке не вызываются, юнит просто
/// заблокирован на секунду. Авто-цель сброшена (`newSTO := 0`), поэтому
/// следующий поиск выберет другую — башня и пушка не залипают на закрытой
/// цели.
///
/// `attackmaxdelay` (полоска перезарядки, `bshowdelay`) у нас отдельным полем
/// не живёт — это чистая визуализация, запись `client.reload-bar`.
fn refuse_shot(w: &mut World, i: usize) {
    if matches!(w.units[i].order, Order::Attack { .. }) {
        crate::orders::finish(&mut w.units[i]);
    }
    w.units[i].chase = None;
    // Оружие опущено: в ветке отказа `weapontag` остаётся нулевым (:8272),
    // а состояние атаки покинуто (`actiontag := action_none`, :8273).
    w.units[i].weapon_ready = false;
    w.units[i].attack_state = None;
    w.units[i].cooldown = w.units[i].cooldown.max(OBSTACLE_DELAY_TICKS);
}

/// Вход в состояние `attackN`: если юнит в нём ещё не стоит И входит в него
/// ИЗ БЕЗОРУЖНОГО состояния, он отыгрывает ЗАМАХ и в этот тик не бьёт
/// (`true` — удара нет).
///
/// Переход в атаку — отдельная запись контроллера, и `actExecuteState` в ней
/// нет: `Name = attack0, From = idle` (`animations/acl/infantry.acl:408-441`)
/// проигрывает только `prepare0`. Бьёт лишь ПЕТЛЯ `attack0 → attack0`
/// (`:1732-1765`), в которую юнит попадает после замаха (кирпич N-K30).
///
/// ЗАМАХ ПЛАТИТСЯ НЕ ВСЕГДА (кирпич N-K31, решение владельца 2026-08-29 —
/// наследовать по букве `.acl`). Запись перехода ищется по ПАРЕ (откуда,
/// куда), и пар `attack{N} From idle{N}` / `From walk{N}` — «оружие N УЖЕ в
/// руках» — в `infantry.acl` НЕТ НИ ОДНОЙ:
///
/// * записи `From = walk0` (`:2-229`) — семь штук: `walk0`, `idle`, `walk`,
///   `idle1`, `attack1`, `idle2`, `attack2`; `attack0` среди них нет;
/// * записи `From = idle0` (`:1146-1349`) — тоже семь: `idle`, `walk`,
///   `idle1`, `attack1`, `idle0`, `idle2`, `attack2`; `attack0` снова нет;
/// * симметрично для второго ствола: у `From = idle1` (`:662-915`) и
///   `From = walk1` (`:1834-1925`) нет `attack1`, у `From = idle2`
///   (`:1350-1603`) и `From = walk2` (`:2190-2213`) нет `attack2`.
///
/// Отсутствующая запись — это вход прямо в петлю, то есть удар без замаха.
/// Тег оружия предыдущего тика даёт [`crate::world::Unit::prev_weapon_tag`]
/// (защёлка [`super::latch_state_tags`], первая фаза тика), и он же — тот
/// самый `oldState` движка (`units/unit.inc/ontagstates.inc:204`).
///
/// Практический смысл: юнит, дошедший до цели по приказу «атаковать» или
/// атак-мувом, оружие в руках уже держит (`weapontag := wtag` в ветке
/// движения `_unit_TryAttack`, `unit.script:8145`; `gc_statetag_weapon_0` у
/// атак-мува, `miscext.script:626`) — он бьёт СРАЗУ. Замах платит тот, кто
/// вошёл в бой из `idle`/`walk` без оружия: самопоиск у зазевавшегося
/// крестьянина или отряда на обычном ходу.
///
/// СМЕНА СТВОЛА ПЛАТИТСЯ ОТДЕЛЬНО (кирпич N-K90). Вход из состояния с ДРУГИМ
/// стволом — тоже отдельная запись, и клип в ней свой: `attack0 From idle1`
/// (`:848-881`) и `attack0 From attack1` (`:1078-1111`) играют `trans10`, а
/// не `prepare0`. Событий в них нет так же, как в замахе, поэтому цена — вся
/// длина клипа ([`crate::class::WeaponClass::swap_ticks`]): у мушкетёра XVIII
/// века 10 тиков на `trans10` и 11 на `trans01` против 19 и 22 на `prepare0`
/// и `prepare1`. Смена ствола примерно вдвое дешевле, чем достать ствол из
/// пустых рук, но не бесплатна.
///
/// Откуда берётся «состояние, в котором юнит стоял»:
///
/// * [`crate::world::Unit::attack_state`] — если юнит уже в петле
///   `attack{M}`, то `From = attack{M}` (`:1078`), и переключиться он может
///   только доиграв цикл (гейт `unit.script:7835`: тело `_unit_TryAttack`
///   исполняется либо по концу анимационного цикла, либо когда юнит не
///   атакует). У нас «цикл доигран» — это `clip_ticks = 0`, и до тех пор
///   выбранный [`crate::combat::acquire`] новый слот в дело не идёт;
/// * иначе [`crate::world::Unit::prev_weapon_tag`] — тег группы `weapon` на
///   конец прошлого тика: `From = idle{M}` (`:848`) либо `walk{M}`
///   (`:1868`). Клип у всех трёх записей один и тот же.
///
/// ПАУЗА И КЛИП НЕ СКЛАДЫВАЮТСЯ (кирпич N-K138). Цена входа ложится в
/// [`crate::world::Unit::clip_ticks`], а пауза ствола живёт в
/// [`crate::world::Unit::cooldown`] и утекает параллельно
/// (`nothing.inc:87-92`); разрешение на удар — [`attack_pause_ok`]
/// (`unit.script:8181`). Поэтому вход со сменой ствола на РУКОПАШНЫЙ
/// начинается сразу, не дожидаясь конца перезарядки, и задержка до первого
/// удара штыком равна длине клипа, а не сумме (спека §3.5, §8 п. 8).
fn enter_attack(w: &mut World, i: usize, slot: u8, wp: &crate::class::WeaponClass) -> bool {
    // Состояние, из которого движок ищет запись перехода: петля `attack{M}`
    // важнее тега оружия — пока цикл не доигран, тег в оригинале не меняется
    // вовсе (`unit.script:7835`), а у нас слот мог уже переехать.
    let from = w.units[i].attack_state.or(w.units[i].prev_weapon_tag);
    w.units[i].attack_state = Some(slot);
    let cost = match from {
        // Оружие N уже в руках: пары `attack{N} From idle{N}` в `.acl` нет
        // вовсе, вход идёт прямо в петлю — ни замаха, ни перехода (N-K31).
        Some(m) if m == slot => 0,
        // Другой ствол — клип `trans{M}{N}` (N-K90).
        Some(m) => wp.swap_ticks.get(m as usize).copied().unwrap_or(0),
        // Пустые руки — замах `prepare{N}` (N-K30).
        None => wp.windup_ticks,
    };
    if cost == 0 {
        return false;
    }
    w.units[i].clip_ticks = cost;
    w.units[i].clip_after_strike = false;
    true
}

/// `bAttackPauseOk := melee or TObj(pobj).attackdelay=0` (`unit.script:8181`),
/// где `melee := radiusmax <= gc_unit_meleeattackradius` (`:8013`,
/// `dmscript.global:197`) — у ВЫБРАННОГО ствола и до всех прибавок высоты.
///
/// Смысл гейта: пауза принадлежит юниту, а не стволу (`attackdelay = Float`,
/// `dmscript.global:1737`), и рукопашный ствол её не спрашивает вовсе.
/// Поэтому мушкетёр XVIII века, выстреливший и получивший врага в штыковую
/// дистанцию, колет по окончании клипа `trans10`, не дожидаясь конца
/// перезарядки мушкета (спека `weapon-swap.md` §3.5, §8 п. 8, кирпич N-K138).
///
/// Темп самого рукопашника от этого не срывается: его период держит счётчик
/// КЛИПА ([`apply_attack_pause`]).
fn attack_pause_ok(u: &crate::world::Unit, wp: &crate::class::WeaponClass) -> bool {
    u.cooldown == 0 || is_melee(wp)
}

/// `melee` из `unit.script:8013`.
fn is_melee(wp: &crate::class::WeaponClass) -> bool {
    wp.range_max <= melee_radius()
}

/// `_unit_ApplyAttackPause(goHnd, weapind)` (`unit.script:10750-10794`):
/// состоявшийся удар ставит паузу СВОЕГО ствола, затирая остаток чужой —
/// поле в оригинале одно на юнита (`dmscript.global:1737`).
///
/// У РУКОПАШНОГО ствола та же величина ложится ещё и в счётчик клипа. Причина:
/// `pause_ticks` такого ствола посчитан не по `weapon[i].pause` (он в данных
/// нулевой), а по длине цикла `attack{N}` (`classgen::anim_pause_ticks`,
/// кирпич N-K29) — то есть это и есть «доигрывается клип удара», а не пауза.
/// Без этого гейт `melee` (`:8181`) снял бы с рукопашника всякий предел
/// скорострельности.
fn apply_attack_pause(w: &mut World, i: usize, wp: &crate::class::WeaponClass, struck: bool) {
    w.units[i].cooldown = wp.pause_ticks;
    if is_melee(wp) {
        w.units[i].clip_ticks = wp.pause_ticks;
        w.units[i].clip_after_strike = struck && wp.pause_ticks != 0;
    }
}

/// Признак состоявшегося удара для клиента (N-C136, круг 2): растёт РОВНО в
/// [`shoot`] и [`shoot_point`], то есть только когда урон уже применён или
/// снаряд уже создан — ни одна из штрафных пауз (`refuse_shot`,
/// `attack_point`, `enough_res_for_shot`, `capture::check_unit`) сюда не
/// заходит. Здания в [`crate::world::Unit::strike_seq`] не пишутся: у них
/// свой отдельный `cooldown` ([`crate::building::Building::cooldown`]), и
/// `UnitView`/аниматор их не касаются.
fn mark_strike(w: &mut World, shooter: Target) {
    if let Some(id) = shooter.unit() {
        if let Some(u) = w.unit_mut(id) {
            u.strike_seq = u.strike_seq.wrapping_add(1);
        }
    }
}

/// Выстрел ПО ТОЧКЕ — ветка `res := 0` в `_unit_TryAttackPoint`
/// (`unit.script:7724-7736`) плюс сам залп (`onaclanimationreachedattack.inc:
/// 117-141`, ветка `trgHnd = 0`).
///
/// Порядок гейтов ОРИГИНАЛА: окно дистанции (`:7568-7569`) → угол и доворот
/// (`SetGameObjectSTArrowAngleByHandle`, `:7650`; `bTurn`, `:7651`,
/// `:7668-7673`) → пауза и ресурсы (`:7652-7654`, `:7676-7681`) → выстрел.
/// Гейт паузы стои́т ПОСЛЕ [`aim_at`] (кирпич N-K141): доворот исполняется
/// каждый тик независимо от `cooldown`, а пауза гасит только сам выстрел.
///
/// **Проверки дружественного огня здесь НЕТ, и это не упрощение.**
/// `_unit_CheckFriendlyFireExplosion` (`unit.script:5290-5331`) зовётся ровно
/// из двух мест — `_unit_TryAttack` (`:8270`) и `_unit_BuildingTryAttack`
/// (`:8533`), — и во второй строке приказ `attackpoint` вычеркнут из условия
/// явно. В самой `_unit_TryAttackPoint` вызова нет вовсе: ядро летит, даже
/// если под ним стоя́т свои. У нас эта проверка не перенесена НИ В ОДНОЙ из
/// веток (долг `ya2-damage.md` §7), поэтому «обстрел точки бьёт по своим»
/// наблюдаем, а разница с обычной атакой — пока нет.
///
/// Препятствие на линии огня — единственная проверка, которая на этом пути
/// ЕСТЬ (`_misc_IsBuildingInRay`, `:7687-7696`): СВОЁ не стеновое здание между
/// орудием и точкой снимает приказ и ставит паузу в секунду. Гейт — флаг
/// `bcheckfriendonline` СНАРЯДА (`weapon.script:56`, off-список `:483-492`):
/// гаубичному `DIMMORT1` и картечи `PSMPOINTTPUS` линия безразлична.
///
/// Ресурсы СПИСЫВАЮТСЯ уже ПОСЛЕ проверки линии — у оригинала это делает кадр
/// анимации (`_unit_ApplyWeaponCost`, `onaclanimationreachedattack.inc:25-26`),
/// до которого дело не доходит, если помеха нашлась. Штрафных пауз
/// [`NO_AMMO_TICKS`] и золотого гейта `bturnoff` в этой ветке нет вовсе: оба
/// живут только в `_unit_TryAttack` (`:8185-8208`), а здесь нехватка железа и
/// угля просто откладывает выстрел, ничего не снимая (спека §3.4 п. 10-11).
fn attack_point(w: &mut World, i: usize, point: V2) {
    let slot = w.units[i].weapon_slot;
    let Some(wp) = crate::upgrade::weapon_of(w, w.units[i].owner, w.units[i].class, slot) else {
        return;
    };
    let from = w.units[i].pos;
    let delta = point - from;
    let rmax = point_range(w, i, point, wp.range_max);
    // Тот же предикат, что остановил подход ([`crate::combat::out_of_max_range`],
    // кирпич N-K89): разойтись «дошёл» и «стреляю» не имеют права.
    if out_of_max_range(delta, rmax) || delta.len_sq() < wp.range_min * wp.range_min {
        w.units[i].attack_state = None;
        return;
    }
    // Доворот исполняется КАЖДЫЙ тик независимо от паузы (кирпич N-K141,
    // `unit.script:7650` — угол ставится ДО `:7652` — `bAttackPauseOk`).
    let turning = !aim_at(w, i, point);
    // `bAttackPauseOk` здесь НЕ тот же, что в бою по объекту: в
    // `_unit_TryAttackPoint` клаузы `melee` нет вовсе —
    // `var bAttackPauseOk : Boolean = (TObj(pobj).attackdelay=0)`
    // (`unit.script:7652`) против `melee or …` в `_unit_TryAttack` (`:8181`).
    // Потому голый счётчик, а не [`attack_pause_ok`]: рукопашный ствол,
    // работая по точке, паузу спрашивает. Случай достижим — [`refuse_shot`]
    // снимает только `Order::Attack`, приказ `AttackPoint` остаётся, а
    // штрафная пауза висит. Гейт стои́т ПОСЛЕ доворота, а не до него.
    let owner = w.units[i].owner;
    // `_unit_EnoughResForShot` (`:7654`, `:7402-7427`): не хватило — орудие
    // ЖДЁТ. Ни паузы, ни снятия приказа (`:7676-7682`).
    let pays = wp.shot_cost != [0; crate::class::NUM_RESOURCES];
    if pays && !w.can_pay_price(owner, &wp.shot_cost) {
        // unit.script:7676–7682; окончание клипа проверяется в начале attack.
        crate::orders::interrupt_attack(&mut w.units[i]);
        return;
    }
    if turning || w.units[i].cooldown != 0 {
        return;
    }
    // Замах перед первым залпом по точке — тот же вход в состояние `attackN`,
    // взводится только после проверки ресурса (unit.script:7683).
    if enter_attack(w, i, slot, &wp) {
        return;
    }
    if crate::terrain_fire::unit_blocked(w, i, slot, &wp, point, true) {
        crate::orders::finish(&mut w.units[i]);
        refuse_shot(w, i);
        return;
    }
    // «Здание на линии» (`:7687-7690`): только для оружия со снарядом и только
    // если у типа снаряда взведён `bcheckfriendonline` (`:7688`).
    let checks_line = crate::friendlyfire::checks_line(w, &wp);
    if checks_line {
        // `ignoreHnd = goHnd` (`:7690`): сам стрелок — не помеха, что для
        // корабля с собственным `CustomAABB` уже не пустая оговорка.
        let hit = crate::ray::obstacle_in_ray(w, owner, None, Some(i as u32), from, point);
        if let Some(t) = hit {
            // Помеха-ЗДАНИЕ снимает приказ (`:7693-7696`); помеха-КОРАБЛЬ
            // оставляет его — только теги `move_idle`/`action_none`
            // (`:7697-7700`, комментарий оригинала «either it is ship»).
            if matches!(t, Target::Building(_)) {
                crate::orders::finish(&mut w.units[i]);
            }
            // Пауза — `MaxFloat(attackdelay, 1)` секунда (`:7701-7702`), лог
            // `obstaclepreventshot` — долг клиента.
            w.units[i].attack_state = None;
            w.units[i].cooldown = w.units[i].cooldown.max(OBSTACLE_DELAY_TICKS);
            return;
        }
    }
    if pays && !w.try_pay_price(owner, wp.shot_cost) {
        crate::orders::interrupt_attack(&mut w.units[i]);
        return;
    }
    let me = Target::Unit(UnitId {
        index: i as u32,
        generation: w.units[i].generation,
    });
    let strike_seq = w.units[i].strike_seq;
    shoot_point(w, me, owner, &wp, from, point);
    // weaponid = 0 при обстреле точки не производит удара
    // (onaclanimationreachedattack.inc:140–141).
    let struck = w.units[i].strike_seq != strike_seq;
    apply_attack_pause(w, i, &wp, struck);
}

/// `MaxFloat(attackdelay, 1)` секунда (`unit.script:7701-7702`) в тиках —
/// пауза, когда выстрел по точке не состоялся из-за помехи на линии.
const OBSTACLE_DELAY_TICKS: u16 = crate::TICK_RATE as u16;

/// Залп в точку: снаряд без цели (`_unit_DoProjectile(myHnd, 0, False, sx, sy,
/// sz, tx, ty, tz, weapind)`, `onaclanimationreachedattack.inc:135`).
///
/// Ветка `weaponid = 0` (рукопашное «оружие» без снаряда) в оригинале
/// кончается `ErrorLog` (`:140-141`), то есть удара по точке не происходит —
/// повторяем это молчаливым выходом. Мгновенный урон (`propagation =
/// immediate`) сюда тоже не заходит: у оригинала он живёт в ветке с целью
/// (`:56-60`), а по точке всегда создаётся объект снаряда.
pub(crate) fn shoot_point(
    w: &mut World,
    shooter: Target,
    owner_player: u8,
    wp: &crate::class::WeaponClass,
    from: V2,
    at: V2,
) {
    if wp.weapon_type == crate::weapon::WEAPON_NONE {
        return;
    }
    // Признак удара — только отсюда и до конца функции идёт настоящий залп
    // (рукопашное «оружие» без снаряда отсеяно строкой выше, N-C136 круг 2).
    mark_strike(w, shooter);
    let damage = shooter_damage(w, shooter, owner_player, wp);
    // unit.inc/ontagstates.inc:790–814. Высота точки берётся до разброса,
    // без выбора высоты цели, weapon.script:625–646.
    let height = shooter
        .unit()
        .and_then(|id| w.unit(id))
        .filter(|unit| w.class_of(unit).is_water())
        .map(|_| w.map.surface_height_at(at));
    crate::projectile::fire(
        w,
        wp.weapon_type,
        shooter,
        owner_player,
        damage,
        wp.kind,
        wp.dispersion,
        from,
        (at, height),
        None,
    );
}

/// `gc_unit_meleeattackradius`-независимый гейт поворота: `True` — юнит уже
/// смотрит на цель и может стрелять, `False` — в этом тике он доворачивается.
///
/// Поворот считается законченным при отклонении `≤ EpsilonAngle = 10°`
/// (`data/objects/ref/refunit.prop:192`, аргумент
/// `GetGameObjectMyEpsilonAngle` в `GameObjectMySetupRotatingToTarget`,
/// `units/unit.inc/ontagstates.inc:459`). Шаг — `rotatespeed*2.225` градуса за
/// `TurnStepInterval = 50` мс (`refunit.prop:191`), то есть ровно за наш тик.
///
/// Гейт доворота применяется ко всем сухопутным бойцам (unit.script:7455–7479,
/// 8306–8345); корабли с секторным огнём используют курс своего борта.
fn aim_at(w: &mut World, i: usize, target_pos: V2) -> bool {
    let c = &w.classes[w.units[i].class as usize];
    let to = (target_pos - w.units[i].pos).norm();
    if to == V2::ZERO {
        return true;
    }
    // Корабль с `bshotdirection` целится БОРТОМ: желаемый курс —
    // `STArrowAngle := angle ± 90 / + 180` по секторам (unit.script:8226-8255,
    // `:7620-7649`), доворот — `_unit_NeedTurnToTrg` с тем же `EpsilonAngle`
    // (`:7455-7482`). Кирпич N-K81b, разбор — [`crate::naval::broadside_facing`].
    let desired = if c.is_water() && c.shot_direction {
        crate::naval::broadside_facing(c.shot_sectors, w.units[i].facing, to)
    } else if !c.is_water() {
        // Обычный land unit также сравнивает фронт с epsilon объекта
        // (unit.script:7455–7479, 8306–8345), в том числе при перезарядке.
        to
    } else {
        return true;
    };
    let step = c.turn_step;
    let (facing, aligned) =
        crate::rotate::step_toward(w.units[i].facing, desired, step, epsilon_angle());
    w.units[i].facing = facing;
    aligned
}

/// `EpsilonAngle = 10` (`data/objects/ref/refunit.prop:192`).
pub(crate) fn epsilon_angle() -> Fx {
    Fx::from_num(10)
}

/// Расход ресурсов на выстрел — буквальный перенос развилки
/// `unit.script:8183-8223`:
///
/// ```text
/// if bturnoff and (золота < 4) then          // :8185
///    attackdelay := max(attackdelay, 100 кадров);  bEnoughRes := False
/// else                                        // :8203
///    bEnoughRes := _unit_EnoughResForShot(…)  // железо и уголь ствола
///    if not bEnoughRes then
///       attackdelay := max(attackdelay, 64 кадра)
/// ```
///
/// Две вещи, на которых легко ошибиться, и обе — находки судьи (круг 2):
///
/// 1. **Гейт по `bturnoff`, а не по расходу.** Флаг стоит у 15 классов ядра
///    (офицеры, барабанщики с волынщиком, пять орудий —
///    [`crate::class::UnitClass::bturnoff`]), а `shot_cost` — у 50: вся
///    стрелковая пехота платит железом, углём или деревом. Мушкетёр и лучник
///    без золота стреляют: замер судьи на оригинале — мушкетёр даёт 72 урона
///    за 900 тиков при нуле золота.
/// 2. **Это `else`, а не два `if` подряд.** Сработавшая золотая ветка гасит
///    проверку боеприпасов В ЭТОТ ЖЕ ТИК: ресурсы ствола НЕ списываются и
///    пауза 64 кадра не ставится (пауза 100 кадров и так длиннее).
///
/// Порядок `not` в исходной строке (`not gPlayer[pl].res[gold]<4`) разрешён
/// ПО СМЫСЛУ (`docs/spec/artillery-capture.md` §11 п. 1, вариант «а»):
/// буквальное чтение `not (gold < 4)` означало бы «стрелять нельзя, пока
/// золото ЕСТЬ», и артиллерия не стреляла бы никогда, а сообщение ветки —
/// `cantshootnogold`.
///
/// **Проверка и списание разнесены** (кирпич N-R1-f): у оригинала это две
/// разные процедуры в разных местах кадра — `_unit_EnoughResForShot`
/// спрашивает ДО гейтов «свои на линии огня» (`:8204`), а
/// `_unit_ApplyWeaponCost` списывает уже в кадре анимации выстрела
/// (`onaclanimationreachedattack.inc:25-28`), до которого отказавший юнит не
/// доходит. Пока обе половины стояли одной функцией, отказ по гейту съедал бы
/// порох.
fn enough_res_for_shot(w: &mut World, i: usize, wp: &crate::class::WeaponClass) -> bool {
    let class = &w.classes[w.units[i].class as usize];
    // Расход — у ВЫБРАННОГО ствола (`_unit_ApplyWeaponCost(weapInd)`,
    // unit.script:7429-7451): у пушки ядро и картечь платят разное, а штык
    // мушкетёра XVIII не платит вовсе.
    let (cost, bturnoff) = (wp.shot_cost, class.bturnoff);
    let owner = w.units[i].owner;
    // Золотой гейт: `gc_resource_type_gold` (dmscript.global:793) — у нас
    // индекс 3 (`economy::RES_GOLD`).
    if bturnoff && w.resources(owner)[crate::economy::RES_GOLD as usize] < 4 {
        w.units[i].cooldown = w.units[i].cooldown.max(NO_GOLD_TICKS);
        return false;
    }
    if cost == [0; crate::class::NUM_RESOURCES] {
        return true;
    }
    if !w.can_pay_price(owner, &cost) {
        w.units[i].cooldown = w.units[i].cooldown.max(NO_AMMO_TICKS);
        return false;
    }
    true
}

/// `_unit_ApplyWeaponCost(goHnd, weapon)` (`unit.script:7429-7451`) — списание
/// уже состоявшегося выстрела. Зовётся только там, где оригинал доходит до
/// кадра анимации: после доворота, ресурсов и всех трёх гейтов.
fn apply_weapon_cost(w: &mut World, i: usize, wp: &crate::class::WeaponClass) {
    if wp.shot_cost == [0; crate::class::NUM_RESOURCES] {
        return;
    }
    let owner = w.units[i].owner;
    w.try_pay_price(owner, wp.shot_cost);
}

/// `100*gc_frames_to_time` = 3.125 с (unit.script:8188-8189) в тиках.
const NO_GOLD_TICKS: u16 = 63;
/// `64*gc_frames_to_time` = 2 с (unit.script:8208-8209) в тиках.
const NO_AMMO_TICKS: u16 = 40;

/// Выстрел одного объекта (юнита или здания) по цели — общая точка для
/// `_unit_TryAttack` и `_unit_BuildingTryAttack`.
///
/// Развилка ровно как в `onaclanimationreachedattack.inc:36-60`:
///
/// * `weaponid = 0` (пики, сабли, штыки) → урон мгновенно;
/// * `propagation = immediate` (`SHOTMUSKET`, `SHOTBLOCKHOUSE`) → тоже
///   мгновенно, снаряд не создаётся, промахнуться нельзя;
/// * иначе → снаряд в ТОЧКУ (позиция цели на момент выстрела + разброс).
///
/// `TProj.trg` ставится ТОЛЬКО для оружия с `buseownerdamage` по зданию
/// (`onaclanimationreachedattack.inc:100-103`); здание-стрелок передаёт `0`
/// всегда (`building.inc/ontagstates.inc:398`, `434`).
pub(crate) fn shoot(
    w: &mut World,
    shooter: Target,
    owner_player: u8,
    wp: &crate::class::WeaponClass,
    from: V2,
    aim: (V2, Option<Fx>),
    trg: Target,
) {
    // Признак состоявшегося удара для клиента (N-C136, круг 2) — ниже по
    // функции только оформление урона/снаряда, отказов больше нет.
    mark_strike(w, shooter);
    // Урон берётся из `objbase` СТРЕЛКА (`damagestatic`/`damagepercent`,
    // player.script:1752-1788) — это ветка 1 юнитских паков и `aca.12-.15`.
    let damage = shooter_damage(w, shooter, owner_player, wp);
    let wt = w.weapons.get(wp.weapon_type as usize);
    let immediate = match wt {
        None => true,
        Some(t) => matches!(t.propagation, crate::weapon::Propagation::Immediate),
    };
    if wp.weapon_type == crate::weapon::WEAPON_NONE || immediate {
        do_damage(w, Some(shooter), trg, damage, wp.kind);
        return;
    }
    let use_owner_damage = wt.is_some_and(|t| t.use_owner_damage);
    let set_trg = aim.1.is_none()
        && use_owner_damage
        && matches!(trg, Target::Building(_))
        && matches!(shooter, Target::Unit(_));
    crate::projectile::fire(
        w,
        wp.weapon_type,
        shooter,
        owner_player,
        damage,
        wp.kind,
        wp.dispersion,
        from,
        aim,
        set_trg.then_some(trg),
    );
}
