//! classgen: конверсия спеков оригинала в классы ядра.
//!
//! Первая часть — на встроенных спеках (без файлов игры): точные ожидаемые
//! статы по правилам конверсии m1. Вторая — против extracted/units.ron
//! (пропускается, если файл не сгенерирован spec-extractor'ом).

use sim::classgen::{self, BuildingDb, BuildingSpec, SpecDb, UnitSpec, WeaponSpec};
use sim::Fx;
use std::collections::BTreeMap;

fn ratio(n: i64, d: i64) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

fn extra(pairs: &[(&str, i64)]) -> BTreeMap<String, i64> {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

fn named(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn weapon(args: [i64; 7], kind: &str) -> WeaponSpec {
    WeaponSpec {
        args: args.to_vec(),
        kind: kind.into(),
        flag: true,
    }
}

/// Мини-«units.ron»: пикинёр, мушкетёр, гусар, гренадер, священник и
/// заведомо исключаемые (пушка, корабль, mis-объект).
fn fixture() -> SpecDb {
    let mut db = SpecDb::default();
    let mut put = |spec: UnitSpec| {
        db.units.insert(spec.sid.clone(), spec);
    };
    // unit.script:630-640 (units.ron): статы пикинёра.
    put(UnitSpec {
        sid: "pikeman".into(),
        maxhp: 90,
        price: vec![25, 0, 0, 3, 20, 0],
        protection: vec![3, 2, 4, 210, 6, 40],
        weapons: vec![weapon(
            [0, 8, 0, 35, 100, 0, 100000],
            "gc_obj_weapon_kind_pike",
        )],
        extra: extra(&[
            ("usage", 20),
            ("searchradius", 700),
            ("acl.movestepinterval", 25),
            // Цикл `attack0` пикинёра: 32..46 = 15 кадров (pikeman.aaf:4),
            // такт актёра 33 мс (refobj.actor:82).
            ("acl.attack0frames", 15),
            ("acl.frameinterval", 33),
        ]),
        extra_named: named(&[
            ("walkintervalfactor", "1.25"),
            ("acl.movestep", "0.03"), // infantry.acl, цикл walk
        ]),
        ..UnitSpec::default()
    });
    // Мушкетёр: единственное оружие в слоте 1 (милишного нет) — и прямые
    // присваивания `objprop.weapon[1].*` (unit.script:775-777) лежат под
    // НОМЕРОМ СЛОТА, а не под позицией ствола в списке.
    put(UnitSpec {
        sid: "musketeer".into(),
        maxhp: 70,
        price: vec![45, 0, 0, 6, 5, 0],
        protection: vec![],
        weapons: vec![weapon(
            [1, 12, 150, 400, 800, 0, 100000],
            "gc_obj_weapon_kind_bullet",
        )],
        extra: extra(&[
            ("usage", 21),
            ("searchradius", 800),
            ("weapon[1].cost[5]", 2), // железо, unit.script:776
            ("weapon[1].cost[6]", 4), // уголь, unit.script:777
        ]),
        extra_named: named(&[
            ("walkintervalfactor", "1.25"),
            ("weapon[1].weaponsid", "SHOTMUSKET"), // unit.script:775
        ]),
        ..UnitSpec::default()
    });
    // Быстрая кавалерия: walkintervalfactor не назначен (дефолт 1,
    // lib/classes.script:3667), радиус коня 15 px.
    put(UnitSpec {
        sid: "hussar".into(),
        maxhp: 230,
        price: vec![75, 0, 0, 2, 5, 0],
        protection: vec![],
        weapons: vec![weapon(
            [0, 9, 0, 25, 65, 0, 100000],
            "gc_obj_weapon_kind_pike",
        )],
        extra: extra(&[
            ("usage", 8),
            ("searchradius", 700),
            ("radius_px", 15),
            ("acl.movestepinterval", 25),
        ]),
        // fasthorse.acl, цикл walk: шаг 0.09 тайла за 25 мс = 3.6 тайла/с.
        extra_named: named(&[("acl.movestep", "0.09")]),
        ..UnitSpec::default()
    });
    // Гренадер: пика + мушкет + граната; ядро берёт самое дальнобойное
    // из поддерживаемых (мушкет), mortarball не поддержан.
    put(UnitSpec {
        sid: "grenadier".into(),
        maxhp: 120,
        price: vec![55, 0, 0, 3, 30, 0],
        protection: vec![],
        weapons: vec![
            weapon([0, 18, 0, 25, 80, 0, 400], "gc_obj_weapon_kind_pike"),
            weapon(
                [1, 16, 170, 400, 900, 400, 50000],
                "gc_obj_weapon_kind_bullet",
            ),
            weapon(
                [2, 110, 75, 200, 500, 0, 50000],
                "gc_obj_weapon_kind_mortarball",
            ),
        ],
        extra: extra(&[("usage", 11), ("searchradius", 900)]),
        extra_named: named(&[("walkintervalfactor", "1.25")]),
        ..UnitSpec::default()
    });
    // Священник (unit.script:1151-1163): единственный ствол — `heal`,
    // `objprop.bpriest := True`, `cankill` только по телам.
    put(UnitSpec {
        sid: "priest".into(),
        maxhp: 100,
        price: vec![60, 0, 0, 25, 0, 0],
        material_can_kill: vec![1, 1, 0, 0, 0, 0],
        weapons: vec![weapon(
            [0, 20, 0, 0, 400, 0, 70000],
            "gc_obj_weapon_kind_heal",
        )],
        extra: extra(&[
            ("usage", 20),
            ("searchradius", 400),
            ("bpriest", 1),
            // Цикл `attack0` священника: 143..173 = 31 кадр (priest.aaf:7).
            ("acl.attack0frames", 31),
            ("acl.frameinterval", 33),
        ]),
        extra_named: named(&[("walkintervalfactor", "1.25")]),
        ..UnitSpec::default()
    });
    // Артиллерия — впускается по `bartillery` (unit.script:1725), а НЕ по
    // usage: usage 10 носят и пушка, и рамная, а корабли делят номера с
    // пехотой. Шаг 0.020625 (refspeed.acl:40), фактора нет, поворот
    // rotatespeed 1 (dmscript.global:624).
    put(UnitSpec {
        sid: "cannon".into(),
        maxhp: 9000,
        weapons: vec![weapon(
            [0, 1800, 350, 550, 2160, 550, 100000],
            "gc_obj_weapon_kind_cannonball",
        )],
        extra: extra(&[
            ("usage", 10),
            ("bartillery", 1),
            ("bcapture", 1),
            ("bartprepare", 1),
            ("artind", 0),
            ("rotatespeed", 1),
            ("radius_px", 15),
            ("acl.movestepinterval", 25),
            ("weapon[0].cost[5]", 20), // железо
            ("weapon[0].cost[6]", 40), // уголь
        ]),
        extra_named: named(&[("acl.movestep", "0.020625")]),
        ..UnitSpec::default()
    });
    // Исключаемые: корабль (frigate=25), mis-объект (usage пехотный, sid mis*).
    put(UnitSpec {
        sid: "frigate".into(),
        maxhp: 4000,
        extra: extra(&[("usage", 25)]),
        ..UnitSpec::default()
    });
    put(UnitSpec {
        sid: "misdonkey".into(),
        maxhp: 150,
        extra: extra(&[("usage", 20)]),
        extra_named: named(&[("walkintervalfactor", "1.4")]),
        ..UnitSpec::default()
    });
    db
}

#[test]
fn filter_sort_and_index() {
    let classes = classgen::build(&fixture());
    let sids: Vec<&str> = classes.iter().map(|c| c.sid.as_str()).collect();
    // Наземные боевые и артиллерия, отсортированы по sid; корабль и mis*
    // исключены.
    assert_eq!(
        sids,
        [
            "cannon",
            "grenadier",
            "hussar",
            "musketeer",
            "pikeman",
            "priest"
        ]
    );
    assert_eq!(classgen::class_index(&classes, "musketeer"), Some(3));
    assert_eq!(classgen::class_index(&classes, "frigate"), None);
}

/// Пушка фикстуры: скорость 0.825 (refspeed.acl:40 при 25 мс, фактора нет),
/// шаг поворота 2.225 °/тик (rotatespeed 1 × 2.225), `bcapture`,
/// `bartprepare`, `artind = 0` и расход на выстрел 20 железа / 40 угля
/// (unit.script:1705-1706).
#[test]
fn artillery_reaches_core_with_its_own_numbers() {
    let classes = classgen::build(&fixture());
    let c = &classes[classgen::class_index(&classes, "cannon").unwrap() as usize];
    assert_eq!(c.speed, ratio(33, 40)); // 0.825
    assert_eq!(c.turn_step, ratio(2225, 1000));
    assert!(c.is_artillery() && c.bcapture && c.bartprepare);
    assert_eq!(c.artind, 0);
    // [food, wood, stone, gold, iron, coal]
    assert_eq!(c.shot_cost, [0, 0, 0, 0, 20, 40]);
    // Захватываемый не защищает и не захватывает (unit.script:2094-2098).
    assert!(!c.bprotector() && !c.bcancapture());
    // Пехота, наоборот, защищает и захватывает.
    let p = &classes[classgen::class_index(&classes, "pikeman").unwrap() as usize];
    assert!(p.bprotector() && p.bcancapture());
    assert_eq!(
        p.turn_step,
        ratio(11125, 1000),
        "rotatespeed по умолчанию 5"
    );
}

#[test]
fn pikeman_exact_m1_stats_with_real_speed() {
    let classes = classgen::build(&fixture());
    let p = &classes[classgen::class_index(&classes, "pikeman").unwrap() as usize];
    assert_eq!(p.maxhp, 90);
    assert_eq!(p.protection, [3, 2, 4, 210, 6, 40]);
    assert_eq!(p.price, [25, 0, 0, 3, 20, 0]);
    // Реальная скорость пехоты: TrackPointMoveStep 0.03 тайла (infantry.acl,
    // он же refspeed.acl:7) за MoveStepInterval 25 мс = 1.2 тайла/с.
    // walkintervalfactor 1.25 (cWalkIntervalInf, lib/unit.script:596) в шаг НЕ
    // входит: он темп проигрывания анимации (ontagstates.inc:512, 938-939) —
    // поправка ночи N-K8 по замеру observed-timings.md §4.6 (было 0.96).
    assert_eq!(p.speed, ratio(6, 5));
    assert_eq!(p.radius, ratio(3, 16)); // 10 px (gc_obj_radius_default)
    let w = p.weapon.as_ref().unwrap();
    assert_eq!(w.damage, 8);
    // pause 0 -> темп задаёт цикл анимации (N-K26): 15 кадров × 41 мс = 615
    // мс = 12.3 тика (кадр действия атаки — `Round(33 / 0.8)`, N-K139).
    assert_eq!(w.pause_ticks, 12);
    assert_eq!(w.range_min, Fx::ZERO); // 35 px < 3.5 тайла -> 0
    assert_eq!(w.range_max, ratio(15, 8)); // 100 px
    assert_eq!(w.detect, ratio(105, 8)); // search 700 px
    assert_eq!(w.kind, sim::class::KIND_PIKE);
}

#[test]
fn musketeer_slot1_bullet_and_frame_conversion() {
    let classes = classgen::build(&fixture());
    let m = &classes[classgen::class_index(&classes, "musketeer").unwrap() as usize];
    let w = m.weapon.as_ref().unwrap();
    assert_eq!(w.kind, sim::class::KIND_BULLET);
    assert_eq!(w.pause_ticks, 94); // 150 кадров × 20/32
    assert_eq!(w.range_min, ratio(15, 2)); // 400 px = 7.5 >= 3.5 — остаётся
    assert_eq!(w.range_max, Fx::from_num(15));
    assert_eq!(w.detect, Fx::from_num(15)); // search 800 px
                                            // Прямые присваивания `objprop.weapon[N].*` ищутся по НОМЕРУ СЛОТА
                                            // (`weapInd`, первый аргумент `SetObjBaseWeapon`, unit.script:773-777), а
                                            // не по позиции ствола в списке спека: у мушкетёра ствол в списке ОДИН, а
                                            // номер у него 1. По позиции ключи `weapon[1].*` не находились, и класс
                                            // получал ни расхода, ни типа снаряда (найдено кругом 2 пакета Я3).
    assert_eq!(w.weapon_type, sim::weapon::W_SHOTMUSKET);
    assert_eq!(m.shot_cost[4], 2, "железо, unit.script:776");
    assert_eq!(m.shot_cost[5], 4, "уголь, unit.script:777");
}

#[test]
fn cavalry_speed_and_radius_from_game_files() {
    let classes = classgen::build(&fixture());
    let h = &classes[classgen::class_index(&classes, "hussar").unwrap() as usize];
    // Скорость быстрой кавалерии: TrackPointMoveStep 0.09 тайла
    // (fasthorse.acl, он же refspeed.acl:31) / MoveStepInterval 25 мс
    // (refunit.prop:177; units/*.prop не перекрывают) при walkintervalfactor
    // по умолчанию 1 (lib/classes.script:3667; ветка fasthorse его не
    // назначает) = 3.6 тайла/с. До пакета Я3 здесь стояло 1.2 — модель
    // считала базовый шаг общим для всех (запись sim.unit-speed).
    assert_eq!(h.speed, ratio(18, 5));
    // Радиус коня: gc_obj_radius_horse = 15 px (dmscript.global:666).
    assert_eq!(h.radius, ratio(9, 32));
}

#[test]
fn grenadier_prefers_longest_supported_weapon() {
    let classes = classgen::build(&fixture());
    let g = &classes[classgen::class_index(&classes, "grenadier").unwrap() as usize];
    let w = g.weapon.as_ref().unwrap();
    assert_eq!((w.kind, w.damage), (sim::class::KIND_BULLET, 16));
    assert_eq!(w.pause_ticks, 106); // 170 кадров × 20/32 = 106.25 -> 106
}

/// Кирпич N-K17: вид оружия `gc_obj_weapon_kind_heal` доезжает до ядра. До
/// него единственный ствол священника выбрасывался, класс собирался БЕЗ
/// оружия, и нанятый священник не делал ничего вовсе.
#[test]
fn priest_heal_weapon_reaches_core() {
    let classes = classgen::build(&fixture());
    let p = &classes[classgen::class_index(&classes, "priest").unwrap() as usize];
    assert_eq!(p.maxhp, 100);
    assert!(p.bpriest, "objprop.bpriest (unit.script:1158)");
    let w = p.weapon.as_ref().expect("ствол лечения");
    assert_eq!(w.kind, sim::class::KIND_HEAL);
    assert_eq!(w.damage, 20); // 5*4, unit.script:1154
    assert_eq!(w.range_max, ratio(15, 2)); // 400 px = 7.5 тайла
    assert_eq!(w.range_min, Fx::ZERO);
    assert_eq!(w.detect, ratio(15, 2)); // searchradius 400 px
                                        // N-K26 (ответ на вопрос N-K17): pause 0 кадров -> цикл `attack0`
                                        // 31 кадр × 41 мс = 1271 мс = 25.42 тика, а не общие 10.
    assert_eq!(w.pause_ticks, 25);
    assert_eq!(p.slots().len(), 1);
    // `SetObjBaseMaterialCanKill(objprop, body, body, 0,0,0,0)` (:1156):
    // лечить можно только тела — ни здания, ни корабли.
    assert!(p.can_kill(sim::class::MATERIAL_BODY));
    assert!(!p.can_kill(sim::class::MATERIAL_BUILDING));
}

/// Кирпич N-K26: темп при `pause = 0` берётся из ДАННЫХ АНИМАЦИИ и по НОМЕРУ
/// СЛОТА оружия, а не из общего «10 тиков».
///
/// Слот выбирает состояние: `gc_statetag_weapon_0 → attack0`, `_1 → attack1`
/// (`units/unit.inc/ontagstates.inc:323-325`). Здесь у ствола номер 1, и
/// правильный ответ — цикл `attack1` (12 кадров), а не `attack0` (31): при
/// путанице слотов вышло бы 16 тиков вместо 6.
#[test]
fn pause_zero_reads_cycle_of_its_own_weapon_slot() {
    let mut db = SpecDb::default();
    db.units.insert(
        "slot1".into(),
        UnitSpec {
            sid: "slot1".into(),
            maxhp: 100,
            weapons: vec![weapon(
                [1, 10, 0, 0, 65, 0, 100000],
                "gc_obj_weapon_kind_sword",
            )],
            extra: extra(&[
                ("usage", 20),
                ("searchradius", 500),
                ("acl.attack0frames", 31),
                ("acl.attack1frames", 12),
                ("acl.frameinterval", 33),
            ]),
            ..UnitSpec::default()
        },
    );
    let classes = classgen::build(&db);
    let w = classes[0].weapon.as_ref().expect("ствол слота 1");
    // 12 × 41 = 492 мс = 9.84 тика.
    assert_eq!(w.pause_ticks, 10);
}

/// Спек без ключей `acl.*` (собран без копии игры) — запасное правило: 10
/// тиков, как было до N-K26. Молча получить ноль или единицу нельзя.
#[test]
fn pause_zero_without_anim_keeps_fallback() {
    let mut db = SpecDb::default();
    db.units.insert(
        "noanim".into(),
        UnitSpec {
            sid: "noanim".into(),
            maxhp: 100,
            weapons: vec![weapon(
                [0, 10, 0, 0, 65, 0, 100000],
                "gc_obj_weapon_kind_sword",
            )],
            extra: extra(&[("usage", 20), ("searchradius", 500)]),
            ..UnitSpec::default()
        },
    );
    let classes = classgen::build(&db);
    assert_eq!(classes[0].weapon.as_ref().unwrap().pause_ticks, 10);
}

/// Ствол с `pause > 0` (кирпич N-K29, круг 2): период квантуется вверх по
/// циклу анимации ТОЛЬКО у РУКОПАШНОГО ствола, а у дальнобойного равен паузе.
///
/// Опора — `_unit_TryAttack`: `var melee : Boolean =
/// radiusmax<=gc_unit_meleeattackradius` (`lib/unit.script:8013`, порог 3.5
/// тайла, `dmscript.global:197`) и `var bAttackPauseOk : Boolean = melee or
/// TObj(pobj).attackdelay=0` (`:8181`). При `not bAttackPauseOk` теги
/// сбрасываются в `action_none`/`move_idle` (`:8321-8330`), то есть стрелок
/// ВЫХОДИТ из состояния `attackN` и ждёт паузу стоя — петля не крутится и
/// событие удара (`onaclanimationreachedattack.inc:9`) не приходит вовсе;
/// когда пауза дошла, идёт обратный вход (`:8331-8340`) и удар. У рукопашного
/// же пауза петлю не останавливает, событие приходит раз в цикл и
/// пропускается, пока `attackdelay > 0`, — отсюда `ceil(пауза/цикл) × цикл`.
///
/// В данных игры ветка квантования сегодня ПУСТА: среди стволов
/// `extracted/units.ron` с `pause > 0` нет ни одного с `radiusmax <= 3.5`.
/// Тест синтетический и держит правило на будущее.
#[test]
fn pause_above_zero_is_quantized_only_for_melee() {
    let make = |pause: i64, frames: i64, range_px: i64| {
        let mut db = SpecDb::default();
        db.units.insert(
            "q".into(),
            UnitSpec {
                sid: "q".into(),
                maxhp: 100,
                weapons: vec![weapon(
                    [0, 10, pause, 0, range_px, 0, 100000],
                    "gc_obj_weapon_kind_sword",
                )],
                extra: extra(&[
                    ("usage", 20),
                    ("searchradius", 800),
                    ("acl.attack0frames", frames),
                    ("acl.frameinterval", 33),
                ]),
                ..UnitSpec::default()
            },
        );
        classgen::build(&db)[0]
            .weapon
            .as_ref()
            .expect("ствол")
            .pause_ticks
    };
    // РУКОПАШНЫЙ ствол (100 px = 1.875 тайла < 3.5): цикл 28 кадров × 41 мс
    // (`Round(33/0.8)`, кирпич N-K139) = 1148 мс.
    // Пауза 75 кадров = 2343.75 мс → 3 цикла = 3444 мс = 69 тиков.
    assert_eq!(make(75, 28, 100), 69);
    // Пауза короче цикла — всё равно целый цикл (событие одно на цикл).
    assert_eq!(make(1, 28, 100), 23);
    // Пауза почти в два цикла: 47 кадров = 1468.75 мс → 2 цикла = 2296 мс =
    // 46 тиков.
    assert_eq!(make(47, 28, 100), 46);
    // `pause = 0` — ровно один цикл, как в N-K26.
    assert_eq!(make(0, 28, 100), 23);

    // ДАЛЬНОБОЙНЫЙ ствол (800 px = 15 тайлов > 3.5): период равен паузе,
    // цикл анимации ни при чём — 75 × 20/32 = 46.875 → 47 тиков.
    assert_eq!(make(75, 28, 800), 47);
    assert_eq!(make(1, 28, 800), 1);
    // Ровно на пороге 3.5 тайла (186.67 px) ствол ещё рукопашный
    // (`radiusmax <= gc_unit_meleeattackradius`, unit.script:8013): 187 px
    // это 3.50625 тайла — уже стрелок, 186 px = 3.4875 — ещё рукопашник.
    assert_eq!(make(75, 28, 186), 69);
    assert_eq!(make(75, 28, 187), 47);
    // `pause = 0` у дальнобойного по-прежнему читает цикл (кирпич N-K26).
    assert_eq!(make(0, 28, 800), 23);
}

/// Тот же ствол без данных анимации: период остаётся ПРЕЖНИМ приближением —
/// пауза как точная величина (75 × 20/32 = 46.875 → 47 тиков). Молча получить
/// квантование не из чего.
#[test]
fn pause_above_zero_without_anim_keeps_the_script_period() {
    let mut db = SpecDb::default();
    db.units.insert(
        "noanim".into(),
        UnitSpec {
            sid: "noanim".into(),
            maxhp: 100,
            weapons: vec![weapon(
                [0, 10, 75, 0, 800, 0, 100000],
                "gc_obj_weapon_kind_arrow",
            )],
            extra: extra(&[("usage", 20), ("searchradius", 800)]),
            ..UnitSpec::default()
        },
    );
    let classes = classgen::build(&db);
    let w = classes[0].weapon.as_ref().expect("ствол");
    assert_eq!(w.pause_ticks, 47);
    assert_eq!(w.windup_ticks, 0, "нет данных — нет и замаха");
}

/// ЗАМАХ (кирпич N-K30) берётся из клипа `prepare{N}` перехода
/// `idle → attackN` и относится к СВОЕМУ слоту оружия.
#[test]
fn windup_comes_from_the_prepare_clip_of_its_own_slot() {
    let mut db = SpecDb::default();
    db.units.insert(
        "slot1".into(),
        UnitSpec {
            sid: "slot1".into(),
            maxhp: 100,
            weapons: vec![weapon(
                [1, 10, 0, 0, 65, 0, 100000],
                "gc_obj_weapon_kind_sword",
            )],
            extra: extra(&[
                ("usage", 20),
                ("searchradius", 500),
                ("acl.attack0frames", 31),
                ("acl.attack1frames", 12),
                // Замах слота 0 длинный, слота 1 — короткий: путаница слотов
                // дала бы 5 тиков вместо 1.
                ("acl.attack0prepareframes", 10),
                ("acl.attack1prepareframes", 2),
                ("acl.frameinterval", 33),
            ]),
            ..UnitSpec::default()
        },
    );
    let classes = classgen::build(&db);
    let w = classes[0].weapon.as_ref().expect("ствол слота 1");
    // 2 × 41 = 82 мс → 2 тика.
    assert_eq!(w.windup_ticks, 2);
    // Ключа `prepareframes` нет вовсе — замаха нет (переход не заведён).
    db.units
        .get_mut("slot1")
        .unwrap()
        .extra
        .remove("acl.attack1prepareframes");
    let classes = classgen::build(&db);
    assert_eq!(classes[0].weapon.as_ref().unwrap().windup_ticks, 0);
}

/// ЦЕНА СМЕНЫ СТВОЛА (кирпич N-K90) берётся из клипа `trans{M}{N}` записи
/// `<состояние со стволом M>` → `attack{N}` и кладётся в СТВОЛ-ЦЕЛЬ.
#[test]
fn weapon_swap_cost_comes_from_the_trans_clip_of_the_pair() {
    let mut db = SpecDb::default();
    db.units.insert(
        "twoslots".into(),
        UnitSpec {
            sid: "twoslots".into(),
            maxhp: 100,
            weapons: vec![
                weapon([0, 10, 0, 0, 65, 0, 100000], "gc_obj_weapon_kind_pike"),
                weapon(
                    [1, 16, 150, 400, 900, 400, 50000],
                    "gc_obj_weapon_kind_bullet",
                ),
            ],
            extra: extra(&[
                ("usage", 20),
                ("searchradius", 800),
                ("acl.attack0frames", 14),
                ("acl.attack1frames", 15),
                ("acl.frameinterval", 33),
                // Числа мушкетёра XVIII века: `trans10` 420..431 = 12 кадров
                // (`musketeer18.aaf:17`), `trans01` 408..420 = 13 (`:16`).
                ("acl.trans10frames", 12),
                ("acl.trans01frames", 13),
            ]),
            ..UnitSpec::default()
        },
    );
    let classes = classgen::build(&db);
    let slots = &classes[0].weapons;
    assert_eq!(slots.len(), 2, "два ствола");
    // 12 × 41 = 492 мс → 10 тиков; 13 × 41 = 533 мс → 11 тиков.
    assert_eq!(slots[0].swap_ticks, [0, 10, 0], "штык из мушкета — trans10");
    assert_eq!(slots[1].swap_ticks, [11, 0, 0], "мушкет из штыка — trans01");
    // Свой же слот — ноль всегда: пары `attack{N} From idle{N}` в `.acl` нет
    // вовсе, вход идёт прямо в петлю (инвариант N-K31).
    assert_eq!(slots[0].swap_ticks[0], 0);
    assert_eq!(slots[1].swap_ticks[1], 0);
    // Ключа нет вовсе — записи перехода нет, смена ствола бесплатна (пушка,
    // галера: клипов `trans*` у них нет ни одного).
    db.units
        .get_mut("twoslots")
        .unwrap()
        .extra
        .remove("acl.trans10frames");
    let classes = classgen::build(&db);
    assert_eq!(classes[0].weapons[0].swap_ticks, [0; 3]);
}

/// Кадры и такт приезжают из РЕАЛЬНЫХ файлов игры через
/// `spec_extractor::acl::attach_attack_cycles` (`.prop` → `acl.lib` → `.acl`
/// → `.aaf`, `Interval` — из `.actor`).
///
/// Числа-якоря: священник `priest.aaf:7` = `"attack0",143,173` (31 кадр),
/// пикинёр `pikeman.aaf:4` = `"attack0",32,46` (15), рейтар `reiter.aaf:9` =
/// `"attack0",640,653` (14), офицер — схема C: `officer.aaf:6` (29..42) плюс
/// «доигровка» `officer.aaf:10` (166..182) = 31 кадр
/// (`infantryofficer.acl:1750-1769`).
#[test]
fn real_units_ron_attack_cycles() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(db) = SpecDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let frames = |sid: &str| db.units[sid].extra.get("acl.attack0frames").copied();
    assert_eq!(frames("priest"), Some(31));
    assert_eq!(frames("pikeman"), Some(15));
    assert_eq!(frames("reiter"), Some(14));
    assert_eq!(frames("officer"), Some(31));
    for sid in ["priest", "pikeman", "reiter", "officer"] {
        assert_eq!(
            db.units[sid].extra.get("acl.frameinterval").copied(),
            Some(33),
            "{sid}: такт актёра refobj.actor:82"
        );
    }
    let classes = classgen::build(&db);
    let pause = |sid: &str| {
        classes[classgen::class_index(&classes, sid).unwrap() as usize]
            .weapon
            .as_ref()
            .unwrap()
            .pause_ticks
    };
    // Кадр действия атаки — `Round(33 / 0.8)` = 41 мс (множитель ДЕЛИТ такт,
    // кирпич N-K139): 31 × 41 = 1271 мс → 25 тиков, 15 × 41 = 615 → 12,
    // 14 × 41 = 574 → 11.
    assert_eq!(pause("priest"), 25);
    assert_eq!(pause("pikeman"), 12);
    assert_eq!(pause("reiter"), 11);
    assert_eq!(pause("officer"), 25);
    // Стволы с НЕНУЛЕВЫМ `pause` — все они дальнобойные, и период у них равен
    // паузе: квантование по циклу (N-K29) закорочено для ближнего боя
    // (`melee or attackdelay=0`, `unit.script:8181`), а стрелок ждёт паузу
    // ВНЕ состояния атаки (`:8321-8330`). Лук 75 кадров (`:999`) × 20/32 = 47,
    // мушкетёр 150 (`:774`) = 94, пушка 350 (`:1703`) = 219.
    assert_eq!(pause("archer"), 47);
    assert_eq!(pause("musketeer"), 94);
    assert_eq!(pause("cannon"), 219);
    // Проверка самой ветки: среди стволов с `pause > 0` в данных игры нет ни
    // одного рукопашного (`radiusmax <= 3.5` тайла), поэтому квантование
    // сегодня не применяется НИ РАЗУ — правило живёт только в тесте
    // `pause_above_zero_is_quantized_only_for_melee`.
    let melee_with_pause: Vec<&str> = db
        .units
        .iter()
        .filter(|(_, u)| {
            u.weapons.iter().any(|w| {
                w.args.get(2).copied().unwrap_or(0) > 0
                    && w.args.get(4).copied().unwrap_or(0) <= 187
            })
        })
        .map(|(sid, _)| sid.as_str())
        .collect();
    assert!(
        melee_with_pause.is_empty(),
        "появился рукопашный ствол с паузой: {melee_with_pause:?} — ветка квантования ожила"
    );

    // ЗАМАХ (кирпич N-K30) — из тех же данных: клип `prepare{N}` перехода
    // `idle → attackN`, у которого нет ни одного `actExecuteState`
    // (`animations/acl/infantry.acl:408-441`).
    let windup = |sid: &str| {
        classes[classgen::class_index(&classes, sid).unwrap() as usize]
            .weapon
            .as_ref()
            .unwrap()
            .windup_ticks
    };
    // `prepare0` пикинёра 135..144 (`pikeman.aaf:7`) = 10 кадров = 410 мс.
    assert_eq!(windup("pikeman"), 8);
    // `prepare0` офицера 104..113 (`officer.aaf:7`) = 10 кадров.
    assert_eq!(windup("officer"), 8);
    // `prepare1` мушкетёра 353..379 (`musketeer.aaf:13`) = 27 кадров = 1107 мс.
    assert_eq!(windup("musketeer"), 22);
    // `prepare0` лучника 28..29 (`archer.aaf:10`) и рейтара 504..505
    // (`reiter.aaf:5`) — по 2 кадра = 82 мс, то есть два тика.
    assert_eq!(windup("archer"), 2);
    assert_eq!(windup("reiter"), 2);
    // У орудий перехода `idle → attackN` в контроллере нет вовсе — замаха
    // ноль (ключ `acl.attack0prepareframes` им не пишется).
    assert_eq!(windup("cannon"), 0);

    // ЦЕНА СМЕНЫ СТВОЛА (кирпич N-K90) — из тех же данных: клип `trans{M}{N}`
    // записи `idle{M} → attack{N}` (`animations/acl/infantry.acl:848-881`).
    let swap = |sid: &str, slot: usize| {
        classes[classgen::class_index(&classes, sid).unwrap() as usize].weapons[slot].swap_ticks
    };
    // Мушкетёр XVIII века: `trans10` 420..431 (`musketeer18.aaf:17`) = 12
    // кадров → 10 тиков в штык; `trans01` 408..420 (`:16`) = 13 → 11 в мушкет
    // (спека `weapon-swap.md` §4.1).
    assert_eq!(swap("musketeer18", 0), [0, 10, 0]);
    assert_eq!(swap("musketeer18", 1), [11, 0, 0]);
    // Гренадёр, три ствола (`grenadier.aaf:17,18,26-29`): 13/23/12/26/22/26
    // кадров → 11/19/10/21/18/21 тиков.
    assert_eq!(swap("grenadier", 0), [0, 10, 18]);
    assert_eq!(swap("grenadier", 1), [11, 0, 21]);
    assert_eq!(swap("grenadier", 2), [19, 21, 0]);
    // Лучник и татарин: клип-заглушка в 2 кадра (`archer.aaf:14-15` =
    // 77..78, `tatar.aaf:17-18` = 504..505) — 82 мс, то есть ДВА тика
    // (округление к ближайшему; спека `weapon-swap.md` §8 п. 5). Минимум в
    // один тик здесь уже не срабатывает — его сторожил бы клип в один кадр
    // (41 мс), а такого `trans` в данных нет.
    assert_eq!(swap("archer", 0), [0, 2, 0]);
    assert_eq!(swap("tatar", 1), [2, 0, 0]);
    // Пушка и галера: стволов два, а клипов `trans*` нет ни одного — смена
    // ствола у них ДЕЙСТВИТЕЛЬНО бесплатна, и это факт данных.
    assert_eq!(swap("cannon", 0), [0; 3]);
    assert_eq!(swap("cannon", 1), [0; 3]);
    assert_eq!(swap("galley", 1), [0; 3]);
}

/// Наследование `.acl` по `{refurl=…}` заголовка секции (RED-находка судьи
/// пакета Я3, круг 2).
///
/// `hardhorsetatar.acl` и `infantryarcher.acl` — файлы-накладки: в них только
/// атаки, цикла ходьбы нет вовсе. Раньше экстрактор в этом случае сваливался в
/// дефолт `refunit.acl:41` (0.03), и татарин ходил пехотным шагом. На деле
/// заголовок каждой накладки ссылается на базу
/// (`hardhorsetatar.acl:1` → `hardhorse.acl`, `infantryarcher.acl:1` →
/// `infantry.acl`), и шаг берётся оттуда:
///
/// * татарин — 0.0525 (`hardhorse.acl:86`) × 1000 / 25 = **2.1**;
/// * лучник — 0.03 (`infantry.acl:86`) × 1000 / 25 = 1.2, число не изменилось
///   (у базы пехоты тот же шаг, что у дефолта), но источник теперь честный.
///
/// `walkintervalfactor` (у обоих 1.25, unit.script:596-597) в шаг не входит —
/// поправка ночи N-K8 (`observed-timings.md` §4.6).
#[test]
fn real_units_ron_acl_inheritance_speeds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(db) = SpecDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    // Источник шага в спеке — не дефолт `refunit.acl`, а база накладки.
    let preset = |sid: &str| {
        db.units[sid]
            .extra_named
            .get("acl.preset")
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(preset("tatar"), "hardhorse.acl:walk");
    assert_eq!(preset("archer"), "infantry.acl:walk");
    // Гренадёр: свой цикл в накладке только `walk0`, ходит он `walk` базы.
    assert_eq!(preset("grenadier"), "infantry.acl:walk");

    let classes = classgen::build(&db);
    let speed = |sid: &str| classes[classgen::class_index(&classes, sid).unwrap() as usize].speed;
    assert_eq!(speed("tatar"), ratio(21, 10), "татарин 2.1 тайла/с");
    for sid in ["archer", "archersco", "archertur"] {
        assert_eq!(speed(sid), ratio(6, 5), "{sid}: 1.2 тайла/с");
    }
    // Кирасир той же базы `hardhorse` — то же число, но у него цикл ходьбы
    // свой: перепутать наследование с «просто совпало» нельзя.
    assert_eq!(speed("cuirassier"), ratio(21, 10));
}

/// Единственная ИЗМЕРЕННАЯ по оригиналу скорость — крестьянская, и она
/// стережёт формулу целиком (`observed-timings.md` §4.6, заход 2026-08-14).
///
/// Замер: крестьянин прошёл 554.2 экранных px за 7.961 с = 69.6 px/с; линейка
/// 48.85 px на тайл (§4.6.1, МНК по стартовой сетке 0.75 тайла,
/// `dogenerate.inc:1258`) даёт **1.425 ± 1 % тайла/с**. Две гипотезы шага
/// расходятся на 25 %: 0.0375 (`peasant.acl` = `refspeed.acl:15`) за 25 мс
/// (`MoveStepInterval`, refunit.prop:177) = 1.5, оно же делённое на
/// `walkintervalfactor = 1.25` = 1.2. Измерение попадает в 1.5 (−5 %, в
/// пределах систематики центроида) и промахивается мимо 1.2 на +18.8 %.
///
/// Отсюда правило ядра: `walkintervalfactor` в скорость НЕ входит, он темп
/// проигрывания анимации (`ontagstates.inc:512` → `animinterval`, `:938-939` →
/// `SetGameObjectIntervalFactorByHandle`; разбор — `formations.md` §10).
#[test]
fn real_peasant_speed_matches_the_measurement() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(db) = SpecDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    // Данные, из которых складывается число: шаг, интервал и «мешающий» фактор.
    assert_eq!(db.units["peaaus"].extra_named["acl.movestep"], "0.0375");
    assert_eq!(db.units["peaaus"].extra["acl.movestepinterval"], 25);
    assert_eq!(
        db.units["peaaus"].extra_named["walkintervalfactor"], "1.25",
        "фактор у крестьянина ЕСТЬ (unit.script:596) — и он не должен влиять"
    );

    let classes = classgen::build(&db);
    let speed = |sid: &str| classes[classgen::class_index(&classes, sid).unwrap() as usize].speed;
    assert_eq!(speed("peaaus"), ratio(3, 2), "крестьянин 1.5 тайла/с");
    // Замер: 1.425 тайла/с при погрешности ±1 % центроида. Держим полосу ±7 %,
    // чтобы тест ловил подмену формулы (1.2 = −20 %), а не шум замера.
    let measured = ratio(1425, 1000);
    let dev = (speed("peaaus") - measured) / measured;
    assert!(
        dev.abs() < ratio(7, 100),
        "расхождение с замером {dev} больше 7 %"
    );
}

