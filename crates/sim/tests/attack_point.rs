//! Приказ «обстрел точки» — `gc_obj_order_type_attackpoint = 6`
//! (`dmscript.global:636`), кирпичи N-K18 и N-R1-a.
//!
//! Спека — `docs/spec/attackpoint.md` и `docs/spec/revision-lib-vs-sim.md` §5,
//! разборы — `docs/design/nk18-attack-point.md` и
//! `docs/design/nr1a-attackpoint.md`. Планка сверки — **data**: каждое число
//! со ссылкой `файл:строка` на скрипты оригинала, допуск ноль.
//!
//! Гейты, доехавшие кирпичом N-R1-a (`standtime`, отход, вода под точкой,
//! здание на линии), собраны разделом «N-R1-a» ниже.

use sim::building::BuildingClass;
use sim::class::UnitClass;
use sim::world::Order;
use sim::{Command, Fx, Map, OrderRequest, UnitId, World, V2};

fn ratio(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// px → тайлы (1 тайл = 160/3 px, `gc_pixels_to_tile`, dmscript.global:172).
fn px(v: i64) -> Fx {
    ratio(v * 3, 160)
}

/// Реальные классы из `extracted/*.ron`; None — экстрактор не гонялся.
fn real() -> Option<(Vec<UnitClass>, Vec<BuildingClass>)> {
    static CACHE: std::sync::OnceLock<Option<(Vec<UnitClass>, Vec<BuildingClass>)>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(load_real).clone()
}

fn load_real() -> Option<(Vec<UnitClass>, Vec<BuildingClass>)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted");
    let (Ok(udb), Ok(bdb)) = (
        sim::classgen::SpecDb::load(&dir.join("units.ron")),
        sim::classgen::BuildingDb::load(&dir.join("buildings.ron")),
    ) else {
        eprintln!("ПРОПУСК: extracted/*.ron не сгенерированы");
        return None;
    };
    let mut units = sim::classgen::build(&udb);
    let mut buildings = sim::classgen::build_buildings(&bdb);
    sim::classgen::attach_production(&mut buildings, &mut units);
    Some((units, buildings))
}

struct Fix {
    w: World,
    classes: Vec<UnitClass>,
}

impl Fix {
    fn new() -> Option<Fix> {
        Fix::seeded(7)
    }

    fn seeded(seed: u64) -> Option<Fix> {
        Fix::on(Map::open(96, 96), seed)
    }

    /// Тот же мир, но на заданной карте — для сцен с рельефом и водой.
    fn on(map: Map, seed: u64) -> Option<Fix> {
        let (classes, buildings) = real()?;
        let mut w = World::new(seed, map, classes.clone()).with_building_classes(buildings);
        // Выстрел орудия стоит железа и угля и требует золота на счету
        // (unit.script:1705-1706, 8185-8221) — про нехватку ресурсов этот файл
        // не про то.
        for p in 0..3u8 {
            w.set_resources(p, [100_000; sim::NUM_RESOURCES]);
        }
        Some(Fix { w, classes })
    }

    fn cls(&self, sid: &str) -> u16 {
        sim::classgen::class_index(&self.classes, sid).unwrap_or_else(|| panic!("нет класса {sid}"))
    }

    fn spawn(&mut self, owner: u8, sid: &str, x: i64, y: i64) -> UnitId {
        let c = self.cls(sid);
        self.w
            .spawn(owner, c, V2::new(Fx::from_num(x), Fx::from_num(y)))
    }

    fn spawn_at(&mut self, owner: u8, sid: &str, pos: V2) -> UnitId {
        let c = self.cls(sid);
        self.w.spawn(owner, c, pos)
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.w.step(&[]);
        }
    }

    fn order(&self, id: UnitId) -> Order {
        self.w.unit(id).expect("юнит жив").order
    }

    fn pos(&self, id: UnitId) -> V2 {
        self.w.unit(id).expect("юнит жив").pos
    }

    fn attack_point(&mut self, id: UnitId, x: i64, y: i64) {
        self.w.step(&[Command::AttackPoint {
            units: vec![id],
            point: v(x, y),
        }]);
    }

    /// «Юнит уже отстоялся»: `standtime >= 0.25` с (unit.script:7563), иначе
    /// дальность до точки режется на `3·uniqrnd` тайла и сцены про геометрию
    /// плывут. Новорождённый юнит стои́т с нулём.
    fn settle(&mut self, id: UnitId) {
        self.w.units[id.index as usize].stand_ticks = sim::STAND_FULL;
    }

    /// Поднять ВЕРШИНУ решётки высот. Позиции тестов целочисленные, а
    /// `Map::height_at` в целой точке берёт ровно вершину `(floor x, floor y)`,
    /// поэтому одной вершины хватает, чтобы задать высоту стоящего там объекта.
    fn raise(&mut self, x: i32, y: i32, h: Fx) {
        self.w.map.set_height(x, y, h);
    }
}

fn v(x: i64, y: i64) -> V2 {
    V2::new(Fx::from_num(x), Fx::from_num(y))
}

/// Пауза выстрела пушки в тиках (`SetObjBaseWeapon(..., 350 кадров, ...)`,
/// unit.script:1703): нужна, чтобы тесты знали, сколько ждать залпа.
fn cannon_pause(f: &Fix) -> u32 {
    let c = &f.w.classes[f.cls("cannon") as usize];
    u32::from(c.slot(0).expect("ствол ядра").pause_ticks)
}

// ---- §5.1 п. 5: кому приказ выдаётся --------------------------------------

/// `objprop.bartprepare` в ПОСТАВКЕ стои́т ровно у трёх классов ЮНИТА:
/// `cannon` (unit.script:1724), `howitzer` (:1756) и `framegun` (:1846).
/// У мортиры, супермортиры и **многоствольной пушки** его нет —
/// спека §5.1 называет `multicannon` вместо `framegun`, и это ошибка разведки
/// (проверено и по скрипту, и по `extracted/units.ron`, где `bartprepare`
/// встречается ровно три раза).
#[test]
fn bartprepare_belongs_to_three_guns() {
    let Some(f) = Fix::new() else { return };
    for sid in ["cannon", "howitzer", "framegun"] {
        assert!(
            f.w.classes[f.cls(sid) as usize].bartprepare,
            "{sid}: обязан иметь bartprepare"
        );
    }
    for sid in ["mortar", "multicannon", "musketeer", "pikeman"] {
        assert!(
            !f.w.classes[f.cls(sid) as usize].bartprepare,
            "{sid}: bartprepare быть не должно"
        );
    }
}

/// `player.script:2456`: приказ получают ТОЛЬКО юниты с `bartprepare`.
/// Остальным из того же списка не происходит ничего — ни приказа, ни отказа.
#[test]
fn only_bartprepare_units_take_the_order() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 10);
    let mortar = f.spawn(0, "mortar", 11, 10);
    let musket = f.spawn(0, "musketeer", 12, 10);
    f.w.step(&[Command::AttackPoint {
        units: vec![gun, mortar, musket],
        point: v(30, 10),
    }]);
    assert!(
        matches!(f.order(gun), Order::AttackPoint { .. }),
        "пушка обязана получить приказ"
    );
    assert!(
        matches!(f.order(mortar), Order::Idle),
        "у мортиры bartprepare нет (unit.script:1760-1790) — приказа не будет"
    );
    assert!(
        matches!(f.order(musket), Order::Idle),
        "мушкетёр приказа не получает вовсе"
    );
}

