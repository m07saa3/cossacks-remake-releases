//! Атака при столкновении тел — `_misc_Collided` (`lib/miscext.script:1237-1290`),
//! кирпич N-R1-b. Спека — `docs/spec/revision-lib-sweep.md` §4.2, проверочный
//! список — §6 пп. 1–2.
//!
//! Все сцены ставят ОБЫЧНЫЙ (не attack-) `Move`: у него `bOrderAllowSearch`
//! ложен (`units/unit.inc/nothing.inc:185-232`, `combat::seeks`), значит
//! автопоиск цели выключен и любой начавшийся бой — заслуга столкновения, а не
//! самопоиска. Это и есть наблюдаемое следствие механики: до кирпича две
//! враждебные толпы на обычном `Move` протекали друг сквозь друга молча.

use sim::class::{UnitClass, MATERIAL_IRON};
use sim::orders;
use sim::scenario::{self, CLASS_MUSKETEER, CLASS_PIKEMAN};
use sim::{Command, Fx, Map, Order, Target, UnitId, World, V2};

fn ratio(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// Точка в десятых долях тайла: `tenths(57, 50)` == (5.7, 5.0).
fn tenths(x: i64, y: i64) -> V2 {
    V2::new(ratio(x, 10), ratio(y, 10))
}

fn world() -> World {
    let mut w = World::new(1, Map::open(64, 64), scenario::m1_classes());
    for p in 0..2u8 {
        w.set_resources(p, [10_000; sim::NUM_RESOURCES]);
    }
    w
}

fn mv(units: Vec<UnitId>, goal: V2) -> Command {
    Command::Move {
        units,
        goal,
        attack: false,
        dir: V2::ZERO,
    }
}

fn order_of(w: &World, id: UnitId, slot: usize) -> Order {
    orders::slot(w.unit(id).expect("юнит жив"), slot)
}

/// §6 п. 1, часть первая: два враждебных пикинёра, идущих ВСТРЕЧНЫМ обычным
/// `Move` сквозь друг друга, вступают в бой при контакте.
///
/// Проверяется ровно то, что делает `_unit_OrderAttack(hnd, trg, True, False,
/// False)` (`miscext.script:1263`): приказ атаки встаёт в слот 0, а исходный
/// `Move` уезжает в слот 1 (`bDoFirst = True`, очередь не очищена —
/// `bClearOrders = False`).
#[test]
fn head_on_move_starts_a_fight_and_keeps_the_move_order() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 100));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(150, 100));
    let cmds = vec![mv(vec![a], tenths(150, 100)), mv(vec![b], tenths(50, 100))];
    w.step(&cmds);
    // До контакта — только марш: автопоиск у обычного Move выключен.
    for _ in 0..20 {
        w.step(&[]);
        assert!(
            w.unit(a).unwrap().chase.is_none(),
            "бой начался до контакта"
        );
    }
    let mut engaged = None;
    for t in 0..400 {
        w.step(&[]);
        if matches!(order_of(&w, a, 0), Order::Attack { .. }) {
            engaged = Some(t);
            break;
        }
    }
    let t = engaged.expect("столкновение так и не завело бой");
    assert!(
        matches!(order_of(&w, a, 0), Order::Attack { target, lock: false } if target == Target::Unit(b)),
        "слот 0 — атака столкнувшегося, без lock (bLockTrg = False, :1263)"
    );
    assert!(
        matches!(order_of(&w, a, 1), Order::Move { .. }),
        "исходный Move обязан уехать в слот 1 (bDoFirst, :1263)"
    );
    // Зеркальная половина обработчика (`:1268-1283`): вторая сторона тоже
    // движется, значит тоже вцепляется.
    assert!(
        matches!(order_of(&w, b, 0), Order::Attack { target, .. } if target == Target::Unit(a)),
        "вторая сторона события разбирается своей веткой (:1271-1279)"
    );
    assert!(t < 400);
}

