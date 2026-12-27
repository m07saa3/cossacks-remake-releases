//! Тесты боёвки (combat::acquire / combat::attack).
//!
//! Юниты расставляются сразу в радиусе атаки/обнаружения — тесты не зависят
//! от деталей движения (скорость сближения, separation). Где важен точный
//! тик удара, учтены период самопоиска (`lastsearchenemy`, nothing.inc:176 —
//! первый поиск на своём первом тике, дальше раз в 6/8/10 тиков) и
//! контратака (жертва получает цель в конце тика удара).
//!
//! Статы референса (R5): пикинёр hp 90, пика 8, prot[pike]=3, pause 10;
//! мушкетёр hp 70, пуля 12, окно 7.5..15, pause 94; prot[bullet] пикинёра 4.

use sim::class::{UnitClass, WeaponClass, KIND_PIKE, NUM_KINDS, NUM_RESOURCES};
use sim::scenario::{self, CLASS_MUSKETEER, CLASS_PIKEMAN};
use sim::snapshot::state_hash;
use sim::{Command, Fx, Map, Order, Target, World, V2};

fn ratio(n: i32, d: i32) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// Боеприпасы всем игрокам: мушкетёр платит за выстрел 2 железа и 4 угля
/// (`objprop.weapon[1].cost`, unit.script:776-777 — введено пакетом Ядро-1),
/// лучник — дерево (:1003). `World::new` рождает мир с нулевой казной.
fn ammo(w: &mut World) {
    for p in 0..2u8 {
        w.set_resources(p, [10_000; sim::NUM_RESOURCES]);
    }
}

/// Точка в десятых долях тайла: tenths(57, 50) == (5.7, 5.0).
fn tenths(x: i32, y: i32) -> V2 {
    V2::new(ratio(x, 10), ratio(y, 10))
}

/// ЗАМАХ пикинёра в тиках (кирпич N-K30, [`sim::WeaponClass::windup_ticks`]):
/// переход `idle → attack0` (`animations/acl/infantry.acl:408-441`) играет
/// только `prepare0` = 10 кадров (135..144, `animations/aaf/pikeman.aaf:7`) и
/// не содержит `actExecuteState`, то есть удара в нём нет: 10 × 41 мс = 410 мс
/// = 8 тиков (кадр действия атаки — `Round(33 / 0.8)` = 41 мс, множитель
/// ДЕЛИТ такт, кирпич N-K139). Тик входа в контакт замах ЗАПУСКАЕТ, удар
/// приходит через `WINDUP_PIKE` тиков после него.
const WINDUP_PIKE: usize = 8;

/// То же у мушкетёра: `prepare1` = 27 кадров (353..379,
/// `animations/aaf/musketeer.aaf:13`) × 41 мс = 1107 мс = 22 тика.
const WINDUP_MUSKET: usize = 22;

/// ПЕРИОД УДАРА пикинёра в тиках (кирпич N-K26,
/// [`sim::WeaponClass::pause_ticks`]): `pause` в скриптах ноль, темп задаёт
/// петля `attack0` — 15 кадров (32..46, `animations/aaf/pikeman.aaf:4`)
/// × 41 мс = 615 мс = 12 тиков.
const PAUSE_PIKE: usize = 12;

/// Прогнать `n` тиков.
/// Снять фазу рождения самопоиска (`lastsearchenemy := random`,
/// `initial.inc:325`, кирпич N-K126): все ищут на первом же тике. Для тестов
/// каденции, где старт обязан быть одновременным.
fn sync_search(w: &mut World) {
    for u in w.units.iter_mut() {
        u.search_timer = 0;
    }
}

/// Тесты каденции начинают контакт с уже развёрнутыми фронтами. Поворот
/// до атаки проверяется отдельным сценарием M4-enemy-response.
fn face_each_other(w: &mut World, a: sim::UnitId, b: sim::UnitId) {
    let dir = (w.unit(b).unwrap().pos - w.unit(a).unwrap().pos).norm();
    w.units[a.index as usize].facing = dir;
    w.units[b.index as usize].facing = V2::ZERO - dir;
}

fn run(w: &mut World, n: usize) {
    for _ in 0..n {
        w.step(&[]);
    }
}

/// Тест 1. Дуэль в упор: два пикинёра в 0.7 тайла, attack-move «на месте».
///
/// С пакета N-K5 самопоиск идёт по часам оригинала (`lastsearchenemy`,
/// `nothing.inc:171-177`), а они при рождении нулевые — значит **оба** юнита
/// находят друг друга на своём ПЕРВОМ тике и бьют одновременно: 8 −
/// prot[pike] = 3 → 5 у каждого. Прежде здесь стоял наш троттлинг
/// `(tick + index) % 8`, из-за которого юнит 1 «просыпался» позже и отвечал
/// контратакой на тике 1. Каденция — `PAUSE_PIKE` (кирпич N-K26: `pause`
/// пикинёра в скриптах 0, темп задаёт цикл `attack0` 15 кадров ×
/// 41 мс = 615 мс; до N-K26 здесь стояли общие 10 тиков, до N-K139 —
/// 8 по инверсии знака множителя).
#[test]
fn duel_point_blank_exact_damage_and_cadence() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50));
    face_each_other(&mut w, a, b);
    // Тест про КАДЕНЦИЮ, а не про фазу рождения: бросок `lastsearchenemy :=
    // random` (`initial.inc:325`, N-K126) размазал бы первый поиск по
    // 0.45 с — снимаем его, чтобы оба искали на первом тике.
    sync_search(&mut w);
    let cmds = vec![
        Command::Move {
            units: vec![a],
            goal: tenths(50, 50),
            attack: true,
            dir: V2::ZERO,
        },
        Command::Move {
            units: vec![b],
            goal: tenths(57, 50),
            attack: true,
            dir: V2::ZERO,
        },
    ];
    w.step(&cmds); // тик 0: вход в контакт — начался ЗАМАХ, урона нет
    for t in 0..WINDUP_PIKE {
        assert_eq!(
            (w.unit(a).unwrap().hp, w.unit(b).unwrap().hp),
            (90, 90),
            "тик {t}: идёт замах prepare0, ударов нет"
        );
        w.step(&[]);
    }
    // Тик `WINDUP_PIKE`: замах отыгран, первый размен.
    assert_eq!(w.unit(b).unwrap().hp, 90 - 5, "первый удар: 8 - 3 = 5");
    assert_eq!(
        w.unit(a).unwrap().hp,
        90 - 5,
        "оба ищут на первом своём тике — размен одновременный"
    );

    for t in 1..PAUSE_PIKE {
        w.step(&[]);
        assert_eq!(
            w.unit(b).unwrap().hp,
            85,
            "тик {t} после первого удара: до PAUSE_PIKE второго удара нет"
        );
        assert_eq!(w.unit(a).unwrap().hp, 85);
    }
    w.step(&[]); // второй размен — ровно через pause_ticks
    assert_eq!(w.unit(b).unwrap().hp, 80, "каденция ровно PAUSE_PIKE");
    assert_eq!(
        w.unit(a).unwrap().hp,
        80,
        "ответный ритм тот же: 8, 20, 32…"
    );
}

