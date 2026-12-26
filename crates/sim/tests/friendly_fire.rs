//! Гейты стрельбы «свои на линии огня» — кирпич N-R1-f.
//!
//! Спека — `docs/spec/friendly-fire-gates.md`, исполнители оригинала:
//! `_misc_IsBuildingInRay` (`misc.script:2241-2380`),
//! `_unit_CheckFriendlyFireExplosion` (`unit.script:5290-5332`),
//! `_unit_CheckFriendlyFireCannister` (`:5336-5441`). Планка сверки —
//! **data**: каждое число со ссылкой `файл:строка`, допуск ноль.
//!
//! Здесь проверяется ПРОВОДКА (кто, когда и какой ценой отказывается
//! стрелять); арифметика самих гейтов — юнит-тесты
//! `crates/sim/src/friendlyfire.rs`.
//!
//! # Чем меряется «выстрелил»
//!
//! Не уроном: у орудий есть разброс (`225`…`300` px, unit.script:1708,
//! :1744), и одиночное ядро в пикинёра на 15–24 тайлах чаще мажет, чем
//! попадает. Меряется РАСХОДОМ: `_unit_ApplyWeaponCost` списывает железо и
//! уголь ровно в момент состоявшегося выстрела (unit.script:7429-7451), а
//! отказавший по гейту не платит ничего (§8 п. 3). Пушка платит 20 Fe + 40 C
//! (:1705-1706), гаубица 20 + 100 (:1741-1742), башня 10 + 30 (:2229-2230).
//! (Ссылки на цену уточнены судьёй N-R1-f 2026-09-03: на :1708-1709 лежит
//! разброс и fxshot, а не стоимость выстрела.)

use sim::building::{BuildingClass, BuildingId};
use sim::class::UnitClass;
use sim::{Command, Fx, Map, Target, UnitId, World, V2};

/// `attackdelay := MaxFloat(attackdelay, 1)` — секунда игрового времени
/// (`unit.script:8280`, у здания `:8536`) в тиках. Константа ядра приватна
/// (`combat::fire::OBSTACLE_DELAY_TICKS`), поэтому здесь она выражена через
/// частоту тика.
const REFUSAL_TICKS: u16 = sim::TICK_RATE as u16;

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
        let (classes, buildings) = real()?;
        let mut w =
            World::new(1, Map::open(96, 96), classes.clone()).with_building_classes(buildings);
        // Выстрел орудия стоит железа и угля (unit.script:1705-1706).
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

    /// Свидетель сцены: стои́т на месте и сам никого не ищет
    /// (`bstandground`, `bsearchenemy := False`, nothing.inc:181). Ставится
    /// ПРЯМО в поля, без `step`: у башни перезарядка стартует с нуля, и лишний
    /// тик до расстановки декораций успел бы стать выстрелом.
    fn calm(&mut self, id: UnitId) {
        let u = &mut self.w.units[id.index as usize];
        u.stand_ground = true;
        u.search_enemy = false;
    }

    /// Тот же покой, но с автопоиском: стрелок сцены стои́т, а цель ищет сам.
    fn hold(&mut self, id: UnitId) {
        self.w.units[id.index as usize].stand_ground = true;
    }

    fn house(&mut self, owner: u8, sid: &str, x: i64, y: i64) -> BuildingId {
        let c = sim::classgen::building_index(&self.w.building_classes, sid)
            .unwrap_or_else(|| panic!("нет здания {sid}"));
        self.w
            .place_building(owner, c, V2::new(Fx::from_num(x), Fx::from_num(y)))
            .expect("здание встало")
    }

    fn cooldown(&self, id: UnitId) -> u16 {
        self.w.unit(id).map_or(0, |u| u.cooldown)
    }

    fn res(&self, owner: u8) -> [i64; sim::NUM_RESOURCES] {
        self.w.resources(owner)
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.w.step(&[]);
        }
    }

    fn attack(&mut self, who: UnitId, trg: UnitId) {
        self.w.step(&[Command::Attack {
            units: vec![who],
            target: Target::Unit(trg),
        }]);
    }
}

// ---- §8 п. 1: гейт висит на ОРУЖИИ ---------------------------------------

/// `bcheckfriendonline` снят у `SHOTMUSKET` (weapon.script:485) и оставлен у
/// ядра пушки `PPOINTT`: мушкетёр стреляет сквозь свой дом, пушка — нет.
///
/// Мушкетёр: окно 400…800 px = 7.5…15 тайлов, searchradius 800 px
/// (unit.script:774, 782), расход 2 Fe + 4 C (:775-776); дом стои́т ровно
/// между ним и целью.
#[test]
fn musket_shoots_through_its_own_house() {
    let Some(mut f) = Fix::new() else { return };
    let shooter = f.spawn(0, "musketeer", 10, 20);
    let victim = f.spawn(1, "pikeman", 20, 20);
    f.hold(shooter);
    f.calm(victim);
    f.house(0, "eurmil", 15, 20);
    let before = f.res(0);
    f.run(60);
    assert_ne!(
        f.res(0),
        before,
        "SHOTMUSKET флага луча не имеет — дом не мешает"
    );
}

