//! Стройка зданий крестьянами (M4): фундамент, удар молотком, точки
//! строителя, цена с подорожанием, стадии недостроя, соседство ресурсов.
//!
//! Числа — из `docs/spec/build-by-peasants.md` (планка сверки data), ссылки
//! `файл:строка` — на Steam-копию оригинала.

use sim::building::{calc_builder_points, MAX_BUILDER_COUNT};
use sim::class::USAGE_PEASANT;
use sim::construction::{self, building_cost, FOUNDATION_HP, HIT_PERIOD_16};
use sim::economy::{RES_FOOD, RES_GOLD, RES_STONE, RES_WOOD};
use sim::snapshot::{load, save, state_hash};
use sim::{
    BuildingClass, Command, Footprint, Fx, Map, Order, PlaceError, UnitClass, World, NUM_RESOURCES,
    V2,
};

const CLASS_PEASANT: u16 = 0;
const CLASS_SOLDIER: u16 = 1;

/// Крестьянин `peaaus` (unit.script:1191-1201): нам важны usage = 23
/// (`gc_obj_usage_peasant`, dmscript.global:330), скорость и радиус.
fn unit_classes() -> Vec<UnitClass> {
    let mut cs = sim::scenario::m1_classes();
    let mut peasant = cs[0].clone();
    peasant.sid = "peaaus".into();
    peasant.usage = USAGE_PEASANT;
    peasant.weapon = None;
    let mut soldier = cs.remove(0);
    soldier.sid = "pikeman".into();
    vec![peasant, soldier]
}

/// `aushou` (unit.script:2403): hp 4000, buildtime 100, costpercent 104,
/// цена 0/100/100/0/0/0. Маска — `data/objects/buildings/aushou.prop`.
fn house() -> BuildingClass {
    let rows: Vec<String> = [
        "0000110000",
        "0001111000",
        "0011111100",
        "0111111111",
        "0011111110",
        "0001111100",
        "0000000000",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mut c = BuildingClass::simple("aushou", 4000, Footprint::from_mask(&rows));
    c.price = [0, 100, 100, 0, 0, 0];
    c.buildtime = 100;
    // 100 * gc_frames_to_time * gc_buildtime_modifier = 31.25 c = 625 тиков
    c.build_ticks = 625;
    c.cost_percent = 10_400;
    c
}

/// `auscen` (unit.script:2371 + :2377): hp 4000, buildtime 150, costpercent
/// 300, цена 0/700/700/0/0/0. Маска для теста — маленькая (важна цена).
fn town_hall() -> BuildingClass {
    let mut c = BuildingClass::simple("auscen", 4000, Footprint::rect(2, 2));
    c.price = [0, 700, 700, 0, 0, 0];
    c.buildtime = 150;
    c.cost_percent = 30_000;
    c
}

/// `eurmil` (unit.script:2143-2151): hp 20000, buildtime 300, costpercent 200,
/// цена 0/30/150/0/0/0. Это ЭТАЛОННЫЙ ОБЪЕКТ ЗАМЕРА темпа стройки
/// (`docs/spec/observed-timings.md` §4.1.1, §8 п.3): 260 ударов — самый
/// длинный ряд, на котором разница гипотез видна невооружённым глазом.
/// `usage` оставлен нулевым намеренно: настоящая мельница по достройке сеет
/// поле (`field::is_mill` смотрит на `usage`), а здесь мерится ТЕМП, и посев
/// только мешал бы. Маска — квадрат: точки строителя тут не предмет.
fn mill() -> BuildingClass {
    let mut c = BuildingClass::simple("eurmil", 20_000, Footprint::rect(4, 4));
    c.price = [0, 30, 150, 0, 0, 0];
    c.buildtime = 300;
    // 300 * gc_frames_to_time * gc_buildtime_modifier = 93.75 c = 1875 тиков
    c.build_ticks = 1875;
    c.cost_percent = 20_000;
    c
}

const CLASS_HOUSE: u16 = 0;
const CLASS_HALL: u16 = 1;
const CLASS_MILL: u16 = 2;

fn world() -> World {
    let classes = vec![house(), town_hall(), mill()];
    let mut w = World::new(9, Map::open(48, 48), unit_classes()).with_building_classes(classes);
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    w
}

/// Позиция первой точки строителя здания (куда крестьянин и придёт).
fn point_of(w: &World, id: sim::BuildingId, i: usize) -> V2 {
    let b = w.building(id).unwrap();
    b.builder_point(&w.building_classes[b.class as usize], i)
        .unwrap()
}

fn construct(w: &mut World, class: u16, pos: V2, builders: Vec<sim::UnitId>) -> sim::BuildingId {
    let before = w.buildings.len();
    w.step(&[Command::Construct {
        owner: 0,
        class,
        pos,
        builders,
    }]);
    assert!(w.buildings.len() > before || w.buildings.iter().any(|b| b.alive));
    let (i, b) = w
        .buildings
        .iter()
        .enumerate()
        .rev()
        .find(|(_, b)| b.alive)
        .expect("фундамент не создан");
    sim::BuildingId {
        index: i as u32,
        generation: b.generation,
    }
}

// ---- Фундамент и цена ---------------------------------------------------

/// Фундамент создаётся с `hp = 10`, `bbuilt = False`, `buildprogress = 0`,
/// а цена списывается ЦЕЛИКОМ и сразу (player.script:1490-1499).
#[test]
fn foundation_starts_at_ten_hp_and_pays_up_front() {
    let mut w = world();
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
    let b = w.building(id).unwrap();
    assert_eq!(b.hp, FOUNDATION_HP);
    assert!(!b.built);
    // `buildprogress := 0`, но тут же вызывается `_unit_ControlBuildProgress`
    // (player.script:1497-1499), и он поднимает прогресс до hp/maxhp.
    assert_eq!(b.build_progress, Fx::from_num(10) / Fx::from_num(4000));
    assert_eq!(b.build_stage(), 0);
    // 0/100/100/0/0/0 (unit.script:2403)
    assert_eq!(w.resources(0)[RES_WOOD as usize], 9_900);
    assert_eq!(w.resources(0)[RES_STONE as usize], 9_900);
}

/// Не хватает хотя бы одного ресурса — не происходит ВООБЩЕ ничего:
/// ни объекта, ни списания (player.script:1484; проверка — конъюнкция
/// «хватает всего», спека §4.3).
#[test]
fn missing_one_resource_does_nothing() {
    let mut w = world();
    w.set_resources(0, [0, 99, 100, 0, 0, 0]);
    w.step(&[Command::Construct {
        owner: 0,
        class: CLASS_HOUSE,
        pos: Map::tile_center(20, 20),
        builders: Vec::new(),
    }]);
    assert_eq!(w.buildings_alive(), 0);
    assert_eq!(w.resources(0), [0, 99, 100, 0, 0, 0]);
    // ровно 100/100 уже хватает
    w.set_resources(0, [0, 100, 100, 0, 0, 0]);
    w.step(&[Command::Construct {
        owner: 0,
        class: CLASS_HOUSE,
        pos: Map::tile_center(20, 20),
        builders: Vec::new(),
    }]);
    assert_eq!(w.buildings_alive(), 1);
    assert_eq!(w.resources(0), [0; NUM_RESOURCES]);
}

/// Подорожание считается по `counter.all`, который растёт УЖЕ НА ФУНДАМЕНТЕ
/// (unit.script:3844-3847): второй `auscen` (costpercent 300) стоит
/// `floor(700*3) = 2100`, третий — 6300 (спека §10.5).
#[test]
fn price_grows_with_counter_all_counted_on_foundation() {
    let mut w = world();
    w.set_resources(0, [0, 100_000, 100_000, 0, 0, 0]);
    assert_eq!(building_cost(&w, 0, CLASS_HALL)[RES_WOOD as usize], 700);
    let _a = construct(&mut w, CLASS_HALL, Map::tile_center(10, 10), Vec::new());
    // счётчик вырос на НЕДОСТРОЕ
    assert_eq!(building_cost(&w, 0, CLASS_HALL)[RES_WOOD as usize], 2_100);
    assert_eq!(building_cost(&w, 0, CLASS_HALL)[RES_STONE as usize], 2_100);
    let b = construct(&mut w, CLASS_HALL, Map::tile_center(20, 20), Vec::new());
    assert_eq!(building_cost(&w, 0, CLASS_HALL)[RES_WOOD as usize], 6_300);
    assert_eq!(w.resources(0)[RES_WOOD as usize], 100_000 - 700 - 2_100);
    // снос возвращает счётчик, но НЕ ресурсы
    w.demolish_building(b);
    assert_eq!(building_cost(&w, 0, CLASS_HALL)[RES_WOOD as usize], 2_100);
    assert_eq!(w.resources(0)[RES_WOOD as usize], 100_000 - 700 - 2_100);
}

/// Ресурсы за недострой не возвращаются НИКОГДА: парной `Return`-функции к
/// `_unit_ApplyCostByID` (unit.script:5726-5762) в скриптах нет (спека §8.2).
#[test]
fn destroyed_foundation_refunds_nothing() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 24));
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), vec![p]);
    for _ in 0..400 {
        w.step(&[]);
    }
    let hp = w.building(id).unwrap().hp;
    assert!(hp > FOUNDATION_HP, "стройка не пошла: hp = {hp}");
    let before = w.resources(0);
    w.damage_building(id, hp);
    assert!(w.building(id).is_none());
    assert_eq!(w.resources(0), before);
}

// ---- Удар молотком ------------------------------------------------------

/// Прогресс даёт только удар: `deltahp = round(maxhp*23/(20*buildtime))`
/// (onaclanimationreachedconstruct.inc:34), hp после k ударов =
/// `min(maxhp, 10 + k*deltahp)`, до готовности
/// `N = ceil((maxhp-10)/deltahp) = 87` для `aushou` (спека §5.2, §10.2).
#[test]
fn house_needs_87_hits() {
    let mut w = world();
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
    let goal = point_of(&w, id, 0);
    let p = w.spawn(0, CLASS_PEASANT, goal);
    w.step(&[Command::Build {
        units: vec![p],
        target: id,
    }]);
    // Крестьянин уже на точке: этот тик он «встал», удары пойдут дальше.
    assert!(matches!(
        w.unit(p).unwrap().order,
        Order::Build { working: true, .. }
    ));

    let deltahp = 46; // round(4000*23/2000)
    let mut hits = 0u32;
    let mut ticks = 0u32;
    while w.building(id).map(|b| !b.built).unwrap_or(false) {
        w.step(&[]);
        ticks += 1;
        let hp = w.building(id).map(|b| b.hp).unwrap_or(4000);
        let expect = (FOUNDATION_HP + (hits + 1) as i32 * deltahp).min(4000);
        if hp != FOUNDATION_HP + hits as i32 * deltahp {
            assert_eq!(hp, expect, "hp скачет не на deltahp (тик {ticks})");
            hits += 1;
        }
        assert!(ticks < 2000, "здание не достроилось");
    }
    assert_eq!(hits, 87, "N = ceil((4000-10)/46)");
    // n-й удар приходит на тике ceil(137n/16) после начала: 87-й — на 745-м.
    assert_eq!(ticks, (u32::from(HIT_PERIOD_16) * 87).div_ceil(16));
    // 745 тиков = 37.25 c. `objbase.buildtime` (100 → 31.25 c = 625 тиков) НЕ
    // равен реальному времени стройки одним крестьянином: измеренный период
    // удара 0.429 с (observed-timings.md §4.1.1) даёт 37.25 с, на 19 % дольше.
    // Раньше мы подгоняли период под это равенство — оригинал так не делает.
    assert_eq!(ticks, 745);
    assert_eq!(w.building_classes[CLASS_HOUSE as usize].build_ticks, 625);
    assert!(ticks > 625);
    let b = w.building(id).unwrap();
    assert!(b.built && b.hp == 4000 && b.build_progress == Fx::ONE);
}