/// Тест 1б (кирпич N-K30). Замах — СОСТОЯНИЕ, а не разовая задержка: он
/// ставится при входе в `attackN`, не повторяется между ударами и
/// отыгрывается заново, когда юнит из этого состояния вышел.
///
/// Опора: вход в атаку — отдельная запись контроллера без `actExecuteState`
/// (`animations/acl/infantry.acl:408-441` для `From = idle`, `:595-627` для
/// `From = walk`), а бьёт только петля `attack0 → attack0` (`:1732-1765`).
/// Пошёл — тег `move_walk`, состояние `walk*`, значит следующий вход в атаку
/// снова через `prepare0`.
#[test]
fn windup_is_a_state_not_a_delay() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50));
    face_each_other(&mut w, a, b);
    sync_search(&mut w);
    // Жертва не отвечает и не ходит — сцена про одного бьющего.
    w.step(&[
        Command::SearchEnemy {
            units: vec![b],
            on: false,
        },
        Command::StandGround {
            units: vec![b],
            on: true,
        },
    ]);
    let at = |w: &World, id: sim::UnitId| {
        let u = w.unit(id).expect("жив");
        (u.attack_state.is_some(), u.clip_ticks, u.hp)
    };
    assert_eq!(
        at(&w, a),
        (true, WINDUP_PIKE as u16, 90),
        "тик входа в контакт: замах взведён, удара нет"
    );
    assert_eq!(
        w.unit(a).unwrap().cooldown,
        0,
        "замах — КЛИП, а не пауза ствола: `attackdelay` пуст (кирпич N-K138)"
    );
    run(&mut w, WINDUP_PIKE);
    assert_eq!(
        at(&w, b).2,
        85,
        "после замаха — первый удар (8 − prot[pike] 3)"
    );
    assert_eq!(
        at(&w, a).1,
        PAUSE_PIKE as u16,
        "дальше идёт обычная пауза цикла, а не замах"
    );
    assert_eq!(
        w.unit(a).unwrap().cooldown,
        PAUSE_PIKE as u16,
        "рукопашный удар ставит и `attackdelay`, и клип цикла (N-K138)"
    );
    run(&mut w, PAUSE_PIKE);
    assert_eq!(
        at(&w, b).2,
        80,
        "второй удар — через pause_ticks, без замаха"
    );

    // Ушёл — вышел из состояния атаки. Приказ ХОДА (attack = false) уводит
    // пикинёра за пределы дальности пики.
    w.step(&[Command::Move {
        units: vec![a],
        goal: tenths(20, 50),
        attack: false,
        dir: V2::ZERO,
    }]);
    run(&mut w, 3);
    assert!(
        w.unit(a).unwrap().attack_state.is_none(),
        "тег move_walk снимает состояние атаки — вход будет через замах"
    );
}

/// Тест 1б (кирпич N-K31). ОРУЖИЕ УЖЕ В РУКАХ — УДАР БЕЗ ЗАМАХА.
///
/// Запись перехода в `.acl` ищется по паре (откуда, куда), и пары
/// `attack0 From walk0` / `attack0 From idle0` в `infantry.acl` НЕТ: среди
/// семи записей `From = walk0` (`:2-229`) и семи `From = idle0`
/// (`:1146-1349`) есть `walk0`, `idle`, `walk`, `idle1`, `attack1`, `idle2`,
/// `attack2` — и ни одной `attack0`. Отсутствующая запись = вход прямо в
/// петлю `attack0 → attack0` (`:1732-1765`), то есть удар без `prepare0`.
///
/// Сцена: пикинёр идёт в атак-муве (`_unit_SetTagStates(hnd, … or
/// gc_statetag_weapon_0)`, `miscext.script:626` — оружие в руках СРАЗУ),
/// враг появляется рядом позже. Удар приходит в тот же тик, в который
/// пикинёр вошёл в состояние атаки, и кулдаун сразу равен паузе цикла (12),
/// а не замаху (8).
#[test]
fn a_unit_with_the_weapon_already_in_hands_strikes_without_a_windup() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    // Незавершённый атак-мув: приказ берёт оружие в руки, врага рядом ещё нет.
    w.step(&[Command::Move {
        units: vec![a],
        goal: tenths(120, 50),
        attack: true,
        dir: V2::ZERO,
    }]);
    run(&mut w, 3);
    assert_eq!(
        w.unit(a).unwrap().prev_weapon_tag,
        Some(0),
        "атак-мув держит `gc_statetag_weapon_0` весь марш"
    );

    let b = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50));
    face_each_other(&mut w, a, b);
    let mut ticks = 0;
    while w.unit(a).unwrap().attack_state.is_none() {
        w.step(&[]);
        ticks += 1;
        assert!(ticks < 20, "самопоиск обязан найти врага в упор");
    }
    assert_eq!(
        w.unit(b).unwrap().hp,
        90 - 5,
        "удар пришёл в тик входа в атаку: замаха нет (8 − prot[pike] 3)"
    );
    assert_eq!(
        w.unit(a).unwrap().cooldown,
        PAUSE_PIKE as u16,
        "и кулдаун сразу равен паузе цикла, а не замаху"
    );
}

/// Тест 1в (кирпич N-K31). ТЕГ БЕРЁТСЯ ЗА ПРЕДЫДУЩИЙ ТИК, А НЕ ЗА ТЕКУЩИЙ.
///
/// Приказ `attackobj` берёт оружие в руки в том же такте, в котором юнит
/// входит в `attackN`: `weapontag := wtag` стои́т рядом с `actiontag :=
/// gc_statetag_action_attack` (`unit.script:8332-8337`). Значит `oldState`
/// (`units/unit.inc/ontagstates.inc:204`) для выбора записи — это тег ДО
/// приказа, `weapon_none`, и запись `attack0 From idle` (`infantry.acl:
/// 408-441`) с её `prepare0` играется.
///
/// Сцена: пикинёр стои́т вплотную к врагу с выключенным самопоиском (оружие
/// не в руках), приказ «атаковать» приходит вторым тиком — замах платится.
#[test]
fn the_weapon_tag_is_read_from_the_previous_tick() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50));
    face_each_other(&mut w, a, b);
    w.step(&[
        Command::SearchEnemy {
            units: vec![a, b],
            on: false,
        },
        Command::StandGround {
            units: vec![a, b],
            on: true,
        },
    ]);
    assert_eq!(
        w.unit(a).unwrap().prev_weapon_tag,
        None,
        "самопоиск выключен — оружие в руки никто не брал"
    );
    w.step(&[Command::Attack {
        units: vec![a],
        target: sim::world::Target::Unit(b),
    }]);
    assert_eq!(
        (w.unit(a).unwrap().clip_ticks, w.unit(b).unwrap().hp),
        (WINDUP_PIKE as u16, 90),
        "приказ этого же тика замах не отменяет: вход из `idle`"
    );
    run(&mut w, WINDUP_PIKE);
    assert_eq!(w.unit(b).unwrap().hp, 85, "удар — после замаха");
    // А следующий вход в атаку замаха уже не стоит: оружие осталось в руках
    // (`idle0`), а записи `attack0 From idle0` в файле нет (`:1146-1349`).
    assert_eq!(w.unit(a).unwrap().prev_weapon_tag, Some(0));
}