/// Куда крестьянин НЕСЁТ добытое — `objprop.resourcebase[restype]`
/// (`_unit_GetNearestStorehouse`, `unit.script:9574-9604`). Проверка на живых
/// файлах игры (пункт владельца 10: «ресурсы можно носить или на склад или в
/// городской центр, пшено — на мельницу»).
///
/// Раскладка оригинала, которую этот тест и сторожит:
///
/// * городской центр (`fracen`) принимает ВСЁ — еду, дерево, камень;
/// * склад (`eursto`) — только дерево и камень, еду он НЕ берёт;
/// * мельница (`eurmil`) — только еду;
/// * шахта (`eurgol`) — своя ветка, крестьянин туда не носит.
#[test]
fn real_buildings_ron_resource_bases() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    let Ok(db) = BuildingDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    // Индексы скриптов 1..3 = еда, дерево, камень (`gc_resource_type_*`).
    // Ключ справочника — пара (нация, sid); нация нас тут не занимает, берём
    // первую запись с таким sid.
    let base = |sid: &str, k: usize| {
        db.buildings
            .iter()
            .find(|((_, s), _)| s == sid)
            .unwrap_or_else(|| panic!("нет {sid}"))
            .1
            .extra
            .get(&format!("resourcebase[{k}]"))
            .copied()
            .unwrap_or(0)
            != 0
    };
    assert_eq!(
        [base("fracen", 1), base("fracen", 2), base("fracen", 3)],
        [true, true, true],
        "городской центр принимает всё"
    );
    assert_eq!(
        [base("eursto", 1), base("eursto", 2), base("eursto", 3)],
        [false, true, true],
        "склад — дерево и камень, но не еду"
    );
    assert_eq!(
        [base("eurmil", 1), base("eurmil", 2), base("eurmil", 3)],
        [true, false, false],
        "мельница — только зерно"
    );
}