/// §6 п. 1, часть вторая: после смерти противника выживший ПРОДОЛЖАЕТ исходный
/// `Move` — очередь не очищалась (`bClearOrders = False`, `:1263`).
#[test]
fn survivor_resumes_the_original_move() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 100));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(150, 100));
    let goal = tenths(150, 100);
    w.step(&[mv(vec![a], goal), mv(vec![b], tenths(50, 100))]);
    // Драка двух пикинёров равными статами — размен; добиваем «вручную»,
    // чтобы тест мерил не боёвку, а судьбу очереди приказов.
    for _ in 0..400 {
        w.step(&[]);
        if matches!(order_of(&w, a, 0), Order::Attack { .. }) {
            break;
        }
    }
    assert!(matches!(order_of(&w, a, 1), Order::Move { .. }));
    w.kill(b);
    w.step(&[]);
    assert!(
        matches!(order_of(&w, a, 0), Order::Move { .. }),
        "мёртвая цель снимает приказ атаки, юнит возвращается к маршу"
    );
    // И действительно идёт: за 50 тиков расстояние до цели сокращается.
    let before = (w.unit(a).unwrap().pos - goal).len();
    for _ in 0..50 {
        w.step(&[]);
    }
    let after = (w.unit(a).unwrap().pos - goal).len();
    assert!(after < before, "марш не возобновился: {before} -> {after}");
}

/// §6 п. 2: юнит с приказом `attackobj` на ДАЛЬНЮЮ цель, упёршийся в другого
/// врага, перецеливается на него — `_unit_SetOrderTrg(hnd, 0, trg, True)`
/// (`miscext.script:1261`). Приказ при этом ОДИН, а не два: оригинал меняет
/// `info.trg` слота 0, а не добавляет новый.
#[test]
fn collision_retargets_an_existing_attack_order() {
    let mut w = world();
    let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 100));
    let far = w.spawn(1, CLASS_PIKEMAN, tenths(300, 100));
    let mid = w.spawn(1, CLASS_PIKEMAN, tenths(160, 100));
    // Приказ игрока: атаковать ДАЛЬНЕГО (lock = true — так шлёт player.script:1415).
    w.step(&[Command::Attack {
        units: vec![a],
        target: Target::Unit(far),
    }]);
    assert_eq!(orders::len(w.unit(a).unwrap()), 1);
    let mut hit = false;
    for _ in 0..400 {
        w.step(&[]);
        if matches!(order_of(&w, a, 0), Order::Attack { target, .. } if target == Target::Unit(mid))
        {
            hit = true;
            break;
        }
    }
    assert!(hit, "перецеливания на столкнувшегося не случилось");
    assert_eq!(
        orders::len(w.unit(a).unwrap()),
        1,
        "перецеливание МЕНЯЕТ приказ слота 0, а не добавляет второй (:1261)"
    );
    assert!(
        matches!(order_of(&w, a, 0), Order::Attack { lock: true, .. }),
        "режим приказа (lock) не трогается: SetOrderTrg пишет только info.trg"
    );
}

/// Гейт материала (`:1250`): в событии участвуют только тела
/// (`gc_obj_material_body`). Класс с материалом `iron` (у оригинала это вся
/// артиллерия, unit.script:1721+) не бьёт и не бьётся по столкновению.
#[test]
fn only_bodies_collide() {
    let mut classes = scenario::m1_classes();
    let iron: UnitClass = UnitClass {
        sid: "iron_dummy".into(),
        material: MATERIAL_IRON,
        ..classes[CLASS_PIKEMAN as usize].clone()
    };
    classes.push(iron);
    let iron_class = (classes.len() - 1) as u16;
    let mut w = World::new(1, Map::open(64, 64), classes);
    for p in 0..2u8 {
        w.set_resources(p, [10_000; sim::NUM_RESOURCES]);
    }
    let a = w.spawn(0, iron_class, tenths(50, 100));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(150, 100));
    // Автопоиск снят у ОБОИХ: разойдясь по целям марша, пара становится
    // праздной и вцепляется друг в друга самопоиском (`chase`), а сцена
    // обязана мерить ровно столкновение — см. шапку файла.
    w.step(&[
        Command::SearchEnemy {
            units: vec![a, b],
            on: false,
        },
        mv(vec![a], tenths(150, 100)),
        mv(vec![b], tenths(50, 100)),
    ]);
    for _ in 0..400 {
        w.step(&[]);
        assert!(
            !matches!(order_of(&w, a, 0), Order::Attack { .. }),
            "материал iron в _misc_Collided не участвует (:1250)"
        );
        assert!(
            !matches!(order_of(&w, b, 0), Order::Attack { .. }),
            "и вторая сторона тоже: гейт требует body у ОБОИХ (:1250)"
        );
    }
}