/// `player.script:2458-2459`: приказ насильно снимает «держать позицию» и
/// включает «атаковать». Второй флаг не косметика — без него
/// `_unit_TryAttackPoint` не исполняет приказ и снимает его (unit.script:7521,
/// 7754-7757).
#[test]
fn the_order_drops_hold_and_enables_attack() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 10);
    f.w.step(&[
        Command::StandGround {
            units: vec![gun],
            on: true,
        },
        Command::SearchEnemy {
            units: vec![gun],
            on: false,
        },
    ]);
    assert!(f.w.unit(gun).unwrap().stand_ground);
    assert!(!f.w.unit(gun).unwrap().search_enemy);
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(30, 10),
    }]);
    let u = f.w.unit(gun).unwrap();
    assert!(
        !u.stand_ground,
        "приказ обязан снять hold (player.script:2458)"
    );
    assert!(
        u.search_enemy,
        "приказ обязан включить автопоиск (player.script:2459)"
    );
}

/// Shift = приказ в ХВОСТ очереди (`bClearOrders := not Shift`,
/// onmousedown.inc:419): у нас это [`OrderRequest::AttackPoint`] в
/// [`Command::Enqueue`]. Без Shift приказ сносит очередь целиком.
#[test]
fn shift_queues_the_order_and_plain_click_replaces_it() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 10);
    f.w.step(&[Command::Move {
        units: vec![gun],
        goal: v(10, 20),
        attack: false,
        dir: V2::ZERO,
    }]);
    f.w.step(&[Command::Enqueue {
        units: vec![gun],
        order: OrderRequest::AttackPoint { point: v(30, 10) },
    }]);
    assert!(
        matches!(f.order(gun), Order::Move { .. }),
        "Shift не трогает текущий приказ"
    );
    assert!(
        matches!(
            sim::orders::slot(f.w.unit(gun).unwrap(), 1),
            Order::AttackPoint { .. }
        ),
        "приказ обязан лечь в хвост очереди"
    );
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(31, 10),
    }]);
    assert!(matches!(f.order(gun), Order::AttackPoint { .. }));
    assert_eq!(
        sim::orders::len(f.w.unit(gun).unwrap()),
        1,
        "без Shift очередь сносится (bClearOrders = True)"
    );
}

// ---- §5.1 п. 6-7: исполнение ----------------------------------------------

/// Пушка бьёт по точке, где нет НИКОГО: цели у приказа нет вовсе
/// (`_unit_DoProjectile(myHnd, 0, ...)`,
/// onaclanimationreachedattack.inc:135). Наблюдаем снаряд в полёте, и приказ
/// при этом НЕ кончается — он бессрочный.
#[test]
fn cannon_shells_an_empty_point() {
    let Some(mut f) = Fix::new() else { return };
    // 15 тайлов — внутри окна ядра [550, 2160] px = [10.3, 40.5] тайла
    // (unit.script:1703).
    let gun = f.spawn(0, "cannon", 10, 10);
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(25, 10),
    }]);
    let mut seen = 0usize;
    for _ in 0..cannon_pause(&f) * 2 {
        f.w.step(&[]);
        seen = seen.max(sim::projectile::alive(&f.w));
    }
    assert!(seen > 0, "пушка обязана выстрелить по пустой точке");
    assert!(
        matches!(f.order(gun), Order::AttackPoint { .. }),
        "приказ обстрела бессрочный: он не кончается сам (unit.script:7514-7765)"
    );
    assert_eq!(
        f.w.unit(gun).unwrap().chase,
        None,
        "STO у приказа обстрела обнуляется каждый заход (miscext.script:353-354)"
    );
}

/// Ствол выбирается ПО ТОЧКЕ (`_unit_GetWeaponToAttackIndexByPoint`,
/// unit.script:6327-6371): у пушки окна ядра и картечи стыкуются ровно по
/// 550 px (`unit.script:1703`, `:1710`), поэтому точка в 5 тайлах — картечь
/// (слот 1), а в 20 тайлах — ядро (слот 0).
#[test]
fn the_barrel_is_chosen_by_the_point() {
    let Some(mut f) = Fix::new() else { return };
    let near = f.spawn(0, "cannon", 10, 10);
    let far = f.spawn(0, "cannon", 10, 30);
    f.w.step(&[
        Command::AttackPoint {
            units: vec![near],
            point: v(15, 10),
        },
        Command::AttackPoint {
            units: vec![far],
            point: v(30, 30),
        },
    ]);
    f.w.step(&[]);
    assert_eq!(
        f.w.unit(near).unwrap().weapon_slot,
        1,
        "5 тайлов < 550 px — окно КАРТЕЧИ (unit.script:1710)"
    );
    assert_eq!(
        f.w.unit(far).unwrap().weapon_slot,
        0,
        "20 тайлов — окно ЯДРА (unit.script:1703)"
    );
}

/// Точка дальше `radiusmax` — орудие ИДЁТ к ней (`_unit_SetSTP(goHnd, tx, tz)`
/// при `bDistanceFar`, unit.script:7545, 7576-7599) и останавливается на
/// дальности ствола, а не доезжает до самой точки.
#[test]
fn the_gun_walks_until_the_point_is_in_range() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 10);
    let point = v(80, 10);
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point,
    }]);
    // Пушка идёт 0.825 тайла/с (`gc_obj_speed_cannon`), пройти надо
    // 70 − 40.5 = 29.5 тайла — это ~1430 тиков.
    f.run(1600);
    let pos = f.w.unit(gun).unwrap().pos;
    let dist = (point - pos).len();
    let rmax = f.w.classes[f.cls("cannon") as usize]
        .slot(0)
        .unwrap()
        .range_max;
    assert!(
        pos.x > Fx::from_num(10),
        "орудие обязано сдвинуться к точке"
    );
    assert!(
        dist <= rmax + Fx::ONE / 2,
        "подход идёт до дальности ствола {rmax}, сейчас {dist}"
    );
    assert!(
        dist > rmax - Fx::from_num(3),
        "дальше дальности ствола орудие не идёт (оно уже стреляет)"
    );
}