/// N-K111. При создании группы среду задаёт первый добавленный член
/// (player.script:942-952,956-957, squad.script:721-735). Для штатных
/// отрядов M4 выбор пути по классу каждого бойца даёт ту же среду.
/// Если появятся смешанные отряды, это допущение придётся пересмотреть.
#[test]
fn real_squad_rosters_share_land_locomotion() {
    use sim::map::Locomotion;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    if !path.exists() {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    }
    let classes = classgen::build(&SpecDb::load(&path).expect("units.ron"));
    for entry in data::formation::OFFICERS {
        for sid in [entry.officer, entry.drummer]
            .into_iter()
            .chain(entry.units.iter().copied())
        {
            let class = &classes[classgen::class_index(&classes, sid).expect(sid) as usize];
            let loco = class.locomotion();
            assert_eq!(loco, Locomotion::Land, "{} с {sid}", entry.officer);
        }
    }
}

/// Против реального extracted/units.ron (перегенерируется spec-extractor'ом
/// из Steam-копии; файл в .gitignore — на машинах без него тест пропускается).
#[test]
fn real_units_ron_ground_combat_set() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(db) = SpecDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let classes = classgen::build(&db);
    // 125 sid оригинала -> 119: 105 наземных боевых (33-4 lightinfantry, mis*
    // вычтены; 21 shooter, 7 grenadier, 7 archer, 8 peasant, 10 fasthorse,
    // 13 hardhorse, 10 horseshooter), ПЯТЬ артиллерийских
    // (`objprop.bartillery`, unit.script:1725, 1757, 1788, 1815, 1847) и
    // ДЕВЯТЬ водных (`objprop.media = water`, unit.script:1860 и далее) —
    // кирпич N-K81.
    assert_eq!(classes.len(), 119, "состав фильтра изменился");
    assert!(classes.windows(2).all(|p| p[0].sid < p[1].sid));
    // Водные: ровно девять sid поставки, ни одним больше.
    let ships: Vec<&str> = classes
        .iter()
        .filter(|c| c.is_water())
        .map(|c| c.sid.as_str())
        .collect();
    assert_eq!(
        ships,
        [
            "battleship",
            "chaika",
            "ferry",
            "fishboat",
            "frigate",
            "galley",
            "xebec",
            "yacht",
            "yachttur",
        ]
    );
    // Артиллерия внутри — ровно пять sid и ни одним больше.
    let art: Vec<&str> = classes
        .iter()
        .filter(|c| c.is_artillery())
        .map(|c| c.sid.as_str())
        .collect();
    assert_eq!(
        art,
        ["cannon", "framegun", "howitzer", "mortar", "multicannon"]
    );
    for absent in ["misdonkey", "unitbox", "misgeneral"] {
        assert_eq!(classgen::class_index(&classes, absent), None, "{absent}");
    }
    // ПРОВОДКА трёх морских чисел из `extracted/units.ron` в класс (кирпич
    // N-K81). Тесты `tests/naval.rs` собирают классы руками, поэтому обрыв
    // проводки виден только здесь.
    //
    // * `speed` — `acl.movestep * 1000 / acl.movestepinterval`
    //   (`refspeed.acl:124-129` `frigatewalk` 0.028125 за 25 мс = 1.125
    //   тайла/с; `:74-78` `fishboatwalk` 0.015 = 0.6; `:113-118` `galleywalk`
    //   0.0375 = 1.5);
    // * `move_turn_step` — `acl.turnstep` (галера 4.45, лодка 1.1125,
    //   остальные 2.225) за шаг `TurnStepInterval = 50` мс
    //   (`ref/refunit.prop:191`), то есть за тик;
    // * `radius` — `objprop.radius` в пикселях (`unit.script:1962` фрегат 90,
    //   `:1858` лодка 40, `:1925` галера 80; `dmscript.global:668-676`),
    //   1 тайл = 160/3 px.
    let ship = |sid: &str| &classes[classgen::class_index(&classes, sid).expect(sid) as usize];
    let px = |n: i64| ratio(n * 3, 160);
    let f = ship("frigate");
    assert_eq!(
        (f.speed, f.move_turn_step, f.move_step_interval_ms, f.radius),
        (ratio(9, 8), ratio(2225, 1000), 25, px(90)),
        "фрегат: 1.125 тайла/с, 2.225 °/тик, 90 px"
    );
    let b = ship("fishboat");
    assert_eq!(
        (b.speed, b.move_turn_step, b.radius),
        (ratio(3, 5), ratio(11125, 10000), px(40)),
        "рыбацкая лодка: 0.6 тайла/с, 1.1125 °/тик, 40 px"
    );
    let g = ship("galley");
    assert_eq!(
        (g.speed, g.move_turn_step, g.radius),
        (ratio(3, 2), ratio(445, 100), px(80)),
        "галера: 1.5 тайла/с, 4.45 °/тик, 80 px"
    );
    // Ни у одного водного класса числа не остались умолчаниями
    // (`refunit.acl:9` = 10 °/шаг, `refunit.prop:177` = 25 мс).
    for c in classes.iter().filter(|c| c.is_water()) {
        assert_ne!(c.move_turn_step, sim::Fx::from_num(10), "{}", c.sid);
        assert_eq!(c.move_step_interval_ms, 25, "{}", c.sid);
        assert!(c.radius > sim::Fx::ZERO, "{}", c.sid);
    }

    // Пикинёр: точные статы m1 (unit.script:631-636), скорость реальная.
    let p = &classes[classgen::class_index(&classes, "pikeman").unwrap() as usize];
    assert_eq!(p.maxhp, 90);
    assert_eq!(p.protection, [3, 2, 4, 210, 6, 40]);
    assert_eq!(p.price, [25, 0, 0, 3, 20, 0]);
    assert_eq!(p.speed, ratio(6, 5));

    // Гусар (быстрая кавалерия): 3.6 тайла/с — TrackPointMoveStep 0.09
    // (fasthorse.acl = refspeed.acl:31) за 25 мс (refunit.prop:177),
    // walkintervalfactor дефолтный 1 (lib/classes.script:3667).
    // Радиус коня 15 px (dmscript.global:666).
    let h = &classes[classgen::class_index(&classes, "hussar").unwrap() as usize];
    assert_eq!(h.speed, ratio(18, 5));
    assert_eq!(h.radius, ratio(9, 32));
    assert_eq!(h.maxhp, 230);

    // Кирасир (тяжёлая кавалерия): шаг 0.0525 (hardhorse.acl = refspeed.acl:23)
    // за 25 мс = 2.1 тайла/с; walkintervalfactor 1.25 (cWalkIntervalHardHorse,
    // lib/unit.script:597, 1429) — темп анимации, в шаг не входит (N-K8).
    // Цена — из ветки `case objprop.sid of 'cuirassier'` (unit.script:1441),
    // а НЕ базовая 120/0/0/10/40/0 общей ветки (:1423).
    let c = &classes[classgen::class_index(&classes, "cuirassier").unwrap() as usize];
    assert_eq!(c.speed, ratio(21, 10));
    assert_eq!(c.maxhp, 300);
    assert_eq!(c.price, [120, 0, 0, 35, 25, 0]);
    assert_eq!(c.protection, [2, 4, 10, 160, 5, 80]); // unit.script:1442
    assert_eq!(c.build_ticks, 450); // 22.5*32 = 720 кадров × 20/32 (:1443)
    assert_eq!(c.radius, ratio(9, 32));

    // Наёмник: `if (bmercenary)` (unit.script:1041-1060) — цена, время найма
    // и удорожание приходят из ДАННЫХ, а не из синтетики теста.
    let a = &classes[classgen::class_index(&classes, "archerdip").unwrap() as usize];
    assert!(a.mercenary, "archerdip — наёмник (unit.script:613-614)");
    assert_eq!(a.price, [0, 0, 0, 15, 0, 0]); // :1048
    assert_eq!(a.maxhp, 20); // :1043
    assert_eq!(a.build_ticks, 25); // 40 кадров × 20/32 = 25 (:1050)
    assert_eq!(a.cost_percent, 10_050); // costpercent 100.5 (:1051)
                                        // обычный лучник наёмником не является и стоит по-другому
    let ar = &classes[classgen::class_index(&classes, "archer").unwrap() as usize];
    assert!(!ar.mercenary);
    assert_eq!(ar.price, [20, 2, 0, 1, 0, 0]); // :1013
    assert_eq!(ar.cost_percent, sim::production::COST_PERCENT_BASE);

    // Четыре священника шиппящейся игры (unit.script:1151-1188, кирпич
    // N-K17): sid, maxhp, лечение за удар, `radiusmax` ствола и
    // `searchradius` объекта в пикселях, цена, золото содержания.
    //
    // ДВА РАЗНЫХ ЧИСЛА: `radiusmax` приходит из `SetObjBaseWeapon`, а
    // `searchradius` — из `SetObjBaseSearchBuildVisionScore`, и у `pope`
    // (350 против 500) и `mullah` (500 против 500 — совпало) они живут в
    // разных строках. Совпадение у `priest`/`padre` — случайность данных.
    for (sid, maxhp, heal, px, search_px, price, gold) in [
        ("priest", 100, 20, 400, 400, [60, 0, 0, 25, 0, 0], 20), // :1154, :1157
        ("pope", 75, 25, 350, 500, [40, 0, 0, 20, 0, 0], 20),    // :1167, :1169
        ("mullah", 75, 15, 500, 500, [30, 0, 0, 10, 0, 0], 15),  // :1175, :1177
        ("padre", 90, 30, 400, 400, [50, 0, 0, 40, 0, 0], 40),   // :1184, :1186
    ] {
        let c = &classes[classgen::class_index(&classes, sid).unwrap() as usize];
        assert!(c.bpriest, "{sid}: objprop.bpriest");
        assert_eq!(c.maxhp, maxhp, "{sid}: maxhp");
        assert_eq!(c.price, price, "{sid}: цена");
        assert_eq!(c.consume[3], gold, "{sid}: consume[gold]");
        let w = c
            .weapon
            .as_ref()
            .unwrap_or_else(|| panic!("{sid}: без ствола"));
        assert_eq!(w.kind, sim::class::KIND_HEAL, "{sid}: вид оружия");
        assert_eq!(w.damage, heal, "{sid}: лечение за удар");
        assert_eq!(w.range_max, ratio(px * 3, 160), "{sid}: радиус ствола");
        assert_eq!(
            c.search_radius(),
            ratio(search_px * 3, 160),
            "{sid}: searchradius (SetObjBaseSearchBuildVisionScore)"
        );
        assert!(
            c.can_kill(sim::class::MATERIAL_BODY) && !c.can_kill(sim::class::MATERIAL_BUILDING),
            "{sid}: cankill только по телам"
        );
    }

    // У каждого сгенерированного класса адекватные статы.
    for cl in &classes {
        assert!(cl.maxhp > 0, "{}", cl.sid);
        assert!(cl.speed > Fx::ZERO, "{}", cl.sid);
        assert!(cl.price.iter().all(|p| *p >= 0), "{}", cl.sid);
        if let Some(w) = &cl.weapon {
            assert!(w.damage > 0 && w.range_max > Fx::ZERO, "{}", cl.sid);
            // `weapkind` шире таблицы защиты: у мортиры это `mortarball`,
            // у священника `heal` — столбца защиты нет ни у того, ни у
            // другого (`protection_of` даёт 0).
            assert!(w.kind <= sim::class::KIND_HEAL, "{}", cl.sid);
        }
    }
}