/// Та же сцена пушкой ядром (`PPOINTT`, флаг на месте): выстрела нет, приказ
/// снят (`unit.script:8274-8277`), ресурсы целы (§8 п. 3).
///
/// Приказ игрока (`locktarget`, player.script:1415) обходит «своих под
/// ядром», но НЕ обходит луч — спека §5.
#[test]
fn cannonball_refuses_to_shoot_through_its_own_house() {
    let Some(mut f) = Fix::new() else { return };
    // Окно ядра 550…2160 px = 10.3…40.5 тайла (unit.script:1707).
    let gun = f.spawn(0, "cannon", 10, 20);
    let victim = f.spawn(1, "pikeman", 34, 20);
    f.calm(victim);
    f.house(0, "eurmil", 22, 20);
    let before = f.res(0);
    f.attack(gun, victim);
    f.run(200);
    assert_eq!(
        f.res(0),
        before,
        "дом на линии — ни выстрела, ни расхода (ApplyWeaponCost в ветке отказа нет, :8271-8302)"
    );
    assert!(
        matches!(f.w.unit(gun).expect("пушка жива").order, sim::Order::Idle),
        "приказ атаки снят (`_unit_RemoveOrder`, :8276-8277)"
    );
    assert!(
        f.cooldown(gun) <= REFUSAL_TICKS,
        "пауза ровно `max(attackdelay, 1 c)` = 20 тиков, а не полная перезарядка 350 кадров"
    );
}

/// Убрать дом — и та же пушка стреляет: гейт именно про ПОМЕХУ, а не про
/// «пушка вообще не стреляет».
#[test]
fn without_the_house_the_same_cannon_fires() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 20);
    let victim = f.spawn(1, "pikeman", 34, 20);
    f.calm(victim);
    let before = f.res(0);
    f.attack(gun, victim);
    f.run(200);
    assert_ne!(f.res(0), before, "линия чиста — выстрел состоялся");
}

// ---- §8 п. 4: кто блокирует, а кто нет -----------------------------------

/// Блокируют только НЕ-враги (`misc.script:2339`): вражеский дом на линии
/// луч игнорирует.
#[test]
fn an_enemy_house_does_not_block() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 20);
    let victim = f.spawn(1, "pikeman", 34, 20);
    f.calm(victim);
    f.house(1, "eurmil", 22, 20);
    let before = f.res(0);
    f.attack(gun, victim);
    f.run(200);
    assert_ne!(f.res(0), before, "чужой дом не мешает (`:2339`)");
}

/// Своя СТЕНА не блокирует никогда: `if (not gObjProp[cid, id].bwall)`
/// (`misc.script:2341`).
#[test]
fn an_own_wall_does_not_block() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "cannon", 10, 20);
    let victim = f.spawn(1, "pikeman", 34, 20);
    f.calm(victim);
    // `eurswa` — стена (`bwall = 1`, extracted/buildings.ron).
    f.house(0, "eurswa", 22, 20);
    let before = f.res(0);
    f.attack(gun, victim);
    f.run(200);
    assert_ne!(f.res(0), before, "своя стена не помеха (`:2341`)");
}

// ---- §8 п. 2, 5: свои под ядром ------------------------------------------

/// Гаубица (`usage = mortar`, unit.script:1758) с АВТО-целью не стреляет,
/// когда рядом с целью стои́т свой: `enemycount >= friendcount*4`
/// (`unit.script:5329`) при 1:1 ложно.
///
/// Окно гаубицы 700…1400 px = 13.125…26.25 тайла, searchradius 1000 px =
/// 18.75 тайла (unit.script:1739, 1748) — цель в 15 тайлах и находится сама,
/// и достаётся ядром. `dmgRad` 3.75 тайла плюс разброс
/// `15·300/2000 = 2.25` — свой в двух тайлах от цели под ядром.
#[test]
fn howitzer_holds_fire_over_its_own_infantry() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "howitzer", 10, 20);
    let victim = f.spawn(1, "pikeman", 25, 20);
    let friend = f.spawn(0, "pikeman", 25, 22);
    f.hold(gun);
    f.calm(victim);
    f.calm(friend);
    let before = f.res(0);
    f.run(200);
    assert_eq!(f.res(0), before, "1 враг против 1 своего: 1 < 1*4");
}

/// Та же сцена без своего — гаубица стреляет (0 ≥ 0, `:5329`).
#[test]
fn howitzer_fires_when_nobody_of_its_own_is_near() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "howitzer", 10, 20);
    let victim = f.spawn(1, "pikeman", 25, 20);
    f.hold(gun);
    f.calm(victim);
    let before = f.res(0);
    f.run(200);
    assert_ne!(f.res(0), before, "никого своего — выстрел разрешён");
}

