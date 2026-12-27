//! Взрыв обломков при смерти здания — `_unit_DoExplosion`, ветка зданий
//! (`lib/unit.script:11420-11516`), кирпич N-R1-e.
//!
//! Планка сверки — **data**: числа со ссылкой `файл:строка` на Steam-копию
//! (пути от `D:\SteamLibrary\steamapps\common\Cossacks 3\data\`).
//! Спека — `docs/spec/revision-lib-sweep.md` §4.4, разбор расхождений —
//! `docs/design/nr1e-building-debris.md`.

use sim::building::{BuildingClass, BuildingId, Footprint, USAGE_WEAKWALL};
use sim::class::{UnitClass, NUM_KINDS};
use sim::production::COST_PERCENT_BASE;
use sim::weapon::{W_DEBRISSTONE, W_PUEXPBUILDINGDEATH, W_SMALL2};
use sim::{Fx, Map, World, NUM_RESOURCES};

/// Пехотинец с запасом здоровья заведомо больше одного обломка (300) и
/// меньше вспышки (900) — чтобы обе ветки списка были различимы.
fn footman() -> UnitClass {
    UnitClass {
        sid: "pikeman".into(),
        maxhp: 100_000,
        speed: Fx::ZERO,
        radius: Fx::from_num(3) / 16,
        protection: [0; NUM_KINDS],
        price: [0; NUM_RESOURCES],
        weapon: None,
        // Короткий найм: длительность к делу не относится, а тик дорог.
        build_ticks: 2,
        cost_percent: COST_PERCENT_BASE,
        fishing: Default::default(),
        mercenary: false,
        usage: 20,
        aiforce: 0,
        shield: 0,
        material: sim::class::MATERIAL_BODY,
        kmask: sim::class::mmask(sim::class::MATERIAL_BODY),
        unit_lock: 0,
        artind: -1,
        turn_step: Fx::from_num(11125) / 1000,
        move_turn_step: Fx::from_num(11125) / 1000,
        move_step_interval_ms: 25,
        bcapture: false,
        bartprepare: false,
        shot_cost: [0; NUM_RESOURCES],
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
    }
}

fn house() -> BuildingClass {
    let mut c = BuildingClass::simple("aushou", 4000, Footprint::rect(4, 4));
    // `clearance` (зазор `bwall`) обнулён: тесты ставят здания вплотную, а
    // сам зазор к взрыву отношения не имеет.
    c.clearance = 0;
    c
}

/// Сосед в одну полуклетку — чтобы встать вплотную к футпринту ратуши.
fn shed() -> BuildingClass {
    let mut c = BuildingClass::simple("eursto", 10_000, Footprint::single());
    c.clearance = 0;
    c
}

fn world_with(cls: Vec<BuildingClass>) -> World {
    let mut w = World::new(2, Map::open(64, 64), vec![footman()]).with_building_classes(cls);
    w.set_resources(0, [1_000_000; NUM_RESOURCES]);
    w
}

/// Убить здание и дать обломкам долететь: hp в ноль, один шаг (фаза смертей
/// зданий живёт в `combat::apply_deaths`, туда же врезан взрыв) и ещё 13 —
/// отложенные точки `POINTOTVZRIV` вспышки `PUEXPBUILDINGDEATH` бьют через
/// 0.275…0.64 с (`miscext2.script:703-704`, кирпич N-K96), то есть не
/// позже 13 тиков после взрыва.
fn kill_building(w: &mut World, id: BuildingId) {
    w.set_hp(sim::world::Target::Building(id), 0);
    for _ in 0..14 {
        w.step(&[]);
    }
}

/// Список `gDestructListBuilding` (weapon.script:614-617) и параметры его
/// снарядов (weapon.script:367, 381, 377) — числа, допуск ноль.
#[test]
fn destruct_list_weapons_match_the_script() {
    let cat = sim::weapon::catalog();
    let flash = &cat[W_PUEXPBUILDINGDEATH as usize];
    assert_eq!(flash.sid, "PUEXPBUILDINGDEATH");
    assert_eq!(flash.damage, 900, "weapon.script:367");
    // `_misc_PixelsToTiles(10)` = 10/53.3333 тайла.
    assert_eq!(flash.radius, Fx::from_num(10) * 3 / 160);
    assert_eq!(flash.childs, vec![sim::weapon::W_POINTOTVZRIV]);
    assert_eq!(
        (flash.child_min, flash.child_max),
        (30, 40),
        "weapon.script:554"
    );

    let stone = &cat[W_DEBRISSTONE as usize];
    assert_eq!(stone.sid, "debrisstone", "регистр как в weapon.script:381");
    assert_eq!(stone.damage, 300, "weapon.script:381");
    assert_eq!(stone.radius, Fx::from_num(15) * 3 / 160);
    assert_eq!(stone.childs, vec![W_SMALL2], "weapon.script:566");
    assert_eq!((stone.child_min, stone.child_max), (1, 1));

    let dust = &cat[W_SMALL2 as usize];
    assert_eq!(dust.sid, "SMALL2");
    assert_eq!(dust.damage, 10, "weapon.script:377");
    assert!(dust.childs.is_empty(), "своей строки childs у SMALL2 нет");
}

/// Главное следствие: смерть здания убивает пехоту, стоящую на его
/// футпринте. У нас этого не было — здание умирало бесшумно.
#[test]
fn a_dying_building_hurts_units_standing_on_its_footprint() {
    let mut w = world_with(vec![house()]);
    let b = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    let pos = w.building(b).unwrap().pos();
    let victim = w.spawn(1, 0, pos);
    let before = w.unit(victim).unwrap().hp;
    kill_building(&mut w, b);
    assert!(
        w.unit(victim).unwrap().hp < before,
        "чужой на футпринте получил урон обломками"
    );
}

