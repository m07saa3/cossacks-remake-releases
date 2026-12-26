//! Постановка стены (`sim.walls-build`): раскладка ломаной, вариации, правила
//! места, кластеры, достройка крестьянами, ворота из готового сегмента.
//!
//! Числа — из `docs/spec/walls.md` (планка сверки data), ссылки `файл:строка`
//! — на Steam-копию оригинала. Боевая половина записи закрыта пакетом Я2 и
//! живёт в `tests/damage.rs`.

use sim::building::{USAGE_HARDWALL, USAGE_WEAKWALL};
use sim::class::{MATERIAL_BUILDING, MATERIAL_WOODWALL, USAGE_PEASANT};
use sim::economy::{RES_STONE, RES_WOOD};
use sim::snapshot::{load, save, state_hash};
use sim::wall;
use sim::{
    BuildingClass, Command, Footprint, Fx, Map, Order, UnitClass, UpgradeDef, World, NUM_RESOURCES,
    V2,
};

const CLASS_PEASANT: u16 = 0;
const WALL: u16 = 0;
const WALL_UKR: u16 = 1;
const GATE: u16 = 2;
const HOUSE: u16 = 3;
/// Общий (не национальный) `ukrwwa` — тот вариант, что видит клиент любой
/// нации: справочник ключуется парой (нация, sid), и общий класс лежит рядом
/// с национальным (`docs/design/m4-building-key.md`).
const WALL_UKR_COMMON: u16 = 4;

fn unit_classes() -> Vec<UnitClass> {
    let mut cs = sim::scenario::m1_classes();
    let mut peasant = cs.remove(0);
    peasant.sid = "peaaus".into();
    peasant.usage = USAGE_PEASANT;
    peasant.weapon = None;
    vec![peasant]
}

/// Каменная стена `eurswa` (unit.script:2258-2265): 50000 hp, buildtime 288,
/// цена 0/0/50/0/0/0, usage hardwall, маска 2×2 полутайла = ровно тайл
/// (`data/objects/buildings/eurswa_01.prop`).
fn stone_wall() -> BuildingClass {
    let mut c = BuildingClass::simple("eurswa", 50_000, Footprint::rect(2, 2));
    c.usage = USAGE_HARDWALL;
    c.bwall = true;
    c.material = MATERIAL_BUILDING;
    c.price = [0, 0, 50, 0, 0, 0];
    c.buildtime = 288;
    c
}

/// Деревянная стена `ukrwwa` глазами УКРАИНЫ (unit.script:2288-2296):
/// 2500 hp, buildtime 26, 12 дерева — против 1500/18/10 у всех прочих
/// (unit.script:2287-2299).
fn ukr_wall() -> BuildingClass {
    let mut c = BuildingClass::simple("ukrwwa", 2500, Footprint::rect(2, 2));
    c.cid = Some(5); // ukr (misc.script:4086)
    c.usage = USAGE_WEAKWALL;
    c.bwall = true;
    c.material = MATERIAL_WOODWALL;
    c.shield = 95;
    c.price = [0, 12, 0, 0, 0, 0];
    c.buildtime = 26;
    c
}

/// Тот же `ukrwwa` глазами ВСЕХ ПРОЧИХ наций (unit.script:2287-2299):
/// 1500 hp, buildtime 18, 10 дерева.
fn ukr_wall_common() -> BuildingClass {
    let mut c = ukr_wall();
    c.cid = None;
    c.maxhp = 1500;
    c.price = [0, 10, 0, 0, 0, 0];
    c.buildtime = 18;
    c
}

/// Ворота `eursga` (unit.script:2281-2282): 32000 hp, цена та же 50 камня.
/// Вариацию (14..17) экземпляр получает при апгрейде из сегмента.
fn gate() -> BuildingClass {
    let mask = ["100001".to_string(), "100001".to_string()];
    let mut c = BuildingClass::simple("eursga", 32_000, Footprint::from_mask(&mask));
    c.usage = USAGE_HARDWALL;
    c.bwall = true;
    c.bgate = true;
    // Ворота вдоль X (`eursga_14.prop`) — чтобы проём был не пуст у ворот,
    // поставленных мимо апгрейда (сценарий, редактор).
    c.gate_variation = 14;
    c.price = [0, 0, 50, 0, 0, 0];
    c.buildtime = 288;
    c
}

/// Обычное здание — чтобы проверять зазор `4+margin` полуклеток
/// (misc.script:4698-4711).
fn house() -> BuildingClass {
    let mut c = BuildingClass::simple("aushou", 4000, Footprint::rect(2, 2));
    c.price = [0, 100, 100, 0, 0, 0];
    c.clearance = 0;
    c
}

fn world() -> World {
    let mut w = World::new(7, Map::open(48, 48), unit_classes()).with_building_classes(vec![
        stone_wall(),
        ukr_wall(),
        gate(),
        house(),
        ukr_wall_common(),
    ]);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    w.set_resources(1, [1_000_000; NUM_RESOURCES]);
    w
}

fn build(w: &mut World, owner: u8, vertices: &[(i32, i32)], builders: Vec<sim::UnitId>) {
    w.step(&[Command::BuildWall {
        owner,
        class: WALL,
        vertices: vertices.to_vec(),
        builders,
    }]);
}

/// Тайлы, занятые живыми сегментами владельца, отсортированные.
fn wall_tiles(w: &World) -> Vec<(i32, i32)> {
    let mut v: Vec<(i32, i32)> = w
        .walls
        .iter()
        .flat_map(|c| c.cells.iter())
        .filter(|c| c.building.and_then(|id| w.building(id)).is_some())
        .map(|c| c.tile)
        .collect();
    v.sort();
    v
}

// ---- 1. Раскладка ломаной -------------------------------------------------

/// Спека §11.1 (`ConnectToPoint`, classes.script:3097-3181): из (0,0) в (5,2)
/// — пять новых клеток, СНАЧАЛА диагональ, потом прямая. Это не Брезенхэм:
/// направление меняется не чаще, чем на 45° за шаг.
#[test]
fn polyline_is_greedy_eight_way_not_bresenham() {
    let m = Map::open(48, 48);
    assert_eq!(
        wall::line_cells(&[(10, 10), (15, 12)], &m),
        vec![(10, 10), (11, 11), (12, 12), (13, 12), (14, 12), (15, 12)]
    );
}

/// Ломаная в три клика продолжается ОТ КОНЦА предыдущего отрезка, а не
/// начинается заново (`KeepSegment`/`UndoSegment`, classes.script:2960-2989).
#[test]
fn polyline_continues_from_previous_vertex() {
    let m = Map::open(48, 48);
    let cells = wall::line_cells(&[(10, 10), (13, 10), (13, 13)], &m);
    assert_eq!(cells[0], (10, 10));
    assert_eq!(*cells.last().unwrap(), (13, 13));
    // Каждый шаг — ровно один тайл по каждой оси (classes.script:3110).
    for pair in cells.windows(2) {
        let (dx, dy) = (pair[1].0 - pair[0].0, pair[1].1 - pair[0].1);
        assert!(dx.abs() <= 1 && dy.abs() <= 1 && (dx != 0 || dy != 0));
    }
    // Клеток без дублей: ломаная не топчется на месте.
    let mut sorted = cells.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), cells.len());
}

/// Резкий разворот НЕ идёт напрямую: скорость поворота ограничена
/// (classes.script:3148-3176) — кардинальное направление доворачивает на 90°,
/// диагональное на 45°, и излом «размазывается» по клеткам. Внутренняя клетка
/// на изломе круче 45° получает спрайт 12 — «башню» (:3037-3038).
#[test]
fn sharp_turn_is_smeared_into_forced_turns() {
    let m = Map::open(48, 48);
    let cells = wall::line_cells(&[(20, 20), (26, 20), (20, 22)], &m);
    assert_eq!(
        cells,
        vec![
            (20, 20),
            (21, 20),
            (22, 20),
            (23, 20),
            (24, 20),
            (25, 20),
            (26, 20), // доворот на 90°: (dir1+2) and 7 = 4 (юг)
            (26, 21),
            (25, 22),
            (24, 22),
            (23, 22),
            (22, 22),
            (21, 22),
            (20, 22),
        ]
    );
    let s = wall::sprites(&cells);
    assert_eq!(s[6], 12, "излом круче 45° — башня");
    assert_eq!(wall::variation(12), 5, "`*_05`, 12 точек строителя");
}

// ---- 2. Вариации ----------------------------------------------------------