/// ЭТАЛОН ЗАМЕРА (`docs/spec/observed-timings.md` §8 п.3): один крестьянин
/// строит мельницу `eurmil` (20000 hp, `buildtime_arg` 300) ровно за 260
/// ударов, а время — ровно `260 · P` при `P = HIT_PERIOD_16/16` тика.
///
/// Числа: `deltahp = round(20000·23/(20·300)) = round(76.67) = 77`,
/// `N = ceil((20000−10)/77) = ceil(259.6) = 260` (вывод формулы —
/// `docs/spec/build-by-peasants.md:249-282`). При измеренном периоде 0.429 с
/// (137/16 тика) это 2227 тиков = **111.35 игровой секунды**; при прежнем
/// 115/16 выходило 93.4 с — те самые 16 %, которые поймал замер.
#[test]
fn mill_needs_260_hits_at_measured_period() {
    let mut w = world();
    let bc = mill();
    assert_eq!(bc.hit_hp(), 77, "round(20000*23/6000)");
    assert_eq!(bc.maxhp, 20_000);
    assert_eq!(bc.buildtime, 300);

    let id = construct(&mut w, CLASS_MILL, Map::tile_center(20, 20), Vec::new());
    let goal = point_of(&w, id, 0);
    let p = w.spawn(0, CLASS_PEASANT, goal);
    w.step(&[Command::Build {
        units: vec![p],
        target: id,
    }]);

    let deltahp = 77;
    let mut hits = 0u32;
    let mut ticks = 0u32;
    let mut hit_ticks: Vec<u32> = Vec::new();
    while w.building(id).map(|b| !b.built).unwrap_or(false) {
        w.step(&[]);
        ticks += 1;
        let hp = w.building(id).map(|b| b.hp).unwrap_or(20_000);
        if hp != FOUNDATION_HP + hits as i32 * deltahp {
            hits += 1;
            hit_ticks.push(ticks);
            let expect = (FOUNDATION_HP + hits as i32 * deltahp).min(20_000);
            assert_eq!(hp, expect, "hp скачет не на deltahp (тик {ticks})");
        }
        assert!(ticks < 5000, "мельница не достроилась");
    }
    assert_eq!(hits, 260, "N = ceil((20000-10)/77)");
    // Каждый удар — на тике ceil(P·n): накопитель в шестнадцатых не копит
    // ошибку, поэтому равенство точное на всех 260 ударах, а не в среднем.
    for (n, t) in hit_ticks.iter().enumerate() {
        let want = (u32::from(HIT_PERIOD_16) * (n as u32 + 1)).div_ceil(16);
        assert_eq!(*t, want, "удар {} пришёл не по периоду", n + 1);
    }
    assert_eq!(ticks, 2227); // 111.35 c при 20 Гц
    let b = w.building(id).unwrap();
    assert!(b.built && b.hp == 20_000 && b.build_progress == Fx::ONE);
}

/// Прогресс линеен по числу строителей: два крестьянина дают вдвое больше
/// ударов в секунду (спека §10.3). Потолок задаёт число точек, не формула.
#[test]
fn two_builders_hit_twice_as_often() {
    let one = ticks_to_build(1);
    let two = ticks_to_build(2);
    let three = ticks_to_build(3);
    // 87 ударов на двоих = по 44 и 43 → примерно половина времени
    assert!(
        two * 2 >= one - 20 && two * 2 <= one + 20,
        "one = {one}, two = {two}"
    );
    assert!(
        three * 3 >= one - 30 && three * 3 <= one + 30,
        "one = {one}, three = {three}"
    );
}

/// Сколько тиков строят `n` крестьян, поставленных сразу на свои точки.
fn ticks_to_build(n: usize) -> u32 {
    let mut w = world();
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
    let mut units = Vec::new();
    for i in 0..n {
        units.push(w.spawn(0, CLASS_PEASANT, point_of(&w, id, i)));
    }
    w.step(&[Command::Build { units, target: id }]);
    let mut ticks = 0;
    while w.building(id).map(|b| !b.built).unwrap_or(false) {
        w.step(&[]);
        ticks += 1;
        assert!(ticks < 4000);
    }
    ticks
}

/// Потолок одновременных строителей — ЧИСЛО ТОЧЕК, а не формула
/// (unit.script:9349: свободной точки нет → приказа нет). У футпринта в одну
/// клетку точек две.
#[test]
fn extra_peasants_get_no_order() {
    let mut w = World::new(3, Map::open(32, 32), unit_classes())
        .with_building_classes(vec![BuildingClass::simple("hut", 100, Footprint::single())]);
    w.set_resources(0, [1000; NUM_RESOURCES]);
    let id = construct(&mut w, 0, Map::tile_center(16, 16), Vec::new());
    assert_eq!(w.building_classes[0].builder_points.len(), 2);
    let ps: Vec<_> = (0..3)
        .map(|k| w.spawn(0, CLASS_PEASANT, Map::tile_center(16, 20 + k)))
        .collect();
    w.step(&[Command::Build {
        units: ps.clone(),
        target: id,
    }]);
    let building = ps
        .iter()
        .filter(|p| matches!(w.unit(**p).unwrap().order, Order::Build { .. }))
        .count();
    assert_eq!(building, 2, "третий крестьянин приказа не получает");
    assert_eq!(MAX_BUILDER_COUNT, 30);
}

/// Приказ на стройку получает только крестьянин: `usage` иного вида молча
/// игнорируется (player.script:1164, unit.script:9409).
#[test]
fn only_peasants_are_ordered_to_build() {
    let mut w = world();
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
    let s = w.spawn(0, CLASS_SOLDIER, Map::tile_center(20, 26));
    w.step(&[Command::Build {
        units: vec![s],
        target: id,
    }]);
    assert!(matches!(w.unit(s).unwrap().order, Order::Idle));
}

/// Регион-гейт стройки (`_unit_SameRegion` в `_unit_OrderBuild`,
/// unit.script:9313): крестьянин за стеной точку строителя не берёт (пакет
/// «Долги-Ядро-1»). Стена рельефа поперёк карты делит её на два региона.
#[test]
fn peasant_across_wall_takes_no_builder_point() {
    let mut map = Map::open(48, 48);
    for ty in 0..48 {
        map.set_blocked(24, ty, true); // сплошная стена посередине
    }
    let mut w =
        World::new(9, map, unit_classes()).with_building_classes(vec![house(), town_hall()]);
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    // Дом СЛЕВА от стены, крестьянин — СПРАВА, в другом регионе.
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(10, 24), Vec::new());
    let far = w.spawn(0, CLASS_PEASANT, Map::tile_center(36, 24));
    w.step(&[Command::Build {
        units: vec![far],
        target: id,
    }]);
    assert!(
        matches!(w.unit(far).unwrap().order, Order::Idle),
        "крестьянин за стеной точку строителя не берёт"
    );
}

/// Контроль: в ОДНОМ регионе крестьянин точку строителя получает — гейт не
/// «крестьянин вообще не строит».
#[test]
fn peasant_same_region_takes_builder_point() {
    let mut w = world();
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 26));
    w.step(&[Command::Build {
        units: vec![p],
        target: id,
    }]);
    assert!(
        matches!(w.unit(p).unwrap().order, Order::Build { .. }),
        "в одном регионе крестьянин получает точку строителя"
    );
}

/// Здание готово — крестьянин снимает приказ и остаётся на месте
/// (unit.script:9426-9433). Гибель последнего строителя недострой НЕ
/// откатывает (спека §8.4).
#[test]
fn builder_stops_when_done_and_frozen_site_keeps_hp() {
    let mut w = world();
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
    let p = w.spawn(0, CLASS_PEASANT, point_of(&w, id, 0));
    w.step(&[Command::Build {
        units: vec![p],
        target: id,
    }]);
    for _ in 0..200 {
        w.step(&[]);
    }
    let frozen = w.building(id).unwrap().hp;
    assert!(frozen > FOUNDATION_HP);
    // строителя убили — недострой замирает навсегда
    w.kill(p);
    for _ in 0..500 {
        w.step(&[]);
    }
    assert_eq!(w.building(id).unwrap().hp, frozen);
    assert!(!w.building(id).unwrap().built);

    // а с живым — достраивается и приказ снимается
    let q = w.spawn(0, CLASS_PEASANT, point_of(&w, id, 0));
    w.step(&[Command::Build {
        units: vec![q],
        target: id,
    }]);
    for _ in 0..1200 {
        w.step(&[]);
        if w.building(id).unwrap().built {
            break;
        }
    }
    assert!(w.building(id).unwrap().built);
    w.step(&[]);
    assert!(matches!(w.unit(q).unwrap().order, Order::Idle));
}

// ---- Стадии и храповик прогресса ---------------------------------------

/// `stage = floor(buildprogress*4)` (unit.script:6596); `buildprogress` —
/// храповик и не убывает даже после попадания в недострой
/// (unit.script:6589-6590, спека §10.4).
#[test]
fn stage_follows_progress_and_never_goes_back() {
    let mut w = world();
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
    let bi = id.index as usize;
    for (hp, stage) in [(960, 0), (1040, 1), (2960, 2), (3040, 3)] {
        w.buildings[bi].hp = hp;
        w.buildings[bi].build_progress = Fx::ZERO;
        w.step(&[]);
        let b = w.building(id).unwrap();
        assert_eq!(b.build_stage(), stage, "hp = {hp}");
        assert_eq!(
            b.mesh_stage(&w.building_classes[CLASS_HOUSE as usize]),
            stage + 1
        );
    }
    // 3040/4000 = 0.76 → стадия 3; расстрел до 10 hp стадию не сбрасывает
    w.damage_building(id, 3030);
    w.step(&[]);
    let b = w.building(id).unwrap();
    assert_eq!(b.hp, 10);
    assert_eq!(b.build_stage(), 3);
}

/// У стены стадий всего две: `stage := 1 + stage div 3`
/// (units/building.inc/ontagstates.inc:247-248). Признак стены — `objprop.bwall`
/// (там же), а НЕ usage: у `eurswa` в спеке `usage = 0`, потому что стены
/// присваивают `objprop.usage := gc_obj_usage_weakwall` напрямую
/// (unit.script:2301), мимо `SetObjBuildingBaseSettings`. Обратный случай —
/// башня `eurtow` с `usage = gc_obj_usage_tower = 5` (dmscript.global:312):
/// она НЕ стена и обязана давать все четыре стадии.
#[test]
fn wall_has_two_stages_tower_has_four() {
    let classes = real_building_classes();
    let Some(classes) = classes else { return };
    let by = |sid: &str| {
        classes
            .iter()
            .find(|c| c.sid == sid)
            .unwrap_or_else(|| panic!("нет класса {sid}"))
            .clone()
    };
    let wall = by("eurswa");
    let tower = by("eurtow");
    assert!(wall.is_wall(), "eurswa — стена (objprop.bwall)");
    assert!(!tower.is_wall(), "eurtow — башня, а не стена");
    // `objprop.usage` у стены приходит ПРЯМЫМ присваиванием
    // (`objprop.usage := gc_obj_usage_hardwall`, unit.script:2264-2265), мимо
    // `SetObjBuildingBaseSettings`; экстрактор кладёт его в `extra`, и с
    // пакета `sim.walls-build` classgen отдаёт предпочтение именно ему —
    // иначе стена не опознавалась бы ни цепной смертью, ни блоком постановки.
    assert_eq!(
        wall.usage,
        sim::building::USAGE_HARDWALL,
        "gc_obj_usage_hardwall (dmscript.global:319)"
    );
    assert_eq!(tower.usage, 5, "gc_obj_usage_tower (dmscript.global:312)");

    let mut w = World::new(1, Map::open(24, 24), unit_classes())
        .with_building_classes(vec![wall.clone(), tower.clone()]);
    w.set_resources(0, [100_000; NUM_RESOURCES]);
    let wid = w.place_foundation(0, 0, Map::tile_center(6, 6)).unwrap();
    let tid = w.place_foundation(0, 1, Map::tile_center(16, 16)).unwrap();
    for (stage, wall_mesh) in [(0u8, 1u8), (1, 1), (2, 1), (3, 2)] {
        let p = Fx::from_num(stage) / 4;
        w.buildings[wid.index as usize].build_progress = p;
        w.buildings[tid.index as usize].build_progress = p;
        assert_eq!(w.building(wid).unwrap().build_stage(), stage);
        assert_eq!(w.building(wid).unwrap().mesh_stage(&wall), wall_mesh);
        assert_eq!(w.building(tid).unwrap().mesh_stage(&tower), stage + 1);
    }
}