// ---- Здания -----------------------------------------------------------

fn building_spec(sid: &str, maxhp: i64, price: [i64; 6], buildtime: i64) -> BuildingSpec {
    BuildingSpec {
        cid: 0,
        sid: sid.into(),
        maxhp,
        price: price.to_vec(),
        buildtime,
        usage: 0,
        ..Default::default()
    }
}

/// Положить спек в справочник под его же (cid, sid).
fn put(db: &mut BuildingDb, spec: BuildingSpec) {
    db.buildings.insert((spec.cid, spec.sid.clone()), spec);
}

/// Конверсия спека здания: цена, HP, футпринт из маски .prop и время стройки
/// (`_misc_BuildtimeToTime`, misc.script:478-482 — 0.03125 × 10 с на единицу).
#[test]
fn building_conversion_units_and_footprint() {
    let mut db = BuildingDb::default();
    // eurmil: unit.script:2141-2145 (hp 20000, buildtime 300, 30 wood/150 stone),
    // маска — eurmil.prop:46-52.
    let mut mill = building_spec("eurmil", 20_000, [0, 30, 150, 0, 0, 0], 300);
    mill.mask = ["00100", "01110", "11111", "01110", "00100"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    put(&mut db, mill);
    // Шахта: usage = gc_obj_usage_mine (7) -> нулевой запас вокруг.
    let mut mine = building_spec("eurgol", 2500, [0, 100, 100, 0, 0, 0], 300);
    mine.usage = sim::building::USAGE_MINE;
    put(&mut db, mine);

    let classes = classgen::build_buildings(&db);
    assert!(classes.windows(2).all(|p| p[0].sid < p[1].sid));
    assert!(classes.iter().all(|c| c.cid.is_none()), "вариантов нет");
    let m = &classes[classgen::building_index(&classes, "eurmil").unwrap() as usize];
    assert_eq!(m.maxhp, 20_000);
    assert_eq!(m.price, [0, 30, 150, 0, 0, 0]);
    // 300 × 0.3125 с = 93.75 с × 20 тиков/с = 1875 тиков
    assert_eq!(m.build_ticks, 1875);
    assert_eq!((m.footprint.w, m.footprint.h), (5, 5));
    assert_eq!(m.footprint.cells.len(), 13);
    assert_eq!(m.clearance, sim::building::CLEARANCE_DEFAULT);

    let g = &classes[classgen::building_index(&classes, "eurgol").unwrap() as usize];
    assert_eq!(g.clearance, 0, "шахта строится вплотную к месторождению");
    // без маски в .prop — футпринт в одну полутайловую клетку
    assert_eq!(g.footprint.cells, vec![(0, 0)]);
    // без секции ExitPoints — центр здания
    assert_eq!(g.exit_point, sim::V2::ZERO);
}

/// `exit_point` спека — сотые мировой единицы (`ExitPoints` из
/// `data/game/var/objcustom.cfg`); класс ядра несёт их точной дробью Fx.
#[test]
fn building_exit_point_hundredths_to_fx() {
    let mut db = BuildingDb::default();
    let mut bar = building_spec("ausbar", 2000, [0, 0, 0, 0, 0, 0], 300);
    bar.exit_point = Some([198, 226]); // objcustom.cfg:3-15, последняя точка
    put(&mut db, bar);
    let classes = classgen::build_buildings(&db);
    let b = &classes[classgen::building_index(&classes, "ausbar").unwrap() as usize];
    assert_eq!(b.exit_point, sim::V2::new(ratio(198, 100), ratio(226, 100)));
}

/// ТОЧКА СДАЧИ каждого приёмника ресурса свободна от собственной маски.
///
/// Это инвариант оригинала, а не наше пожелание: `_unit_DoReturnToStorehouse`
/// пишет `ErrorLog('resourcepoint on collision')`, если точка попала на
/// коллизию (unit.script:9624). Держим его тестом, потому что на нём стоит вся
/// сдача: крестьянин идёт именно в эту точку и засчитывает ношу в 0.7071 тайла
/// от неё (unit.script:9702-9705). Точка на занятой полуклетке = ноша,
/// которую некому донести.
///
/// Без `extracted/buildings.ron` тест пропускается.
#[test]
fn resource_point_of_every_store_is_free_of_its_own_mask() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    let Ok(db) = BuildingDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let classes = classgen::build_buildings(&db);
    let mut checked = 0;
    let mut bad: Vec<String> = Vec::new();
    for c in &classes {
        if !c.resource_base.iter().any(|v| *v) {
            continue;
        }
        // Класс без маски — фантом: у наций `lit` (23) и `tat` (22) есть
        // номер в country.script:33-34, но ни одного файла `.prop`, поэтому
        // футпринт вырождается в одну ячейку ([`Footprint::single`]). Спрашивать
        // с них точку сдачи нечего — в игре таких зданий не существует.
        if c.footprint == sim::Footprint::single() {
            continue;
        }
        let off = c.resource_point.expect("класс из спека всегда несёт точку");
        // Ячейка маски = полтайла: смещение в мировых единицах -> полуклетка
        // того же якоря (`Footprint::cells_at((0, 0))`).
        let cell = (sim::map::half_of(off.x), sim::map::half_of(off.y));
        if c.footprint.cells_at((0, 0)).any(|p| p == cell) {
            bad.push(format!("{} {off:?} -> {cell:?}", c.sid));
        }
        checked += 1;
    }
    assert!(checked > 20, "приёмников ресурса проверено: {checked}");
    assert!(
        bad.is_empty(),
        "точка сдачи на занятой полуклетке: {bad:?}. Если тут ВЕСЬ список          приёмников с (0, 0) — файл extracted/buildings.ron СТАРЫЙ, снят до          импорта `ResourcePoint`: перегенерируйте          `cargo run -p spec-extractor -- --buildings`"
    );
}