/// Спека §11.2 (`CreateSprites`, classes.script:3006-3053): та же ломаная даёт
/// спрайты 3, 3, 11, 2, 2, 2 — то есть `wallvariation` 4, 4, 6, 1, 1, 1
/// (misc.script:4215-4234, :4062-4069).
#[test]
fn variations_follow_create_sprites() {
    let m = Map::open(48, 48);
    let cells = wall::line_cells(&[(10, 10), (15, 12)], &m);
    let s = wall::sprites(&cells);
    assert_eq!(s, vec![3, 3, 11, 2, 2, 2]);
    assert_eq!(
        s.iter().map(|x| wall::variation(*x)).collect::<Vec<_>>(),
        vec![4, 4, 6, 1, 1, 1]
    );
}

/// Зеркальная ломаная (поворот в другую сторону) берёт ДРУГУЮ ветку
/// `CreateSprites`: `ddir > 0` даёт `4 + ((dir0+9) and 7)`
/// (classes.script:3046), а не `4 + ((dir0+4) and 7)` (:3044). На подъёме
/// вправо-вверх внутренняя клетка получает спрайт 6 (`*_07`), а не 11.
#[test]
fn mirrored_turn_takes_the_other_corner_branch() {
    let m = Map::open(48, 48);
    let cells = wall::line_cells(&[(10, 10), (15, 8)], &m);
    assert_eq!(
        cells,
        vec![(10, 10), (11, 9), (12, 8), (13, 8), (14, 8), (15, 8)]
    );
    let s = wall::sprites(&cells);
    assert_eq!(s, vec![1, 1, 6, 2, 2, 2]);
    assert_eq!(
        s.iter().map(|x| wall::variation(*x)).collect::<Vec<_>>(),
        vec![3, 3, 7, 1, 1, 1]
    );
}

/// Вариация доезжает до ЭКЗЕМПЛЯРА здания: клиент рисует по ней меш
/// `<sid>_NN` (`obj.wallvariation`, dmscript.global:1754).
#[test]
fn segments_carry_variation() {
    let mut w = world();
    build(&mut w, 0, &[(10, 10), (14, 10)], Vec::new());
    let vars: Vec<u8> = w
        .buildings
        .iter()
        .filter(|b| b.alive)
        .map(|b| b.variation)
        .collect();
    assert_eq!(vars.len(), 5);
    // Прямая вдоль X — спрайт 2, вариация 1 (`eurswa_01`).
    assert!(vars.iter().all(|v| *v == 1), "{vars:?}");
}

/// Долги-Ядро-2 (`object-direction.md` §3.4, §7.7): направление СЕГМЕНТА берётся
/// из его вариации, а не из базового класса. Ломаная `(10,10)-(15,12)` даёт
/// вариации 4,4,6,1,1,1 (`variations_follow_create_sprites`), а
/// `DefaultRollAngle` этих вариаций — 90/90/270/90/90/90 (`eurswa_NN.prop`):
/// `wall_variation_roll`, сверено с игрой.
#[test]
fn segments_direction_follows_variation() {
    // `wall_variation_roll` — прямая транскрипция `eurswa_NN.prop`.
    assert_eq!(sim::building::wall_variation_roll(1), 90);
    assert_eq!(sim::building::wall_variation_roll(4), 90);
    assert_eq!(sim::building::wall_variation_roll(6), 270);
    assert_eq!(
        sim::building::wall_variation_roll(16),
        -45,
        "ворота диагональ"
    );

    let mut w = world();
    build(&mut w, 0, &[(10, 10), (15, 12)], Vec::new());
    let dirs: Vec<(u8, V2)> = w
        .buildings
        .iter()
        .filter(|b| b.alive)
        .map(|b| {
            (
                b.variation,
                b.direction(&w.building_classes[b.class as usize]),
            )
        })
        .collect();
    for (var, dir) in &dirs {
        // Сегмент разворачивается по своей вариации, а не по классу (у `eurswa`
        // базовый угол 0 → (1,0), а сегменты смотрят иначе).
        assert_eq!(
            *dir,
            sim::rotate::dir_from_roll(sim::building::wall_variation_roll(*var)),
            "вариация {var}"
        );
    }
    // Есть и «прямой» сегмент (var 1 → 90° → (0,−1)), и «угловой» (var 6 → 270°
    // → (0,+1)) — направление действительно зависит от вариации.
    assert!(dirs.iter().any(|(v, _)| *v == 1));
    assert!(dirs
        .iter()
        .any(|(_, d)| *d == sim::rotate::dir_from_roll(270)));
}

// ---- 3. Постановка кластера -----------------------------------------------

/// Двойной клик кладёт НЕДОСТРОИ по одному на тайл (writewall.inc:52-65):
/// `bbuilt = False`, `hp = 10`.
#[test]
fn commit_lays_one_foundation_per_tile() {
    let mut w = world();
    build(&mut w, 0, &[(10, 10), (14, 10)], Vec::new());
    assert_eq!(
        wall_tiles(&w),
        vec![(10, 10), (11, 10), (12, 10), (13, 10), (14, 10)]
    );
    for b in w.buildings.iter().filter(|b| b.alive) {
        assert!(!b.built, "сегмент — недострой");
        assert_eq!(b.hp, 10, "writewall.inc:64");
    }
}

/// Кластер попадает в `World` целиком и в порядке ПОСТРОЙКИ: writewall идёт
/// `for i := count-1 downto 0` (writewall.inc:27), поэтому первая клетка
/// кластера — последняя вершина ломаной.
#[test]
fn cluster_is_stored_in_reverse_order() {
    let mut w = world();
    build(&mut w, 0, &[(10, 10), (13, 10)], Vec::new());
    assert_eq!(w.walls.len(), 1);
    let tiles: Vec<(i32, i32)> = w.walls[0].cells.iter().map(|c| c.tile).collect();
    assert_eq!(tiles, vec![(13, 10), (12, 10), (11, 10), (10, 10)]);
    assert_eq!(w.walls[0].owner, 0);
    assert_eq!(w.walls[0].wall_type, USAGE_HARDWALL);
}

/// Цена сегментов НЕ списывается (спека §6.3): во всём пути постройки стены
/// нет ни одного `_res_AddResToPlayerByIndex`. Проверка цены на входе одна и
/// без списания (`_unit_CanApplyCostByID`, eventunitcontrol.inc:483).
#[test]
fn segments_are_free_but_entry_check_costs_one() {
    let mut w = world();
    let before = w.resources(0)[RES_STONE as usize];
    build(&mut w, 0, &[(10, 10), (16, 10)], Vec::new());
    assert_eq!(wall_tiles(&w).len(), 7);
    assert_eq!(
        w.resources(0)[RES_STONE as usize],
        before,
        "стена бесплатна (walls.md §6.3)"
    );
    // Не хватает даже на один сегмент — команда игнорируется целиком.
    let mut w2 = world();
    w2.set_resources(0, [0; NUM_RESOURCES]);
    build(&mut w2, 0, &[(20, 20), (24, 20)], Vec::new());
    assert!(w2.walls.is_empty(), "eventunitcontrol.inc:483");
}

/// Национальный вариант: команда несёт общий класс, а ставится класс НАЦИИ.
/// У Украины частокол 2500 hp против 1500 (unit.script:2288-2296).
#[test]
fn nation_variant_wins_over_command_class() {
    // Украина: команда называет ОБЩИЙ класс, ставится национальный (2500 hp).
    let mut w = world();
    w.set_nation(0, 5); // ukr (misc.script:4086)
    w.step(&[Command::BuildWall {
        owner: 0,
        class: WALL_UKR_COMMON,
        vertices: vec![(10, 10), (12, 10)],
        builders: Vec::new(),
    }]);
    let b = w.buildings.iter().find(|b| b.alive).expect("сегмент");
    assert_eq!(b.class, WALL_UKR, "взят национальный вариант");
    assert_eq!(w.building_classes[b.class as usize].maxhp, 2500);
    assert_eq!(
        w.building_classes[b.class as usize].price[RES_WOOD as usize],
        12
    );
    // Австрия: тот же общий класс так и остаётся общим — 1500 hp, 10 дерева.
    let mut w = world();
    w.set_nation(0, 0); // aus
    w.step(&[Command::BuildWall {
        owner: 0,
        class: WALL_UKR_COMMON,
        vertices: vec![(10, 10), (12, 10)],
        builders: Vec::new(),
    }]);
    let b = w.buildings.iter().find(|b| b.alive).expect("сегмент");
    assert_eq!(b.class, WALL_UKR_COMMON);
    assert_eq!(w.building_classes[b.class as usize].maxhp, 1500);
}

/// Ломаная упирается в край карты: цель зажимается `NormalizePosToMapInt`
/// (classes.script:3055-3065), дальше края стена не строится.
#[test]
fn line_stops_at_map_edge() {
    let m = Map::open(16, 16);
    let cells = wall::line_cells(&[(12, 8), (99, 8)], &m);
    assert_eq!(*cells.last().unwrap(), (15, 8));
}

// ---- 4. Правила места (misc.script:4672-4943) -----------------------------