/// Класс с ДВУМЯ стволами — мушкетёр XVIII века (`unit.script:943, 946`):
/// слот 0 штык (урон 10, `pause = 0`, окно 35..65 px, выбор до 400 px), слот 1
/// мушкет (урон 16, `pause = 150` кадров, окно 400..900 px, выбор от 400 px).
///
/// Числа анимации — из файлов игры (`extracted/units.ron`, sid `musketeer18`):
/// цикл `attack0` 14 кадров, замахи `prepare0` 23 и `prepare1` 27 кадров,
/// переходы `trans10` 12 кадров (`musketeer18.aaf:17`) и `trans01` 13 (`:16`),
/// такт актёра 33 мс; множитель темпа атаки 0.8 его ДЕЛИТ, поэтому кадр
/// ДЕЙСТВИЯ АТАКИ — `Round(33 / 0.8)` = 41 мс (кирпич N-K139).
fn musketeer18_classes() -> Vec<UnitClass> {
    let px = |v: i32| ratio(v * 3, 160);
    let mut classes = scenario::m1_classes();
    let c = &mut classes[CLASS_MUSKETEER as usize];
    c.sid = "musketeer18".into();
    let mut musket = c.weapon.clone().expect("ствол мушкетёра");
    musket.damage = 16;
    // Расход выстрела в этом тесте не участвует.
    musket.shot_cost = [0; NUM_RESOURCES];
    c.shot_cost = [0; NUM_RESOURCES];
    musket.range_min = px(400);
    musket.range_max = px(900);
    musket.detect_min = px(400);
    musket.detect_max = px(50_000);
    // `prepare1` 27 кадров = 1107 мс = 22 тика; `trans01` 13 кадров = 533 мс
    // = 11 тиков (спека `weapon-swap.md` §4.1, §4.3).
    musket.windup_ticks = 22;
    musket.swap_ticks = [11, 0, 0];
    let bayonet = WeaponClass {
        damage: 10,
        // `pause = 0` → период равен циклу `attack0`: 14 кадров = 574 мс.
        pause_ticks: 11,
        // `prepare0` 23 кадра (307..329, `musketeer18.aaf:12`) = 943 мс.
        windup_ticks: 19,
        // `trans10` 12 кадров (420..431, `musketeer18.aaf:17`) = 492 мс.
        swap_ticks: [0, 10, 0],
        // radiusmin 35 px < 3.5 тайла — движок его обнуляет (правило m1).
        range_min: Fx::ZERO,
        idle_bonus: Fx::ZERO,
        range_max: px(65),
        detect: Fx::from_num(15),
        detect_min: Fx::ZERO,
        detect_max: px(400),
        attmask: 0,
        shot_cost: [0; NUM_RESOURCES],
        kind: KIND_PIKE,
        weapon_type: sim::weapon::WEAPON_NONE,
        dispersion: Fx::ZERO,
    };
    c.weapons = vec![bayonet, musket.clone()];
    c.weapon = Some(musket);
    classes
}

/// Тест 1г (кирпич N-K90). СМЕНА СТВОЛА В БОЮ СТОИТ КЛИПА `trans{M}{N}`.
///
/// Запись перехода ищется по ПАРЕ (откуда, куда), и пара со сменой ЦИФРЫ
/// ствола — своя: `Name = attack0, From = idle1` играет `trans10`
/// (`animations/acl/infantry.acl:848-881`), `From = attack1` — тот же клип
/// (`:1078-1111`). `actExecuteState` в этих записях нет, значит время клипа
/// проходит без ударов.
///
/// Сцена мушкетёра XVIII века: выстрел по цели в 8 тайлах (вход из пустых рук
/// — замах `prepare1`, 14 тиков), затем цель оказывается в штыковой
/// дистанции. Штык бьёт не сразу: сперва играется `trans10` — 6 тиков.
/// Обратный ход (цель снова далеко) стоит `trans01` — 7 тиков.
#[test]
fn switching_the_weapon_in_combat_costs_the_trans_clip() {
    let mut w = World::new(1, Map::open(32, 32), musketeer18_classes());
    let a = w.spawn(0, CLASS_MUSKETEER, tenths(50, 50));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(130, 50));
    face_each_other(&mut w, a, b);
    sync_search(&mut w);
    // Жертва не отвечает и не ходит — сцена про одного стреляющего.
    w.step(&[
        Command::SearchEnemy {
            units: vec![b],
            on: false,
        },
        Command::StandGround {
            units: vec![b],
            on: true,
        },
    ]);
    // Вход в атаку из ПУСТЫХ РУК — замах `prepare1` (кирпич N-K30).
    assert_eq!(
        (
            w.unit(a).unwrap().clip_ticks,
            w.unit(a).unwrap().attack_state
        ),
        (WINDUP_MUSKET as u16, Some(1)),
        "первый вход: замах мушкета, состояние `attack1`"
    );
    let hp0 = w.unit(b).unwrap().hp;
    run(&mut w, WINDUP_MUSKET);
    assert!(w.unit(b).unwrap().hp < hp0, "после замаха — выстрел");
    assert_eq!(
        w.unit(a).unwrap().cooldown,
        94,
        "дальше идёт пауза мушкета (150 кадров), а не замах"
    );

    // Цель вошла в штыковую дистанцию, цикл выстрела доигран.
    w.units[b.index as usize].pos = tenths(60, 50);
    w.units[a.index as usize].cooldown = 0;
    let hp1 = w.unit(b).unwrap().hp;
    w.step(&[]);
    assert_eq!(
        w.unit(a).unwrap().weapon_slot,
        0,
        "в упор выбирается штык (окно выбора мушкета — от 400 px)"
    );
    assert_eq!(
        (w.unit(a).unwrap().clip_ticks, w.unit(b).unwrap().hp),
        (10, hp1),
        "смена ствола 1 -> 0: играется `trans10` (12 кадров × 41 мс = 492 мс)"
    );
    run(&mut w, 10);
    assert!(
        w.unit(b).unwrap().hp < hp1,
        "штык бьёт по окончании клипа перехода"
    );
    assert_eq!(
        w.unit(a).unwrap().cooldown,
        11,
        "дальше — обычный цикл штыка, перехода больше нет"
    );

    // Обратная смена стоит СВОЕГО клипа: `trans01` длиннее на кадр. Обнуляем
    // ОБА счётчика: цикл штыка (клип) доигран, паузы у штыка нет (N-K138).
    w.units[b.index as usize].pos = tenths(130, 50);
    w.units[a.index as usize].cooldown = 0;
    w.units[a.index as usize].clip_ticks = 0;
    let hp2 = w.unit(b).unwrap().hp;
    w.step(&[]);
    assert_eq!(
        (
            w.unit(a).unwrap().weapon_slot,
            w.unit(a).unwrap().clip_ticks
        ),
        (1, 11),
        "смена ствола 0 -> 1: играется `trans01` (13 кадров × 41 = 533 мс)"
    );
    assert_eq!(w.unit(b).unwrap().hp, hp2, "и выстрела в этот тик нет");
}