/// Против реального extracted/buildings.ron (генерируется
/// `spec-extractor --buildings`; без файла тест пропускается).
#[test]
fn real_buildings_ron_shape() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    let Ok(db) = BuildingDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let classes = classgen::build_buildings(&db);
    assert!(classes.len() > 200, "зданий: {}", classes.len());
    // Порядок таблицы — (sid, cid); общий вариант sid идёт первым.
    assert!(classes
        .windows(2)
        .all(|p| (p[0].sid.as_str(), p[0].cid) < (p[1].sid.as_str(), p[1].cid)));

    // Мельница: unit.script:2141-2145; маска eurmil.prop — ромб 5×5.
    let m = &classes[classgen::building_index(&classes, "eurmil").unwrap() as usize];
    assert_eq!(m.maxhp, 20_000);
    assert_eq!(m.price, [0, 30, 150, 0, 0, 0]);
    assert_eq!(m.build_ticks, 1875);
    assert_eq!((m.footprint.w, m.footprint.h), (5, 5));
    // Русская мельница — ветка commonrus (unit.script:2146-2150).
    let r = &classes[classgen::building_index(&classes, "rusmil").unwrap() as usize];
    assert_eq!(r.maxhp, 15_000);
    assert_eq!(r.price, [0, 210, 0, 0, 0, 0]);

    // Ратуша: базовые 4000 hp / 700 wood / 700 stone (unit.script:2371),
    // французская — 4500 (unit.script:2380).
    let a = &classes[classgen::building_index(&classes, "auscen").unwrap() as usize];
    assert_eq!(a.maxhp, 4000);
    assert_eq!(a.price, [0, 700, 700, 0, 0, 0]);
    // Точка выхода — ПОСЛЕДНЯЯ запись `ExitPoints` (objcustom.cfg:15033,
    // doprogressorders.inc:256-258), а не центр здания.
    assert_eq!(
        a.exit_point,
        sim::V2::new(ratio(195, 100), ratio(231, 100)),
        "auscen: точка выхода"
    );
    let bar = &classes[classgen::building_index(&classes, "ausbar").unwrap() as usize];
    assert_eq!(
        bar.exit_point,
        sim::V2::new(ratio(198, 100), ratio(226, 100))
    );
    let sta = &classes[classgen::building_index(&classes, "aussta").unwrap() as usize];
    assert_eq!(
        sta.exit_point,
        sim::V2::new(ratio(285, 100), ratio(177, 100))
    );
    let f = &classes[classgen::building_index(&classes, "fracen").unwrap() as usize];
    assert_eq!(f.maxhp, 4500);

    // Дом: 4000 hp, 100 wood/100 stone (unit.script:2403).
    let h = &classes[classgen::building_index(&classes, "aushou").unwrap() as usize];
    assert_eq!(h.maxhp, 4000);
    assert_eq!(h.price, [0, 100, 100, 0, 0, 0]);

    // Каждый класс пригоден к постановке.
    for c in &classes {
        assert!(c.maxhp > 0, "{}", c.sid);
        assert!(!c.footprint.cells.is_empty(), "{}", c.sid);
        assert!(c.price.iter().all(|p| *p >= 0), "{}", c.sid);
        assert!(c.clearance >= 0, "{}", c.sid);
    }
    // Палитра редактора: у польской нации здания должны быть в наборе.
    for sid in ["polcen", "polhou", "polbar", "eursto", "eurtow"] {
        assert!(
            classgen::building_index(&classes, sid).is_some(),
            "нет здания {sid}"
        );
    }
}