/// Шаг 2 (misc.script:4698-4711): в квадрате `[−4, 3]²` полуклеток вокруг
/// якоря не должно быть ни одной клетки с тегом ЗДАНИЯ — стена не лепится
/// вплотную к постройкам. Соседний СЕГМЕНТ при этом не мешает: он пишет тег
/// 95, а не 80 (`eurswa_01.prop` против `ref/refbuilding.prop:43`).
#[test]
fn wall_keeps_gap_from_buildings_but_not_from_walls() {
    let mut w = world();
    w.place_building(0, HOUSE, Map::tile_center(20, 20))
        .unwrap();
    // Впритык к дому — отказ.
    build(&mut w, 0, &[(21, 20), (23, 20)], Vec::new());
    assert!(
        !wall_tiles(&w).contains(&(21, 20)),
        "сегмент в одном тайле от дома"
    );
    assert!(
        !wall_tiles(&w).contains(&(22, 20)),
        "сегмент в двух тайлах от дома"
    );
    // Три тайла от дома — уже за квадратом `[−4, 3]` полуклеток, встаёт.
    assert_eq!(wall_tiles(&w), vec![(23, 20)]);
    // Соседние сегменты друг другу не мешают: их тег 95, а не 80.
    build(&mut w, 0, &[(30, 20), (34, 20)], Vec::new());
    assert_eq!(wall_tiles(&w).len(), 6);
}

/// Шаг 4 (misc.script:4736-4794): одиночный сегмент в ДВУХ тайлах от чужого
/// (без промежуточного) не ставится, в ОДНОМ — ставится всегда (:4747).
#[test]
fn lone_segment_two_tiles_away_is_refused() {
    let mut w = world();
    build(&mut w, 0, &[(20, 20)], Vec::new());
    assert_eq!(wall_tiles(&w), vec![(20, 20)]);
    // Два тайла — примыкания нет.
    build(&mut w, 0, &[(22, 20)], Vec::new());
    assert_eq!(wall_tiles(&w), vec![(20, 20)], "misc.script:4750");
    // Один тайл — разрешено.
    build(&mut w, 0, &[(21, 20)], Vec::new());
    assert_eq!(wall_tiles(&w), vec![(20, 20), (21, 20)]);
    // Теперь промежуточный есть — два тайла разрешены.
    build(&mut w, 0, &[(22, 20)], Vec::new());
    assert_eq!(wall_tiles(&w), vec![(20, 20), (21, 20), (22, 20)]);
}

/// Шаг 3 (misc.script:4724-4733): рядом с ВРАЖЕСКОЙ стеной ставить нельзя —
/// весь ромб `|i|+|j| ∈ [1,4]` запрещён, а вплотную к своей — можно.
#[test]
fn enemy_wall_blocks_the_whole_diamond() {
    let mut w = world();
    build(&mut w, 1, &[(20, 20)], Vec::new());
    for off in [(1, 0), (2, 0), (1, 1), (2, 2), (0, -2)] {
        build(&mut w, 0, &[(20 + off.0, 20 + off.1)], Vec::new());
    }
    assert_eq!(
        wall_tiles(&w),
        vec![(20, 20)],
        "у чужой стены не встал ни один сегмент"
    );
    // За ромбом (три тайла по оси) — встаёт.
    build(&mut w, 0, &[(23, 20)], Vec::new());
    assert!(wall_tiles(&w).contains(&(23, 20)));
}

/// Спека §6.1 (misc.script:4974-4980) вместе с §6.2: занятая клетка стену НЕ
/// отклоняет, поэтому стена проходит там, где здание не встанет. Но
/// послабление не безгранично: тайл, ЦЕЛИКОМ перекрытый рельефом, не
/// проходит шаг 1 (:4675-4681), а коллизия в двух тайлах отклоняет
/// постановку (тело `case` дистанции 2 закомментировано, :4823-4832).
#[test]
fn wall_relaxation_walks_along_terrain_but_not_through_it() {
    let mut w = world();
    // Полоса непроходимого рельефа поперёк будущей стены.
    for y in 18..=22 {
        w.map.set_blocked(24, y, true);
    }
    // Рядом с рельефом (дистанция 1) стена ставится: `bAllowed := True`
    // (misc.script:4812-4819).
    build(&mut w, 0, &[(23, 20), (23, 22)], Vec::new());
    assert!(wall_tiles(&w).contains(&(23, 20)), "вдоль склона — можно");
    // На самом рельефе — шаг 1 не пройден: все четыре полуклетки заняты.
    build(&mut w, 0, &[(24, 20)], Vec::new());
    assert!(!wall_tiles(&w).contains(&(24, 20)), "misc.script:4675-4681");
    // Дом на таком месте не встанет вовсе — это и есть послабление §6.1.
    assert!(w
        .can_place_building(0, HOUSE, Map::tile_center(24, 20))
        .is_err());
}

/// Коллизия РОВНО В ДВУХ тайлах отклоняет постановку: тело `case` дистанции 2
/// в оригинале закомментировано (misc.script:4823-4832), поэтому `bAllowed`
/// остаётся ложным. Спасает только «спасательный» блок (:4895-4899) — своя
/// стена между новым сегментом и коллизией.
#[test]
fn collision_two_tiles_away_needs_the_rescue_block() {
    let mut w = world();
    w.map.set_blocked(30, 30, true);
    // Два тайла от рельефа, своей стены рядом нет — отказ.
    build(&mut w, 0, &[(32, 30)], Vec::new());
    assert!(wall_tiles(&w).is_empty(), "misc.script:4823-4832");
    // Вплотную к рельефу — можно (дистанция 1 разрешена всегда, :4812-4819).
    build(&mut w, 0, &[(31, 30)], Vec::new());
    assert_eq!(wall_tiles(&w), vec![(31, 30)]);
    // Теперь между сегментом и рельефом стоит своя стена — спасательный блок
    // разрешает (`bAllowed := _misc_IsPlayerWallExists(x-1, y)`, :4897).
    build(&mut w, 0, &[(32, 30)], Vec::new());
    assert_eq!(wall_tiles(&w), vec![(31, 30), (32, 30)]);
}

/// Крайние случаи §8.1-8.2: клетка, не прошедшая валидацию, МОЛЧА
/// пропускается — в стене остаётся дырка, остальные сегменты строятся
/// (writewall.inc:37-38).
#[test]
fn failed_cell_leaves_a_hole_others_are_built() {
    let mut w = world();
    // Дом посреди будущей трассы: зазор запретит два тайла вокруг него.
    w.place_building(0, HOUSE, Map::tile_center(20, 30))
        .unwrap();
    build(&mut w, 0, &[(14, 30), (26, 30)], Vec::new());
    let tiles = wall_tiles(&w);
    assert!(tiles.contains(&(14, 30)) && tiles.contains(&(26, 30)));
    assert!(!tiles.contains(&(20, 30)), "клетка под домом пропущена");
    assert!(tiles.len() >= 8, "остальные сегменты построены: {tiles:?}");
}

/// Долг «превью стены строже команды» (журнал 2026-08-09, решение владельца
/// 2026-08-12): клетку, которую спасает СОСЕД по той же ломаной (шаг 4
/// примыкания, misc.script:4736-4794), клиент раньше отклонял, спрашивая место
/// каждой клетки поодиночке (`can_place_building` с пустым списком призраков).
/// Теперь и превью, и команда зовут `wall::line_plan` — вердикт один по
/// построению.
#[test]
fn preview_and_command_share_one_verdict_along_the_polyline() {
    let mut w = world();
    // Своя стена — якорь примыкания.
    build(&mut w, 0, &[(20, 20)], Vec::new());
    // Ломаная (21,20)→(23,20): средняя клетка (22,20) в ДВУХ тайлах от якоря,
    // её спасает промежуточная (21,20) — но лишь если считать место с
    // призраками всей ломаной.
    let verts = [(21, 20), (23, 20)];
    let plan = wall::line_plan(&w, 0, WALL, &verts);
    let ok_tiles: Vec<(i32, i32)> = plan.iter().filter(|c| c.ok).map(|c| c.tile).collect();
    assert_eq!(
        ok_tiles,
        vec![(21, 20), (22, 20), (23, 20)],
        "план принимает все три клетки"
    );
    // СТАРОЕ превью (место клетки поодиночке, пустой список призраков) отвергало
    // именно среднюю клетку — это и был рассинхрон с командой.
    assert!(
        w.can_place_building(0, WALL, Map::tile_center(22, 20))
            .is_err(),
        "поодиночке (22,20) отклонялась — старое превью строже команды"
    );
    // Команда строит РОВНО то, что показал план: те же клетки с `ok = true`.
    build(&mut w, 0, &verts, Vec::new());
    let after = wall_tiles(&w);
    for t in &ok_tiles {
        assert!(after.contains(t), "команда построила план-клетку {t:?}");
    }
    // И ни одной сверх плана: новые тайлы (кроме якоря) = тайлы плана.
    let mut new_tiles: Vec<(i32, i32)> = after.into_iter().filter(|t| *t != (20, 20)).collect();
    new_tiles.sort();
    assert_eq!(
        new_tiles, ok_tiles,
        "команда не построила ничего сверх плана"
    );
}