/// Тест 1е (кирпич N-K138). ПАУЗА СТВОЛА И КЛИП ПЕРЕХОДА НЕ СКЛАДЫВАЮТСЯ.
///
/// `attackdelay` утекает игровым временем (`attackdelay := attackdelay -
/// deltatime`, `units/unit.inc/nothing.inc:87-92`), а разрешение на удар —
/// `bAttackPauseOk := melee or TObj(pobj).attackdelay=0`
/// (`unit.script:8181`): РУКОПАШНЫЙ ствол паузу не спрашивает. Значит
/// мушкетёр XVIII века, только что выстреливший и получивший врага в штыковую
/// дистанцию, платит ровно клип `trans10`, а не «остаток перезарядки + клип»
/// (спека `weapon-swap.md` §3.5, §8 п. 8).
///
/// Сцена та же, что в тесте 1г, но `cooldown` руками НЕ обнуляется: паузе
/// мушкета (150 кадров = 94 тика) остаётся почти вся длина.
#[test]
fn the_weapon_pause_and_the_transition_clip_do_not_add_up() {
    let mut w = World::new(1, Map::open(32, 32), musketeer18_classes());
    let a = w.spawn(0, CLASS_MUSKETEER, tenths(50, 50));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(130, 50));
    face_each_other(&mut w, a, b);
    sync_search(&mut w);
    w.step(&[
        Command::SearchEnemy {
            units: vec![b],
            on: false,
        },
        Command::StandGround {
            units: vec![b],
            on: true,
        },
    ]);
    // Замах мушкета, затем выстрел: дальше висит пауза ствола.
    run(&mut w, WINDUP_MUSKET);
    let paused = w.unit(a).unwrap().cooldown;
    assert!(paused > 90, "после выстрела висит пауза мушкета: {paused}");
    assert_eq!(w.unit(a).unwrap().clip_ticks, 0, "клип выстрела доигран");

    // Враг в упор. Штык — рукопашный ствол, паузу мушкета он не ждёт.
    let hp = w.unit(b).unwrap().hp;
    w.units[b.index as usize].pos = tenths(60, 50);
    w.step(&[]);
    let swap = w.unit(a).unwrap().clip_ticks;
    assert_eq!(
        (w.unit(a).unwrap().weapon_slot, swap),
        (0, 10),
        "смена ствола началась СРАЗУ: играется `trans10`"
    );
    assert!(
        w.unit(a).unwrap().cooldown >= paused - 2,
        "и пауза мушкета при этом продолжает течь своим ходом"
    );
    // Удар приходит через длину клипа, а не через остаток паузы.
    run(&mut w, swap as usize - 1);
    assert_eq!(w.unit(b).unwrap().hp, hp, "внутри клипа ударов нет");
    w.step(&[]);
    assert!(
        w.unit(b).unwrap().hp < hp,
        "штык колет по концу `trans10`, не дожидаясь конца перезарядки"
    );
    assert!(
        w.unit(a).unwrap().cooldown > 0,
        "остаток паузы мушкета к этому времени ещё не вышел — сумма была бы {}",
        paused + swap
    );
}

/// N-K151: `cooldown` и `clip_ticks` могут совпадать как при переходе
/// к штыку, так и после его удара. Stop и невалидная цель должны отличать
/// эти фазы, в том числе после загрузки снапшота.
#[test]
fn interrupting_bayonet_transition_preserves_only_the_struck_weapon_pause() {
    for invalid_target in [false, true] {
        let mut w = World::new(1, Map::open(32, 32), musketeer18_classes());
        let a = w.spawn(0, CLASS_MUSKETEER, tenths(50, 50));
        let b = w.spawn(1, CLASS_PIKEMAN, tenths(130, 50));
        let c = w.spawn(1, CLASS_PIKEMAN, tenths(290, 290));
        face_each_other(&mut w, a, b);
        w.step(&[
            Command::SearchEnemy {
                units: vec![b, c],
                on: false,
            },
            Command::Attack {
                units: vec![a],
                target: Target::Unit(b),
            },
        ]);
        run(&mut w, WINDUP_MUSKET);
        let u = w.unit(a).unwrap();
        assert_eq!(u.strike_seq, 1);
        assert!(u.cooldown > 90);
        // Даже сравнение двух остатков не отличает переход от цикла
        // удара: дождёмся 11 тиков перезарядки, затем начнём trans10.
        let wait = usize::from(u.cooldown - 11);
        run(&mut w, wait);
        w.units[b.index as usize].pos = tenths(60, 50);
        w.step(&[]);
        let u = w.unit(a).unwrap();
        assert_eq!(
            (u.attack_state, u.clip_ticks, u.cooldown),
            (Some(0), 10, 10)
        );
        assert!(!u.clip_after_strike);
        assert_eq!(u.strike_seq, 1);

        let hash = state_hash(&w);
        let mut restored = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
        assert_eq!(state_hash(&restored), hash);
        restored.units[a.index as usize].clip_after_strike = true;
        assert_ne!(state_hash(&restored), hash);
        restored.units[a.index as usize].clip_after_strike = false;
        w = restored;

        w.units[a.index as usize].search_timer = 5;
        if invalid_target {
            w.kill(b);
            w.step(&[]);
        } else {
            w.step(&[Command::Stop { units: vec![a] }]);
        }
        let u = w.unit(a).unwrap();
        assert_eq!((u.attack_state, u.clip_ticks, u.cooldown), (None, 0, 9));
        assert_eq!(u.strike_seq, 1);
        assert!(matches!(u.order, Order::Idle));
        assert_eq!(u.chase, None);

        // Новая цель на той же дистанции. Оружие в руках, новый удар
        // штыком разрешён, хотя остаток перезарядки ещё не исчерпан.
        let target = if invalid_target {
            w.units[c.index as usize].pos = tenths(60, 50);
            c
        } else {
            b
        };
        let attack = Command::Attack {
            units: vec![a],
            target: Target::Unit(target),
        };
        let hp = w.unit(target).unwrap().hp;
        w.step(std::slice::from_ref(&attack));
        let u = w.unit(a).unwrap();
        assert_eq!(u.strike_seq, 2);
        assert!(w.unit(target).unwrap().hp < hp);
        assert_eq!((u.clip_ticks, u.cooldown), (11, 11));
        assert!(u.clip_after_strike);

        let hash = state_hash(&w);
        w = sim::snapshot::load(&sim::snapshot::save(&w).unwrap()).unwrap();
        assert_eq!(state_hash(&w), hash);
        assert!(w.unit(a).unwrap().clip_after_strike);
        w.units[a.index as usize].search_timer = 5;
        w.step(&[Command::Stop { units: vec![a] }]);
        assert_eq!(w.unit(a).unwrap().clip_ticks, 10);
        w.step(&[attack]);
        run(&mut w, 8);
        assert_eq!(w.unit(a).unwrap().strike_seq, 2);
        w.step(&[]);
        assert_eq!(w.unit(a).unwrap().strike_seq, 3);
    }
}

/// Тест 1ж (кирпич N-K138). ШТРАФНУЮ ПАУЗУ РУКОПАШНИК НЕ ЖДЁТ.
///
/// `bAttackPauseOk := melee or TObj(pobj).attackdelay=0`
/// (`unit.script:8181`): пауза принадлежит ЮНИТУ (`attackdelay = Float`,
/// `dmscript.global:1737`), но рукопашный ствол её не спрашивает. Значит
/// `MaxFloat(attackdelay, …)` веток отказа (`:7701`, `:8188`, `:8209`,
/// `:8280`, `miscext.script:1039`) гейтит стрелка, а не пикинёра.
#[test]
fn a_melee_weapon_does_not_wait_out_the_attack_delay() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50));
    face_each_other(&mut w, a, b);
    sync_search(&mut w);
    w.step(&[
        Command::SearchEnemy {
            units: vec![b],
            on: false,
        },
        Command::StandGround {
            units: vec![b],
            on: true,
        },
    ]);
    run(&mut w, WINDUP_PIKE);
    let hp = w.unit(b).unwrap().hp;
    // Штрафная пауза в секунду, как её ставит ветка отказа, и доигранный клип.
    w.units[a.index as usize].cooldown = 50;
    w.units[a.index as usize].clip_ticks = 0;
    w.step(&[]);
    assert!(
        w.unit(b).unwrap().hp < hp,
        "пика бьёт, не спрашивая `attackdelay`"
    );
    assert_eq!(
        w.unit(a).unwrap().clip_ticks,
        PAUSE_PIKE as u16,
        "а темп ей задаёт цикл `attack0` в счётчике клипа"
    );
}