#[test]
fn cannon_goes_around_the_wall_and_fires_at_the_original_point() {
    // Как и другие сценарии этого файла, нужны оба каталога установленной игры.
    // Частичная выгрузка и ошибки чтения по-прежнему должны завершаться ошибкой.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted");
    if !dir.join("units.ron").exists() && !dir.join("buildings.ron").exists() {
        eprintln!("ПРОПУСК: нужны extracted/units.ron и extracted/buildings.ron");
        return;
    }
    for (occupied, raised) in [(false, false), (true, false), (true, true)] {
        let mut map = Map::open(64, 64);
        for y in 0..=20 {
            map.set_blocked(8, y, true);
        }
        map.set_blocked(60, 10, occupied);
        let mut f = Fix::on(map, 1).expect("для сцены с cannon нужны extracted/*.ron");
        // Без случайного разброса dest совпадает с координатами приказа
        // (onaclanimationreachedattack.inc:125–135).
        let class = f.cls("cannon") as usize;
        f.w.classes[class].weapons[0].dispersion = Fx::ZERO;
        let gun = f.spawn_at(0, "cannon", Map::tile_center(4, 10));
        let point = Map::tile_center(60, 10);
        f.w.step(&[Command::AttackPoint {
            units: vec![gun],
            point,
        }]);
        let mut max_y = Fx::ZERO;
        for tick in 0..2000 {
            if tick == 400 && raised {
                for x in 60..=61 {
                    for y in 10..=11 {
                        f.raise(x, y, Fx::ONE);
                    }
                }
            }
            f.w.step(&[]);
            let u = f.w.unit(gun).unwrap();
            max_y = max_y.max(u.pos.y);
            assert!(!f.w.map.blocked_at(u.pos));
            assert_eq!(u.order, Order::AttackPoint { point });
            assert_eq!(u.weapon_slot, 0);
            if sim::projectile::alive(&f.w) > 0 {
                break;
            }
        }
        assert!(max_y >= Fx::from_num(21));
        let shot =
            f.w.projectiles
                .iter()
                .find(|p| p.alive)
                .expect("выстрел по точке");
        assert_eq!(shot.dest, point);
        assert_eq!(shot.target, None);
        assert!((point - f.pos(gun)).len() <= Fx::from_num(81) / 2);
    }
}

/// Свои под ядром: проверки дружественного огня в ветке обстрела точки НЕТ
/// (`_unit_CheckFriendlyFireExplosion` зовётся только из `_unit_TryAttack`,
/// unit.script:8270, и из башенной ветки, где `attackpoint` вычеркнут явно,
/// :8533). Пехота СВОЕГО игрока, стоящая на точке, получает урон.
#[test]
fn friendly_infantry_under_the_shell_takes_damage() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 10);
    let point = v(22, 10);
    // Кучка своих ровно на точке: разброс ядра на 12 тайлах — до
    // 12*225/2000 = 1.35 тайла по каждой оси (weapon.script:627-646).
    let mut mates = Vec::new();
    for dx in -1..=1 {
        for dy in -1..=1 {
            mates.push(f.spawn_at(
                0,
                "musketeer",
                V2::new(point.x + Fx::from_num(dx), point.y + Fx::from_num(dy)),
            ));
        }
    }
    let before: i32 = mates.iter().map(|m| f.w.unit(*m).map_or(0, |u| u.hp)).sum();
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point,
    }]);
    f.run(cannon_pause(&f) * 3);
    let after: i32 = mates.iter().map(|m| f.w.unit(*m).map_or(0, |u| u.hp)).sum();
    assert!(
        after < before,
        "свои под собственным ядром обязаны получить урон: было {before}, стало {after}"
    );
}

// ---- §5.1 п. 5, §5.4: когда приказ кончается ------------------------------

/// «Не атаковать» (`bsearchenemy := False`) СНИМАЕТ приказ обстрела:
/// `if (TObj(pobj).bsearchenemy)` охраняет всю функцию (unit.script:7521), а
/// else-ветка удаляет приказ (`:7754-7757`).
#[test]
fn disabling_attack_cancels_the_order() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 10);
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(25, 10),
    }]);
    assert!(matches!(f.order(gun), Order::AttackPoint { .. }));
    f.w.step(&[Command::SearchEnemy {
        units: vec![gun],
        on: false,
    }]);
    f.w.step(&[]);
    assert!(
        matches!(f.order(gun), Order::Idle),
        "приказ обязан сняться (unit.script:7754-7757)"
    );
}

/// Ствола под дистанцию нет — приказ снимается (`weapon = -1`, `res := 2`,
/// unit.script:7740-7746). У пушки окна двух стволов кроют `[0, 100000]` px,
/// то есть всю карту, а у `framegun` единственный ствол начинает видеть цель
/// только с `detectradiusmin = 250` px = 4.6875 тайла
/// (`SetObjBaseWeapon(..., 250, 100000, ...)`, unit.script:1830) — точка под
/// носом попадает в его МЁРТВУЮ ЗОНУ.
#[test]
fn no_barrel_for_the_distance_drops_the_order() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "framegun", 10, 10);
    let dmin = f.w.classes[f.cls("framegun") as usize]
        .slot(0)
        .unwrap()
        .detect_min;
    assert_eq!(
        dmin,
        px(250),
        "detectradiusmin рамочной пушки (unit.script:1830)"
    );
    // Приказ ставится и снимается В ТОМ ЖЕ ТИКЕ: команды применяются в начале
    // `World::step`, а `combat::acquire` идёт следом — как у оригинала, где
    // `_unit_TryAttackPoint` зовётся диспетчером того же кадра.
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(12, 10),
    }]);
    assert!(
        matches!(f.order(gun), Order::Idle),
        "точка в мёртвой зоне единственного ствола снимает приказ"
    );
}

/// «Держать позицию», ВКЛЮЧЁННОЕ ПОСЛЕ приказа, снимает его, если точка вне
/// окна огня (`bStandGround` при `not bDistanceOk`, unit.script:7605-7613).
/// Сам приказ hold снимает (player.script:2458), поэтому иначе эта ветка
/// недостижима.
#[test]
fn hold_switched_on_after_the_order_drops_it() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 10);
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(80, 10),
    }]);
    // Вторая половина гейта — `standtime > 0` (`:7570`): едущее орудие приказ
    // держит, снимает его только ОТСТОЯВШЕЕСЯ.
    f.settle(gun);
    f.w.step(&[Command::StandGround {
        units: vec![gun],
        on: true,
    }]);
    f.w.step(&[]);
    assert!(
        matches!(f.order(gun), Order::Idle),
        "hold + точка вне дальности = снятие приказа (unit.script:7605-7613)"
    );
}

/// Пушка под приказом обстрела НЕ ищет врага сама: в таблице
/// `bOrderAllowSearch` (`units/unit.inc/nothing.inc:186-192`) типа
/// `attackpoint` нет вовсе, значит у живого игрока флаг ложен. Враг рядом —
/// приказ и цель прежние.
#[test]
fn the_gun_under_the_order_does_not_hunt() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 10);
    let _enemy = f.spawn(1, "musketeer", 22, 10);
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(25, 30),
    }]);
    f.run(40);
    assert!(matches!(f.order(gun), Order::AttackPoint { .. }));
    assert_eq!(
        f.w.unit(gun).unwrap().chase,
        None,
        "цели у пушки быть не должно — она бьёт по точке"
    );
}

// ---- высоты: две РАЗНЫЕ формулы одного перепада ---------------------------

/// Пушка в (10, 10) на высоте `h`, точка — на `dist` тайлов восточнее, на
/// нулевой высоте. Возвращает «орудие НЕ сдвинулось и выстрелило», то есть
/// «точка попала в окно огня с учётом бонуса высоты».
fn stands_and_fires(h: Fx, dist: Fx) -> Option<bool> {
    let mut f = Fix::new()?;
    let gun = f.spawn(0, "cannon", 10, 10);
    f.raise(10, 10, h);
    // Сцена — про бонус высоты, поэтому штраф «только что тронулся»
    // (`radiusmax − 3·uniqrnd`, `:7564`) из неё убран.
    f.settle(gun);
    let point = V2::new(Fx::from_num(10) + dist, Fx::from_num(10));
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point,
    }]);
    let start = f.w.unit(gun).unwrap().pos;
    let mut fired = false;
    for _ in 0..cannon_pause(&f) + 20 {
        f.w.step(&[]);
        fired |= sim::projectile::alive(&f.w) > 0;
    }
    Some(f.w.unit(gun).unwrap().pos == start && fired)
}