/// План и постройка совпадают и на ломаной с ДЫРКОЙ: клетка под зазором чужого
/// здания отклонена в обоих (writewall.inc:37-38). Один вердикт — значит превью
/// покажет ровно ту же дырку, что оставит команда.
#[test]
fn plan_marks_the_same_hole_the_command_leaves() {
    let mut w = world();
    w.place_building(0, HOUSE, Map::tile_center(20, 30))
        .unwrap();
    let verts = [(14, 30), (26, 30)];
    let plan = wall::line_plan(&w, 0, WALL, &verts);
    // В плане клетка под домом (и её зазор) помечена `ok = false`.
    assert!(
        plan.iter().any(|c| c.tile == (20, 30) && !c.ok),
        "план видит дырку у дома"
    );
    let plan_ok: Vec<(i32, i32)> = plan.iter().filter(|c| c.ok).map(|c| c.tile).collect();
    build(&mut w, 0, &verts, Vec::new());
    let mut built = wall_tiles(&w);
    built.sort();
    let mut expect = plan_ok.clone();
    expect.sort();
    assert_eq!(built, expect, "построено ровно то, что план пометил ok");
}

// ---- 5. Достройка крестьянами ---------------------------------------------

/// Весь список крестьян отдаётся КАЖДОМУ сегменту (writewall.inc:132-133), а
/// лишних разводит по соседям перенаправление `_unit_GetNextWallForWork`
/// (unit.script:9211-9224). Ни один сегмент не получает больше своих точек.
#[test]
fn builders_spread_along_the_cluster() {
    let mut w = world();
    let peasants: Vec<sim::UnitId> = (0..10)
        .map(|k| w.spawn(0, CLASS_PEASANT, Map::tile_center(10 + k, 25)))
        .collect();
    build(&mut w, 0, &[(10, 20), (14, 20)], peasants.clone());
    let mut per_target: Vec<(sim::BuildingId, usize)> = Vec::new();
    for p in &peasants {
        if let Order::Build { target, .. } = w.unit(*p).unwrap().order {
            match per_target.iter_mut().find(|(t, _)| *t == target) {
                Some((_, n)) => *n += 1,
                None => per_target.push((target, 1)),
            }
        }
    }
    let busy: usize = per_target.iter().map(|(_, n)| *n).sum();
    assert!(busy >= 8, "десять крестьян разошлись по стене: {busy}");
    assert!(
        per_target.len() >= 3,
        "не все в один сегмент: {:?}",
        per_target
    );
    for (_, n) in &per_target {
        assert!(
            *n <= 4,
            "точек строителя у сегмента 4 (wallcustom.cfg:3-22)"
        );
    }
}

/// Набор шеститочечной синтетической вариации позволяет проверить слоты
/// после четвёртого через нормальный приказ стройки.
#[test]
fn custom_variation_assigns_later_slots_and_survives_snapshot() {
    let mut w = world();
    let mut db = data::BuildingDb::default();
    db.wall_builder_points.insert(
        5,
        vec![
            [-2000, 0],
            [-2000, 1000],
            [0, -2000],
            [0, 2000],
            [2000, 0],
            [2000, 1000],
        ],
    );
    let mut spec = data::BuildingSpec {
        sid: "eurswa".into(),
        mask: vec!["11".into(), "11".into()],
        maxhp: 1000,
        buildtime: 288,
        ..Default::default()
    };
    spec.extra.insert("bwall".into(), 1);
    spec.extra.insert("usage".into(), USAGE_HARDWALL);
    db.buildings.insert((0, spec.sid.clone()), spec);
    w.building_classes[WALL as usize] = sim::classgen::build_buildings(&db).remove(0);

    build(&mut w, 0, &[(20, 20), (21, 20), (21, 21)], vec![]);
    let id = w.walls[0]
        .cells
        .iter()
        .find_map(|c| {
            let id = c.building?;
            (w.building(id)?.variation == 5).then_some(id)
        })
        .expect("угловая башня");
    let b = w.building(id).unwrap();
    let class = &w.building_classes[b.class as usize];
    assert_eq!(b.builder_offsets(class).len(), 6);
    let points: Vec<_> = (0..6).map(|i| b.builder_point(class, i).unwrap()).collect();
    assert_eq!(
        points[5],
        b.aligned_pos(class) + V2::new(Fx::from_num(2), Fx::ONE)
    );
    let peasants: Vec<_> = points
        .iter()
        .map(|point| w.spawn(0, CLASS_PEASANT, *point))
        .collect();
    w.step(&[Command::Build {
        units: peasants.clone(),
        target: id,
    }]);
    for (i, p) in peasants.iter().enumerate() {
        assert!(
            matches!(w.unit(*p).unwrap().order, Order::Build { target, point, goal, .. }
            if target == id && usize::from(point) == i && goal == points[i])
        );
    }
    let mut restored = load(&save(&w).unwrap()).unwrap();
    assert_eq!(state_hash(&restored), state_hash(&w));
    restored.step(&[]);
    w.step(&[]);
    assert_eq!(state_hash(&restored), state_hash(&w));
}

#[test]
fn custom_wall_redirect_skips_points_in_the_other_region() {
    let mut w = world();
    for y in 0..48 {
        w.map.set_blocked(24, y, true);
    }
    // Две независимые стены в радиусе 10 и точка на другом берегу у первой.
    // Вариация 1 в одноклеточной стене. Синтетическое смещение позволяет
    // проверить именно регион точки, а не центр здания.
    let class = &mut w.building_classes[WALL as usize];
    class
        .wall_builder_points
        .insert(1, vec![V2::new(Fx::from_num(5), Fx::ZERO)]);
    build(&mut w, 0, &[(20, 20)], vec![]);
    build(&mut w, 0, &[(14, 20)], vec![]);
    let first = w.walls[0].cells[0].building.unwrap();
    let second = w.walls[1].cells[0].building.unwrap();
    let unit = w.spawn(0, CLASS_PEASANT, Map::tile_center(19, 22));
    w.step(&[Command::Build {
        units: vec![unit],
        target: first,
    }]);
    assert!(matches!(w.unit(unit).unwrap().order, Order::Build { target, .. } if target == second));
}

/// Обход кластера — «ёлочкой» С ЗАВОРОТОМ по модулю длины
/// (unit.script:9211-9224): от крайней клетки индекс `−1` заворачивается в
/// последнюю, и следующим берётся ДАЛЁКИЙ конец стены, а не ближайший сосед.
/// Это и отличает обход кластера от резервного поиска радиусом 10 (:9236-9265),
/// который выбрал бы ближнего.
#[test]
fn cluster_walk_wraps_around_before_falling_back_to_radius() {
    let mut w = world();
    build(&mut w, 0, &[(20, 20), (24, 20)], Vec::new());
    let cells = &w.walls[0].cells;
    assert_eq!(cells.len(), 5);
    // Кластер в обратном порядке: cells[0] — (24,20), cells[4] — (20,20).
    let head = cells[0].building.unwrap();
    let tail_tile = cells[4].tile;
    let next = wall::next_for_work(&w, head, false).expect("следующий сегмент");
    let next_tile = w.walls[0]
        .cells
        .iter()
        .find(|c| c.building == Some(next))
        .unwrap()
        .tile;
    assert_eq!(
        next_tile, tail_tile,
        "ind = 0 − 1 = −1 → +count = 4 (unit.script:9219-9220)"
    );
}

/// Достроив сегмент, крестьянин НЕ расходится по домам, а переползает на
/// следующий (`gc_result_trybuild_buildwall`, unit.script:9436-9437 →
/// miscext.script:343-350).
#[test]
fn builder_crawls_to_the_next_segment() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 21));
    w.step(&[Command::BuildWall {
        owner: 0,
        class: WALL_UKR,
        vertices: vec![(20, 20), (22, 20)],
        builders: vec![p],
    }]);
    let first = match w.unit(p).unwrap().order {
        Order::Build { target, .. } => target,
        o => panic!("нет приказа стройки: {o:?}"),
    };
    // `ukrwwa` вне Украины — 16 ударов; ждём достройки первого сегмента.
    for _ in 0..2000 {
        w.step(&[]);
        if w.building(first).is_some_and(|b| b.built) {
            break;
        }
    }
    assert!(w.building(first).unwrap().built, "первый сегмент достроен");
    // Готовность объявляет `_unit_ControlBuildProgress` в конце фазы стройки,
    // а перенаправление разбирает СЛЕДУЮЩИЙ проход приказов — как в оригинале,
    // где `_unit_TryBuild` спрашивают на очередном цикле анимации.
    w.step(&[]);
    match w.unit(p).unwrap().order {
        Order::Build { target, .. } => assert_ne!(target, first, "переполз на соседний"),
        o => panic!("крестьянин бросил стену: {o:?}"),
    }
}