/// Тест 1д (кирпич N-K90). ТОТ ЖЕ СТВОЛ — ЦЕНЫ НЕТ, инвариант N-K31.
///
/// Пары `attack{N} From idle{N}` в `.acl` нет вовсе, значит вход идёт прямо в
/// петлю: юнит, продолжающий бить ТЕМ ЖЕ стволом, не платит ни замаха, ни
/// перехода — цикл за циклом ровно `pause_ticks`.
#[test]
fn keeping_the_same_weapon_costs_nothing() {
    let mut w = World::new(1, Map::open(32, 32), musketeer18_classes());
    let a = w.spawn(0, CLASS_MUSKETEER, tenths(50, 50));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(60, 50));
    face_each_other(&mut w, a, b);
    sync_search(&mut w);
    w.step(&[
        Command::SearchEnemy {
            units: vec![b],
            on: false,
        },
        Command::StandGround {
            units: vec![b],
            on: true,
        },
    ]);
    // В упор ствол один — штык, вход из пустых рук: замах `prepare0` = 23
    // кадра × 41 мс = 943 мс = 19 тиков.
    assert_eq!(
        (
            w.unit(a).unwrap().weapon_slot,
            w.unit(a).unwrap().clip_ticks
        ),
        (0, 19),
        "замах штыка"
    );
    run(&mut w, 19);
    let hp = w.unit(b).unwrap().hp;
    assert_eq!(w.unit(a).unwrap().cooldown, 11, "первый удар, дальше цикл");
    // Три цикла подряд: удар ровно раз в 11 тиков, надбавок нет.
    for cycle in 1..=3 {
        run(&mut w, 11);
        assert_eq!(
            w.unit(b).unwrap().hp,
            hp - (10 - 3) * cycle,
            "цикл {cycle}: 10 − prot[pike] 3, без перехода и замаха"
        );
    }
}

/// Тест 2. Protection вычитается из урона: мушкетёр без защиты от пики
/// получает полные 8, пикинёр с prot[pike]=3 — только 5.
#[test]
fn protection_reduces_damage() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    let _atk = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let m = w.spawn(1, CLASS_MUSKETEER, tenths(55, 50));
    face_each_other(&mut w, _atk, m);
    sync_search(&mut w);
    w.units[m.index as usize].search_enemy = false;
    // Тик входа в контакт + замах пикинёра: первый удар на тике WINDUP_PIKE.
    run(&mut w, 1 + WINDUP_PIKE);
    assert_eq!(w.unit(m).unwrap().hp, 70 - 8, "без защиты — полный урон");

    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    let _atk = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let p = w.spawn(1, CLASS_PIKEMAN, tenths(55, 50));
    face_each_other(&mut w, _atk, p);
    sync_search(&mut w);
    run(&mut w, 1 + WINDUP_PIKE);
    assert_eq!(w.unit(p).unwrap().hp, 90 - 5, "prot[pike]=3 съедает 3");
}

/// Тест 3. Мушкетёр стреляет с дистанции (10 ∈ [7.5, 15]) без сближения, а
/// в мёртвой зоне (0.5 < range_min=7.5) — не стреляет вовсе и не двигается.
#[test]
fn musketeer_fires_in_band_but_not_inside_range_min() {
    // В боевой полосе: выстрел на тике 0 (prot[bullet] пикинёра = 4).
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    // С пакета Ядро-1 выстрел мушкетёра стоит 2 железа и 4 угля
    // (unit.script:776-777) — без казны он молчит.
    ammo(&mut w);
    let m = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 10));
    let p = w.spawn(1, CLASS_PIKEMAN, V2::from_int(20, 10));
    face_each_other(&mut w, m, p);
    sync_search(&mut w);
    w.units[p.index as usize].search_enemy = false;
    // Замах мушкетёра (`prepare1`, 14 тиков) идёт до первого выстрела.
    run(&mut w, WINDUP_MUSKET);
    assert_eq!(w.unit(p).unwrap().hp, 90, "во время замаха выстрела нет");
    w.step(&[]);
    assert_eq!(
        w.unit(p).unwrap().hp,
        90 - (12 - 4),
        "пуля с дистанции 10: 12 - prot[bullet]=4 = 8"
    );
    assert_eq!(
        w.unit(m).unwrap().pos,
        V2::from_int(10, 10),
        "стрелок не сближается: цель уже в [range_min, range_max]"
    );

    // Мёртвая зона при hold: 0.5 < range_min — ни одного выстрела,
    // приказ не допускает сближение или отход.
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let m = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 10));
    let p = w.spawn(1, CLASS_PIKEMAN, tenths(105, 100));
    w.units[m.index as usize].stand_ground = true;
    for _ in 0..6 {
        w.step(&[]);
    }
    assert_eq!(w.unit(p).unwrap().hp, 90, "в мёртвой зоне выстрелов нет");
    assert_eq!(
        w.unit(m).unwrap().pos,
        V2::from_int(10, 10),
        "погоня не включается: стрелок стоит"
    );
}

#[test]
fn land_shooter_turns_during_reload_and_waits_for_alignment() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    ammo(&mut w);
    let m = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 10));
    let p = w.spawn(1, CLASS_PIKEMAN, V2::from_int(20, 10));
    w.units[m.index as usize].facing = V2::from_int(-1, 0);
    w.units[m.index as usize].cooldown = 10;
    w.units[p.index as usize].search_enemy = false;
    w.step(&[sim::Command::Attack {
        units: vec![m],
        target: p.into(),
    }]);
    let u = w.unit(m).unwrap();
    assert_ne!(u.facing, V2::from_int(-1, 0));
    assert_eq!(u.strike_seq, 0);
    assert_eq!(u.cooldown, 9);
}

#[test]
fn too_close_shooter_retreats_with_attack_preserved() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let m = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 10));
    let p = w.spawn(1, CLASS_PIKEMAN, V2::from_int(11, 10));
    w.units[p.index as usize].search_enemy = false;
    w.step(&[sim::Command::Attack {
        units: vec![m],
        target: p.into(),
    }]);
    let u = w.unit(m).unwrap();
    assert!(matches!(u.order, sim::Order::Move { runaway: true, .. }));
    assert!(
        matches!(u.queue.first(), Some(sim::Order::Attack { target, .. }) if *target == p.into())
    );
    assert!(u.pos.x < Fx::from_num(10));
    assert_eq!(u.strike_seq, 0);
}

#[test]
fn active_land_attack_clip_holds_position_until_finished() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    ammo(&mut w);
    let m = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 10));
    let p = w.spawn(1, CLASS_PIKEMAN, V2::from_int(20, 10));
    w.units[p.index as usize].search_enemy = false;
    let u = &mut w.units[m.index as usize];
    sim::orders::add(
        u,
        sim::Order::Attack {
            target: p.into(),
            lock: true,
        },
        true,
        false,
    );
    u.chase = Some(p.into());
    u.attack_state = Some(0);
    u.clip_ticks = 3;
    w.units[p.index as usize].pos = V2::from_int(29, 10);
    for _ in 0..3 {
        w.step(&[]);
        let u = w.unit(m).unwrap();
        assert_eq!(u.pos, V2::from_int(10, 10));
        assert!(!u.walking);
    }
    w.step(&[]);
    let u = w.unit(m).unwrap();
    assert!(u.pos.x > Fx::from_num(10));
    assert!(u.walking);
}