/// Реальные классы зданий; None — `extracted/buildings.ron` не сгенерирован.
fn real_building_classes() -> Option<Vec<BuildingClass>> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    match sim::classgen::BuildingDb::load(&path) {
        Ok(db) => Some(sim::classgen::build_buildings(&db)),
        Err(_) => {
            eprintln!("extracted/buildings.ron нет — тест пропущен");
            None
        }
    }
}

// ---- Точки строителя на реальных масках ---------------------------------

/// Против реального `extracted/buildings.ron`: числа точек — из спеки §5.4
/// (пересчёт `_unit_CalcBuilderPoints` разведчиком по маскам `.prop`), а
/// ручные точки восьми объектов — из `data/game/var/objcustom.cfg`.
#[test]
fn real_builder_points_match_spec() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    let Ok(db) = sim::classgen::BuildingDb::load(&path) else {
        eprintln!("extracted/buildings.ron нет — тест пропущен");
        return;
    };
    let classes = sim::classgen::build_buildings(&db);
    let count = |sid: &str| {
        classes
            .iter()
            .find(|c| c.sid == sid)
            .unwrap_or_else(|| panic!("нет класса {sid}"))
            .builder_points
            .len()
    };
    // обход контура (спека §5.4)
    for (sid, n) in [
        ("auscen", 23),
        ("aushou", 15),
        ("ausbar", 25),
        ("ausbla", 17),
        ("aussta", 21),
        ("ausaca", 26),
        ("ausart", 22),
        ("austem", 28),
        ("ausdip", 24),
        ("ausba2", 29),
        ("eurmar", 25),
        ("eurmil", 10),
    ] {
        assert_eq!(count(sid), n, "{sid}");
    }
    // ручные из objcustom.cfg
    for sid in ["eurgol", "euriro", "eurcoa"] {
        assert_eq!(count(sid), 5, "{sid}");
    }
    for sid in ["eurtow", "eursto", "russto", "tursto", "rustow"] {
        assert_eq!(count(sid), 8, "{sid}");
    }
    assert!(
        classes
            .iter()
            .all(|c| c.builder_points.len() <= MAX_BUILDER_COUNT),
        "gc_MaxBuilderCount = 30"
    );
    // Реальные статы: deltahp пяти зданий сверки (спека §5.2).
    let hit = |sid: &str| classes.iter().find(|c| c.sid == sid).unwrap().hit_hp();
    assert_eq!(hit("aushou"), 46);
    assert_eq!(hit("eursto"), 115);
    assert_eq!(hit("eurmil"), 77);
    assert_eq!(hit("ausbla"), 21);
    assert_eq!(hit("auscen"), 31);
    // costpercent (unit.script:2371, 2403, 2143-2144, 2206-2207, 2514)
    let cp = |sid: &str| classes.iter().find(|c| c.sid == sid).unwrap().cost_percent;
    assert_eq!(cp("auscen"), 30_000);
    assert_eq!(cp("aushou"), 10_400);
    assert_eq!(cp("eurmil"), 20_000);
    assert_eq!(cp("eursto"), 15_000);
    assert_eq!(cp("ausbla"), 40_000);
}

/// M4-store-resume. Маски четырёх складов (objects/buildings/*.prop:45–51),
/// прерывание до первого удара и повторный Build на каждой стадии.
#[test]
fn stores_resume_on_the_same_foundation_without_paying_twice() {
    let Some(buildings) = real_building_classes() else {
        return;
    };
    for (cid, sid, occupied) in [
        (0, "eursto", 5),
        (4, "russto", 5),
        (10, "tursto", 8),
        (3, "spasto", 11),
    ] {
        let class = sim::classgen::building_index_for(&buildings, cid, sid).unwrap();
        let bc = &buildings[class as usize];
        let mut w = World::new(1, Map::open(64, 64), unit_classes())
            .with_building_classes(buildings.clone());
        w.set_nation(0, cid);
        w.set_resources(0, [10_000; NUM_RESOURCES]);
        let target = construct(&mut w, class, Map::tile_center(20, 20), vec![]);
        let anchor = w.building(target).unwrap().anchor;
        let cells: Vec<_> = bc.footprint.cells_at(anchor).collect();
        assert_eq!(cells.len(), occupied, "{sid}");
        let check_mask = |w: &World| {
            for x in anchor.0 - 4..=anchor.0 + 4 {
                for y in anchor.1 - 3..=anchor.1 + 3 {
                    assert_eq!(
                        w.map.blocked_half(x, y),
                        cells.contains(&(x, y)),
                        "{sid} ({x},{y})"
                    );
                }
            }
        };
        check_mask(&w);
        let worker_pos = if sid == "tursto" {
            w.building(target).unwrap().pos()
        } else {
            Map::tile_center(15, 20)
        };
        assert!(!w.map.blocked_at(worker_pos));
        let p = w.spawn(0, CLASS_PEASANT, worker_pos);
        let paid = w.resources(0);
        let build = Command::Build {
            units: vec![p],
            target,
        };
        w.step(std::slice::from_ref(&build));
        w.step(&[Command::Stop { units: vec![p] }]);
        assert_eq!(w.building(target).unwrap().hp, FOUNDATION_HP);
        for stage in 0..4 {
            let before = w.building(target).unwrap();
            assert_eq!(before.build_stage(), stage, "{sid}");
            let hp = before.hp;
            if stage == 1 {
                w.step(&[Command::Move {
                    units: vec![p],
                    goal: Map::tile_center(15, 20),
                    attack: false,
                    dir: V2::ZERO,
                }]);
                w.step(&[Command::Enqueue {
                    units: vec![p],
                    order: sim::OrderRequest::Build { target },
                }]);
                assert!(matches!(
                    w.unit(p).unwrap().queue.as_slice(),
                    [Order::Build { target: queued, .. }] if *queued == target
                ));
            } else {
                w.step(std::slice::from_ref(&build));
            }
            for _ in 0..2000 {
                w.step(&[]);
                let b = w.building(target).unwrap();
                if b.built || b.build_stage() > stage {
                    break;
                }
            }
            let b = w.building(target).unwrap();
            assert!(b.hp > hp && (b.built || b.build_stage() > stage), "{sid}");
            assert_eq!(w.buildings_alive(), 1);
            assert_eq!(w.resources(0), paid);
            check_mask(&w);
            w.step(&[Command::Stop { units: vec![p] }]);
        }
        assert!(w.building(target).unwrap().built);
        w.set_hp(target.into(), bc.maxhp - 20);
        w.step(&[Command::Repair {
            units: vec![p],
            target,
        }]);
        for _ in 0..200 {
            w.step(&[]);
            if w.building(target).unwrap().hp == bc.maxhp {
                break;
            }
        }
        assert_eq!(w.building(target).unwrap().hp, bc.maxhp);
        assert_eq!(w.resources(0), paid);
        check_mask(&w);
    }
}

/// Алгоритм контура сам по себе (без данных Steam-копии).
#[test]
fn contour_of_rect_is_half_its_perimeter() {
    // 4×4: контур 16 клеток → 8 точек
    assert_eq!(calc_builder_points(&Footprint::rect(4, 4)).len(), 8);
    // 6×2: контур 16 → 8
    assert_eq!(calc_builder_points(&Footprint::rect(6, 2)).len(), 8);
}

// ---- Соседство ресурсов и зачистка деревьев -----------------------------

/// Дерево постройке НЕ мешает (ветка `if (not nearBuild)` мертва из-за
/// `if True or …`, misc.script:4658-4661), а камень ближе `envRad+0.45 = 0.95`
/// и еда ближе `envRad+0.5 = 1.0` — мешают (misc.script:5002-5037).
#[test]
fn stone_and_food_block_placement_wood_does_not() {
    let mut w = world();
    let c = Map::tile_center(20, 20);
    w.spawn_resource_node(RES_WOOD, c, 100);
    assert_eq!(w.check_place_for_test(CLASS_HALL, c), Ok(()));
    let stone = w.spawn_resource_node(RES_STONE, c, 100);
    assert_eq!(
        w.check_place_for_test(CLASS_HALL, c),
        Err(PlaceError::ResourceInWay)
    );
    w.remove_node(stone);
    // Еда: порог 1.0 по КАЖДОЙ оси и от КАЖДОЙ ячейки футпринта. Ближняя
    // ячейка rect(2,2) — центр (20.75, 20.75), поэтому 0.9 от неё блокирует,
    // а ровно 1.0 уже нет («строго меньше», misc.script:5031).
    let near = w.spawn_resource_node(RES_FOOD, V2::new(ratio(2165, 100), ratio(2075, 100)), 100);
    assert_eq!(
        w.check_place_for_test(CLASS_HALL, c),
        Err(PlaceError::ResourceInWay)
    );
    w.remove_node(near);
    w.spawn_resource_node(RES_FOOD, V2::new(ratio(2175, 100), ratio(2075, 100)), 100);
    assert_eq!(w.check_place_for_test(CLASS_HALL, c), Ok(()));
}