/// Ключ (нация, sid) доезжает до классов ядра: у деревянной стены и ворот
/// два набора чисел, и `building_index_for` отдаёт нации её собственный.
///
/// Числа — unit.script:2285-2309: база 1500 hp / 18 buildtime / 10 дерева /
/// 32 расхода, у Украины 2500 / 26 / 12 / 40; ворота `ukrwga` — 1500 hp у
/// Украины (:2306) против 1000 у всех прочих (:2308).
#[test]
fn real_nation_variants_reach_core_classes() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    let Ok(db) = BuildingDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let classes = classgen::build_buildings(&db);
    // cid Украины — 5 (country.script:10-33).
    const UKR: u8 = 5;
    let at = |i: u16| &classes[i as usize];

    for (sid, common_hp, ukr_hp) in [("ukrwwa", 1500, 2500), ("ukrwga", 1000, 1500)] {
        let common = classgen::building_index(&classes, sid).expect(sid);
        let ukr = classgen::building_index_for(&classes, UKR, sid).expect(sid);
        assert_ne!(common, ukr, "{sid}: у Украины обязан быть свой класс");
        assert_eq!(at(common).cid, None, "{sid}: общий вариант");
        assert_eq!(at(ukr).cid, Some(UKR), "{sid}: украинский вариант");
        assert_eq!(at(common).maxhp, common_hp, "{sid}: hp общего");
        assert_eq!(at(ukr).maxhp, ukr_hp, "{sid}: hp украинского");
        // Прочие нации получают общий класс — тот же индекс.
        for cid in [0u8, 4, 10, 21] {
            assert_eq!(
                classgen::building_index_for(&classes, cid, sid),
                Some(common),
                "{sid}: нация {cid} обязана брать общий вариант"
            );
        }
    }
    // Цена и расход камня/дерева у стены тоже расходятся (unit.script:2290-2296).
    let wwa_common = at(classgen::building_index(&classes, "ukrwwa").unwrap());
    let wwa_ukr = at(classgen::building_index_for(&classes, UKR, "ukrwwa").unwrap());
    assert_eq!(wwa_common.price, [0, 10, 0, 0, 0, 0]);
    assert_eq!(wwa_ukr.price, [0, 12, 0, 0, 0, 0]);
    assert_eq!(wwa_common.buildtime, 18);
    assert_eq!(wwa_ukr.buildtime, 26);

    // Здание без расхождений — один класс на всех, у него `cid = None`.
    let mill = classgen::building_index(&classes, "eurmil").expect("eurmil");
    assert_eq!(at(mill).cid, None);
    for cid in [0u8, 1, 3, 21] {
        assert_eq!(
            classgen::building_index_for(&classes, cid, "eurmil"),
            Some(mill)
        );
    }
    // Ровно два расхождения на всю игру — деревянная стена и ворота Украины.
    let variants: Vec<(&str, u8)> = classes
        .iter()
        .filter_map(|c| c.cid.map(|cid| (c.sid.as_str(), cid)))
        .collect();
    assert_eq!(variants, vec![("ukrwga", UKR), ("ukrwwa", UKR)]);
}