// ---- 6. Ворота ------------------------------------------------------------

/// Апгрейд «построить ворота» (`ukrwwa.1`, country.script:3942-3943): среднему
/// из трёх подряд одинаковых ДОСТРОЕННЫХ сегментов, не крайнему в кластере,
/// при ровно трёх стенах в радиусе 1.85 тайла (misc.script:4007-4040).
fn gate_upgrade() -> UpgradeDef {
    UpgradeDef {
        cid: 0,
        sid: "eurswa.1".into(),
        place: "eurswa".into(),
        level: 2,
        itype: sim::nation::upg_type::SINGLE_BUILDGATE,
        value: 5,
        enabled: true,
        time_frames: 1,
        x: 0,
        y: 0,
        price: [0, 0, 500, 0, 0, 0], // country.script:3969
        individual: true,
        requirements: Vec::new(),
        links: Vec::new(),
    }
}

/// Точка строителя сегмента, лежащая на СВОБОДНОМ тайле: у сегмента внутри
/// стены половина точек приходится на соседние сегменты, и туда крестьянин не
/// дойдёт (в оригинале такие точки отсекает регион-гейт, unit.script:9313).
fn open_builder_point(w: &World, id: sim::BuildingId) -> V2 {
    let b = w.building(id).unwrap();
    let bc = &w.building_classes[b.class as usize];
    (0..bc.builder_points.len())
        .filter_map(|i| b.builder_point(bc, i))
        .find(|p| {
            let (x, y) = (p.x.floor().to_num::<i32>(), p.y.floor().to_num::<i32>());
            w.map.occupancy(x, y) == 0
        })
        .expect("свободная точка строителя")
}

/// Мир с деревом апгрейдов, где `eurswa.1` — «построить ворота».
fn gate_world() -> World {
    let mut w = World::new(7, Map::open(48, 48), unit_classes())
        .with_building_classes(vec![
            stone_wall(),
            ukr_wall(),
            gate(),
            house(),
            ukr_wall_common(),
        ])
        .with_upgrades(vec![gate_upgrade()]);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    w
}

fn built_wall(w: &mut World, vertices: &[(i32, i32)]) {
    build(w, 0, vertices, Vec::new());
    for i in 0..w.buildings.len() {
        if w.buildings[i].alive {
            let maxhp = w.building_classes[w.buildings[i].class as usize].maxhp;
            w.buildings[i].hp = maxhp;
        }
    }
    w.step(&[]);
}

#[test]
fn gate_needs_three_identical_built_segments_in_a_row() {
    let mut w = world();
    // Одиночный сегмент — крайний в кластере, апгрейд недоступен (:4007).
    built_wall(&mut w, &[(20, 20)]);
    let lone = w.walls[0].cells[0].building.unwrap();
    assert!(wall::gate_base_sprite(&w, lone).is_none());

    let mut w = world();
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    let mid = w.walls[0].cells[1].building.unwrap();
    // Три подряд, все достроены, четвёртой стены рядом нет — ворота вдоль X
    // (спрайт базы 2 → 14, misc.script:4050).
    assert_eq!(wall::gate_base_sprite(&w, mid), Some(14));
    // Крайние — нет.
    let edge = w.walls[0].cells[0].building.unwrap();
    assert!(wall::gate_base_sprite(&w, edge).is_none());
}

/// Четвёртая стена в радиусе 1.85 тайла закрывает апгрейд (misc.script:4023-4040).
#[test]
fn fourth_wall_nearby_closes_the_gate_upgrade() {
    let mut w = world();
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    let mid = w.walls[0].cells[1].building.unwrap();
    assert_eq!(wall::gate_base_sprite(&w, mid), Some(14));
    // Ещё один сегмент вплотную сверху — теперь их четыре.
    built_wall(&mut w, &[(21, 21)]);
    assert!(wall::gate_base_sprite(&w, mid).is_none());
}

/// Применение апгрейда (player.script:1585-1645): два соседа УМИРАЮТ, на месте
/// среднего встают ворота со списанием цены `eursga`, а достраиваются они
/// МГНОВЕННО — `individual.upglevel > 0` даёт `hp := maxhp` на первом же тике
/// (unit.script:6580-6581).
#[test]
fn gate_upgrade_kills_two_neighbours_and_finishes_instantly() {
    let mut w = gate_world();
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    let mid = w.walls[0].cells[1].building.unwrap();
    let stone_before = w.resources(0)[RES_STONE as usize];

    w.step(&[Command::Upgrade {
        buildings: vec![mid],
        upgrade: 0,
    }]);
    // time = 1 кадр → готово на первом же тике (`is_done_at`).
    for _ in 0..3 {
        w.step(&[]);
    }
    let alive: Vec<u16> = w
        .buildings
        .iter()
        .filter(|b| b.alive)
        .map(|b| b.class)
        .collect();
    assert_eq!(alive, vec![GATE], "остались одни ворота");
    let g = w.buildings.iter().find(|b| b.alive).unwrap();
    assert!(g.built, "ворота достроились мгновенно (unit.script:6580)");
    assert_eq!(g.hp, 32_000, "unit.script:2282");
    assert_eq!(g.variation, 14, "ворота вдоль X (misc.script:4050)");
    assert!(!g.gate_open, "рождаются закрытыми (initial.inc:287)");
    assert_eq!(
        stone_before - w.resources(0)[RES_STONE as usize],
        500 + 50,
        "500 камня апгрейд (country.script:3969) + 50 цена eursga"
    );
    // Клетки соседей остались в кластере — пустыми (player.script:1608-1610).
    assert_eq!(w.walls[0].cells.len(), 3);
    assert_eq!(w.walls[0].cells[0].sprite, -1);
    assert_eq!(w.walls[0].cells[2].sprite, -1);
    assert_eq!(w.walls[0].cells[1].sprite, 14);
}

#[test]
fn actual_gate_footprint_leaves_builder_point_accessible_for_repair() {
    let mut w = gate_world();
    let class = &mut w.building_classes[GATE as usize];
    // eursga_14.prop:31-34 — опоры 6×2; базовая маска eursga.prop:46-54
    // имеет высоту 7, то есть без выбора вариации закрывает подход.
    class.gate_footprints.insert(14, class.footprint.clone());
    class.footprint = Footprint::rect(6, 7);
    let n = Fx::from_num(-9) / 10;
    // Упорядоченная выборка точек 14-й вариации, wallcustom.cfg:311-330.
    class.wall_builder_points.insert(
        14,
        vec![
            V2::new(-Fx::ONE * 3 / 4, n),
            V2::new(-Fx::ONE / 2, n),
            V2::new(-Fx::ONE / 4, n),
            V2::new(Fx::ONE / 4, n),
            V2::new(Fx::ONE / 2, n),
        ],
    );
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    let mid = w.walls[0].cells[1].building.unwrap();
    w.step(&[Command::Upgrade {
        buildings: vec![mid],
        upgrade: 0,
    }]);
    for _ in 0..3 {
        w.step(&[]);
    }
    let gate = w.walls[0].cells[1].building.unwrap();
    let b = w.building(gate).unwrap();
    assert_eq!(b.variation, 14);
    let p = b
        .builder_point(&w.building_classes[GATE as usize], 4)
        .unwrap();
    assert_eq!(p, Map::tile_center(21, 20) + V2::new(Fx::ONE / 2, n));
    assert!(!w.map.blocked_at(p));
    w.damage_building(gate, 100);
    let u = w.spawn(0, CLASS_PEASANT, p);
    w.step(&[Command::Repair {
        units: vec![u],
        target: gate,
    }]);
    assert!(
        matches!(w.unit(u).unwrap().order, Order::Build { target, point: 4, goal, repair: true, .. } if target == gate && goal == p)
    );
    w.demolish_building(gate);
    assert!(!w.map.blocked_at(Map::tile_center(21, 20)));
}

// ---- 7. Смерть сегмента и снапшот -----------------------------------------

/// Спека §7.3: снесённый сегмент оставляет клетку в кластере с пустым хендлом
/// — дыра не схлопывается и индексы соседей не сдвигаются
/// (unit.script:3953-3954).
#[test]
fn dead_segment_keeps_its_cell() {
    let mut w = world();
    build(&mut w, 0, &[(20, 20), (24, 20)], Vec::new());
    let before = w.walls[0].cells.len();
    let victim = w.walls[0].cells[2].building.unwrap();
    w.demolish_building(victim);
    assert_eq!(w.walls[0].cells.len(), before, "клетка осталась");
    assert!(w.walls[0].cells[2].building.is_none(), "хендл снят");
    assert_eq!(w.walls[0].cells[2].tile, (22, 20), "тайл на месте");
    // Клетка карты снова проходима — стена исчезает без руин (§7.3).
    assert_eq!(w.map.occupancy(22, 20), 0);
}