/// Гейт «движется» (`:1252`, `:1268`): СТОЯЩИЙ юнит приказа от столкновения не
/// получает, а подошедший к нему движущийся — получает. Стоящий сам вступит в
/// бой только контратакой (`combat::attack`), то есть уже после первого удара.
#[test]
fn only_the_moving_side_gets_the_order() {
    let mut w = world();
    let still = w.spawn(0, CLASS_PIKEMAN, tenths(100, 100));
    let walker = w.spawn(1, CLASS_PIKEMAN, tenths(200, 100));
    w.step(&[mv(vec![walker], tenths(50, 100))]);
    let mut seen = false;
    for _ in 0..400 {
        w.step(&[]);
        if matches!(order_of(&w, walker, 0), Order::Attack { .. }) {
            seen = true;
            break;
        }
        assert!(
            !matches!(order_of(&w, still, 0), Order::Attack { .. }),
            "стоящий юнит от чужого толчка приказа не получает (:1252)"
        );
    }
    assert!(seen, "движущаяся сторона обязана вцепиться");
}

/// Гейт ствола — замена `res <= gc_result_tryattack_outofrange` (`:1256`).
/// Мушкетёр на дистанции контакта берёт ШТЫК (слот 0, `range_min = 0`) и
/// дерётся; юнит, у которого на этой дистанции ствола нет, приказа не получает.
///
/// Сцена «мушкетёр против пикинёра» заодно пинает выбор ствола: попадание в
/// окно огня штыка — тот же `select_weapon`, что в бою.
#[test]
fn musketeer_uses_the_bayonet_on_contact() {
    let mut w = world();
    let a = w.spawn(0, CLASS_MUSKETEER, tenths(50, 100));
    let b = w.spawn(1, CLASS_PIKEMAN, tenths(150, 100));
    w.step(&[mv(vec![a], tenths(150, 100)), mv(vec![b], tenths(50, 100))]);
    let mut ok = false;
    for _ in 0..400 {
        w.step(&[]);
        if matches!(order_of(&w, a, 0), Order::Attack { target, .. } if target == Target::Unit(b)) {
            ok = true;
            break;
        }
    }
    assert!(ok, "мушкетёр обязан ввязаться в штыковую при контакте");
}

/// Сцена «прохожу мимо стоящего врага»: `walker` идёт строго на восток по
/// линии `y`, `still` стоит в (15.0, 10.0) и НЕ ищет цель сам
/// (`Command::SearchEnemy(off)`) — иначе бой начал бы автопоиск, а не
/// столкновение. Возвращает `(получил ли walker приказ атаки, минимальная
/// дистанция между телами)`.
///
/// Свежий юнит смотрит на СЕВЕР (`default_facing = unit_dir_from_roll(0) =
/// (0, -1)`, `world/types.rs` + `rotate::dir_from_roll`), поэтому линия хода
/// взята ЮЖНЕЕ стоящего (`y` больше): у `still` идущий всегда за спиной, его
/// конус закрыт при любом смещении, и наблюдаем ровно конус `walker`.
fn brush_past(lane_y_tenths: i64) -> (bool, Fx) {
    let mut w = world();
    let walker = w.spawn(0, CLASS_PIKEMAN, tenths(100, lane_y_tenths));
    let still = w.spawn(1, CLASS_PIKEMAN, tenths(150, 100));
    w.step(&[
        Command::SearchEnemy {
            units: vec![still],
            on: false,
        },
        mv(vec![walker], tenths(250, lane_y_tenths)),
    ]);
    let mut engaged = false;
    let mut min_d = Fx::from_num(1000);
    for _ in 0..400 {
        w.step(&[]);
        let d = (w.unit(walker).unwrap().pos - w.unit(still).unwrap().pos).len();
        if d < min_d {
            min_d = d;
        }
        if matches!(order_of(&w, walker, 0), Order::Attack { .. }) {
            engaged = true;
            break;
        }
    }
    (engaged, min_d)
}