fn ratio(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// Деревья под футпринтом сносятся при закладке (player.script:1511-1554),
/// камень — нет (фильтр по типу с `continue`, player.script:1543-1544).
///
/// Камень поставлен так, чтобы фильтр был ЕДИНСТВЕННОЙ причиной его выживания:
/// у `rect(2,2)` ширина чётная, поэтому ячейки закладки на полтайла правее
/// ячеек валидации (player.script:1519 против misc.script:4956). Камень в 0.45
/// правее ячейки ЗАКЛАДКИ `(ax+1, az)` лежит ровно в 0.95 от ближайшей
/// ВАЛИДИРУЕМОЙ ячейки — место проходит (0.95 не меньше 0.95, misc.script:5029),
/// — и при этом внутри коробки 0.75 зачистки (player.script:1549). Убери
/// фильтр типа — тест покраснеет.
#[test]
fn foundation_clears_trees_only() {
    let mut w = world();
    let c = Map::tile_center(20, 20);
    let tree = w.spawn_resource_node(RES_WOOD, c, 100);
    let far = w.spawn_resource_node(RES_WOOD, Map::tile_center(30, 30), 100);
    let (ax, az) = sim::building::half_cell_of(c);
    let stone = w.spawn_resource_node(
        RES_STONE,
        sim::building::half_cell_center(ax + 1, az) + V2::new(ratio(45, 100), Fx::ZERO),
        100,
    );
    assert_eq!(
        w.check_place_for_test(CLASS_HALL, c),
        Ok(()),
        "камень в 0.95 от валидируемой ячейки месту не мешает"
    );
    construct(&mut w, CLASS_HALL, c, Vec::new());
    assert!(w.node(tree).is_none(), "дерево под фундаментом не снесено");
    assert!(
        w.node(stone).is_some(),
        "камень под фундаментом обязан выжить (player.script:1543)"
    );
    assert!(w.node(far).is_some());
}

/// Шахта (`usage = gc_obj_usage_mine`) ставится вплотную к ЖИЛЕ: проверка
/// зовётся с `colRad = 0`, `envRad = 0`, `mineRad = -1`
/// (gui/menu.inc/onmousedown.inc:240), а зачистка окружения не делается
/// (player.script:1502).
///
/// Но от камня и еды шахта НЕ освобождена: `renvminerad = MaxFloat(0, -1) = 0`,
/// и `if (tries=1) and (renvminerad>=0)` истинно (misc.script:4662, :5002) —
/// проход выполняется, камень даёт `0+0.45`, еда `0+0.5`
/// (misc.script:5017-5018), и только руду отсекает `dist>=0` (:5029).
#[test]
fn mine_is_freed_from_ore_check_only() {
    let mut w = World::new(5, Map::open(32, 32), unit_classes()).with_building_classes(vec![{
        let mut c = BuildingClass::simple("eurgol", 2500, Footprint::single());
        c.usage = sim::building::USAGE_MINE;
        c.clearance = 0;
        c
    }]);
    w.set_resources(0, [1000; NUM_RESOURCES]);
    let c = Map::tile_center(16, 16);
    let vein = w.spawn_resource_node(RES_GOLD, c, 100);
    let tree = w.spawn_resource_node(RES_WOOD, c, 100);
    assert_eq!(w.check_place_for_test(0, c), Ok(()));

    // Камень в 0.4 от ЯЧЕЙКИ футпринта (порог 0.45) — место запрещено.
    let (hx, hz) = sim::building::half_cell_of(c);
    let cell = sim::building::half_cell_center(hx, hz);
    let stone = w.spawn_resource_node(RES_STONE, cell + V2::new(ratio(4, 10), Fx::ZERO), 100);
    assert_eq!(
        w.check_place_for_test(0, c),
        Err(PlaceError::ResourceInWay),
        "шахта от камня не освобождена"
    );
    w.remove_node(stone);
    // ровно 0.45 — «строго меньше» уже не срабатывает
    w.spawn_resource_node(RES_STONE, cell + V2::new(ratio(45, 100), Fx::ZERO), 100);
    assert_eq!(w.check_place_for_test(0, c), Ok(()));

    construct(&mut w, 0, c, Vec::new());
    assert!(w.node(vein).is_some(), "жила остаётся под шахтой");
    assert!(w.node(tree).is_some(), "у шахты зачистки нет");
}

/// Правило соседства ресурсов — ЧИСТО ПО-ОСЕВОЕ, круга нет: список берётся с
/// `bcheckdist = False` (misc.script:5004), а без него
/// `_misc_MakeListEnvironmentInRadius` фильтра по расстоянию не делает
/// (misc.script:2719) — коробка ячеек ресурсной решётки шире квадрата
/// `2*dist` при любом нашем dist.
///
/// Контрпример судьи: жила с проекциями (3.2, 1.5) от ячейки футпринта.
/// Евклид 3.534 > mineRad = 3.24, но обе проекции меньше 3.24, а угол
/// `min(25.1°, 64.9°) = 25.1° <= 44°` — поблажки нет, место запрещено.
#[test]
fn resource_rule_is_per_axis_not_euclidean() {
    let mut w = World::new(7, Map::open(48, 48), unit_classes())
        .with_building_classes(vec![BuildingClass::simple("hut", 100, Footprint::single())]);
    w.set_resources(0, [1000; NUM_RESOURCES]);
    // Футпринт в одну клетку: единственная ячейка = центр якорной клетки.
    let pos = Map::tile_center(20, 20);
    let cell = sim::building::half_cell_center(
        sim::building::half_cell_of(pos).0,
        sim::building::half_cell_of(pos).1,
    );
    let ore = cell + V2::new(ratio(320, 100), ratio(150, 100));
    let d = ore - cell;
    assert!(
        d.len() > ratio(324, 100),
        "евклид обязан быть БОЛЬШЕ mineRad, иначе тест не о том"
    );
    let id = w.spawn_resource_node(RES_GOLD, ore, 100);
    assert_eq!(
        w.check_place_for_test(0, pos),
        Err(PlaceError::ResourceInWay)
    );
    w.remove_node(id);
    // За квадратом 3.24 по одной оси — уже можно.
    w.spawn_resource_node(
        RES_GOLD,
        cell + V2::new(ratio(324, 100), ratio(150, 100)),
        100,
    );
    assert_eq!(w.check_place_for_test(0, pos), Ok(()));
}

/// Зачистка деревьев идёт раскладкой ЗАКЛАДКИ (player.script:1516-1519), а не
/// коллизионной: при ЧЁТНОЙ ширине маски она на полтайла правее. У `aushou`
/// ширина 10, значит дерево у левого края футпринта остаётся, а за правым —
/// сносится.
#[test]
fn tree_clearing_uses_construct_layout() {
    // Маска 2×1: коллизионные ячейки якорь+(-1,0) и якорь+(0,0), ячейки
    // закладки — якорь+(0,0) и якорь+(1,0). Порог зачистки 0.75 по оси
    // накрывает соседнюю клетку (0.5), но не через одну (1.0), поэтому
    // полутайловый сдвиг виден ровно на клетках якорь±2.
    let mut w = World::new(4, Map::open(48, 48), unit_classes()).with_building_classes(vec![{
        let mut c = BuildingClass::simple("hut2x1", 100, Footprint::rect(2, 1));
        c.clearance = 0;
        c
    }]);
    w.set_resources(0, [1000; NUM_RESOURCES]);
    let pos = Map::tile_center(20, 20);
    let (ax, az) = sim::building::half_cell_of(pos);
    let at = |dx: i32| sim::building::half_cell_center(ax + dx, az);
    let keep = w.spawn_resource_node(RES_WOOD, at(-2), 100);
    let cut = w.spawn_resource_node(RES_WOOD, at(2), 100);
    let inside = w.spawn_resource_node(RES_WOOD, at(0), 100);
    construct(&mut w, 0, pos, Vec::new());
    assert!(
        w.node(keep).is_some(),
        "слева от чётной маски оригинал не сносит (player.script:1518)"
    );
    assert!(w.node(cut).is_none(), "справа — сносит");
    assert!(w.node(inside).is_none(), "под маской — сносит");
}

/// Раскладка ячейки маски существует в оригинале В ДВУХ ВАРИАНТАХ, и оба у
/// нас воспроизведены буквально (см. шапку `sim::building`):
///
/// * валидация места — `testX := x + (j-w/2)/2` при чётной ширине
///   (misc.script:4953-4956), та же формула в `_unit_SetTerrainCollision`
///   (unit.script:12248-12256);
/// * закладка фундамента — `testX := px + (j+1-w/2)/2`
///   (player.script:1516-1519), на ПОЛТАЙЛА правее.
///
/// По строкам расхождения нет: `(i-h/2)/2` в обоих (player.script:1525 =
/// misc.script:4962). При НЕЧЁТНОЙ ширине формулы совпадают целиком.
#[test]
fn mask_layout_matches_both_original_formulas() {
    let anchor = (10, 10);
    let even = Footprint::rect(2, 2);
    assert_eq!(
        even.cells_at(anchor).collect::<Vec<_>>(),
        vec![(9, 9), (10, 9), (9, 10), (10, 10)],
        "валидация: (j - w/2), misc.script:4956"
    );
    assert_eq!(
        even.cells_at_construct(anchor).collect::<Vec<_>>(),
        vec![(10, 9), (11, 9), (10, 10), (11, 10)],
        "закладка: (j + 1 - w/2), player.script:1519 — на полтайла правее"
    );
    let odd = Footprint::rect(3, 3);
    assert_eq!(
        odd.cells_at(anchor).collect::<Vec<_>>(),
        odd.cells_at_construct(anchor).collect::<Vec<_>>(),
        "нечётная ширина: обе формулы — (j-(w-1)/2)"
    );
}

// ---- Лес под футпринтом (спека wood-stone-gathering.md §3.9-3.10) --------

/// Мир с одноклеточным зданием: единственная ячейка футпринта — центр якорной
/// полуклетки, поэтому пороги видны «в чистом виде», без вклада соседних ячеек.
fn one_cell_world(usage: i64) -> World {
    let mut w = World::new(12, Map::open(48, 48), unit_classes()).with_building_classes(vec![{
        let mut c = BuildingClass::simple("hut", 100, Footprint::single());
        c.usage = usage;
        if usage == sim::building::USAGE_MINE {
            c.clearance = 0;
        }
        c
    }]);
    w.set_resources(0, [1000; NUM_RESOURCES]);
    w
}

/// Центр якорной полуклетки — точка отсчёта всех порогов
/// (`testX := Floor(2*testX)/2+0.25`, misc.script:5000-5001).
fn anchor_cell(pos: V2) -> V2 {
    let (hx, hz) = sim::building::half_cell_of(pos);
    sim::building::half_cell_center(hx, hz)
}

#[test]
fn tower_site_checks_resources_at_the_edge_of_the_mask() {
    let mask = Footprint::rect(2, 2);
    let anchor = (40, 40);
    let corner = sim::building::half_cell_center(39, 39);
    // Только крайняя клетка в пределах порога (misc.script:5017–5029,
    // dmscript.global:45). На одну сотую дальше место уже свободно.
    for (kind, limit) in [(RES_STONE, 95), (RES_FOOD, 100), (RES_GOLD, 324)] {
        let mut w = World::new(9, Map::open(48, 48), unit_classes());
        let pos = |d| corner - V2::new(ratio(d, 100), Fx::ZERO);
        let id = w.spawn_resource_node(kind, pos(limit - 1), 100);
        w.step(&[]);
        let restored = load(&save(&w).unwrap()).unwrap();
        for world in [&w, &restored] {
            assert_eq!(
                world.check_tower_site(&mask, anchor),
                Err(PlaceError::ResourceInWay),
                "kind={kind}"
            );
        }
        w.remove_node(id);
        w.spawn_resource_node(kind, pos(limit), 100);
        assert_eq!(w.check_tower_site(&mask, anchor), Ok(()));
    }
}

#[test]
fn tower_site_is_read_only_and_checks_terrain_before_resources_and_units() {
    let mut w = World::new(9, Map::open(48, 48), unit_classes());
    let mask = Footprint::rect(2, 2);
    let anchor = (40, 40);
    let center = sim::building::half_cell_center(40, 40);
    assert_eq!(w.check_tower_site(&mask, (0, 0)), Err(PlaceError::OutOfMap));
    w.spawn_resource_node(RES_WOOD, center, 100);
    let before = state_hash(&w);
    assert_eq!(w.check_tower_site(&mask, anchor), Ok(()));
    assert_eq!(state_hash(&w), before);
    w.spawn(0, CLASS_PEASANT, center);
    assert_eq!(w.check_tower_site(&mask, anchor), Err(PlaceError::Blocked));
    w.spawn_resource_node(RES_STONE, center, 100);
    assert_eq!(
        w.check_tower_site(&mask, anchor),
        Err(PlaceError::ResourceInWay)
    );
}

/// §8 п. 1 спеки `wood-stone-gathering.md`: **лес не мешает строить никогда**
/// (ветка `if (not nearBuild)` мертва — `nearBuild` взводится безусловным
/// `if True or …`, misc.script:4658-4661), а под футпринтом деревья
/// УНИЧТОЖАЮТСЯ при закладке: ни пня, ни дерева игроку
/// (player.script:1538-1550; ресурс не начисляется — начисление живёт только в
/// сдаче ноши, unit.script:9715-9747).
#[test]
fn forest_never_blocks_placement_and_dies_at_foundation() {
    // Казарма-заглушка: маска 3×2 полутайла = ШЕСТЬ занятых ячеек. Ширина
    // НЕЧЁТНАЯ намеренно — тогда раскладка валидации (misc.script:4956) и
    // раскладка закладки (player.script:1517) совпадают, и все шесть деревьев
    // лежат под футпринтом в обеих формулах.
    let mut w = World::new(11, Map::open(48, 48), unit_classes()).with_building_classes(vec![
        BuildingClass::simple("aubar", 2000, Footprint::rect(3, 2)),
    ]);
    w.set_resources(0, [1000; NUM_RESOURCES]);
    let pos = Map::tile_center(20, 20);
    let anchor = sim::building::half_cell_of(pos);
    let cells: Vec<(i32, i32)> = w.building_classes[0].footprint.cells_at(anchor).collect();
    assert_eq!(cells.len(), 6, "футпринт обязан накрывать шесть полуклеток");
    let trees: Vec<sim::NodeId> = cells
        .iter()
        .map(|(hx, hz)| {
            w.spawn_resource_node(RES_WOOD, sim::building::half_cell_center(*hx, *hz), 100)
        })
        .collect();
    // Один из шести — ПЕНЬ (`hp = 0` → env/env.inc/ontagstates.inc:50-78). Он
    // всё ещё дерево (`pinestump` содержит `pine`, initial.inc:57) и сносится
    // на общих основаниях (player.script:1543).
    w.nodes[trees[0].index as usize].stump = true;
    let outside = w.spawn_resource_node(RES_WOOD, Map::tile_center(30, 30), 100);

    assert_eq!(
        w.check_place_for_test(0, pos),
        Ok(()),
        "лес обязан пропускать место (misc.script:4658-4661)"
    );
    let wood_before = w.resources(0)[RES_WOOD as usize];
    let id = construct(&mut w, 0, pos, Vec::new());
    assert!(w.building(id).is_some(), "фундамент не заложен");
    for (k, t) in trees.iter().enumerate() {
        assert!(w.node(*t).is_none(), "дерево {k} под футпринтом уцелело");
    }
    assert!(w.node(outside).is_some(), "дерево вне футпринта не трогаем");
    assert_eq!(
        w.nodes_alive(),
        1,
        "уничтожение под фундаментом не оставляет ни пня, ни обломка"
    );
    assert_eq!(
        w.resources(0)[RES_WOOD as usize],
        wood_before,
        "за снесённые деревья дерева НЕ дают (player.script:1550 — просто destroy)"
    );
}

/// Продолжение §8 п. 1: снос дерева под фундаментом идёт через УНИЧТОЖЕНИЕ
/// объекта, а значит через `env/env.inc/ondestroy.inc:12-56` — лесоруб,
/// нацеленный на это дерево, освобождается и берёт соседнее (приказ несёт
/// точку, а не цель, unit.script:5546 + miscext.script:289-304).
#[test]
fn foundation_frees_the_lumberjack_of_the_doomed_tree() {
    let mut w = World::new(13, Map::open(48, 48), unit_classes()).with_building_classes(vec![
        BuildingClass::simple("aubar", 2000, Footprint::rect(3, 2)),
    ]);
    w.set_resources(0, [1000; NUM_RESOURCES]);
    let pos = Map::tile_center(20, 20);
    let doomed = w.spawn_resource_node(RES_WOOD, pos, 1000);
    // Соседнее дерево — в радиусе поиска 6 тайлов от ТОЧКИ ПРИКАЗА и вне
    // футпринта (dmscript.global:662).
    let neighbour = w.spawn_resource_node(RES_WOOD, Map::tile_center(24, 20), 1000);
    // Крестьянин далеко: пока он идёт, место ещё свободно от тел
    // (`tries = 2`, misc.script:5039-5057), и фундамент ложится.
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(14, 20));
    w.step(&[Command::Gather {
        units: vec![p],
        node: doomed,
    }]);
    construct(&mut w, 0, pos, Vec::new());
    assert!(w.node(doomed).is_none(), "дерево под фундаментом уцелело");
    w.step(&[]);
    match w.unit(p).unwrap().order {
        Order::Gather { node, .. } => assert_eq!(node, neighbour, "лесоруб не перецелился"),
        other => panic!("приказ обязан выжить, получено {other:?}"),
    }
}