/// Кластеры — полноценное состояние: снапшот и state-hash их видят
/// (CLAUDE.md, п. 4).
#[test]
fn clusters_survive_snapshot() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 22));
    build(&mut w, 0, &[(20, 20), (24, 20)], vec![p]);
    for _ in 0..40 {
        w.step(&[]);
    }
    let bytes = save(&w).unwrap();
    let mut restored = load(&bytes).unwrap();
    assert_eq!(state_hash(&w), state_hash(&restored));
    assert_eq!(restored.walls, w.walls);
    for _ in 0..40 {
        w.step(&[]);
        restored.step(&[]);
    }
    assert_eq!(state_hash(&w), state_hash(&restored), "шагают бит-в-бит");
}

/// Две одинаковые партии дают один и тот же кластер: раскладка ломаной,
/// порядок клеток и раздача крестьян детерминированы.
#[test]
fn build_wall_is_deterministic() {
    let run = || {
        let mut w = world();
        let peasants: Vec<sim::UnitId> = (0..6)
            .map(|k| w.spawn(0, CLASS_PEASANT, Map::tile_center(12 + k, 26)))
            .collect();
        w.step(&[Command::BuildWall {
            owner: 0,
            class: WALL,
            vertices: vec![(12, 20), (18, 23), (24, 23)],
            builders: peasants,
        }]);
        for _ in 0..60 {
            w.step(&[]);
        }
        state_hash(&w)
    };
    assert_eq!(run(), run());
}

/// Мусорная команда не роняет ядро и ничего не делает: пустой список вершин,
/// не-стена, ворота, чужой класс.
#[test]
fn garbage_commands_are_ignored() {
    let mut w = world();
    for (class, vertices) in [
        (WALL, vec![]),
        (HOUSE, vec![(20, 20), (22, 20)]),
        (GATE, vec![(20, 20), (22, 20)]),
        (99, vec![(20, 20)]),
    ] {
        w.step(&[Command::BuildWall {
            owner: 0,
            class,
            vertices,
            builders: Vec::new(),
        }]);
    }
    assert!(w.walls.is_empty());
    assert_eq!(w.buildings_alive(), 0);
}

/// Ломаная не может стоить бесконечно: потолок клеток кластера — наша
/// страховка вместо `while (true)` оригинала (classes.script:3097).
#[test]
fn cluster_size_is_capped() {
    let m = Map::open(256, 256);
    let vertices: Vec<(i32, i32)> = (0..64)
        .map(|k| if k % 2 == 0 { (5, 250) } else { (250, 5) })
        .collect();
    assert!(wall::line_cells(&vertices, &m).len() <= wall::MAX_CELLS);
}

/// Fx не участвует в раскладке (она целочисленная), но позиция сегмента —
/// центр тайла (writewall.inc:53-54).
#[test]
fn segment_sits_in_the_tile_center() {
    let mut w = world();
    build(&mut w, 0, &[(20, 20)], Vec::new());
    let b = w.buildings.iter().find(|b| b.alive).unwrap();
    let aligned = b.aligned_pos(&w.building_classes[b.class as usize]);
    assert_eq!(aligned, V2::new(Fx::from_num(41) / 2, Fx::from_num(41) / 2));
}

// ---- 8. Доразведка N-S6 (спека §12) ---------------------------------------

/// §12.3: валидация каждого сегмента идёт ДВАЖДЫ — каждый кадр у призраков
/// (`_misc_GUIProgressPickedBldUID`, miscext2.script:1066-1080) и ещё раз на
/// коммите (`writewall.inc:37`). Между ними мир успевает измениться, и решает
/// ВТОРАЯ: план, снятый до появления дома, обещал сплошную стену, а команда
/// оставила на его месте дырку.
#[test]
fn commit_revalidates_the_cells_after_the_world_changed() {
    let mut w = world();
    let verts = [(14, 30), (26, 30)];
    let before = wall::line_plan(&w, 0, WALL, &verts);
    assert!(before.iter().all(|c| c.ok), "до дома трасса чиста");
    // Дом встаёт МЕЖДУ кадром предпросмотра и двойным кликом.
    w.place_building(0, HOUSE, Map::tile_center(20, 30))
        .unwrap();
    build(&mut w, 0, &verts, Vec::new());
    let tiles = wall_tiles(&w);
    assert!(
        !tiles.contains(&(20, 30)),
        "коммит увидел дом и пропустил клетку"
    );
    assert!(tiles.contains(&(14, 30)) && tiles.contains(&(26, 30)));
}

/// §12.3 и §12.10 п.11: лес под футпринтом сегмента ВЫРУБАЕТСЯ
/// (writewall.inc:100-118 — `baseid = nil` либо `res` типа `wood`/`none`,
/// окно `|d| < 0.75`), а камень не вырубается и сам не пускает сегмент
/// (общий цикл проверки места, misc.script:5002-5037).
#[test]
fn trees_under_the_wall_are_cut_stone_blocks_the_cell() {
    let mut w = world();
    let tree = w.spawn_resource_node(RES_WOOD, Map::tile_center(20, 20), 100);
    let stone = w.spawn_resource_node(RES_STONE, Map::tile_center(23, 20), 100);
    let plan = wall::line_plan(&w, 0, WALL, &[(19, 20), (24, 20)]);
    assert!(
        plan.iter().any(|c| c.tile == (20, 20) && c.ok),
        "дерево постановке не мешает"
    );
    assert!(
        plan.iter().any(|c| c.tile == (23, 20) && !c.ok),
        "камень клетку отклоняет"
    );
    build(&mut w, 0, &[(19, 20), (24, 20)], Vec::new());
    assert!(w.node(tree).is_none(), "дерево под сегментом вырублено");
    assert!(w.node(stone).is_some(), "камень остался на месте");
    assert!(!wall_tiles(&w).contains(&(23, 20)), "на камне дырка");
}

/// §12.8 п.20: стена, проведённая поверх УЖЕ СТОЯЩЕЙ стены, перекрытых клеток
/// не получает — в оригинале им не создают призрака вовсе
/// (miscext2.script:948-949), у нас тайл занят маской соседа и не проходит шаг
/// 1 блока стен (misc.script:4675-4681). Второго объекта на тайле не
/// появляется ни там, ни там.
#[test]
fn wall_over_own_wall_skips_the_taken_tiles() {
    let mut w = world();
    build(&mut w, 0, &[(20, 20), (24, 20)], Vec::new());
    assert_eq!(wall_tiles(&w).len(), 5);
    // Вторая ломаная идёт ровно по первой и на два тайла дальше.
    build(&mut w, 0, &[(22, 20), (26, 20)], Vec::new());
    let tiles = wall_tiles(&w);
    let mut uniq = tiles.clone();
    uniq.dedup();
    assert_eq!(uniq, tiles, "на тайле не больше одного сегмента");
    assert!(tiles.contains(&(25, 20)) && tiles.contains(&(26, 20)));
}

/// ОТСТУПЛЕНИЕ `gate-from-three-towers` (`coverage/improvements.ron`, решение
/// владельца 2026-08-21; спека §12.4 и §12.8 п.22). У оригинала три подряд
/// клетки с ОДИНАКОВЫМ спрайтом вне 0..3 (три «башни» 12) проваливаются мимо
/// `case` в `_misc_GetGateBaseSprite`, `newSprite` остаётся НОЛЬ
/// (misc.script:4047-4053) — кнопка апгрейда видна, деньги списываются, соседи
/// гибнут, а на месте среднего сегмента встаёт обычная прямая стена
/// (`_misc_GetSIDBySprite(0)` = `eurswa_02`, misc.script:4216). Мы этот баг
/// чиним: получаются ВОРОТА, ось — из хорды `p1 → p3`.
///
/// Раскладка ломаной трёх «башен» подряд не даёт (скорость поворота
/// ограничена), поэтому кластер доводится руками — так же, как он мог бы
/// сложиться в оригинале из нескольких изломов подряд.
#[test]
fn three_towers_upgrade_builds_a_real_gate() {
    let mut w = gate_world();
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    for c in w.walls[0].cells.iter_mut() {
        c.sprite = 12; // «башня» (classes.script:3037-3038)
    }
    let mid = w.walls[0].cells[1].building.unwrap();
    // Тройка лежит вдоль X: хорда (22,20) − (20,20) = (2,0) → dir8 = 2 →
    // `dir & 3` = 2 → ворота 14 «вдоль X» (та же таблица, что и у прямых,
    // misc.script:4050).
    assert_eq!(
        wall::gate_base_sprite(&w, mid),
        Some(14),
        "три «башни» дают ворота вдоль X, а не спрайт прямой стены"
    );
    let stone_before = w.resources(0)[RES_STONE as usize];
    w.step(&[Command::Upgrade {
        buildings: vec![mid],
        upgrade: 0,
    }]);
    for _ in 0..3 {
        w.step(&[]);
    }
    let survivors: Vec<u16> = w
        .buildings
        .iter()
        .filter(|b| b.alive)
        .map(|b| b.class)
        .collect();
    assert_eq!(survivors, vec![GATE], "на месте среднего сегмента — ворота");
    let seg = w.buildings.iter().find(|b| b.alive).unwrap();
    assert_eq!(
        seg.variation, 14,
        "вариация ворот = спрайт (`eursga_14`, misc.script:4230)"
    );
    assert!(seg.built, "upglevel > 0 достраивает ворота мгновенно");
    assert_eq!(
        stone_before - w.resources(0)[RES_STONE as usize],
        500 + 50,
        "цена та же: апгрейд плюс сегмент ворот"
    );
}