/// Бонус дальности при стрельбе ВНИЗ — ровно `(py − dstHeight)·2`
/// (`unit.script:7552`), а НЕ `·4`, как в бою по объекту у артиллерии
/// (`:7856-7859`), и БЕЗ отсечки `bonusrng < 0.25` (`:7860`).
///
/// Пушка бьёт ядром на `2160` px = 40.5 тайла (unit.script:1703).
#[test]
fn point_bonus_is_twice_the_drop_and_has_no_cutoff() {
    let ten = Fx::from_num(10);
    // Перепад 1 тайл: окно 40.5 + 2 = 42.5.
    let Some(a) = stands_and_fires(Fx::ONE, Fx::from_num(41)) else {
        return;
    };
    assert!(
        a,
        "41 тайла при подъёме на 1 — внутри 42.5, орудие обязано стоять"
    );
    let b = stands_and_fires(Fx::ONE, Fx::from_num(44)).unwrap();
    assert!(
        !b,
        "44 тайла — вне 42.5; попади сюда множитель 4 (40.5+4 = 44.5), орудие бы стояло"
    );
    // Перепад 0.05 тайла: бонус 0.1 — окно 40.6. Формула боя по объекту дала
    // бы 0.05·4 = 0.2 < 0.25 и обнулила бы бонус (unit.script:7860).
    let small = Fx::from_num(5) / 100;
    let c = stands_and_fires(small, Fx::from_num(4055) / 100).unwrap();
    assert!(
        c,
        "40.55 тайла при подъёме 0.05 — внутри 40.6: отсечки 0.25 в этой ветке нет"
    );
    let d = stands_and_fires(small, Fx::from_num(4065) / 100).unwrap();
    assert!(!d, "40.65 тайла — уже вне 40.6");
    let _ = ten;
}

/// Стрельба ВВЕРХ: у выбора ствола свой `bonusrng` БЕЗ `MaxFloat`
/// (`unit.script:6339`), поэтому он ОТРИЦАТЕЛЬНЫЙ и СУЖАЕТ окна детекта
/// (`:6354`) и огня (`:6356`). У пушки окна стволов состыкованы встык
/// (картечь `[0, 550]`, ядро `[550, 100000]` px, `:1710`, `:1703`), и подъём
/// цели на тайл рвёт стык: в дыре `8.3125 … 10.3125` тайла ствол не
/// выбирается вовсе (`weapon = -1`), а приказ снимается (`:7740-7746`).
#[test]
fn shooting_uphill_tears_the_seam_between_barrels() {
    // Контроль: та же дистанция по ровному месту — приказ живёт, стреляет
    // картечь.
    let Some(mut flat) = Fix::new() else { return };
    let gun = flat.spawn(0, "cannon", 10, 10);
    flat.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(19, 10),
    }]);
    assert!(
        matches!(flat.order(gun), Order::AttackPoint { .. }),
        "9 тайлов по ровному — окно картечи [0, 10.3125]"
    );
    assert_eq!(flat.w.unit(gun).unwrap().weapon_slot, 1);

    let mut f = Fix::new().unwrap();
    let gun = f.spawn(0, "cannon", 10, 10);
    // Точка на тайл ВЫШЕ орудия: bonusrng = (0 − 1)·2 = −2.
    f.raise(19, 10, Fx::ONE);
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(19, 10),
    }]);
    assert!(
        matches!(f.order(gun), Order::Idle),
        "9 тайлов в дыре 8.3125…10.3125 — ствола нет, приказ снят"
    );
}

// ---- детерминизм ----------------------------------------------------------

/// Два мира с одним зерном и одним потоком команд дают один state-hash: в
/// обстреле точки нет ни времени, ни внешней случайности — только `World::rng`
/// (разброс выстрела).
#[test]
fn attack_point_is_deterministic() {
    // Как и другие сценарии этого файла, нужны оба каталога установленной игры.
    // Частичная выгрузка и ошибки чтения по-прежнему должны завершаться ошибкой.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted");
    if !dir.join("units.ron").exists() && !dir.join("buildings.ron").exists() {
        eprintln!("ПРОПУСК: нужны extracted/units.ron и extracted/buildings.ron");
        return;
    }
    let hash = |seed: u64| -> u64 {
        let mut f = Fix::seeded(seed).expect("extracted");
        let gun = f.spawn(0, "cannon", 10, 10);
        let gun2 = f.spawn(0, "howitzer", 12, 10);
        for dx in -1..=1 {
            for dy in -1..=1 {
                f.spawn_at(
                    1,
                    "musketeer",
                    V2::new(Fx::from_num(30 + dx), Fx::from_num(10 + dy)),
                );
            }
        }
        f.w.step(&[Command::AttackPoint {
            units: vec![gun, gun2],
            point: v(30, 10),
        }]);
        f.run(600);
        sim::snapshot::state_hash(&f.w)
    };
    assert_eq!(hash(11), hash(11), "один сид — один hash");
    assert_ne!(hash(11), hash(12), "разные сиды — разный разброс");
}

/// Мир с приказом обстрела переживает снапшот: новый вариант приказа лежит в
/// состоянии, а не в производных (CLAUDE.md п. 4).
#[test]
fn the_order_survives_a_snapshot() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 10);
    f.w.step(&[Command::AttackPoint {
        units: vec![gun],
        point: v(25, 10),
    }]);
    f.run(5);
    let bytes = sim::snapshot::save(&f.w).expect("снапшот");
    let back = sim::snapshot::load(&bytes).expect("восстановление");
    assert_eq!(
        sim::snapshot::state_hash(&f.w),
        sim::snapshot::state_hash(&back)
    );
    assert!(matches!(
        back.unit(gun).unwrap().order,
        Order::AttackPoint { .. }
    ));
}

// ---- выбор ствола: чистая функция -----------------------------------------

/// `_unit_GetWeaponToAttackIndexByPoint` (unit.script:6327-6371) на окнах
/// пушки: ядро `[550, 2160]` px при детекте `[550, 100000]`, картечь
/// `[0, 450]` при детекте `[0, 550]` (unit.script:1703, 1710).
#[test]
fn select_weapon_by_point_matches_the_script() {
    let Some(f) = Fix::new() else { return };
    let c = &f.w.classes[f.cls("cannon") as usize];
    let pick = |d: Fx| sim::class::select_weapon_by_point(c.slots(), d, Fx::ZERO);
    assert_eq!(pick(px(100)), Some(1), "100 px — картечь");
    assert_eq!(pick(px(449)), Some(1), "449 px — картечь в окне огня");
    assert_eq!(
        pick(px(500)),
        Some(1),
        "500 px — вне окна огня картечи, но в её окне детекта: ближайший ствол"
    );
    assert_eq!(pick(px(600)), Some(0), "600 px — ядро");
    assert_eq!(pick(px(2000)), Some(0), "2000 px — ядро");
    // Дальше окна ОГНЯ ядра, но внутри его окна ДЕТЕКТА (100000 px): ствол
    // выбирается, приказ живёт, орудие идёт ближе (`:6358`).
    assert_eq!(pick(px(3000)), Some(0), "3000 px — ядро, надо подойти");

    // Бонус ОТРИЦАТЕЛЬНЫЙ (стрельба вверх, `:6339` без MaxFloat): оба окна
    // сужаются на 2 тайла и стык картечи с ядром расходится в дыру.
    let up = |d: Fx| sim::class::select_weapon_by_point(c.slots(), d, Fx::from_num(-2));
    assert_eq!(up(Fx::from_num(8)), Some(1), "8 тайлов — ещё картечь");
    assert_eq!(
        up(Fx::from_num(9)),
        None,
        "9 тайлов — дыра: картечь потеряла детект (10.3125−2), ядро не начало (10.3125)"
    );
    assert_eq!(up(Fx::from_num(11)), Some(0), "11 тайлов — уже ядро");
}