/// Камень: порог `envRad + 0.45 = 0.95` тайла по КАЖДОЙ оси
/// (misc.script:5017), сравнение строгое (`distx < dist`, :5029).
#[test]
fn stone_blocks_within_095_by_each_axis() {
    let mut w = one_cell_world(0);
    let pos = Map::tile_center(20, 20);
    let cell = anchor_cell(pos);
    let stone = |w: &mut World, dx: Fx, dy: Fx| {
        w.spawn_resource_node(RES_STONE, cell + V2::new(dx, dy), 100)
    };

    let id = stone(&mut w, ratio(94, 100), Fx::ZERO);
    assert_eq!(
        w.check_place_for_test(0, pos),
        Err(PlaceError::ResourceInWay),
        "0.94 по оси — ближе порога 0.95"
    );
    w.remove_node(id);
    let id = stone(&mut w, ratio(95, 100), Fx::ZERO);
    assert_eq!(
        w.check_place_for_test(0, pos),
        Ok(()),
        "ровно 0.95 — строгое `<` уже не срабатывает"
    );
    w.remove_node(id);
    // Правило по КАЖДОЙ оси: отказ только когда ОБЕ проекции меньше порога.
    let id = stone(&mut w, ratio(94, 100), ratio(94, 100));
    assert_eq!(
        w.check_place_for_test(0, pos),
        Err(PlaceError::ResourceInWay)
    );
    w.remove_node(id);
    stone(&mut w, ratio(94, 100), ratio(95, 100));
    assert_eq!(
        w.check_place_for_test(0, pos),
        Ok(()),
        "хватает одной оси не ближе порога"
    );
}

/// Поле: порог `envRad + 0.5` — 1.0 тайла обычному зданию и 0.5 шахте
/// (misc.script:5018 при `envRad` 0.5 / 0, gui/menu.inc/onmousedown.inc:240,247).
/// Камень шахте мешает с 0.45 (см. также `mine_is_freed_from_ore_check_only`).
#[test]
fn field_threshold_is_one_tile_and_half_that_for_a_mine() {
    let mut w = one_cell_world(0);
    let pos = Map::tile_center(20, 20);
    let cell = anchor_cell(pos);
    let id = w.spawn_resource_node(RES_FOOD, cell + V2::new(ratio(99, 100), Fx::ZERO), 100);
    assert_eq!(
        w.check_place_for_test(0, pos),
        Err(PlaceError::ResourceInWay)
    );
    w.remove_node(id);
    w.spawn_resource_node(RES_FOOD, cell + V2::new(Fx::ONE, Fx::ZERO), 100);
    assert_eq!(w.check_place_for_test(0, pos), Ok(()));

    let mut w = one_cell_world(sim::building::USAGE_MINE);
    let cell = anchor_cell(pos);
    let id = w.spawn_resource_node(RES_FOOD, cell + V2::new(ratio(49, 100), Fx::ZERO), 100);
    assert_eq!(
        w.check_place_for_test(0, pos),
        Err(PlaceError::ResourceInWay),
        "шахта от поля не освобождена: envRad = 0 даёт порог 0.5"
    );
    w.remove_node(id);
    w.spawn_resource_node(RES_FOOD, cell + V2::new(Fx::ONE / 2, Fx::ZERO), 100);
    assert_eq!(w.check_place_for_test(0, pos), Ok(()));
    // Камень шахте: 0.44 мешает, 0.45 уже нет (misc.script:5017 при envRad = 0).
    let id = w.spawn_resource_node(RES_STONE, cell + V2::new(ratio(44, 100), Fx::ZERO), 100);
    assert_eq!(
        w.check_place_for_test(0, pos),
        Err(PlaceError::ResourceInWay)
    );
    w.remove_node(id);
    w.spawn_resource_node(RES_STONE, cell + V2::new(ratio(45, 100), Fx::ZERO), 100);
    assert_eq!(w.check_place_for_test(0, pos), Ok(()));
}

/// Залежь: порог `mineRad = gc_path_minemincoldist = 3.24` (dmscript.global:45)
/// плюс диагональная поблажка — при `angle > 44°` к ОБЕИМ осям к каждой
/// проекции прибавляется 1.5 (misc.script:5023-5028). На 45° это освобождает
/// угол: 3.0 + 1.5 = 4.5 > 3.24.
#[test]
fn ore_diagonal_bonus_frees_the_corner() {
    let mut w = one_cell_world(0);
    let pos = Map::tile_center(24, 24);
    let cell = anchor_cell(pos);
    let id = w.spawn_resource_node(RES_GOLD, cell + V2::new(ratio(3, 1), ratio(3, 1)), 100);
    assert_eq!(
        w.check_place_for_test(0, pos),
        Ok(()),
        "45°: обе проекции 3.0 < 3.24, но поблажка +1.5 снимает отказ"
    );
    w.remove_node(id);
    // Пин величины поблажки снизу: 2.3 + 1.5 = 3.8 > 3.24 — можно, а надбавка
    // хоть сколько-нибудь меньше 0.94 (например 0.5) дала бы 2.8 < 3.24, то
    // есть отказ. Вместе с точкой 3.0 сверху это зажимает +1.5 с двух сторон.
    let id = w.spawn_resource_node(RES_GOLD, cell + V2::new(ratio(23, 10), ratio(23, 10)), 100);
    assert_eq!(
        w.check_place_for_test(0, pos),
        Ok(()),
        "45°: 2.3 + 1.5 = 3.8 — поблажка обязана быть именно +1.5, а не меньше"
    );
    w.remove_node(id);
    // 42° (2.7/3.0) — вне окна (44°, 46°), поблажки нет.
    w.spawn_resource_node(RES_GOLD, cell + V2::new(ratio(3, 1), ratio(27, 10)), 100);
    assert_eq!(
        w.check_place_for_test(0, pos),
        Err(PlaceError::ResourceInWay),
        "42° — поблажки нет, обе проекции меньше 3.24"
    );
}

/// До первого тика после загрузки решётка пуста и превью видит даже руду
/// в 220 тайлах от ратуши. Решение должно совпасть с обходом по решётке.
#[test]
fn ore_far_from_town_hall_is_harmless_after_snapshot() {
    let mut w = World::new(42, Map::open(256, 256), unit_classes())
        .with_building_classes(vec![town_hall()]);
    w.set_resources(0, [10_000; NUM_RESOURCES]);
    let ore = Map::tile_center(140, 31);
    let site = Map::tile_center(140, 251);
    w.spawn_resource_node(RES_GOLD, ore, 100);
    w.rebuild_node_grid();
    let restored: World = load(&save(&w).unwrap()).unwrap();
    for world in [&w, &restored] {
        assert_eq!(world.can_place_building(0, 0, site), Ok(()));
        assert_eq!(
            world.can_place_building(0, 0, ore),
            Err(PlaceError::ResourceInWay)
        );
    }
}

// ---- Состояние ----------------------------------------------------------

/// Всё новое состояние — в снапшоте и state-hash.
#[test]
fn build_state_is_in_snapshot_and_hash() {
    let mut w = world();
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
    let p = w.spawn(0, CLASS_PEASANT, point_of(&w, id, 0));
    w.step(&[Command::Build {
        units: vec![p],
        target: id,
    }]);
    for _ in 0..40 {
        w.step(&[]);
    }
    let h = state_hash(&w);
    let back: World = load(&save(&w).unwrap()).unwrap();
    assert_eq!(state_hash(&back), h);
    assert_eq!(back, w);

    // прогресс меняет хеш
    let mut other = w.clone();
    other.buildings[id.index as usize].build_progress += Fx::ONE / 8;
    assert_ne!(state_hash(&other), h);
    // кулдаун удара — тоже часть состояния
    let mut third = w.clone();
    if let Order::Build { cooldown, .. } = &mut third.units[p.index as usize].order {
        *cooldown += 1;
    }
    assert_ne!(state_hash(&third), h);
    assert_eq!(HIT_PERIOD_16, 137);
}

/// Один и тот же поток команд даёт один и тот же хеш (детерминизм фазы).
#[test]
fn construction_is_deterministic() {
    let run = || {
        let mut w = world();
        let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
        let ps: Vec<_> = (0..4)
            .map(|k| w.spawn(0, CLASS_PEASANT, Map::tile_center(24 + k, 24)))
            .collect();
        w.step(&[Command::Build {
            units: ps,
            target: id,
        }]);
        for _ in 0..300 {
            w.step(&[]);
        }
        state_hash(&w)
    };
    assert_eq!(run(), run());
}

/// Публичная проверка места для превью клиента.
#[test]
fn can_construct_reports_price_and_site() {
    let mut w = world();
    w.set_resources(0, [0, 50, 50, 0, 0, 0]);
    assert_eq!(
        construction::can_construct(&w, 0, CLASS_HOUSE, Map::tile_center(20, 20)),
        Err(PlaceError::NoResources)
    );
    assert_eq!(
        construction::can_construct(&w, 0, 99, Map::tile_center(20, 20)),
        Err(PlaceError::BadClass)
    );
}

/// Обёртка: `World::check_site` — внутренний метод, тестам нужен вердикт
/// места без учёта цены.
trait CheckSite {
    fn check_place_for_test(&self, class: u16, pos: V2) -> Result<(), PlaceError>;
}
impl CheckSite for World {
    fn check_place_for_test(&self, class: u16, pos: V2) -> Result<(), PlaceError> {
        match self.can_place_building(0, class, pos) {
            Err(PlaceError::NoResources) => Ok(()),
            other => other,
        }
    }
}

// ---- Точка строителя в непроходимой клетке (баг владельца 2026-08-29) ----