/// Ось ворот из трёх «башен» берётся из ГЕОМЕТРИИ, а не из спрайта: лесенка
/// «вправо-вниз-вправо» даёт хорду (1,1) → dir8 = 3 → `dir & 3` = 3 → ворота
/// 17 (диагональ). Это и есть то место, где отступление
/// `gate-from-three-towers` расходится с `case` оригинала
/// (misc.script:4047-4052).
#[test]
fn three_towers_gate_axis_comes_from_geometry() {
    let mut w = gate_world();
    // Клетки лесенкой: (20,20) → (21,20) → (21,21); хорда = (1,1).
    built_wall(&mut w, &[(20, 20), (21, 20)]);
    built_wall(&mut w, &[(21, 21)]);
    // Кластеры разные — сводим тройку в один руками (в оригинале так сложилась
    // бы ломаная с двумя изломами круче 45°). Клетки в кластер кладутся в
    // ОБРАТНОМ порядке (writewall.inc:27), поэтому первый разворачиваем.
    let mut cells = w.walls[0].cells.clone();
    cells.reverse();
    cells.push(w.walls[1].cells[0].clone());
    w.walls.truncate(1);
    w.walls[0].cells = cells;
    for c in w.walls[0].cells.iter_mut() {
        c.sprite = 12;
    }
    assert_eq!(w.walls[0].cells[1].tile, (21, 20));
    let mid = w.walls[0].cells[1].building.unwrap();
    assert_eq!(wall::gate_base_sprite(&w, mid), Some(17));
}

/// §12.4: `gbool_gui_gatefinished` (player.script:1587) — тик, в котором
/// достроились ворота, помечен, чтобы клиент не слал в ленту «У Вас потери»
/// за три снесённых апгрейдом сегмента (miscext2.script:4253). Флаг живёт
/// ровно один тик (`doprogress.inc:1737`).
#[test]
fn gate_upgrade_marks_the_tick_and_the_flag_lives_one_tick() {
    let mut w = gate_world();
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    assert!(!w.gate_finished, "в обычном тике флага нет");
    let mid = w.walls[0].cells[1].building.unwrap();
    // Апгрейд длится один кадр (`_misc_FramesToTime(1)` = 1/32 c,
    // country.script:632) — ворота встают в тот же тик, что и заказ.
    w.step(&[Command::Upgrade {
        buildings: vec![mid],
        upgrade: 0,
    }]);
    assert!(w.gate_finished, "тик сноса трёх сегментов помечен");
    assert_eq!(w.buildings.iter().filter(|b| b.alive).count(), 1);
    w.step(&[]);
    assert!(
        !w.gate_finished,
        "флаг живёт один тик (doprogress.inc:1737)"
    );
}

/// Кирпич N-C55: тот же взвод в МОНОТОННОМ `World::gate_events` — наш канал
/// доставки пометки кадру. Булев живёт один тик, а клиент сравнивает копии
/// мира с частотой кадра и тики пропускает, поэтому счётчик обязан пережить
/// следующий тик (спека `docs/spec/N-C55.md` §7, вариант A).
#[test]
fn gate_upgrade_bumps_the_monotonic_counter() {
    let mut w = gate_world();
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    let before = w.gate_events;
    let mid = w.walls[0].cells[1].building.unwrap();
    w.step(&[Command::Upgrade {
        buildings: vec![mid],
        upgrade: 0,
    }]);
    assert_eq!(w.gate_events, before + 1, "тик достройки ворот сосчитан");
    w.step(&[]);
    assert!(!w.gate_finished, "булев погас");
    assert_eq!(w.gate_events, before + 1, "счётчик не гаснет никогда");
}

/// §9 п.2: `gbool_gui_gatefinished := True` стои́т ПЕРВОЙ строкой процедуры
/// (player.script:1587), а проверка выполнимости `_misc_GetGateBaseSprite` —
/// только на :1590. Значит неудачная попытка (крайний сегмент кластера
/// воротами стать не может, misc.script:4007) всё равно помечает тик, и стена
/// остаётся цела.
#[test]
fn failed_gate_attempt_still_marks_the_tick() {
    let mut w = gate_world();
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    let end = w.walls[0].cells[0].building.unwrap();
    assert_eq!(
        wall::gate_base_sprite(&w, end),
        None,
        "крайняя клетка кластера воротами не станет"
    );
    let before = w.gate_events;
    w.step(&[Command::Upgrade {
        buildings: vec![end],
        upgrade: 0,
    }]);
    assert!(w.gate_finished, "флаг взведён до проверки выполнимости");
    assert_eq!(w.gate_events, before + 1, "счётчик — там же, где флаг");
    assert_eq!(
        w.buildings.iter().filter(|b| b.alive).count(),
        3,
        "ранний return: стена цела, ворот нет"
    );
}

/// §12.4 и §12.8 п.23: повторный апгрейд ворот отклоняется гейтом
/// `upgrade.level = individual.upglevel + 2` (writeupgrade.inc:47): у ворот
/// `upglevel = 1`, а запись несёт `level = 2`. Ресурсы не тратятся.
#[test]
fn second_gate_upgrade_is_refused_and_costs_nothing() {
    let mut w = gate_world();
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    let mid = w.walls[0].cells[1].building.unwrap();
    w.step(&[Command::Upgrade {
        buildings: vec![mid],
        upgrade: 0,
    }]);
    for _ in 0..3 {
        w.step(&[]);
    }
    let gate_id = w.walls[0].cells[1].building.unwrap();
    assert_eq!(w.building(gate_id).unwrap().upg_level, 1);
    let stone_before = w.resources(0)[RES_STONE as usize];
    w.step(&[Command::Upgrade {
        buildings: vec![gate_id],
        upgrade: 0,
    }]);
    for _ in 0..3 {
        w.step(&[]);
    }
    assert_eq!(
        w.resources(0)[RES_STONE as usize],
        stone_before,
        "заказ отклонён, 500 камня на месте"
    );
    assert_eq!(w.buildings.iter().filter(|b| b.alive).count(), 1);
    assert_eq!(w.building(gate_id).unwrap().upg_level, 1);
}

/// §12.4 (ИСПРАВЛЕНО кругом 2 N-K11, разведка §12.4 ошибалась): ворота
/// ЗАКРЫТЫ С ПЕРВОГО КАДРА, недострой в том числе. `initial.inc:285-287` зовёт
/// `_misc_OpenCloseGates(myHnd, False, true)` безусловно при рождении любого
/// объекта с `bgate`, а ветка «открыть» (ontagstates.inc:224-225) вложена в
/// `essential_none` (:196) — у недостроя `essential = birth`
/// (unit.script:6605), и это реакция КНОПКИ у готовых ворот, а не стадия
/// стройки. Достройка проём не трогает: переход в `essential_none |
/// visual_none` закрывает уже закрытое (:211-212).
#[test]
fn gate_foundation_is_closed_from_the_first_frame() {
    let mut w = world();
    let id = w
        .place_foundation(0, GATE, Map::tile_center(20, 20))
        .expect("фундамент ворот");
    // Проём ворот 14 — полуклетки между столбами (miscext2.script:1640-1644);
    // статический футпринт `100001` их не занимает, поэтому счётчик занятости
    // на них — это ровно створки.
    let anchor = w.building(id).unwrap().anchor;
    let busy = |w: &World| {
        sim::building::gate_passage(14)
            .into_iter()
            .filter(|(dx, dz)| w.map.occupancy_half(anchor.0 + dx, anchor.1 + dz) > 0)
            .count()
    };
    let all = sim::building::gate_passage(14).len();
    assert!(!w.building(id).unwrap().built, "это недострой");
    assert_eq!(busy(&w), all, "фундамент ворот перекрывает проём");
    // Кнопка до достройки карту не меняет: «закрыть» уже закрытое — не
    // операция (`gate_open` уже false).
    assert!(!sim::building_combat::set_gate(&mut w, id, false));
    assert_eq!(busy(&w), all);
    // Достройка оставляет ворота закрытыми и НЕ занимает проём второй раз.
    w.buildings[id.index as usize].hp = 32_000;
    w.step(&[]);
    assert!(w.building(id).unwrap().built);
    assert!(
        !w.building(id).unwrap().gate_open,
        "закрыты (initial.inc:287)"
    );
    assert_eq!(busy(&w), all, "проём перекрыт ровно один раз");
    // Открыть — проём свободен; закрыть — снова занят; снос открывает проход
    // (ontagstates.inc:89-90).
    assert!(sim::building_combat::set_gate(&mut w, id, true));
    assert_eq!(busy(&w), 0, "открытые ворота пропускают всех");
    assert!(sim::building_combat::set_gate(&mut w, id, false));
    assert_eq!(busy(&w), all);
    w.demolish_building(id);
    assert_eq!(busy(&w), 0, "смерть ворот открывает проход");
}