/// N-C136 круг 2: пять веток штрафа поднимают `Unit::cooldown` БЕЗ единого
/// выстрела (судья нашёл их поиском `\.cooldown\s*=` — `refuse_shot`,
/// `attack_point`, `enough_res_for_shot` дважды, `capture::check_unit`).
/// Здесь — `enough_res_for_shot` (`combat/fire.rs:594`, `NO_AMMO_TICKS`):
/// казна нулевая (`ammo()` НЕ зовём), мушкетёр платит железом/углём за
/// выстрел (`objprop.weapon[1].cost`, unit.script:776-777). Ресурс
/// спрашивается ДО входа в замах (`bAttackPauseOk` в `_unit_TryAttack`
/// гейтит и `enter_attack`), поэтому уже на ПЕРВОМ же тике контакта юнит
/// получает штраф и в замах не входит вовсе — цикл «пауза 40 тиков, снова
/// гейт, снова пауза» повторяется, а `attack_state`/`clip_ticks` не трогаются
/// ни разу. Раньше клиент ловил удар ЛЮБЫМ ростом `cooldown` (`anim.rs:842`)
/// и принял бы каждый такой цикл за удар; сигнал должен идти по
/// `Unit::strike_seq`, который растёт РОВНО в `combat::shoot`/
/// `combat::shoot_point`.
#[test]
fn ammo_shortage_grows_cooldown_without_a_strike() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let m = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 10));
    let p = w.spawn(1, CLASS_PIKEMAN, V2::from_int(20, 10));
    face_each_other(&mut w, m, p);
    sync_search(&mut w);
    w.units[p.index as usize].search_enemy = false;
    w.step(&[]); // тик 0: контакт есть, казна пуста — гейт бьёт до всякого замаха
    assert_eq!(
        (w.unit(m).unwrap().cooldown, w.unit(m).unwrap().strike_seq),
        (40, 0),
        "NO_AMMO_TICKS легла сразу, удара и замаха не было"
    );
    // Ровно ещё один полный цикл штрафа (40 тиков): гейт повторяется —
    // `cooldown` снова стоит на `NO_AMMO_TICKS`, выстрела и удара всё ещё
    // не было ни разу.
    run(&mut w, 40);
    assert_eq!(w.unit(p).unwrap().hp, 90, "выстрела не было — казна пуста");
    assert_eq!(
        w.unit(m).unwrap().strike_seq,
        0,
        "удара не было ни разу — сигнал клиенту не растёт"
    );
    assert_eq!(
        w.unit(m).unwrap().cooldown,
        40,
        "штрафная пауза NO_AMMO_TICKS снова легла на cooldown ровно через цикл"
    );
}

/// unit.script:8185–8224,8306–8324. Отказ в золоте у bturnoff и
/// отсутствие одного угля задают разные паузы и допускают доворот.
#[test]
fn dry_shooter_turns_without_a_strike_and_keeps_the_correct_penalty() {
    for (missing, delay) in [(sim::economy::RES_GOLD, 63), (sim::economy::RES_COAL, 40)] {
        let mut classes = scenario::m1_classes();
        classes[CLASS_MUSKETEER as usize].bturnoff = true;
        let mut w = World::new(1, Map::open(32, 32), classes);
        let m = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 10));
        let p = w.spawn(1, CLASS_PIKEMAN, V2::from_int(20, 10));
        let mut stock = [100; NUM_RESOURCES];
        stock[missing as usize] = 0;
        w.set_resources(0, stock);
        w.units[m.index as usize].facing = V2::from_int(-1, 0);
        w.units[p.index as usize].search_enemy = false;
        let hp = w.unit(p).unwrap().hp;
        w.step(&[Command::Attack {
            units: vec![m],
            target: p.into(),
        }]);
        let u = w.unit(m).unwrap();
        assert_ne!(u.facing, V2::from_int(-1, 0));
        assert_eq!(
            (u.cooldown, u.attack_state, u.clip_ticks, u.strike_seq),
            (delay, None, 0, 0)
        );
        run(&mut w, usize::from(delay));
        let u = w.unit(m).unwrap();
        assert_eq!(
            (u.cooldown, u.attack_state, u.clip_ticks, u.strike_seq),
            (delay, None, 0, 0)
        );
        assert_eq!(w.unit(p).unwrap().hp, hp);
        assert_eq!(w.resources(0), stock);
    }
}

/// Два стрелка с одним зарядом взводят замах в одном тике. Первый расходует
/// заряд на спуске, второй должен выйти из action_attack без события удара.
#[test]
fn ammo_exhaustion_during_prepare_aborts_the_unaccepted_shot() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    let a = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 10));
    let b = w.spawn(0, CLASS_MUSKETEER, V2::from_int(10, 12));
    let p = w.spawn(1, CLASS_PIKEMAN, V2::from_int(20, 11));
    face_each_other(&mut w, a, p);
    face_each_other(&mut w, b, p);
    w.units[p.index as usize].search_enemy = false;
    let cost = w.classes[CLASS_MUSKETEER as usize]
        .weapon
        .as_ref()
        .unwrap()
        .shot_cost;
    w.set_resources(0, cost);
    w.step(&[Command::Attack {
        units: vec![a, b],
        target: p.into(),
    }]);
    for id in [a, b] {
        let u = w.unit(id).unwrap();
        assert!(u.attack_state.is_some());
        assert_eq!(u.clip_ticks, WINDUP_MUSKET as u16);
        assert!(!u.clip_after_strike);
        assert_eq!(u.strike_seq, 0);
    }
    run(&mut w, WINDUP_MUSKET);
    let a = w.unit(a).unwrap();
    assert_eq!(a.strike_seq, 1);
    assert_eq!(a.cooldown, 94);
    let u = w.unit(b).unwrap();
    assert_eq!(
        (u.attack_state, u.clip_ticks, u.cooldown, u.strike_seq),
        (None, 0, 40, 0)
    );
    assert!(!u.clip_after_strike);
    run(&mut w, 40);
    let u = w.unit(b).unwrap();
    assert_eq!(
        (u.attack_state, u.clip_ticks, u.cooldown, u.strike_seq),
        (None, 0, 40, 0)
    );
}

/// Тест 4. Смерть: слот уходит в free-list (spawn переиспользует индекс с
/// новым generation), chase убийцы сбрасывается на валидации следующего тика.
#[test]
fn death_frees_slot_and_killer_forgets_target() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    let killer = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let victim = w.spawn(1, CLASS_PIKEMAN, tenths(55, 50));
    face_each_other(&mut w, killer, victim);
    sync_search(&mut w);
    w.units[victim.index as usize].hp = 5; // удар в 5 добьёт

    // Тик 0 — вход в контакт (замах), тик WINDUP_PIKE — удар 5 → hp = 0 →
    // смерть в фазе смертей.
    run(&mut w, 1 + WINDUP_PIKE);
    assert!(w.unit(victim).is_none(), "жертва мертва");
    assert_eq!(w.alive_count(), 1);

    w.step(&[]); // тик 1: валидация цели сбрасывает chase
    assert_eq!(
        w.unit(killer).unwrap().chase,
        None,
        "generation-проверка обязана снять мёртвую цель"
    );

    let reborn = w.spawn(0, CLASS_PIKEMAN, V2::from_int(8, 8));
    assert_eq!(
        reborn.index, victim.index,
        "free-list переиспользует освободившийся слот"
    );
    assert_eq!(reborn.generation, victim.generation + 1);
    assert!(w.unit(reborn).is_some());
    assert!(
        w.unit(victim).is_none(),
        "старый id со старым generation невалиден"
    );
}