/// Урон идёт по площади (`_misc_DoRoundDamage`), а она СВОИХ не различает
/// (miscext2.script:589): ратуша, умирая, бьёт собственную пехоту.
///
/// Юнит здесь ровно один: у каждого снаряда списка потолок площади
/// (`round_damage_cap`) невелик, и двое в одной точке отняли бы друг у друга
/// попадания — тест мерил бы потолок, а не дружественный огонь.
#[test]
fn the_blast_does_not_spare_its_own_owner() {
    let mut w = world_with(vec![house()]);
    let b = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    let pos = w.building(b).unwrap().pos();
    let mine = w.spawn(0, 0, pos);
    let before = w.unit(mine).unwrap().hp;
    kill_building(&mut w, b);
    assert!(w.unit(mine).unwrap().hp < before);
}

/// Юнит вдалеке от футпринта не задет: радиус самого крупного снаряда списка
/// — 15 px = 0.28 тайла (weapon.script:381).
#[test]
fn debris_does_not_reach_across_the_map() {
    let mut w = world_with(vec![house()]);
    let b = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    let far = w.spawn(1, 0, Map::tile_center(40, 40));
    let before = w.unit(far).unwrap().hp;
    kill_building(&mut w, b);
    assert_eq!(w.unit(far).unwrap().hp, before);
}

/// Слабая стена не взрывается никогда (`usage <> gc_obj_usage_weakwall`,
/// unit.script:11427).
#[test]
fn a_weak_wall_does_not_explode() {
    let mut cls = house();
    cls.usage = USAGE_WEAKWALL;
    let mut w = world_with(vec![cls]);
    let b = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    let pos = w.building(b).unwrap().pos();
    let near = w.spawn(1, 0, pos);
    let before = w.unit(near).unwrap().hp;
    kill_building(&mut w, b);
    assert_eq!(w.unit(near).unwrap().hp, before, "слабая стена молчит");
}

/// Гейт вызова (`units/building.inc/ontagstates.inc:309-311`): недострой
/// взрывается, только если дошёл до `visual_stage_2/3`, то есть прогресса
/// 0.5 (спека §4.4). Свежий котлован умирает беззвучно.
#[test]
fn an_unfinished_building_below_half_progress_does_not_explode() {
    let mut w = world_with(vec![house()]);
    let b = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    // Здание из `place_building` рождается достроенным — откатываем его в
    // недострой на четверти прогресса.
    w.buildings[b.index as usize].built = false;
    w.buildings[b.index as usize].build_progress = Fx::ONE / 4;
    let pos = w.building(b).unwrap().pos();
    let near = w.spawn(1, 0, pos);
    let before = w.unit(near).unwrap().hp;
    kill_building(&mut w, b);
    assert_eq!(w.unit(near).unwrap().hp, before, "котлован не взрывается");
}

/// Та же половина прогресса с другой стороны: недострой со `stage_2` уже
/// взрывается — иначе гейт легко «починить» в глухое «недострой молчит».
#[test]
fn an_unfinished_building_at_half_progress_does_explode() {
    let mut w = world_with(vec![house()]);
    let b = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    w.buildings[b.index as usize].built = false;
    w.buildings[b.index as usize].build_progress = Fx::ONE / 2;
    let pos = w.building(b).unwrap().pos();
    let near = w.spawn(1, 0, pos);
    let before = w.unit(near).unwrap().hp;
    kill_building(&mut w, b);
    assert!(w.unit(near).unwrap().hp < before);
}

/// Урон по площади НИКОГДА не задевает здания (`not TObjProp.bbuilding` в
/// `_misc_DoRoundDamage`, miscext2.script:589).
///
/// Свидетель обязателен: соседняя постройка стоит В ЗОНЕ взрыва (юнит на её
/// клетке урон получает), а сама не теряет ни очка.
#[test]
fn the_blast_never_touches_buildings() {
    let mut w = world_with(vec![house(), shed()]);
    let a = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
    // Якорь ратуши — полуклетка 41 (`half_of(20.5)`), футпринт 4x4 занимает
    // 39..42; сосед встаёт в 43-ю, вплотную. Ближайшая четверть взрыва
    // (21.25 + 0.375 = 21.625) отстоит от центра соседа (21.75) на 0.125
    // тайла — внутри радиуса debrisstone 15 px = 0.28125.
    let next = sim::map::half_cell_center(43, 41);
    let b = w.place_building(0, 1, next).unwrap();
    let witness = w.spawn(1, 0, next);
    let (bhp, uhp) = (w.building(b).unwrap().hp, w.unit(witness).unwrap().hp);
    kill_building(&mut w, a);
    assert!(
        w.unit(witness).unwrap().hp < uhp,
        "свидетель на клетке соседа урон получил — значит взрыв дотянулся"
    );
    assert_eq!(
        w.building(b).unwrap().hp,
        bhp,
        "а само здание не потеряло ни очка"
    );
}

/// Взрыв детерминирован: два одинаковых мира дают один и тот же урон.
#[test]
fn the_explosion_is_deterministic() {
    let run = || {
        let mut w = world_with(vec![house()]);
        let b = w.place_building(0, 0, Map::tile_center(20, 20)).unwrap();
        let pos = w.building(b).unwrap().pos();
        let v = w.spawn(1, 0, pos);
        kill_building(&mut w, b);
        (w.unit(v).unwrap().hp, sim::snapshot::state_hash(&w))
    };
    assert_eq!(run(), run());
}