/// Все выделенные крестьяне обязаны начать стройку с ПЕРВОГО приказа, даже
/// если их точка строителя лежит в непроходимой клетке.
///
/// Так бывает штатно: сдвиг точки наружу на `gc_BuilderShift = 0.5`
/// (unit.script:9042-9057) делается без повторной проверки коллизии, и у 134
/// из 263 классов игры хотя бы одна точка после сдвига оказывается внутри
/// собственного футпринта; на живой карте туда же попадают крутой склон и
/// соседняя застройка. Оригиналу это не мешает — он начинает бить по «движение
/// кончилось» (`gc_statetag_move_idle`, `_unit_TryBuild`, unit.script:9476-9479),
/// у нас цель проецируется на ближайшую свободную клетку
/// ([`sim::Map::nearest_free`]).
///
/// До правки такой крестьянин упирался в контур, скользил вдоль него и
/// дёргался туда-сюда до конца партии, а стройка шла силами уцелевших.
#[test]
fn builders_with_blocked_points_still_build_from_the_first_order() {
    let mut w = world();
    let pos = Map::tile_center(20, 20);
    let id = construct(&mut w, CLASS_MILL, pos, Vec::new());
    let n = w.building_classes[CLASS_MILL as usize].builder_points.len();
    assert!(n >= 4);
    // Делаем непроходимыми клетки ПОЛОВИНЫ точек строителя — так выглядит
    // склон или соседнее здание, накрывшее подход.
    let mut blocked = 0;
    for i in (0..n).step_by(2) {
        let p = point_of(&w, id, i);
        let (hx, hz) = sim::map::half_cell_of(p);
        w.map.set_tag_both(hx, hz, sim::map::TAG_TERRAIN);
        blocked += 1;
    }
    assert!(blocked >= 2);
    let ps: Vec<_> = (0..n)
        .map(|k| {
            w.spawn(
                0,
                CLASS_PEASANT,
                Map::tile_center(14 + (k as i32 % 4), 26 + (k as i32) / 4),
            )
        })
        .collect();
    w.step(&[Command::Build {
        units: ps.clone(),
        target: id,
    }]);
    let ordered = ps
        .iter()
        .filter(|p| matches!(w.unit(**p).unwrap().order, Order::Build { .. }))
        .count();
    assert_eq!(ordered, n, "точку строителя обязан получить каждый");
    for _ in 0..400 {
        w.step(&[]);
    }
    for (k, p) in ps.iter().enumerate() {
        let u = w.unit(*p).unwrap();
        assert!(
            matches!(u.order, Order::Build { working: true, .. }),
            "крестьянин {k} не начал бить: {:?} pos={:?}",
            u.order,
            u.pos
        );
        assert!(
            !w.map.blocked_at(u.pos),
            "крестьянин {k} стои́т в непроходимой клетке"
        );
    }
}

/// Тот же случай глазами «дребезга»: позиции строителей обязаны
/// СТАБИЛИЗИРОВАТЬСЯ. Юнит, колеблющийся между двумя клетками, ломает и
/// картинку, и state-hash (тот перестаёт сходиться к неподвижному миру).
#[test]
fn builders_stop_moving_once_they_reach_their_points() {
    let mut w = world();
    let pos = Map::tile_center(20, 20);
    let id = construct(&mut w, CLASS_MILL, pos, Vec::new());
    let n = w.building_classes[CLASS_MILL as usize].builder_points.len();
    for i in 0..n {
        let p = point_of(&w, id, i);
        let (hx, hz) = sim::map::half_cell_of(p);
        w.map.set_tag_both(hx, hz, sim::map::TAG_TERRAIN);
    }
    let ps: Vec<_> = (0..4)
        .map(|k| w.spawn(0, CLASS_PEASANT, Map::tile_center(14, 26 + k)))
        .collect();
    w.step(&[Command::Build {
        units: ps.clone(),
        target: id,
    }]);
    for _ in 0..400 {
        w.step(&[]);
    }
    for (k, p) in ps.iter().enumerate() {
        assert!(
            matches!(
                w.unit(*p).unwrap().order,
                Order::Build { working: true, .. }
            ),
            "крестьянин {k} не начал бить, хотя все точки перекрыты"
        );
    }
    let settled: Vec<V2> = ps.iter().map(|p| w.unit(*p).unwrap().pos).collect();
    for _ in 0..60 {
        w.step(&[]);
        for (k, p) in ps.iter().enumerate() {
            assert_eq!(
                w.unit(*p).unwrap().pos,
                settled[k],
                "крестьянин {k} дребезжит"
            );
        }
    }
}

// ---- Очередь приказов на постройку (баг владельца 6) ---------------------
//
// Обработчик ПКМ оригинала гейтит Shift-ом не только движение: те же
// `(not GetGUIShiftStateShift)` стоят у стройки и ремонта
// (`_player_OrderUnitsToBuild(gSelectedObjects, goHnd,
// (not GetGUIShiftStateShift), (TObj(pobj).bbuilt), true)`,
// onmousedown.inc:730) и у закладки нового здания
// (`_player_ConstructBuildingList(..., (not GetGUIShiftStateShift), True)`,
// :253). Флаг доезжает до `_unit_AddOrder` (unit.script:9371) и по сети
// (`clrord`, readorder.inc:9, 42).

/// Приказ строить С Shift дописывается В ХВОСТ: текущее движение уцелело,
/// стройка ждёт в слоте 1.
#[test]
fn queued_construct_appends_the_build_order() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    w.step(&[Command::Move {
        units: vec![p],
        goal: Map::tile_center(10, 30),
        attack: false,
        dir: V2::ZERO,
    }]);
    assert!(matches!(w.unit(p).unwrap().order, Order::Move { .. }));
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Construct {
            owner: 0,
            class: CLASS_HOUSE,
            pos: Map::tile_center(20, 20),
        },
    }]);
    let u = w.unit(p).unwrap();
    assert!(
        matches!(u.order, Order::Move { .. }),
        "Shift обязан оставить движение приказом №0, а там {:?}",
        u.order
    );
    assert!(
        matches!(sim::orders::slot(u, 1), Order::Build { .. }),
        "стройка обязана лечь в слот 1, а там {:?}",
        sim::orders::slot(u, 1)
    );
    // Котлован и списание цены от Shift не зависят (player.script:1490-1499):
    // `bClearOrders` доезжает только до `_player_OrderUnitsToBuild` (:1562).
    assert_eq!(w.resources(0)[RES_WOOD as usize], 9_900);
    assert!(w.buildings.iter().any(|b| b.alive && !b.built));
}

#[test]
fn queued_construction_stops_after_both_buildings() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(11, 10), 1000);
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    assert!(matches!(w.unit(p).unwrap().order, Order::Gather { .. }));
    for pos in [Map::tile_center(20, 20), Map::tile_center(28, 20)] {
        w.step(&[Command::Enqueue {
            units: vec![p],
            order: sim::OrderRequest::Construct {
                owner: 0,
                class: CLASS_HOUSE,
                pos,
            },
        }]);
    }
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Build { .. }));
    assert!(matches!(sim::orders::slot(u, 1), Order::Build { .. }));
    assert_eq!(sim::orders::len(u), 2);
    for _ in 0..3000 {
        w.step(&[]);
        if matches!(w.unit(p).unwrap().order, Order::Idle) {
            break;
        }
    }
    assert_eq!(w.buildings.len(), 2);
    assert!(w.buildings.iter().all(|b| b.alive && b.built));
    let u = w.unit(p).unwrap();
    assert_eq!(u.order, Order::Idle);
    assert!(u.queue.is_empty());
}

#[test]
fn plain_construct_replaces_old_work_and_deferred_gathering() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(11, 10), 1000);
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Construct {
            owner: 0,
            class: CLASS_HOUSE,
            pos: Map::tile_center(20, 20),
        },
    }]);
    assert!(w.unit(p).unwrap().queue.is_empty());
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Move {
            goal: Map::tile_center(15, 28),
            attack: false,
            dir: V2::ZERO,
        },
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Gather { node },
    }]);
    assert!(matches!(
        sim::orders::slot(w.unit(p).unwrap(), 2),
        Order::Gather { .. }
    ));
    let replacement = construct(&mut w, CLASS_HOUSE, Map::tile_center(28, 20), vec![p]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Build { target, .. } if target == replacement));
    assert_eq!(sim::orders::len(u), 1);
    for _ in 0..1500 {
        w.step(&[]);
        if matches!(w.unit(p).unwrap().order, Order::Idle) {
            break;
        }
    }
    assert!(w.building(replacement).unwrap().built);
    assert!(!w.buildings[0].built, "старая стройка отменена");
    assert_eq!(w.unit(p).unwrap().order, Order::Idle);
}

#[test]
fn plain_build_then_shift_construct_cancels_gathering_and_stop_clears_queue() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(11, 10), 1000);
    let first = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), vec![]);
    w.step(&[Command::Gather {
        units: vec![p],
        node,
    }]);
    w.step(&[Command::Build {
        units: vec![p],
        target: first,
    }]);
    assert!(w.unit(p).unwrap().queue.is_empty());
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Construct {
            owner: 0,
            class: CLASS_HOUSE,
            pos: Map::tile_center(28, 20),
        },
    }]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Build { target, .. } if target == first));
    assert!(matches!(sim::orders::slot(u, 1), Order::Build { .. }));
    assert_eq!(sim::orders::len(u), 2);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Gather { node },
    }]);
    assert!(matches!(
        sim::orders::slot(w.unit(p).unwrap(), 2),
        Order::Gather { .. }
    ));
    w.step(&[Command::Stop { units: vec![p] }]);
    assert!(matches!(w.unit(p).unwrap().order, Order::Idle));
    assert!(w.unit(p).unwrap().queue.is_empty());
    for _ in 0..1500 {
        w.step(&[]);
    }
    assert!(w.buildings.iter().all(|b| !b.built));
    assert!(matches!(w.unit(p).unwrap().order, Order::Idle));
}

#[test]
fn interrupted_working_builder_leaves_the_site_and_cancels_gather_return() {
    for stop in [true, false] {
        let mut w = world();
        let first = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), vec![]);
        let p = w.spawn(0, CLASS_PEASANT, point_of(&w, first, 0));
        let node = w.spawn_resource_node(RES_WOOD, Map::tile_center(10, 10), 1000);
        w.step(&[Command::Gather {
            units: vec![p],
            node,
        }]);
        w.step(&[Command::Build {
            units: vec![p],
            target: first,
        }]);
        w.step(&[Command::Enqueue {
            units: vec![p],
            order: sim::OrderRequest::Construct {
                owner: 0,
                class: CLASS_HOUSE,
                pos: Map::tile_center(28, 20),
            },
        }]);
        for _ in 0..200 {
            w.step(&[]);
            if w.building(first).unwrap().hp > FOUNDATION_HP {
                break;
            }
        }
        assert!(matches!(
            w.unit(p).unwrap().order,
            Order::Build { working: true, .. }
        ));
        let hp = w.building(first).unwrap().hp;
        assert!(hp > FOUNDATION_HP);
        let before = w.unit(p).unwrap().pos;
        let command = if stop {
            Command::Stop { units: vec![p] }
        } else {
            Command::Move {
                units: vec![p],
                goal: Map::tile_center(10, 30),
                attack: false,
                dir: V2::ZERO,
            }
        };
        w.step(&[command]);
        for _ in 0..300 {
            w.step(&[]);
        }
        let u = w.unit(p).unwrap();
        assert!(u.queue.is_empty());
        if stop {
            assert!(matches!(u.order, Order::Idle));
            assert_eq!(u.pos, before);
        } else {
            assert!(matches!(u.order, Order::Move { arrived: true, .. }));
            assert_ne!(u.pos, before);
        }
        assert_eq!(w.building(first).unwrap().hp, hp);
        assert_eq!(w.buildings[1].hp, FOUNDATION_HP);
    }
}