/// У одного бойца удар дошёл до события, у второго цель погибла внутри
/// prepare. Смерть отменяет только непринятый остаток действия.
#[test]
fn death_cancels_prepare_but_preserves_the_confirmed_strike_clip() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    let killer = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let preparing = w.spawn(0, CLASS_PIKEMAN, tenths(50, 60));
    let victim = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50));
    let _next = w.spawn(1, CLASS_PIKEMAN, tenths(65, 60));
    face_each_other(&mut w, killer, victim);
    face_each_other(&mut w, preparing, victim);
    w.units[victim.index as usize].hp = 5;
    w.units[victim.index as usize].search_enemy = false;
    w.units[_next.index as usize].search_enemy = false;
    for id in [killer, preparing] {
        let u = &mut w.units[id.index as usize];
        sim::orders::add(
            u,
            Order::Attack {
                target: victim.into(),
                lock: true,
            },
            true,
            false,
        );
        u.chase = Some(victim.into());
        u.attack_state = Some(0);
    }
    w.units[preparing.index as usize].clip_ticks = 4;
    w.step(&[]);
    assert!(w.unit(victim).is_none());
    let u = w.unit(killer).unwrap();
    assert_eq!(
        (u.attack_state, u.clip_ticks, u.strike_seq),
        (None, PAUSE_PIKE as u16, 1)
    );
    assert!(u.clip_after_strike);
    let u = w.unit(preparing).unwrap();
    assert_eq!((u.attack_state, u.clip_ticks, u.strike_seq), (None, 0, 0));
    assert!(!u.clip_after_strike);
}

/// Кастомные классы для теста 5: вооружённый «ходок» и безоружная мишень —
/// мишень не ищет целей, не бьёт и не контратакует.
fn walker_and_dummy() -> Vec<UnitClass> {
    vec![
        UnitClass {
            sid: "walker".into(),
            maxhp: 90,
            speed: Fx::from_num(2),
            radius: ratio(3, 16),
            protection: [0; NUM_KINDS],
            price: [0; sim::NUM_RESOURCES],
            weapon: Some(WeaponClass {
                damage: 10,
                pause_ticks: 20,
                windup_ticks: 0,
                swap_ticks: [0; 3],
                range_min: Fx::ZERO,
                idle_bonus: Fx::ZERO,
                range_max: ratio(9, 10),
                detect: Fx::from_num(10),
                detect_min: Fx::ZERO,
                kind: KIND_PIKE,
                weapon_type: sim::weapon::WEAPON_NONE,
                dispersion: Fx::ZERO,
                detect_max: Fx::ZERO,
                attmask: 0,
                shot_cost: [0; NUM_RESOURCES],
            }),
            build_ticks: 0,
            cost_percent: sim::production::COST_PERCENT_BASE,
            fishing: Default::default(),
            mercenary: false,
            usage: 0,
            aiforce: 0,
            unit_lock: 0,
            artind: sim::access::ARTIND_NONE,
            turn_step: sim::Fx::from_num(11125) / 1000,
            move_turn_step: sim::Fx::from_num(11125) / 1000,
            move_step_interval_ms: 25,
            bcapture: false,
            bartprepare: false,
            shot_cost: [0; sim::NUM_RESOURCES],
            bturnoff: false,
            score: 0,
            weapons: Vec::new(),
            search_min: None,
            vision: 0,
            consume: [0; NUM_RESOURCES],
            nohungry: false,
            bpriest: false,
            sm_interval_ms: 100,
            media: sim::class::MEDIA_LAND,
            show_delay: false,
            transport: 0,
            exit_delay_ticks: 0,
            shot_direction: false,
            shot_sectors: 0,
            explradius: sim::fx::Fx::ZERO,
            explmedia: sim::class::EXPLMEDIA_DEFAULT,
            exit_points: Vec::new(),
            custom_aabb: None,
            shield: 0,
            material: sim::class::MATERIAL_BODY,
            kmask: sim::class::mmask(sim::class::MATERIAL_BODY),
        },
        UnitClass {
            sid: "dummy".into(),
            maxhp: 100,
            speed: Fx::from_num(2),
            radius: ratio(3, 16),
            protection: [0; NUM_KINDS],
            price: [0; sim::NUM_RESOURCES],
            weapon: None,
            build_ticks: 0,
            cost_percent: sim::production::COST_PERCENT_BASE,
            fishing: Default::default(),
            mercenary: false,
            usage: 0,
            aiforce: 0,
            unit_lock: 0,
            artind: sim::access::ARTIND_NONE,
            turn_step: sim::Fx::from_num(11125) / 1000,
            move_turn_step: sim::Fx::from_num(11125) / 1000,
            move_step_interval_ms: 25,
            bcapture: false,
            bartprepare: false,
            shot_cost: [0; sim::NUM_RESOURCES],
            bturnoff: false,
            score: 0,
            weapons: Vec::new(),
            search_min: None,
            vision: 0,
            consume: [0; NUM_RESOURCES],
            nohungry: false,
            bpriest: false,
            sm_interval_ms: 100,
            media: sim::class::MEDIA_LAND,
            show_delay: false,
            transport: 0,
            exit_delay_ticks: 0,
            shot_direction: false,
            shot_sectors: 0,
            explradius: sim::fx::Fx::ZERO,
            explmedia: sim::class::EXPLMEDIA_DEFAULT,
            exit_points: Vec::new(),
            custom_aabb: None,
            shield: 0,
            material: sim::class::MATERIAL_BODY,
            kmask: sim::class::mmask(sim::class::MATERIAL_BODY),
        },
    ]
}

/// Тест 5. Обычный Move (attack=false) мимо врага в detect-радиусе: chase не
/// появляется, пока юнит не дошёл; после arrived он становится искателем и
/// находит цель в пределах окна троттлинга (8 тиков).
#[test]
fn plain_move_ignores_enemies_until_arrival() {
    let mut w = World::new(1, Map::open(32, 32), walker_and_dummy());
    let walker = w.spawn(0, 0, V2::from_int(5, 5));
    let dummy = w.spawn(1, 1, V2::from_int(10, 7)); // в 2 тайлах от пути

    w.step(&[Command::Move {
        units: vec![walker],
        goal: V2::from_int(15, 5),
        attack: false,
        dir: V2::ZERO,
    }]);
    let mut steps = 0u32;
    loop {
        let u = w.unit(walker).unwrap();
        if matches!(u.order, Order::Move { arrived: true, .. }) {
            break;
        }
        assert_eq!(u.chase, None, "обычный Move не отвлекается на врагов");
        w.step(&[]);
        steps += 1;
        assert!(steps < 1000, "юнит так и не дошёл до цели");
    }
    assert_eq!(w.unit(dummy).unwrap().hp, 100, "по пути мишень не трогали");

    // После прибытия — искатель: цель найдётся не позже чем через 8 тиков.
    let mut acquired = false;
    for _ in 0..=8 {
        if w.unit(walker).unwrap().chase == Some(dummy.into()) {
            acquired = true;
            break;
        }
        w.step(&[]);
    }
    assert!(acquired, "arrived-юнит обязан найти врага в detect-радиусе");
}