// ---- кирпич N-R1-a: standtime, отход, вода, здание на линии ---------------

/// Штраф дальности «только что двигался»: `standtime < 0.25 c` укорачивает
/// `radiusmax` на `gc_obj_maxattackradiusdisp·uniqrnd` = до 3 тайлов
/// (unit.script:7563-7565, dmscript.global:116). Сцена ставит точку РОВНО в
/// зазор между укороченной и полной дальностью: отстоявшееся орудие стреляет
/// с места, а тронувшееся — доезжает.
#[test]
fn just_moved_unit_loses_up_to_three_tiles_of_range() {
    let Some(mut f) = Fix::new() else { return };
    let id = f.spawn(0, "cannon", 5, 20);
    let uniq = f.w.unit(id).unwrap().uniqrnd;
    // Зазор существует, только если бросок `uniqrnd` не выродился в ноль.
    assert!(uniq > Fx::ZERO, "uniqrnd юнита должен быть ненулевым");
    // `radiusmax` ядра = 2160 px = 40.5 тайла (unit.script:1703).
    let full = px(2160);
    let cut = full - Fx::from_num(3) * uniq;
    let mid = (full + cut) / 2;
    let target = V2::new(Fx::from_num(5) + mid, Fx::from_num(20));

    f.settle(id);
    f.w.step(&[Command::AttackPoint {
        units: vec![id],
        point: target,
    }]);
    let before = f.pos(id);
    f.run(3);
    assert_eq!(f.pos(id), before, "отстоявшийся стреляет с места");

    // Тот же юнит, но «только что двигался»: дальность урезана, точка вне её.
    f.w.units[id.index as usize].stand_ticks = 0;
    f.run(3);
    assert!(
        f.pos(id).x > before.x,
        "с урезанной дальностью орудие обязано подъехать"
    );
}

/// Слишком близкая точка — отход `_unit_DoRunAway` (unit.script:7603, 7184):
/// приказ движения встаёт ПЕРЕД обстрелом (`bDoFirst`), обстрел ждёт в слоте 1,
/// а орудие уезжает ОТ точки.
#[test]
fn too_close_point_makes_the_gun_back_off() {
    let Some(mut f) = Fix::new() else { return };
    // Гаубица: `radiusmin` 700 px = 13.125 тайла (unit.script:1739) — «слишком
    // близко» у неё начинается далеко.
    let id = f.spawn(0, "howitzer", 30, 30);
    f.settle(id);
    f.attack_point(id, 32, 30);
    assert!(
        matches!(f.order(id), Order::Move { .. }),
        "в слоте 0 обязан оказаться отход"
    );
    assert!(
        matches!(
            sim::orders::slot(f.w.unit(id).unwrap(), 1),
            Order::AttackPoint { .. }
        ),
        "обстрел уехал в слот 1 и ждёт"
    );
    let d0 = (v(32, 30) - f.pos(id)).len();
    f.run(30);
    let d1 = (v(32, 30) - f.pos(id)).len();
    assert!(d1 > d0, "орудие обязано отойти от точки: {d0} → {d1}");
    // Отход конечен: один вызов уводит не дальше 3.5 тайла
    // (`gc_unit_runawaydist`, dmscript.global:199), поэтому гаубица повторяет
    // его, пока точка не войдёт в окно огня, и ВОЗВРАЩАЕТСЯ к обстрелу —
    // приказ не теряется по дороге.
    f.run(600);
    let d2 = (v(32, 30) - f.pos(id)).len();
    assert!(
        d2 >= px(700),
        "гаубица обязана отойти на свои 700 px (unit.script:1739): {d2}"
    );
    assert!(
        matches!(f.order(id), Order::AttackPoint { .. }),
        "отойдя, орудие возвращается к обстрелу"
    );
}

/// Своё здание на линии огня снимает приказ у пушки (`_misc_IsBuildingInRay`,
/// unit.script:7687-7696) — у её ядра `PPOINTT` флаг `bcheckfriendonline`
/// оставлен включённым (weapon.script:56, off-список :483-492).
#[test]
fn friendly_building_on_the_line_drops_the_order() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 40);
    f.settle(gun);
    put(&mut f, 0, "aushou", 25, 40);
    f.attack_point(gun, 40, 40);
    let iron0 = f.w.resources(0)[sim::economy::RES_IRON as usize];
    // Доворот корпуса (2.225°/тик, refunit.prop:191) идёт ДО проверки линии,
    // поэтому сцене нужно время на разворот.
    f.run(120);
    assert!(
        matches!(f.order(gun), Order::Idle),
        "своё здание на линии обязано снять приказ (unit.script:7693-7696)"
    );
    assert_eq!(
        f.w.resources(0)[sim::economy::RES_IRON as usize],
        iron0,
        "выстрела не было — ресурсы не списываются (платит кадр выстрела, onaclanimationreachedattack.inc:25)"
    );
}

/// Гаубице линия безразлична: её снаряд `DIMMORT1` стои́т в off-списке
/// `bcheckfriendonline` (weapon.script:489) — она стреляет ПОВЕРХ своих
/// зданий, и приказ живёт.
#[test]
fn howitzer_ignores_buildings_on_the_line() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "howitzer", 10, 60);
    f.settle(gun);
    put(&mut f, 0, "aushou", 20, 60);
    // 700..1400 px = 13.125..26.25 тайла (unit.script:1739): 25 тайлов — окно.
    f.attack_point(gun, 35, 60);
    let iron0 = f.w.resources(0)[sim::economy::RES_IRON as usize];
    f.run(120);
    assert!(
        matches!(f.order(gun), Order::AttackPoint { .. }),
        "гаубица линию не проверяет — приказ обязан жить"
    );
    assert!(
        iron0 > f.w.resources(0)[sim::economy::RES_IRON as usize],
        "и выстрел состоялся ПОВЕРХ своего дома (unit.script:1741)"
    );
}

