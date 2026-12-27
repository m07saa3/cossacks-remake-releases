//! «Стоп» по ПОСТРОЙКЕ — кирпич N-K117.
//!
//! Спека — `docs/spec/script-sweep.md` §4.4. Приёмник приказа
//! `units/global.inc/readstop.inc:19-20` гоняет по всему списку выделенного
//! один фильтр:
//!
//! ```text
//! if (not _unit_IsBuilding(hnd)) or (_unit_GetUsage(hnd)=gc_obj_usage_tower) then
//! _unit_Stop(hnd);
//! ```
//!
//! Тот же фильтр стои́т в локальной ветке `_player_StopSelectedUnits`
//! (`player.script:569`), то есть он не сетевая частность. Планка сверки —
//! **data**: каждое число со ссылкой `файл:строка`, допуск ноль.

use sim::building::{BuildingClass, BuildingId, USAGE_TOWER};
use sim::class::UnitClass;
use sim::{Command, Fx, Map, World, V2};

fn v(x: i64, y: i64) -> V2 {
    V2::new(Fx::from_num(x), Fx::from_num(y))
}

/// Реальные классы из `extracted/*.ron`; None — экстрактор не гонялся.
fn real() -> Option<(Vec<UnitClass>, Vec<BuildingClass>)> {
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
        let (classes, buildings) = real()?;
        let mut w =
            World::new(7, Map::open(96, 96), classes.clone()).with_building_classes(buildings);
        // Выстрел башни стоит железа и угля и требует золота на счету
        // (unit.script:1705-1706, 8185-8221) — этот файл не про нехватку.
        for p in 0..3u8 {
            w.set_resources(p, [100_000; sim::NUM_RESOURCES]);
        }
        Some(Fix { w, classes })
    }

    fn bcls(&self, sid: &str) -> u16 {
        sim::classgen::building_index(&self.w.building_classes, sid)
            .unwrap_or_else(|| panic!("нет здания {sid}"))
    }

    /// Поставить здание без проверки места: порт этим тестам нужен на суше.
    fn put(&mut self, owner: u8, sid: &str, x: i64, y: i64) -> BuildingId {
        let c = self.bcls(sid);
        self.w
            .place_building_forced(owner, c, v(x, y))
            .unwrap_or_else(|| panic!("{sid} не встал"))
    }

    fn spawn(&mut self, owner: u8, sid: &str, x: i64, y: i64) -> sim::UnitId {
        let c = sim::classgen::class_index(&self.classes, sid)
            .unwrap_or_else(|| panic!("нет класса {sid}"));
        self.w.spawn(owner, c, v(x, y))
    }
}

/// Ловушка кирпича: башня опознаётся по `usage`, а не по имени и не по
/// наличию оружия. `gc_obj_usage_tower = 5` (`dmscript.global:312`)
/// присваивается ровно в двух местах — `<common>tow` (`unit.script:2224`) и
/// блокгауз `misblg`/`misblg2` (`unit.script:2540`). Португальский порт
/// `porpor` СТРЕЛЯЕТ и несёт `bartprepare` (`unit.script:2171`), но его
/// usage — `gc_obj_usage_port = 19` (`dmscript.global:326`).
#[test]
fn tower_is_recognised_by_usage_not_by_weapon() {
    let Some(f) = Fix::new() else { return };
    for sid in ["eurtow", "rustow", "turtow"] {
        assert_eq!(
            f.w.building_classes[f.bcls(sid) as usize].usage,
            USAGE_TOWER,
            "{sid}: SetObjBuildingBaseSettings(…, gc_obj_usage_tower), unit.script:2224"
        );
    }
    let por = &f.w.building_classes[f.bcls("porpor") as usize];
    assert!(por.bartprepare, "porpor стреляет (unit.script:2171)");
    assert_ne!(
        por.usage, USAGE_TOWER,
        "порт — не башня: стрельба к usage отношения не имеет"
    );
    assert_ne!(
        f.w.building_classes[f.bcls("eursto") as usize].usage,
        USAGE_TOWER
    );
}