/// Тест 6. Троттлинг не ломает детерминизм: два прогона battle-сценария дают
/// одинаковый hash, и бой реально происходит (суммарный hp живых упал).
#[test]
fn battle_two_runs_same_hash_and_fight_happens() {
    let r = scenario::battle(30, 400, 42);
    let initial_hp: i64 = r
        .commands
        .iter()
        .map(|(_, c)| match c {
            Command::Spawn { class, .. } => i64::from(r.classes[*class as usize].maxhp),
            _ => 0,
        })
        .sum();

    let w1 = r.run_with(|_, _| {});
    let w2 = r.run_with(|_, _| {});
    assert_eq!(
        state_hash(&w1),
        state_hash(&w2),
        "троттлинг/боёвка сломали детерминизм"
    );

    let final_hp: i64 = w1
        .units
        .iter()
        .filter(|u| u.alive)
        .map(|u| i64::from(u.hp))
        .sum();
    assert!(
        final_hp < initial_hp,
        "боя не случилось: hp живых не убыло ({final_hp} из {initial_hp})"
    );
}

/// Тест 7. Смертельно раненный раньше по проходу юнит в тот же тик ещё бьёт:
/// смерти применяются после полного прохода урона — взаимное убийство
/// одним тиком возможно и детерминированно.
#[test]
fn lethal_damage_is_simultaneous_within_tick() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50));
    face_each_other(&mut w, a, b);
    // Обоим hp ровно на один удар (5) и взведённые цели: бьют одним тиком.
    w.units[a.index as usize].hp = 5;
    w.units[b.index as usize].hp = 5;
    w.units[a.index as usize].chase = Some(b.into());
    w.units[b.index as usize].chase = Some(a.into());
    // Оба УЖЕ стоят в состоянии `attack0` (замах отыгран) — тест про
    // одновременность смертей, а не про вход в контакт (N-K30).
    w.units[a.index as usize].attack_state = Some(0);
    w.units[b.index as usize].attack_state = Some(0);

    w.step(&[]);
    assert!(
        w.unit(a).is_none() && w.unit(b).is_none(),
        "оба должны умереть в один тик"
    );
    assert_eq!(w.alive_count(), 0);
}

/// Тест 9 (кирпич N-K89). Погоня ОБЯЗАНА встать ВНУТРИ окна дальности.
///
/// Два пикинёра строго по оси, приказ «атаковать» с `locktarget`. Прежде
/// подход целился ровно в кромку окна (`шаг = min(step, dist − radiusmax)`),
/// и из-за усечения корня в Q32.32 юнит замирал на `radiusmax + 1 ulp`:
/// движение мерило `len()` (корень вниз — «дошёл»), удар мерил `len_sq()`
/// («не дошёл»), и пара висела вечно с `walking = true` и `cooldown = 0`.
///
/// В оригинале такого зазора быть не может: точка ходьбы преследователя —
/// САМА ЦЕЛЬ (`FindSTP`: `stpx := trgX; stpz := trgZ`, unit.script:7780,
/// 7790, 7801-7802), а встаёт юнит там, где его застал `bDistanceOk`
/// (`:8034`) — вход в атаку переносит точку ходьбы в его собственные
/// координаты (`:8335-8340`). Значит остановка всегда строго внутри окна.
#[test]
fn chase_stops_inside_the_range_window() {
    let mut w = World::new(1, Map::open(64, 64), scenario::m1_classes());
    let a = w.spawn(0, CLASS_PIKEMAN, V2::from_int(5, 5));
    let b = w.spawn(1, CLASS_PIKEMAN, V2::from_int(12, 5));
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(b),
    }]);
    // Пика: 100 px = 1.875 тайла (`objprop.weapon[0].radiusmax`, scenario.rs).
    let rmax = ratio(15, 8);
    let mut stop = None;
    let mut hit = None;
    for t in 0..80u32 {
        w.step(&[]);
        let (ua, ub) = (w.unit(a).unwrap(), w.unit(b).unwrap());
        let d2 = (ub.pos - ua.pos).len_sq();
        if stop.is_none() && !ua.walking {
            stop = Some(d2);
        }
        if hit.is_none() && ub.hp < 90 {
            hit = Some(t);
            break;
        }
    }
    let d2 = stop.expect("преследователь обязан остановиться");
    assert!(
        d2 <= rmax * rmax,
        "остановка вне окна: d² = {d2}, radiusmax² = {}",
        rmax * rmax
    );
    assert!(
        hit.is_some(),
        "дойдя, пикинёр обязан ударить: зависание на кромке окна (N-K89)"
    );
    // И ровно то же — в обратную сторону: цель тоже дошла и не висит снаружи.
    let (ua, ub) = (w.unit(a).unwrap(), w.unit(b).unwrap());
    assert!(
        !ua.walking && !ub.walking,
        "оба стоят в контакте, а не идут"
    );
}

/// N-K126. У первых двух стрелков на seed 37 броски initial.inc:325
/// равны 0.7756… и 0.2742… с. У первого без приказа срабатывает отсечка
/// nothing.inc:172–173, у второго первый поиск на тике ceil(0.2742… × 20).
#[test]
fn birth_smears_the_first_enemy_search_over_the_first_half_second() {
    let mut w = World::new(37, Map::open(64, 64), scenario::m1_classes());
    ammo(&mut w);
    let a = w.spawn(0, CLASS_MUSKETEER, tenths(100, 100));
    let b = w.spawn(0, CLASS_MUSKETEER, tenths(100, 110));
    let enemy = w.spawn(1, CLASS_PIKEMAN, tenths(200, 100));
    w.units[enemy.index as usize].search_enemy = false;
    let target = Some(Target::Unit(enemy));
    for tick in 0..=6 {
        w.step(&[]);
        assert_eq!(w.unit(a).unwrap().chase, target);
        assert_eq!(
            w.unit(b).unwrap().chase,
            if tick < 6 { None } else { target }
        );
    }
    // После первой секунды абсолютный random уже в прошлом.
    run(&mut w, 15);
    let late = w.spawn(0, CLASS_MUSKETEER, tenths(100, 120));
    w.step(&[]);
    assert_eq!(w.unit(late).unwrap().chase, target);
}

/// Тот же первый бросок даёт 16 тиков ожидания при Guard (18 > 1,
/// dmscript.global:648,631). При смене приказа на Move остаток сравнивается
/// с 0.45 с заново: 10 тиков > 9, но 9 уже не больше 9.
#[test]
fn first_search_uses_the_current_order_for_the_cutoff() {
    for (move_tick, expected) in [(None, 16), (Some(0), 0), (Some(6), 6), (Some(7), 16)] {
        let mut w = World::new(37, Map::open(64, 64), scenario::m1_classes());
        ammo(&mut w);
        let guard = w.spawn(0, CLASS_MUSKETEER, tenths(100, 100));
        let ally = w.spawn(0, CLASS_PIKEMAN, tenths(100, 110));
        let enemy = w.spawn(1, CLASS_PIKEMAN, tenths(200, 100));
        w.units[ally.index as usize].search_enemy = false;
        w.units[enemy.index as usize].search_enemy = false;
        for tick in 0..=expected {
            if move_tick == Some(tick) {
                w.step(&[Command::Move {
                    units: vec![guard],
                    goal: tenths(100, 150),
                    attack: true,
                    dir: V2::ZERO,
                }]);
            } else if tick == 0 {
                w.step(&[Command::Guard {
                    units: vec![guard],
                    target: Target::Unit(ally),
                }]);
                assert!(matches!(w.unit(guard).unwrap().order, Order::Guard { .. }));
            } else {
                w.step(&[]);
            }
            let target = (tick == expected).then_some(Target::Unit(enemy));
            assert_eq!(
                w.unit(guard).unwrap().chase,
                target,
                "move={move_tick:?}, tick={tick}"
            );
        }
    }
}