/// Сумма радиусов двух пикинёров: `radius = 3/16` тайла (10 px,
/// `scenario::m1_classes`), значит тела перекрываются ближе 0.375.
fn bodies_touch() -> Fx {
    ratio(3, 8)
}

/// Гейт фронтального сектора `ExecEn(2, 90.0)`
/// (`units/unit.inc/initial.inc:306`, `miscext2.script:2803`): КАСАТЕЛЬНОЕ
/// столкновение, при котором враг не попал в ±45° ни одному из двоих, приказа
/// не даёт — юнит проходит мимо.
///
/// Смещение линии 0.30 тайла подобрано геометрией, а не на глаз: перекрытие
/// требует `|d| < 0.375`, а конус — `|dx| >= |dy| = 0.30`, откуда
/// `|d| >= 0.424` — условия несовместны, конус закрыт всё время контакта.
#[test]
fn tangential_contact_outside_the_cone_starts_no_fight() {
    let (engaged, min_d) = brush_past(103);
    assert!(
        min_d < bodies_touch(),
        "сцена вырождена: тела так и не соприкоснулись, min={min_d}"
    );
    assert!(
        !engaged,
        "враг вне ±45° события не поднимает (initial.inc:306), min={min_d}"
    );
}

/// Тот же проход, но линия смещена на 0.10 тайла: теперь на отрезке
/// `0.10 <= |dx| < 0.374` враг И перекрыт телом, И внутри ±45° — бой
/// начинается. Пара к тесту выше: различие сцен ровно в смещении, значит
/// различие исхода — ровно конус.
#[test]
fn tangential_contact_inside_the_cone_starts_a_fight() {
    let (engaged, min_d) = brush_past(101);
    assert!(min_d < bodies_touch(), "тела обязаны соприкоснуться");
    assert!(engaged, "враг в ±45° при контакте обязан завести бой");
}

/// Гейт RUNAWAY (`miscext.script:1258`): юнит в стойке отхода в драку не
/// ввязывается, даже уткнувшись во врага лбом.
///
/// Обе половины сразу: без стойки та же сцена бой ЗАВОДИТ. У пикинёра
/// `min_attack_radius = 0`, поэтому стойка не уводит его с курса
/// (`movement::runaway_dir` возвращает `None`) — наблюдаем чистый гейт.
#[test]
fn runaway_stance_never_engages_on_contact() {
    for runaway in [false, true] {
        let mut w = world();
        let a = w.spawn(0, CLASS_PIKEMAN, tenths(50, 100));
        let b = w.spawn(1, CLASS_PIKEMAN, tenths(150, 100));
        let mut cmds = vec![
            Command::SearchEnemy {
                units: vec![b],
                on: false,
            },
            mv(vec![a], tenths(250, 100)),
        ];
        if runaway {
            cmds.push(Command::SetStance {
                units: vec![a],
                stance: sim::world::Stance::Runaway,
            });
        }
        w.step(&cmds);
        let mut engaged = false;
        let mut min_d = Fx::from_num(1000);
        for _ in 0..400 {
            w.step(&[]);
            let d = (w.unit(a).unwrap().pos - w.unit(b).unwrap().pos).len();
            if d < min_d {
                min_d = d;
            }
            if matches!(order_of(&w, a, 0), Order::Attack { .. }) {
                engaged = true;
                break;
            }
        }
        assert!(min_d < bodies_touch(), "тела обязаны соприкоснуться");
        assert_eq!(
            engaged, !runaway,
            "runaway={runaway}: стойка отхода обязана глушить приказ (:1258)"
        );
    }
}