/// Без железа и угля орудие ДЕРЖИТ приказ и позицию, а стрельба возобновляется
/// при пополнении: штрафной паузы `NO_AMMO_TICKS` и золотого гейта `bturnoff`
/// на этом пути нет — оба живут только в `_unit_TryAttack` (:8185-8208), а
/// `_unit_TryAttackPoint` просто ждёт (:7676-7682).
#[test]
fn no_ammo_keeps_the_point_order_and_resumes() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 85);
    f.settle(gun);
    f.w.set_resources(0, [0; sim::NUM_RESOURCES]);
    f.attack_point(gun, 30, 85);
    f.run(120);
    assert!(
        matches!(f.order(gun), Order::AttackPoint { .. }),
        "нехватка боеприпасов приказ не снимает"
    );
    assert_eq!(
        f.w.unit(gun).unwrap().cooldown,
        0,
        "и штрафной паузы за пустой склад на этом пути нет"
    );
    f.w.set_resources(0, [1000; sim::NUM_RESOURCES]);
    f.run(30);
    assert!(
        f.w.resources(0)[sim::economy::RES_IRON as usize] < 1000,
        "с пополнением выстрел обязан состояться"
    );
}

/// Высота точки НАД ВОДОЙ — уровень ГЛАДИ, а не дно (`if (not RayCastWater(tx,
/// tz, dstHeight)) then dstHeight := RayCastHeight(...)`, unit.script:7550-7551
/// и :6336-6337).
///
/// Проверяется и величина, и её наблюдаемое следствие: дно озера из маски
/// `b = 255` лежит на −1.1 тайла (`map::mask_water_height`), гладь — на −0.5
/// (`map::water_field_y_offset`, generatemap.inc:688). Разница высоты 0.6
/// тайла даёт через коэффициент 2 ровно 1.2 тайла дальности, поэтому точка,
/// поставленная в этот зазор, «от глади» недостижима, а «от дна» была бы в
/// окне огня.
#[test]
fn water_point_uses_the_surface_not_the_bottom() {
    // Озеро 12×12 тайлов в середине карты.
    let (w, h) = (96usize, 96usize);
    let mut blue = vec![0u8; w * h];
    for row in blue.chunks_mut(w).take(54).skip(42) {
        for cell in row.iter_mut().take(54).skip(42) {
            *cell = 255;
        }
    }
    let mut map = Map::open(w as u32, h as u32);
    map.generate_terrain(&sim::map::HeightMask::new(w as u32, h as u32, blue));

    let lake = v(48, 48);
    assert!(
        map.is_water_field(24, 24),
        "поле в середине озера обязано быть водным"
    );
    assert_eq!(
        map.surface_height_at(lake),
        sim::map::water_field_y_offset(),
        "над водой — гладь −0.5, а не дно"
    );
    let bottom = map.height_at(lake);
    assert!(
        bottom < sim::map::water_field_y_offset(),
        "дно озера обязано лежать НИЖЕ глади: {bottom}"
    );

    // Точка в зазоре: дальность «от глади» = 40.5 + (0 − (−0.5))·2 = 41.5,
    // «от дна» была бы 40.5 + (0 − (−1.1))·2 = 42.7.
    let Some(mut f) = Fix::on(map, 7) else { return };
    let id = f.spawn_at(
        0,
        "cannon",
        V2::new(Fx::from_num(48 - 42), Fx::from_num(48)),
    );
    f.settle(id);
    f.w.step(&[Command::AttackPoint {
        units: vec![id],
        point: lake,
    }]);
    let before = f.pos(id);
    f.run(3);
    assert!(
        f.pos(id).x > before.x,
        "42 тайла до глади — вне дальности 41.5, орудие обязано подъехать; со дна оно бы стреляло с места"
    );
}

// ---- кирпич N-K84: тот же приказ ЗДАНИЮ -----------------------------------

/// Индекс класса здания по sid.
fn bcls(f: &Fix, sid: &str) -> u16 {
    sim::classgen::building_index(&f.w.building_classes, sid)
        .unwrap_or_else(|| panic!("нет здания {sid}"))
}

/// Поставить здание без проверки зазора: тесты ставят их вплотную к лучу,
/// а `clearance` к делу не относится.
fn put(f: &mut Fix, owner: u8, sid: &str, x: i64, y: i64) -> sim::building::BuildingId {
    let c = bcls(f, sid);
    f.w.place_building_forced(owner, c, v(x, y))
        .unwrap_or_else(|| panic!("{sid} не встал"))
}

/// `objprop.bartprepare` у ЗДАНИЙ стои́т ровно в двух местах скрипта: башня
/// `<common>tow` (unit.script:2240) и порт `<common>por` ВНУТРИ ветки
/// `if (commonpor)` (:2171) — то есть только португальский, потому что и ствол
/// порту даётся только там (:2156-2163). В `extracted/buildings.ron` это
/// башни всех наций и один-единственный `porpor`.
#[test]
fn bartprepare_belongs_to_the_tower_and_the_portuguese_port() {
    let Some(f) = Fix::new() else { return };
    for sid in ["eurtow", "rustow", "turtow", "porpor"] {
        assert!(
            f.w.building_classes[bcls(&f, sid) as usize].bartprepare,
            "{sid}: обязан иметь bartprepare"
        );
    }
    for sid in ["eurpor", "eursto", "eurmil"] {
        assert!(
            !f.w.building_classes[bcls(&f, sid) as usize].bartprepare,
            "{sid}: bartprepare быть не должно"
        );
    }
}

/// `_player_OrderUnitsToAttackPoint` (player.script:2447-2481) гейтит приказ
/// ОДНИМ `bartprepare` (:2456): гейта «не здание» там нет (сравните с
/// `_player_OrderUnitsToGuard`, :2422, где он есть). Значит башня приказ
/// берёт, а склад — нет.
#[test]
fn only_bartprepare_buildings_take_the_order() {
    let Some(mut f) = Fix::new() else { return };
    let tower = put(&mut f, 0, "eurtow", 20, 20);
    let tower_point = f.w.building(tower).unwrap().pos() + v(9, 12);
    let store = put(&mut f, 0, "eursto", 20, 40);
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower, store],
        point: tower_point,
    }]);
    assert_eq!(
        f.w.building(tower).unwrap().attack_point,
        Some(tower_point),
        "у башни bartprepare стои́т (unit.script:2240)"
    );
    assert_eq!(
        f.w.building(store).unwrap().attack_point,
        None,
        "складу не происходит ничего — ни приказа, ни отказа"
    );
}

/// Башня бьёт по ПУСТОЙ точке снарядом без цели: `_unit_BuildingTryAttack`
/// с `bpoint = True` (unit.script:8456, вызов —
/// `units/building.inc/doprogressorders.inc:398-403`), залп —
/// `_unit_DoProjectile(myHnd, 0, False, …)`
/// (`units/building.inc/ontagstates.inc:434`).
///
/// 15 тайлов — внутри окна башни `[550, 1500]` px = `[10.31, 28.12]` тайла
/// (`SetObjBaseWeapon(…, 550, 1500, …)`, unit.script:2227).
#[test]
fn the_tower_shells_an_empty_point() {
    let Some(mut f) = Fix::new() else { return };
    let tower = put(&mut f, 0, "eurtow", 20, 20);
    let tower_point = f.w.building(tower).unwrap().pos() + v(9, 12);
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: tower_point,
    }]);
    let mut seen = 0usize;
    for _ in 0..4 {
        f.w.step(&[]);
        seen = seen.max(sim::projectile::alive(&f.w));
    }
    assert!(seen > 0, "башня обязана выстрелить по пустой точке");
    assert_eq!(
        f.w.building(tower).unwrap().attack_point,
        Some(tower_point),
        "приказ обстрела бессрочный: сам он не кончается"
    );
    assert!(
        f.w.building(tower).unwrap().cooldown > 0,
        "после залпа стои́т пауза ствола (unit.script:2227 — 400 кадров)"
    );
}