/// Наблюдаемое: башня, которой велели обстреливать точку, после «стоп»
/// приказ теряет и стрелять перестаёт.
///
/// 15 тайлов — внутри окна башни `[550, 1500]` px = `[10.31, 28.12]` тайла
/// (`SetObjBaseWeapon(…, 550, 1500, …)`, `unit.script:2227`).
#[test]
fn stop_cancels_the_towers_shelling_order() {
    let Some(mut f) = Fix::new() else { return };
    let tower = f.put(0, "eurtow", 20, 20);
    let tower_point = f.w.building(tower).unwrap().pos() + v(9, 12);
    f.w.step(&[Command::AttackPointBuildings {
        buildings: vec![tower],
        point: tower_point,
    }]);
    let mut fired = 0usize;
    for _ in 0..4 {
        f.w.step(&[]);
        fired = fired.max(sim::projectile::alive(&f.w));
    }
    assert!(fired > 0, "до «стоп» башня обязана стрелять");

    f.w.step(&[Command::StopBuildings {
        buildings: vec![tower],
    }]);
    assert_eq!(
        f.w.building(tower).unwrap().attack_point,
        None,
        "`_unit_Stop` сносит приказ обстрела (unit.script:4767-4774)"
    );
    // Снаряды, уже летящие, досчитывают своё; новых быть не должно.
    for _ in 0..60 {
        f.w.step(&[]);
    }
    assert_eq!(
        sim::projectile::alive(&f.w),
        0,
        "после «стоп» башня по точке больше не бьёт"
    );
}

/// Прочим зданиям «стоп» не делает НИЧЕГО — ни действия, ни отказа. Проверяем
/// на единственной небашне, у которой вообще есть что снимать: португальский
/// порт `porpor` приказ обстрела берёт (`bartprepare`, `unit.script:2171`,
/// гейта «не здание» у `_player_OrderUnitsToAttackPoint` нет,
/// `player.script:2456`), а «стоп» игнорирует — `usage` у него не башенный.
#[test]
fn stop_leaves_every_other_building_alone() {
    let Some(mut f) = Fix::new() else { return };
    let tower = f.put(0, "eurtow", 20, 20);
    let tower_point = f.w.building(tower).unwrap().pos() + v(9, 12);
    let port = f.put(0, "porpor", 20, 60);
    let port_point = f.w.building(port).unwrap().pos() + v(9, 12);
    let store = f.put(0, "eursto", 20, 80);
    // Каждому — своя точка внутри СВОЕГО окна `[550, 1500]` px = `[10.31,
    // 28.12]` тайла: у порта окно то же (`SetObjBaseWeapon(…, 550, 1500, …)`,
    // unit.script:2227 — башня, :2158 — порт).
    f.w.step(&[
        Command::AttackPointBuildings {
            buildings: vec![tower],
            point: tower_point,
        },
        Command::AttackPointBuildings {
            buildings: vec![port],
            point: port_point,
        },
    ]);
    assert_eq!(f.w.building(port).unwrap().attack_point, Some(port_point));

    f.w.step(&[Command::StopBuildings {
        buildings: vec![tower, port, store],
    }]);
    assert_eq!(f.w.building(tower).unwrap().attack_point, None, "башня");
    assert_eq!(
        f.w.building(port).unwrap().attack_point,
        Some(port_point),
        "порт «стоп» не слушает (readstop.inc:19)"
    );
    assert!(f.w.building(store).unwrap().alive, "складу — ничего");
}

/// Второе, что снимает `_unit_Stop`, — боевая цель: `_unit_SetSTO(goHnd, 0)`
/// (`unit.script:4771`). Через `World::step` это не наблюдается: приказы
/// применяются ДО фазы зданий, и башня в тот же тик выберет того же врага
/// заново (`_unit_DoSearchVictim`, `bld/nothing.inc:426-436`) — ровно как в
/// оригинале. Поэтому цель проверяется на самом приёмнике приказа.
#[test]
fn stop_drops_the_towers_current_target() {
    let Some(mut f) = Fix::new() else { return };
    let tower = f.put(0, "eurtow", 20, 20);
    let port = f.put(0, "porpor", 20, 60);
    // Враг на 15 тайлах — внутри окна башни (unit.script:2227).
    f.spawn(1, "musketeer", 35, 20);
    f.spawn(1, "musketeer", 35, 60);
    for _ in 0..3 {
        f.w.step(&[]);
    }
    assert!(
        f.w.building(tower).unwrap().chase.is_some(),
        "башня обязана сама выбрать цель"
    );
    let port_target = f.w.building(port).unwrap().chase;
    assert!(
        port_target.is_some(),
        "порт тоже выбирает цель сам — иначе проверять было бы нечего"
    );

    assert!(sim::building_combat::stop(&mut f.w, tower), "приказ принят");
    assert_eq!(f.w.building(tower).unwrap().chase, None, "цель снята");
    assert!(
        !sim::building_combat::stop(&mut f.w, port),
        "порт приказ не принимает"
    );
    assert_eq!(
        f.w.building(port).unwrap().chase,
        port_target,
        "у порта цель не тронута"
    );
}