/// `sim.object-direction`: `DefaultRollAngle` из `.prop` доезжает до классов
/// ядра и совпадает со спекой §4.1 посимвольно. Угол — чистая функция sid: у
/// разных наций ратуша развёрнута по-разному, но у одной нации всегда одинаково.
#[test]
fn building_roll_reaches_classes_and_matches_props() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/buildings.ron");
    let Ok(db) = BuildingDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    let classes = classgen::build_buildings(&db);
    let roll =
        |sid: &str| classes[classgen::building_index(&classes, sid).expect(sid) as usize].roll_deg;
    // Ратуши четырёх наций — четыре разных разворота (спека §4.1, строки cen).
    assert_eq!(roll("auscen"), 45);
    assert_eq!(roll("engcen"), 135);
    assert_eq!(roll("bavcen"), 225);
    assert_eq!(roll("porcen"), 315);
    // Семь алжирских зданий своей секции `directionupproperty` не имеют — угол
    // наследуется по ФАЙЛОВОМУ refurl с `turbar` (спека §5.1, крайний случай 1):
    // 135, а НЕ 0. Это и был баг импортёра, о котором говорит спека.
    assert_eq!(roll("turbar"), 135);
    assert_eq!(roll("algbar"), 135);
    // Направление — единичный вектор из угла (`BuildingClass::direction`).
    let cen = &classes[classgen::building_index(&classes, "auscen").unwrap() as usize];
    assert_eq!(cen.direction(), sim::rotate::dir_from_roll(45));
    assert_eq!(cen.direction(), sim::rotate::dir_from_roll(cen.roll_deg));
}