/// Приказ обстрела закрывает автопоиск целиком: `_unit_DoSearchVictim`
/// у здания зовётся только при `orders[0].itype = gc_obj_order_type_none`
/// (`units/building.inc/nothing.inc:429`).
#[test]
fn the_order_closes_the_towers_auto_search() {
    let Some(mut f) = Fix::new() else { return };
    let tower = put(&mut f, 0, "eurtow", 20, 20);
    let tower_point = f.w.building(tower).unwrap().pos() + v(9, 12);
    // Враг стоит ровно в окне детекта башни (550 px = 10.31 тайла и дальше).
    f.spawn(1, "musketeer", 32, 20);
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: tower_point,
    }]);
    f.run(3);
    assert_eq!(
        f.w.building(tower).unwrap().chase,
        None,
        "под приказом башня цели не ищет (bld/nothing.inc:429)"
    );

    // Без приказа она того же врага находит — значит дело именно в приказе.
    let free = put(&mut f, 0, "eurtow", 20, 40);
    f.spawn(1, "musketeer", 32, 40);
    f.run(3);
    assert!(
        f.w.building(free).unwrap().chase.is_some(),
        "без приказа автопоиск работает"
    );
}

/// СВОЁ здание на линии огня запрещает выстрел и СНИМАЕТ приказ:
/// `FriendOnLine := _misc_IsBuildingInRay(…)` (unit.script:8531) ⇒ `res := 2`
/// (:8535) ⇒ `_unit_SetSTO(0)` и `_unit_RemoveOrder(0)` (:8574-8580), а
/// `attackdelay := MaxFloat(attackdelay, 1)` (:8536) — секунда паузы.
#[test]
fn a_friendly_building_on_the_line_blocks_the_shot() {
    let Some(mut f) = Fix::new() else { return };
    let tower = put(&mut f, 0, "eurtow", 20, 20);
    put(&mut f, 0, "eursto", 27, 20);
    let before = f.w.resources(0);
    // Приказ применяется и исполняется в ОДНОМ тике: команда едет в фазу
    // приказов, а `building_combat` идёт следом.
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: v(35, 20),
    }]);
    assert_eq!(sim::projectile::alive(&f.w), 0, "выстрела быть не должно");
    assert_eq!(
        f.w.building(tower).unwrap().attack_point,
        None,
        "препятствие снимает приказ (res := 2, unit.script:8574-8577)"
    );
    assert_eq!(
        f.w.building(tower).unwrap().cooldown,
        sim::TICK_RATE as u16,
        "пауза ровно секунда (MaxFloat(attackdelay, 1), unit.script:8536)"
    );
    assert_eq!(
        f.w.resources(0),
        before,
        "ресурсы НЕ списаны: `_unit_ApplyWeaponCost` живёт в ветке `else`          (unit.script:8559), а сюда пришла ветка препятствия (:8535)"
    );
    // И следующие тики выстрела тоже не дают: приказа больше нет.
    f.run(3);
    assert_eq!(sim::projectile::alive(&f.w), 0);
}

/// ВРАЖЕСКОЕ здание на линии не мешает (`(enemyplmask and myplmask)=0` —
/// гейт «это НЕ враг», misc.script:2339), стена — тоже (`not bwall`, :2341).
#[test]
fn an_enemy_building_and_a_wall_do_not_block_the_line() {
    let Some(mut f) = Fix::new() else { return };
    let tower = put(&mut f, 0, "eurtow", 20, 20);
    let tower_point = f.w.building(tower).unwrap().pos() + v(9, 12);
    put(&mut f, 1, "eursto", 24, 26);
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: tower_point,
    }]);
    f.w.step(&[]);
    assert!(
        sim::projectile::alive(&f.w) > 0,
        "вражеское здание луч не держит"
    );

    // Своя СТЕНА на линии — тоже не держит.
    let walled = put(&mut f, 0, "eurtow", 20, 40);
    let walled_point = f.w.building(walled).unwrap().pos() + v(9, 12);
    let wall = bcls(&f, "eurswa");
    assert!(
        f.w.building_classes[wall as usize].is_wall(),
        "eurswa — стена по objprop.bwall"
    );
    f.w.place_building_forced(0, wall, v(24, 46))
        .expect("стена встала");
    let before = sim::projectile::alive(&f.w);
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![walled],
        point: walled_point,
    }]);
    assert!(
        sim::projectile::alive(&f.w) > before,
        "стена луч не держит (misc.script:2341)"
    );
    assert_eq!(
        f.w.building(walled).unwrap().attack_point,
        Some(walled_point),
        "приказ остался: препятствия не было"
    );
}

/// Точка вне окна ствола: `_unit_GetWeaponToAttackIndexByPoint` возвращает −1
/// (unit.script:6368) ⇒ `res := 2` ⇒ приказ снимается (:8574-8577). У башни
/// окно детекта `[550, 50000]` px (unit.script:2227), поэтому точка в пяти
/// тайлах ствола не находит.
#[test]
fn a_point_out_of_the_barrel_window_drops_the_buildings_order() {
    let Some(mut f) = Fix::new() else { return };
    let tower = put(&mut f, 0, "eurtow", 20, 20);
    // Приказ ВЫДАЁТСЯ (гейт один — `bartprepare`), но тот же тик его и
    // снимает: ствола под такую дистанцию нет.
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: v(25, 20),
    }]);
    assert_eq!(
        f.w.building(tower).unwrap().attack_point,
        None,
        "ствола под 5 тайлов нет — приказ снят"
    );
    assert_eq!(sim::projectile::alive(&f.w), 0);
    assert_eq!(
        f.w.building(tower).unwrap().cooldown,
        0,
        "это не препятствие: паузы `MaxFloat(attackdelay, 1)` здесь нет"
    );
}

/// `bcheckfriendonline` рождается True у КАЖДОГО типа снаряда
/// (`weapon.script:56`) и гасится поимённым списком из десяти строк
/// (`:483-492`). Ствол башни и португальского порта — `PPOINTTTOW`
/// (unit.script:2228, :2159) — в списке НЕТ, а мушкетная пуля `SHOTMUSKET`
/// (:485) и стрела `STRELA` (:483) — есть.
#[test]
fn check_friend_on_line_is_on_by_default_and_off_by_name() {
    let cat = sim::weapon::catalog();
    for id in [
        sim::weapon::W_PPOINTTTOW,
        sim::weapon::W_NUCL2PTOW,
        sim::weapon::W_PPOINTT,
    ] {
        assert!(
            cat[id as usize].check_friend_on_line,
            "{}: в списке отключений его нет",
            cat[id as usize].sid
        );
    }
    for id in [
        sim::weapon::W_STRELA,
        sim::weapon::W_OSTRELA,
        sim::weapon::W_SHOTMUSKET,
        sim::weapon::W_SHOTBLOCKHOUSE,
        sim::weapon::W_NUCLGRE,
        sim::weapon::W_PSMPOINTTPUS,
        sim::weapon::W_DIMMORT1,
        sim::weapon::W_DIMMORT2NEW,
        sim::weapon::W_PSMPOINTT,
    ] {
        assert!(
            !cat[id as usize].check_friend_on_line,
            "{}: weapon.script:483-492 гасит его поимённо",
            cat[id as usize].sid
        );
    }
}