/// ОТСТУПЛЕНИЕ `repair-chain-damaged-segment` (`coverage/improvements.ron`,
/// решение владельца 2026-08-21; спека §12.5 и §12.8 п.24). У оригинала
/// `TestWallToConstruct` требует `(not bbuilt) or (maxhp < hp)`
/// (unit.script:9156), а `maxhp < hp` у повреждённой стены не бывает — цепочка
/// ремонта пуста, и каждый сегмент чинится отдельным ПКМ. У нас условие
/// написано так, как автор имел в виду (`hp < maxhp`): дочинив сегмент,
/// крестьянин сам берётся за соседний повреждённый.
#[test]
fn repair_chain_picks_up_a_damaged_neighbour() {
    let mut w = world();
    built_wall(&mut w, &[(20, 20), (22, 20)]);
    let first = w.walls[0].cells[0].building.unwrap();
    let neighbour = w.walls[0].cells[1].building.unwrap();
    let p = w.spawn(0, CLASS_PEASANT, open_builder_point(&w, first));
    // Оба повреждены, чинить приказано только первому.
    w.damage_building(first, 40);
    w.damage_building(neighbour, 40);
    w.step(&[Command::Repair {
        units: vec![p],
        target: first,
    }]);
    let maxhp = w.building_classes[WALL as usize].maxhp;
    for _ in 0..400 {
        w.step(&[]);
        if w.building(first).unwrap().hp >= maxhp {
            break;
        }
    }
    assert_eq!(w.building(first).unwrap().hp, maxhp, "первый дочинен");
    w.step(&[]);
    match w.unit(p).unwrap().order {
        Order::Build { target, repair, .. } => {
            assert_eq!(target, neighbour, "цепочка перешла на повреждённого соседа");
            assert!(repair, "тип приказа тот же (miscext.script:349)");
        }
        o => panic!("цепочка ремонта пуста: {o:?}"),
    }
    for _ in 0..400 {
        w.step(&[]);
        if w.building(neighbour).unwrap().hp >= maxhp {
            break;
        }
    }
    assert_eq!(
        w.building(neighbour).unwrap().hp,
        maxhp,
        "сосед дочинен без второго приказа"
    );
}

/// Обратная сторона того же отступления: цепочка СТРОЙКИ повреждённые
/// сегменты по-прежнему не берёт. Приказ `build` по достроенной стене кончается
/// на первом же тике (`if (not bRepair) and (TObj(pTrgObj).bbuilt)`,
/// unit.script:9416) и снова отдаёт `gc_result_trybuild_buildwall`
/// (:9436-9437), так что крестьянин прыгал бы по соседям вечно. Достроив
/// последний недострой, он встаёт.
#[test]
fn build_chain_ignores_damaged_neighbours() {
    let mut w = world();
    let p = w.spawn(0, CLASS_PEASANT, Map::tile_center(20, 21));
    // `ukrwwa` вне Украины — 16 ударов, иначе стройка не влезает в тест.
    w.step(&[Command::BuildWall {
        owner: 0,
        class: WALL_UKR,
        vertices: vec![(20, 20), (22, 20)],
        builders: vec![p],
    }]);
    let first = match w.unit(p).unwrap().order {
        Order::Build { target, .. } => target,
        o => panic!("нет приказа стройки: {o:?}"),
    };
    // Оба соседа достроены, один из них повреждён.
    let maxhp = w.building_classes[WALL_UKR as usize].maxhp;
    let others: Vec<sim::BuildingId> = w.walls[0]
        .cells
        .iter()
        .filter_map(|c| c.building)
        .filter(|&id| id != first)
        .collect();
    for &id in &others {
        w.buildings[id.index as usize].hp = maxhp;
    }
    w.step(&[]);
    let neighbour = others[0];
    w.damage_building(neighbour, 40);
    for _ in 0..2000 {
        w.step(&[]);
        if w.building(first).unwrap().built {
            break;
        }
    }
    assert!(w.building(first).unwrap().built, "свой сегмент достроен");
    w.step(&[]);
    w.step(&[]);
    assert!(
        matches!(w.unit(p).unwrap().order, Order::Idle),
        "стройка на повреждённого соседа не переходит: {:?}",
        w.unit(p).unwrap().order
    );
    assert_eq!(w.building(neighbour).unwrap().hp, maxhp - 40);
}

/// §12.5: цепочка после ремонта формально РАБОТАЕТ — просто её предикат
/// пропускает только НЕДОСТРОЕННЫЕ сегменты (unit.script:9156, первая половина
/// условия). Дочинив свой сегмент, крестьянин уходит достраивать соседний
/// недострой (miscext.script:343-350 зовёт `_player_OrderUnitsToBuild` с тем же
/// `bRepair`, а `_unit_TryBuild` на недострое продолжает бить).
#[test]
fn repair_chain_moves_to_an_unfinished_neighbour() {
    let mut w = world();
    build(&mut w, 0, &[(20, 20), (22, 20)], Vec::new());
    let first = w.walls[0].cells[0].building.unwrap();
    let p = w.spawn(0, CLASS_PEASANT, open_builder_point(&w, first));
    // Готов ТОЛЬКО первый сегмент; соседи остаются фундаментами.
    let maxhp = w.building_classes[WALL as usize].maxhp;
    w.buildings[first.index as usize].hp = maxhp;
    w.step(&[]);
    w.damage_building(first, 40);
    w.step(&[Command::Repair {
        units: vec![p],
        target: first,
    }]);
    for _ in 0..400 {
        w.step(&[]);
        if w.building(first).unwrap().hp >= maxhp {
            break;
        }
    }
    assert_eq!(w.building(first).unwrap().hp, maxhp);
    w.step(&[]);
    match w.unit(p).unwrap().order {
        Order::Build { target, .. } => assert_ne!(target, first, "ушёл на недострой"),
        o => panic!("цепочка не сработала: {o:?}"),
    }
}

/// **Стена не меняет владельца** (`capture-ally-army.md` §8 п. 8). В оригинале
/// у стены своя ветка захвата (`_unit_SearchCapturersForWall`,
/// unit.script:4666-4691), и успех в ней означает не переход, а `bDie := True`
/// (miscext.script:1106-1109). Ветка не перенесена (долг Я3), поэтому у нас
/// стена и её НЕДОСТРОЙ выведены из проверки захвата: «ничего не происходит»
/// ближе к оригиналу, чем «стена стала вражеской».
#[test]
fn a_wall_never_changes_hands() {
    // Класс захватчика: не крестьянин и не захватываемый ⇒ `bcancapture`
    // (unit.script:2097). Оружия у него нет — сцена про захват, не про урон.
    let mut classes = unit_classes();
    let mut soldier = classes[0].clone();
    soldier.sid = "musketeer".into();
    soldier.usage = 21; // gc_obj_usage_shooter (dmscript.global:328)
    classes.push(soldier);
    let mut w = World::new(7, Map::open(48, 48), classes).with_building_classes(vec![
        stone_wall(),
        ukr_wall(),
        gate(),
        house(),
    ]);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    // Недострой стены игрока 0 (строителей не даём — фундамент так и стоит).
    build(&mut w, 0, &[(20, 20)], Vec::new());
    let seg = w.walls[0].cells[0].building.expect("сегмент поставлен");
    assert!(!w.building(seg).unwrap().built, "это недострой");
    // Враг вплотную: 1 тайл — глубоко внутри радиуса захвата 4.0125.
    w.spawn(1, 1, V2::new(Fx::from_num(21), Fx::from_num(20)));
    for _ in 0..80 {
        w.step(&[]);
    }
    assert_eq!(
        w.building(seg).map(|b| b.owner),
        Some(0),
        "стену нельзя ни забрать, ни потерять по захвату"
    );
}