/// Море, второй слой (кирпич N-K81b): числа парома и секторы залпа доезжают
/// до класса из `extracted/units.ron` и `objcustom.cfg`.
///
/// Паром: `transport = 80+40 = 120` (unit.script:2043), `exitMaxDelay =
/// 0.375` с (`:2048`) → 8 тиков, `explradius = 95` px (`:2047`), точки выхода
/// `(0, 0)` и `(5.5, 0)`, корпус `x ±1`, `z ±3.5` (objcustom.cfg:26618-26639).
/// Фрегат: оба борта (`:1983-1987`), корпус `x ±0.7`, `z −2..3.2`
/// (objcustom.cfg:26815-26823). Галера — нос (`:1953-1957`), чайка — нос и
/// корма (`:2026-2029`). Рыболов — нулевой корпус (`:26606-26615`).
#[test]
fn real_units_ron_naval_second_layer() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/units.ron");
    let Ok(db) = SpecDb::load(&path) else {
        eprintln!("skip: {} не сгенерирован", path.display());
        return;
    };
    if db.units["ferry"].custom_aabb.is_none() {
        eprintln!("skip: units.ron собран старым экстрактором (нет CustomAABB)");
        return;
    }
    let classes = classgen::build(&db);
    let cls = |sid: &str| &classes[classgen::class_index(&classes, sid).expect(sid) as usize];
    let px = |v: i64| Fx::from_num(v * 3) / 160;
    let tiles = |h: i64| Fx::from_num(h) / 100;
    let ferry = cls("ferry");
    assert_eq!(ferry.transport, 120);
    assert!(ferry.is_transport());
    assert_eq!(ferry.exit_delay_ticks, 8);
    assert_eq!(ferry.explradius, px(95));
    assert_eq!(
        ferry.exit_points,
        vec![sim::V2::ZERO, sim::V2::new(tiles(550), Fx::ZERO)]
    );
    assert_eq!(
        ferry.custom_aabb,
        // objcustom.cfg:26621-26626 — X ±1, Y −0.2…1, Z ±3.5.
        Some([
            tiles(-100),
            tiles(100),
            tiles(-20),
            tiles(100),
            tiles(-350),
            tiles(350)
        ])
    );
    assert!(!ferry.shot_direction, "у парома оружия нет");
    let frigate = cls("frigate");
    assert!(frigate.shot_direction);
    assert_eq!(
        frigate.shot_sectors,
        sim::class::SHOT_LEFT | sim::class::SHOT_RIGHT
    );
    assert_eq!(
        frigate.custom_aabb,
        // objcustom.cfg:26817-26822 — X ±0.7, Y −0.4…0.9, Z −2…3.2.
        Some([
            tiles(-70),
            tiles(70),
            tiles(-40),
            tiles(90),
            tiles(-200),
            tiles(320)
        ])
    );
    assert_eq!(frigate.explradius, px(80));
    assert_eq!(cls("galley").shot_sectors, sim::class::SHOT_FORWARD);
    assert_eq!(
        cls("chaika").shot_sectors,
        sim::class::SHOT_FORWARD | sim::class::SHOT_BACK
    );
    assert_eq!(cls("fishboat").custom_aabb, Some([Fx::ZERO; 6]));
    for sid in ["pikeman", "musketeer", "cannon"] {
        assert_eq!(cls(sid).transport, 0, "{sid}: не транспорт");
        assert!(cls(sid).exit_points.is_empty(), "{sid}");
        assert!(cls(sid).custom_aabb.is_none(), "{sid}");
    }
    // Артиллерия несёт свой `explradius` (unit.script:1729): 25 px.
    assert_eq!(cls("cannon").explradius, px(25));
    assert_eq!(cls("pikeman").explradius, Fx::ZERO);
}