/// Новое поле состояния едет в снапшоте и в state-hash: башня, оставленная
/// под приказом, восстанавливается с ним (правило ядра «всё состояние — в
/// `World`», `REPLAY_VERSION` v90).
#[test]
fn the_buildings_order_survives_a_snapshot() {
    let Some(mut f) = Fix::new() else { return };
    let tower = put(&mut f, 0, "eurtow", 20, 20);
    let tower_point = f.w.building(tower).unwrap().pos() + v(9, 12);
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: tower_point,
    }]);
    f.run(5);
    assert_eq!(f.w.building(tower).unwrap().attack_point, Some(tower_point));
    let bytes = sim::snapshot::save(&f.w).expect("снапшот");
    let back = sim::snapshot::load(&bytes).expect("восстановление");
    assert_eq!(
        sim::snapshot::state_hash(&f.w),
        sim::snapshot::state_hash(&back)
    );
    assert_eq!(
        back.building(tower).unwrap().attack_point,
        Some(tower_point)
    );
}

/// `bEnoughRes` считается ДО луча (`unit.script:8524` против `:8531`), и
/// разница ветвей наблюдаема: **не хватило железа — приказ ОСТАЁТСЯ** (ветка
/// `if bEnoughRes then …`, `:8525-8564`, просто не берётся, `res` остаётся 0),
/// **хватило и мешает здание — приказ снимается**, а ресурсы не тратятся
/// (`_unit_ApplyWeaponCost` стои́т в `else`, `:8559`).
///
/// Выстрел башни стоит железа 10 и угля 30 (unit.script:2229-2230).
#[test]
fn no_iron_keeps_the_order_and_costs_nothing() {
    let Some(mut f) = Fix::new() else { return };
    let tower = put(&mut f, 0, "eurtow", 20, 20);
    let tower_point = f.w.building(tower).unwrap().pos() + v(9, 12);
    let mut res = f.w.resources(0);
    res[sim::economy::RES_IRON as usize] = 9;
    f.w.set_resources(0, res);

    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: tower_point,
    }]);
    f.run(5);
    assert_eq!(sim::projectile::alive(&f.w), 0, "нечем стрелять");
    assert_eq!(
        f.w.building(tower).unwrap().attack_point,
        Some(tower_point),
        "нехватка ресурсов приказ НЕ снимает (unit.script:8525-8564)"
    );
    assert_eq!(
        f.w.building(tower).unwrap().cooldown,
        0,
        "и штрафной паузы у зданий нет: `NO_AMMO_TICKS` живёт только у юнита"
    );
    assert_eq!(f.w.resources(0), res, "ничего не списано");

    // Дали железо — тот же приказ немедленно стреляет и платит.
    res[sim::economy::RES_IRON as usize] = 100;
    f.w.set_resources(0, res);
    f.w.step(&[]);
    assert!(sim::projectile::alive(&f.w) > 0, "теперь есть чем");
    let after = f.w.resources(0);
    assert_eq!(
        after[sim::economy::RES_IRON as usize],
        100 - 10,
        "железо 10 за выстрел (unit.script:2229)"
    );
    assert_eq!(
        res[sim::economy::RES_COAL as usize] - after[sim::economy::RES_COAL as usize],
        30,
        "уголь 30 за выстрел (unit.script:2230)"
    );
}

/// Второе здание с `bartprepare` — португальский порт `porpor`: ствол ему
/// даётся только при `commonpor` (`SetObjBaseWeapon(…, 1000, 280, 550, 1500,
/// 550, 50000, cannonball, True)`, unit.script:2158), там же `weaponsid :=
/// 'PPOINTTTOW'` (:2159) и там же стои́т `bartprepare` (:2171). Окно то же,
/// что у башни, — `[550, 1500]` px, поэтому точка в 15 тайлах годится.
#[test]
fn the_portuguese_port_shells_a_point_too() {
    let Some(mut f) = Fix::new() else { return };
    let port = put(&mut f, 0, "porpor", 20, 20);
    let port_point = f.w.building(port).unwrap().pos() + v(9, 12);
    let before = f.w.resources(0);
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![port],
        point: port_point,
    }]);
    assert!(
        sim::projectile::alive(&f.w) > 0,
        "порт обязан выстрелить: код-путь у него тот же, что у башни"
    );
    assert_eq!(
        f.w.building(port).unwrap().attack_point,
        Some(port_point),
        "приказ бессрочный"
    );
    let after = f.w.resources(0);
    assert_eq!(
        before[sim::economy::RES_IRON as usize] - after[sim::economy::RES_IRON as usize],
        10,
        "железо 10 (unit.script:2160)"
    );
    assert_eq!(
        before[sim::economy::RES_COAL as usize] - after[sim::economy::RES_COAL as usize],
        30,
        "уголь 30 (unit.script:2161)"
    );

    // Порт БЕЗ `commonpor` ствола не имеет и приказа не берёт (:2156).
    let plain = put(&mut f, 0, "eurpor", 20, 45);
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![plain],
        point: v(35, 45),
    }]);
    assert_eq!(f.w.building(plain).unwrap().attack_point, None);
}

/// Порядок гейтов внутри `_unit_BuildingTryAttack`: окно дистанции и выбор
/// ствола считаются ДО паузы ствола. `bAttackPauseOk` (unit.script:8519) лежит
/// в `else`-ветке `bDistanceOk` (:8516-8518), а негодная точка уходит в
/// `if (not bDistanceOk)` (:8510-8514) с `res := 2` ⇒ `RemoveOrder`
/// (:8574-8577) — то есть снимается ближайшим тактом, даже если ствол ещё
/// остывает после залпа (у башни пауза 400 кадров, :2227).
#[test]
fn a_bad_point_drops_the_order_without_waiting_out_the_barrel_pause() {
    let Some(mut f) = Fix::new() else { return };
    let tower = put(&mut f, 0, "eurtow", 20, 20);
    let tower_point = f.w.building(tower).unwrap().pos() + v(9, 12);
    // Годная точка — залп и пауза ствола.
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: tower_point,
    }]);
    assert!(sim::projectile::alive(&f.w) > 0, "залп по годной точке");
    let paused = f.w.building(tower).unwrap().cooldown;
    assert!(paused > 1, "ствол остывает: пауза {paused} тиков");

    // Не дожидаясь конца паузы, приказываем бить в 5 тайлах — ближе
    // `detectradiusmin` = 550 px = 10.3 тайла.
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: v(25, 20),
    }]);
    assert_eq!(
        f.w.building(tower).unwrap().attack_point,
        None,
        "негодная точка снимается тем же тактом, а не после паузы ствола"
    );
    assert_eq!(
        f.w.building(tower).unwrap().cooldown,
        paused - 1,
        "пауза при этом только тикает: своей паузы у снятия приказа нет"
    );
}