/// Четверо врагов на одного своего — порог взят ровно (`4 >= 1*4`).
#[test]
fn four_enemies_per_friend_open_the_fire() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "howitzer", 10, 20);
    let victim = f.spawn(1, "pikeman", 25, 20);
    f.hold(gun);
    f.calm(victim);
    for k in 0..3 {
        let e = f.spawn(1, "pikeman", 25 + k, 21);
        f.calm(e);
    }
    let friend = f.spawn(0, "pikeman", 25, 22);
    f.calm(friend);
    let before = f.res(0);
    f.run(200);
    assert_ne!(f.res(0), before, "4 >= 1*4 — стрелять можно");
}

/// Приказ игрока (`bLockTarget`) гейт «свои под ядром» ПРОПУСКАЕТ
/// (`unit.script:8270`): по приказу гаубица кладёт ядро в гущу своих.
#[test]
fn a_players_order_ignores_the_friendly_shell_gate() {
    let Some(mut f) = Fix::new() else { return };
    let gun = f.spawn(0, "howitzer", 10, 20);
    let victim = f.spawn(1, "pikeman", 25, 20);
    let friend = f.spawn(0, "pikeman", 25, 22);
    f.calm(victim);
    f.calm(friend);
    let before = f.res(0);
    f.attack(gun, victim);
    f.run(200);
    assert_ne!(
        f.res(0),
        before,
        "locktarget обходит Expl (`not bLockTarget`, :8270)"
    );
}

// ---- §8 п. 7: башня ------------------------------------------------------

/// Башня (`PPOINTTTOW`, kind cannonball) со своим домом на линии бросает цель
/// и не платит за выстрел: `res := 2` → `SetSTO(0)` + `RemoveOrder`
/// (`unit.script:8574-8577`), `_unit_ApplyWeaponCost` только в `else`-ветке
/// (`:8559`).
///
/// Окно башни 550…1500 px = 10.3…28.1 тайла, searchradius 1400 px = 26.25
/// (unit.script:2227).
#[test]
fn a_tower_drops_the_target_behind_its_own_house() {
    let Some(mut f) = Fix::new() else { return };
    let tower = f.house(0, "eurtow", 10, 20);
    let victim = f.spawn(1, "pikeman", 30, 20);
    f.calm(victim);
    f.house(0, "eurmil", 20, 20);
    let before = f.res(0);
    f.run(200);
    assert_eq!(
        f.res(0),
        before,
        "свой дом на линии — ни выстрела, ни расхода"
    );
    // Цель БРОШЕНА и берётся заново на каждом скане (`SetSTO(0)` +
    // `RemoveOrder`, :8574-8577), поэтому спустя 200 тиков `chase` снова
    // занят — наблюдаемо не это, а пауза: у отказавшей башни она ровно
    // `max(attackdelay, 1 c)` = 20 тиков, а не 400 кадров перезарядки.
    assert!(
        f.w.building(tower).expect("башня жива").cooldown <= REFUSAL_TICKS,
        "пауза отказа, а не перезарядка выстрела (:8536)"
    );
}

/// Та же башня без дома на линии — стреляет (контроль сцены).
#[test]
fn a_tower_with_a_clear_line_fires() {
    let Some(mut f) = Fix::new() else { return };
    f.house(0, "eurtow", 10, 20);
    let victim = f.spawn(1, "pikeman", 30, 20);
    f.calm(victim);
    let before = f.res(0);
    f.run(200);
    assert_ne!(f.res(0), before, "линия чиста — башня бьёт");
}

/// Башня НЕ закрывает себе линию собственным футпринтом: `ignoreHnd = goHnd`
/// (`unit.script:8531`). Без этого исключения предыдущий тест был бы
/// невозможен вовсе — отрезок начинается внутри её же коробки.
#[test]
fn a_tower_does_not_block_itself() {
    let Some(mut f) = Fix::new() else { return };
    let tower = f.house(0, "eurtow", 10, 20);
    let victim = f.spawn(1, "pikeman", 30, 20);
    f.calm(victim);
    f.run(4);
    assert!(
        f.w.building(tower).expect("башня жива").chase.is_some(),
        "цель взята, а не сброшена собственным футпринтом"
    );
}

/// Башня с автоцелью не кладёт ядро в кучу, где своих больше четверти
/// (`_unit_CheckFriendlyFireExplosion` под `:8533`): своя пехота рядом с
/// врагом запирает огонь, хотя линия чиста.
///
/// Отличие от юнита — приказа `locktarget` у здания нет, поэтому обхода гейта
/// у башни нет вовсе (`nr1f-friendly-fire.md` §5 п. 5).
#[test]
fn a_tower_holds_fire_over_its_own_infantry() {
    let Some(mut f) = Fix::new() else { return };
    f.house(0, "eurtow", 10, 20);
    let victim = f.spawn(1, "pikeman", 24, 20);
    let friend = f.spawn(0, "pikeman", 24, 21);
    f.calm(victim);
    f.calm(friend);
    let before = f.res(0);
    f.run(200);
    assert_eq!(
        f.res(0),
        before,
        "1 враг против 1 своего под ядром: 1 < 1*4 — башня молчит"
    );
}