#[test]
fn explicit_shift_gather_is_preserved_after_later_shift_construction() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    let wood = w.spawn_resource_node(RES_WOOD, Map::tile_center(11, 10), 1000);
    let stone = w.spawn_resource_node(RES_STONE, Map::tile_center(29, 27), 1000);
    w.step(&[Command::Gather {
        units: vec![p],
        node: wood,
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Construct {
            owner: 0,
            class: CLASS_HOUSE,
            pos: Map::tile_center(20, 20),
        },
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Gather { node: stone },
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Construct {
            owner: 0,
            class: CLASS_HOUSE,
            pos: Map::tile_center(28, 20),
        },
    }]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Build { .. }));
    assert!(matches!(sim::orders::slot(u, 1), Order::Build { .. }));
    assert_eq!(sim::orders::len(u), 3);
    assert!(matches!(
        sim::orders::slot(w.unit(p).unwrap(), 2),
        Order::Gather {
            kind: RES_STONE,
            ..
        }
    ));
    for _ in 0..3000 {
        w.step(&[]);
        let u = w.unit(p).unwrap();
        if matches!(u.order, Order::Gather { node, kind: RES_STONE, .. } if node == stone)
            && u.carry.amount > 0
        {
            break;
        }
    }
    assert!(w.buildings.iter().all(|b| b.alive && b.built));
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Gather { node, kind: RES_STONE, .. } if node == stone));
    assert_eq!(u.carry.kind, Some(RES_STONE));
    assert!(u.carry.amount > 0);
}

/// Приказ строить БЕЗ Shift по-прежнему заменяет конечные приказы
/// (`bClearOrders = True`, onmousedown.inc:253).
#[test]
fn plain_construct_wipes_the_queue() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    w.step(&[Command::Move {
        units: vec![p],
        goal: Map::tile_center(10, 30),
        attack: false,
        dir: V2::ZERO,
    }]);
    construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), vec![p]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Build { .. }));
    assert_eq!(sim::orders::len(u), 1, "движение обязано было исчезнуть");
}

/// Движение + стройка в очередь: крестьянин доходит до точки движения, ТОЛЬКО
/// потом идёт к точке строителя и начинает бить. Проверяется наблюдаемое
/// действие (прогресс недостроя вырос), а не индекс слота.
#[test]
fn queued_move_then_build_runs_in_order() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    let waypoint = Map::tile_center(10, 24);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Move {
            goal: waypoint,
            attack: false,
            dir: V2::ZERO,
        },
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Construct {
            owner: 0,
            class: CLASS_HOUSE,
            pos: Map::tile_center(24, 24),
        },
    }]);
    let id = w
        .buildings
        .iter()
        .enumerate()
        .rev()
        .find(|(_, b)| b.alive)
        .map(|(i, b)| sim::BuildingId {
            index: i as u32,
            generation: b.generation,
        })
        .expect("фундамент не создан");
    let start = w.building(id).unwrap().build_progress;
    // Пока идёт первый приказ, недострой не трогается: крестьянин ещё в пути
    // к своей путевой точке.
    let mut passed_waypoint = false;
    for _ in 0..200 {
        w.step(&[]);
        if (w.unit(p).unwrap().pos - waypoint).len() < Fx::from_num(2) {
            passed_waypoint = true;
            break;
        }
    }
    assert!(passed_waypoint, "крестьянин не дошёл до путевой точки");
    for _ in 0..600 {
        w.step(&[]);
    }
    assert!(
        matches!(
            w.unit(p).unwrap().order,
            Order::Build {
                target: t,
                working: true,
                ..
            } if t == id
        ),
        "после движения обязан был начаться приказ стройки, а там {:?}",
        w.unit(p).unwrap().order
    );
    assert!(
        w.building(id).unwrap().build_progress > start,
        "недострой не сдвинулся"
    );
}

/// Тринадцатый приказ теряется молча и у стройки: `_unit_AddOrder` пишет
/// только при `ind >= 0` (unit.script:4358), слотов ровно
/// `gc_obj_MaxOrderCount = 12` (dmscript.global:113).
#[test]
fn thirteenth_queued_build_is_lost_silently() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 10));
    // 12 движений — очередь полна.
    for k in 0..12 {
        w.step(&[Command::Enqueue {
            units: vec![p],
            order: sim::OrderRequest::Move {
                goal: Map::tile_center(10, 12 + k),
                attack: false,
                dir: V2::ZERO,
            },
        }]);
    }
    assert_eq!(sim::orders::len(w.unit(p).unwrap()), 12);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Construct {
            owner: 0,
            class: CLASS_HOUSE,
            pos: Map::tile_center(30, 30),
        },
    }]);
    let u = w.unit(p).unwrap();
    assert_eq!(sim::orders::len(u), 12, "очередь переполнилась");
    assert!(
        (0..12).all(|i| matches!(sim::orders::slot(u, i), Order::Move { .. })),
        "приказ стройки вытеснил движение"
    );
    // Котлован при этом всё равно заложен и оплачен: отказ `_unit_AddOrder`
    // не откатывает `_player_ConstructBuildingList` (player.script:1490).
    assert!(w.buildings.iter().any(|b| b.alive && !b.built));
    assert_eq!(w.resources(0)[RES_WOOD as usize], 9_900);
}

/// `dist := dist+(ordcount*100000)` (player.script:1126, комментарий движка —
/// «units with less build orders are first prior»): очередь приказов входит в
/// ключ сортировки строителей, поэтому занятый крестьянин УСТУПАЕТ точку
/// свободному. Проверяется наблюдаемым переворотом раздачи, а не индексом.
#[test]
fn a_busy_peasant_yields_the_builder_point() {
    // Двое подходят с юга; ближний к зданию — `near`.
    fn deal(busy_first: bool) -> (V2, V2) {
        let mut w = world();
        let near = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 28));
        let far = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 34));
        if busy_first {
            // Приказ движения даёт `ordcount = 1` и штраф 100000.
            w.step(&[Command::Move {
                units: vec![near],
                goal: Map::tile_center(30, 34),
                attack: false,
                dir: V2::ZERO,
            }]);
        }
        construct(
            &mut w,
            CLASS_HOUSE,
            Map::tile_center(20, 20),
            vec![near, far],
        );
        let goal = |u| match w.unit(u).unwrap().order {
            Order::Build { goal, .. } => goal,
            other => panic!("нет приказа стройки: {other:?}"),
        };
        (goal(near), goal(far))
    }
    let (near_free, far_free) = deal(false);
    let (near_busy, far_busy) = deal(true);
    assert_ne!(
        near_free, far_free,
        "оба взяли одну точку — тест бессмыслен"
    );
    assert_eq!(
        far_busy, near_free,
        "точку занятого обязан был забрать свободный"
    );
    assert_eq!(
        near_busy, far_free,
        "занятый обязан был уйти на дальнюю точку"
    );
}

/// ПКМ по чужому недострою С Shift — `_player_OrderUnitsToBuild(...,
/// (not GetGUIShiftStateShift), False, true)` (onmousedown.inc:730): приказ
/// «доделать» ложится в хвост, движение доигрывается.
#[test]
fn shift_queues_the_build_order_on_an_existing_site() {
    let mut w = world();
    let id = construct(&mut w, CLASS_HOUSE, Map::tile_center(20, 20), Vec::new());
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(10, 34));
    w.step(&[Command::Move {
        units: vec![p],
        goal: Map::tile_center(10, 40),
        attack: false,
        dir: V2::ZERO,
    }]);
    w.step(&[Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Build { target: id },
    }]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Move { .. }));
    assert!(matches!(
        sim::orders::slot(u, 1),
        Order::Build {
            repair: false,
            target: t,
            ..
        } if t == id
    ));
}

#[test]
fn algerian_stable_inherits_mask_and_loaded_peasants_construct() {
    let Some(mut buildings) = real_building_classes() else {
        return;
    };
    for suffix in ["aca", "art", "bar", "bla", "dip", "sta", "tem"] {
        let alg = format!("alg{suffix}");
        let tur = format!("tur{suffix}");
        let alg = buildings.iter().find(|c| c.sid == alg).unwrap();
        let tur = buildings.iter().find(|c| c.sid == tur).unwrap();
        assert_eq!(alg.footprint, tur.footprint);
    }
    let mut units = unit_classes();
    units[0].sid = "peatur".into();
    sim::classgen::attach_production(&mut buildings, &mut units);
    let stable = sim::classgen::building_index_for(&buildings, 11, "algsta").unwrap();
    let smith = sim::classgen::building_index_for(&buildings, 11, "algbla").unwrap();
    let c = &buildings[stable as usize];
    // tursta.prop:47-59; unit.script:2502-2509.
    assert_eq!(
        (c.footprint.w, c.footprint.h, c.footprint.cells.len()),
        (14, 13, 99)
    );
    assert_eq!(c.builder_points.len(), 25);
    assert_eq!(c.maxhp, 55_000);
    assert_eq!(c.price, [0, 1000, 2200, 0, 0, 0]);
    let mut w = World::new(7, Map::open(64, 64), units).with_building_classes(buildings);
    w.set_nation(0, 11);
    w.set_resources(0, [50_000; NUM_RESOURCES]);
    let pos = Map::tile_center(28, 28);
    assert_eq!(
        construction::can_construct(&w, 0, stable, pos),
        Err(PlaceError::NoAccess)
    );
    w.place_building(0, smith, Map::tile_center(12, 12))
        .unwrap();
    assert_eq!(construction::can_construct(&w, 0, stable, pos), Ok(()));
    let peasants: Vec<_> = (0..4)
        .map(|i| {
            let id = w.spawn(0, 0, Map::tile_center(21, 24 + i));
            w.units[id.index as usize].carry = sim::economy::Carry {
                kind: Some(0),
                amount: 8 + i as u16,
            };
            id
        })
        .collect();
    let id = construct(&mut w, stable, pos, peasants.clone());
    assert_eq!(w.building(id).unwrap().hp, 10);
    assert_eq!(building_cost(&w, 0, stable), [0, 7000, 15400, 0, 0, 0]);
    for _ in 0..400 {
        w.step(&[]);
    }
    assert!(w.building(id).unwrap().hp > 10);
    for p in peasants {
        let u = w.unit(p).unwrap();
        assert!(matches!(u.order, Order::Build { working: true, .. }));
        assert!(!w.map.blocked_at(u.pos));
    }
}

#[test]
fn newly_blocked_work_point_is_reassigned_without_standing_in_collision() {
    let mut w = world();
    let target = construct(&mut w, CLASS_MILL, Map::tile_center(20, 20), Vec::new());
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(14, 20));
    w.step(&[Command::Build {
        units: vec![p],
        target,
    }]);
    let Order::Build {
        goal: old,
        point: old_point,
        ..
    } = w.unit(p).unwrap().order
    else {
        panic!("no build")
    };
    let (hx, hz) = sim::map::half_cell_of(old);
    w.map.set_tag_both(hx, hz, sim::map::TAG_TERRAIN);
    for _ in 0..400 {
        w.step(&[]);
    }
    let u = w.unit(p).unwrap();
    let Order::Build {
        goal,
        point,
        working: true,
        ..
    } = u.order
    else {
        panic!("no active build")
    };
    assert!(goal != old || point != old_point);
    assert!(!w.map.blocked_at(u.pos));
    assert!(w.building(target).unwrap().hp > 10);
}

// M4-build-queue. Узкая площадка с заданными точками позволяет проверить
// выдачу и подход через обычные команды, не подменяя состояние очереди.
fn queue_world(offsets: &[V2]) -> (World, sim::BuildingId, sim::BuildingId) {
    let mut w = world();
    w.building_classes[CLASS_HALL as usize].builder_points = offsets.to_vec();
    let a = w
        .place_foundation(0, CLASS_HALL, Map::tile_center(20, 20))
        .unwrap();
    let b = w
        .place_foundation(0, CLASS_HALL, Map::tile_center(30, 20))
        .unwrap();
    (w, a, b)
}

fn shift_build(p: sim::UnitId, target: sim::BuildingId) -> Command {
    Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Build { target },
    }
}

fn shift_move(p: sim::UnitId) -> Command {
    Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Move {
            goal: Map::tile_center(35, 35),
            attack: false,
            dir: V2::ZERO,
        },
    }
}

#[test]
fn full_site_rejects_only_the_clicked_order_and_repeat_keeps_the_worker() {
    let (mut w, a, b) = queue_world(&[V2::from_int(0, 2)]);
    let worker = w.spawn(0, CLASS_PEASANT, point_of(&w, a, 0));
    let other = w.spawn(0, CLASS_PEASANT, Map::tile_center(8, 8));
    w.step(&[
        shift_build(worker, a),
        shift_move(worker),
        shift_move(other),
    ]);
    let tail = w.unit(worker).unwrap().queue.clone();
    let old = w.unit(other).unwrap().order;
    w.step(&[
        Command::Build {
            units: vec![worker],
            target: a,
        },
        shift_build(other, a),
        shift_build(other, b),
    ]);
    let u = w.unit(worker).unwrap();
    assert!(matches!(u.order, Order::Build { target, working: true, point: 0, .. } if target == a));
    assert_eq!(u.queue, tail);
    let u = w.unit(other).unwrap();
    assert_eq!(u.order, old);
    assert!(matches!(u.queue.as_slice(), [Order::Build { target, .. }] if *target == b));
}

#[test]
fn one_click_reserves_each_free_point_once_and_next_click_orders_the_rest() {
    let (mut w, a, b) = queue_world(&[V2::from_int(0, 2), V2::from_int(2, 2)]);
    let worker = w.spawn(0, CLASS_PEASANT, point_of(&w, a, 0));
    let near = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 27));
    let far = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 32));
    w.step(&[shift_build(worker, a)]);
    let units = vec![far, near];
    w.step(&[
        Command::Enqueue {
            units: units.clone(),
            order: sim::OrderRequest::Build { target: a },
        },
        Command::Enqueue {
            units,
            order: sim::OrderRequest::Build { target: b },
        },
    ]);
    let u = w.unit(near).unwrap();
    assert!(matches!(u.order, Order::Build { target, point: 1, .. } if target == a));
    assert!(matches!(u.queue.as_slice(), [Order::Build { target, .. }] if *target == b));
    let u = w.unit(far).unwrap();
    assert!(matches!(u.order, Order::Build { target, .. } if target == b));
    assert!(u.queue.is_empty());
}

#[test]
fn simultaneous_arrivals_claim_one_point_in_unit_order() {
    let (mut w, a, b) = queue_world(&[V2::from_int(0, 2)]);
    let goal = point_of(&w, a, 0);
    let first = w.spawn(0, CLASS_PEASANT, goal);
    let second = w.spawn(0, CLASS_PEASANT, goal);
    w.step(&[
        shift_build(second, a),
        shift_build(second, b),
        shift_build(first, a),
    ]);
    assert!(
        matches!(w.unit(first).unwrap().order, Order::Build { target, working: true, .. } if target == a)
    );
    let u = w.unit(second).unwrap();
    assert!(matches!(u.order, Order::Build { target, working: false, .. } if target == b));
    assert!(u.queue.is_empty());
}

#[test]
fn queued_site_filled_on_the_way_advances_once_and_never_returns() {
    let (mut w, a, b) = queue_world(&[V2::from_int(0, 2)]);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(8, 8));
    w.step(&[shift_build(p, a), shift_build(p, b), shift_move(p)]);
    let u = w.unit(p).unwrap();
    assert!(matches!(u.order, Order::Build { target, working: false, .. } if target == a));
    let tail = u.queue.clone();
    assert!(
        matches!(tail.as_slice(), [Order::Build { target, .. }, Order::Move { .. }] if *target == b)
    );

    // Подходящий не резервирует точку для следующего вызова выдачи.
    let worker = w.spawn(0, CLASS_PEASANT, point_of(&w, a, 0));
    w.step(&[shift_build(worker, a), shift_move(worker)]);
    let worker_tail = w.unit(worker).unwrap().queue.clone();
    assert!(matches!(
        w.unit(worker).unwrap().order,
        Order::Build { working: true, .. }
    ));
    let before = w.unit(p).unwrap().pos;
    w.step(&[]);
    let u = w.unit(p).unwrap();
    assert_eq!(u.pos, before);
    assert_eq!(u.order, tail[0]);
    assert_eq!(u.queue, tail[1..]);
    let u = w.unit(worker).unwrap();
    assert!(matches!(u.order, Order::Build { target, working: true, point: 0, .. } if target == a));
    assert_eq!(u.queue, worker_tail);
    w.step(&[Command::Stop {
        units: vec![worker],
    }]);
    let u = w.unit(p).unwrap();
    assert_eq!(u.order, tail[0]);
    assert_eq!(u.queue, tail[1..]);
    assert_ne!(u.pos, before);
}

#[test]
fn rejected_wall_builder_continues_on_the_next_segment_and_clears_the_queue() {
    let (mut w, a, b) = queue_world(&[V2::from_int(0, 2)]);
    let wall = &mut w.building_classes[CLASS_HALL as usize];
    wall.usage = sim::building::USAGE_HARDWALL;
    wall.bwall = true;
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(8, 8));
    w.step(&[shift_build(p, a), shift_move(p)]);
    let worker = w.spawn(0, CLASS_PEASANT, point_of(&w, a, 0));
    w.step(&[shift_build(worker, a)]);
    let before = w.unit(p).unwrap().pos;
    w.step(&[]);
    let u = w.unit(p).unwrap();
    assert_eq!(u.pos, before);
    assert!(matches!(u.order, Order::Build { target, working: false, .. } if target == b));
    assert!(u.queue.is_empty());
    assert!(
        matches!(w.unit(worker).unwrap().order, Order::Build { target, working: true, .. } if target == a)
    );
    w.step(&[]);
    assert_ne!(w.unit(p).unwrap().pos, before);
}

#[test]
fn rejected_builder_defers_gather_until_the_next_tick() {
    for remove_tree in [false, true] {
        let (mut w, a, _) = queue_world(&[V2::from_int(0, 2)]);
        let pos = Map::tile_center(8, 8);
        let p = w.spawn(0, CLASS_PEASANT, pos);
        let node = w.spawn_resource_node(RES_WOOD, pos, 1000);
        let gather = Command::Enqueue {
            units: vec![p],
            order: sim::OrderRequest::Gather { node },
        };
        w.step(&[shift_build(p, a), gather]);
        let worker = w.spawn(0, CLASS_PEASANT, point_of(&w, a, 0));
        w.step(&[shift_build(worker, a)]);
        if remove_tree {
            w.remove_node(node);
        }
        let tail = w.unit(p).unwrap().queue.clone();
        assert!(matches!(tail.as_slice(), [Order::Gather { .. }]));
        let rng = w.rng.clone();
        w.step(&[]);
        let u = w.unit(p).unwrap();
        assert_eq!(u.order, tail[0]);
        assert_eq!(u.queue, tail[1..]);
        assert_eq!(w.rng, rng);
        w.step(&[]);
        let u = w.unit(p).unwrap();
        if remove_tree {
            assert_eq!(u.order, Order::Idle);
            assert!(u.queue.is_empty());
        } else {
            assert!(matches!(u.order, Order::Gather { node: n, .. } if n == node));
            assert_eq!(u.queue, tail[1..]);
        }
    }
}

#[test]
fn rejected_builder_defers_boarding_until_the_next_tick() {
    let (mut w, a, _) = queue_world(&[V2::from_int(0, 2)]);
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(8, 8));
    let class = &mut w.classes[CLASS_SOLDIER as usize];
    class.transport = 1;
    class.exit_points = vec![V2::ZERO, V2::from_int(1, 0)];
    let ferry = w.spawn(0, CLASS_SOLDIER, Map::tile_center(8, 16));
    w.units[ferry.index as usize].rally = Some(Map::tile_center(9, 16));
    let board = Command::Enqueue {
        units: vec![p],
        order: sim::OrderRequest::Board { target: ferry },
    };
    w.step(&[shift_build(p, a), board, shift_move(p)]);
    let worker = w.spawn(0, CLASS_PEASANT, point_of(&w, a, 0));
    w.step(&[shift_build(worker, a)]);
    let tail = w.unit(p).unwrap().queue.clone();
    assert!(matches!(
        tail.as_slice(),
        [Order::GoTransport { .. }, Order::Move { .. }]
    ));
    // Аппарель поднялась за время подхода.
    w.units[ferry.index as usize].rally = None;
    w.step(&[]);
    let u = w.unit(p).unwrap();
    assert_eq!(u.order, tail[0]);
    assert_eq!(u.queue, tail[1..]);
    w.step(&[]);
    let u = w.unit(p).unwrap();
    assert_eq!(u.order, tail[1]);
    assert!(u.queue.is_empty());
}

#[test]
fn approach_reuses_nearest_free_point_even_if_another_peasant_is_walking_to_it() {
    let (mut w, a, _) = queue_world(&[V2::from_int(0, 2), V2::from_int(-2, 2), V2::from_int(2, 2)]);
    let center = point_of(&w, a, 0);
    let p = w.spawn(0, CLASS_PEASANT, center + V2::from_int(0, 6));
    let q = w.spawn(0, CLASS_PEASANT, center + V2::from_int(0, 8));
    w.step(&[
        shift_build(p, a),
        shift_move(p),
        shift_build(q, a),
        shift_move(q),
    ]);
    for id in [p, q] {
        assert!(matches!(
            w.unit(id).unwrap().order,
            Order::Build {
                point: 0,
                working: false,
                ..
            }
        ));
    }
    let worker = w.spawn(0, CLASS_PEASANT, center);
    w.step(&[shift_build(worker, a)]);
    let tails = [p, q].map(|id| w.unit(id).unwrap().queue.clone());
    w.step(&[]);
    for (id, tail) in [p, q].into_iter().zip(tails) {
        let u = w.unit(id).unwrap();
        assert!(
            matches!(u.order, Order::Build { point: 1, goal, working: false, cooldown: 0, .. }
            if goal == point_of(&w, a, 1))
        );
        assert_eq!(u.queue, tail);
    }
    assert!(matches!(
        w.unit(worker).unwrap().order,
        Order::Build {
            point: 0,
            working: true,
            ..
        }
    ));
}

#[test]
fn released_before_approach_keeps_the_build_but_full_without_tail_goes_idle() {
    for released in [false, true] {
        let (mut w, a, _) = queue_world(&[V2::from_int(0, 2)]);
        let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(8, 8));
        let worker = w.spawn(0, CLASS_PEASANT, point_of(&w, a, 0));
        w.step(&[shift_build(p, a), shift_build(worker, a)]);
        assert!(matches!(
            w.unit(worker).unwrap().order,
            Order::Build { working: true, .. }
        ));
        if released {
            w.step(&[Command::Stop {
                units: vec![worker],
            }]);
            assert!(
                matches!(w.unit(p).unwrap().order, Order::Build { target, point: 0, .. } if target == a)
            );
        } else {
            w.step(&[]);
            assert_eq!(w.unit(p).unwrap().order, Order::Idle);
        }
    }
}

#[test]
fn approach_ignores_a_free_point_across_the_region_boundary() {
    let (mut w, a, _) = queue_world(&[V2::from_int(0, 2), V2::from_int(4, 2)]);
    for y in 0..48 {
        w.map.set_blocked(22, y, true);
    }
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(8, 8));
    let worker = w.spawn(0, CLASS_PEASANT, point_of(&w, a, 0));
    w.step(&[shift_build(p, a), shift_move(p), shift_build(worker, a)]);
    let next = w.unit(p).unwrap().queue[0];
    w.step(&[]);
    assert_eq!(w.unit(p).unwrap().order, next);
}

#[test]
fn repair_blocks_approach_only_strictly_inside_epsilon_but_not_build_issuance() {
    for offset in [Fx::ONE / 8, Fx::ONE / 4] {
        let (mut w, a, _) = queue_world(&[V2::from_int(0, 2)]);
        let goal = point_of(&w, a, 0);
        let worker = w.spawn(0, CLASS_PEASANT, goal);
        let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(8, 8));
        w.step(&[shift_build(worker, a)]);
        // Ремонт недостроя и STP со смещением (unit.script:9443-9455, 9491).
        let Order::Build {
            repair, goal: stp, ..
        } = &mut w.units[worker.index as usize].order
        else {
            panic!("worker");
        };
        *repair = true;
        *stp = goal + V2::new(offset, Fx::ZERO);
        w.step(&[shift_build(p, a), shift_move(p)]);
        let u = w.unit(p).unwrap();
        if offset < Fx::ONE / 4 {
            assert!(matches!(u.order, Order::Move { .. }));
            assert!(u.queue.is_empty());
        } else {
            assert!(matches!(u.order, Order::Build { target, point: 0, .. } if target == a));
            assert!(matches!(u.queue.as_slice(), [Order::Move { .. }]));
        }
    }
}
