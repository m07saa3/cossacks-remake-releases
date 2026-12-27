//! Встроенные сценарии: тесты, бенч, золотые реплеи. Голдены и бенч не
//! зависят от Steam-копии.
//!
//! Статы M1.5 — ТОЧНЫЕ значения оригинала (сверены агентом R5 по
//! lib/unit.script через spec-extractor): 1 мировая единица = 1 тайл =
//! 53.3333 пикселя C3; тики = кадры × 20/32 (кадр оригинала = 1/32 с).
//! Скорость всех пятерых — 1.2 тайла/с: `TrackPointMoveStep = 0.03` цикла
//! ходьбы (`data/animations/acl/infantry.acl`, он же `refspeed.acl:7`) за
//! `MoveStepInterval = 25` мс (`data/objects/ref/refunit.prop:177`).
//! `walkintervalfactor = 1.25` (`cWalkIntervalInf`, unit.script:596) сюда НЕ
//! входит: он темп проигрывания анимации (`ontagstates.inc:512, 938-939`), а
//! не шаг трек-поинта — доказано замером крестьянина 1.425 ± 1 % тайла/с
//! (`observed-timings.md` §4.6, ночь N-K8; до неё здесь стояло 0.96).
//! Радиус тела пехоты — 10 px = 0.1875 тайла.
//! Pause милишников в оригинале 0: движок паузы не ставит вовсе
//! (`unit.script:10759`, `:10786`), темп ударов задаёт петля состояния
//! `attackN` контроллера `.acl` — один удар на проигрывание клипа
//! (`infantry.acl:1732-1765`). Пауза = кадры клипа × `Round(Interval / 0.8)`,
//! где `Interval` = 33 мс (`refobj.actor:82`), а 0.8 — `animinterval` действия
//! атаки (`ontagstates.inc:267-268`), который такт ДЕЛИТ
//! (`cossacks.exe:0x00568baf`, кирпич N-K139): 41 мс на кадр. Те же числа
//! ядро считает из спека в `classgen::anim_pause_ticks` (кирпич N-K26). До
//! N-K26 всем троим стояли общие 10 тиков; до N-K139 множитель стоял в
//! числителе и весь темп боя шёл в 1.55 раза быстрее оригинала.

use crate::access::ARTIND_NONE;
use crate::building::BuildingClass;
use crate::class::{
    mmask, UnitClass, WeaponClass, KIND_ARROW, KIND_BULLET, KIND_PIKE, MATERIAL_BODY,
    MATERIAL_WOODWALL, NUM_KINDS, NUM_RESOURCES,
};
use crate::command::Command;
use crate::formation::FormationKind;
use crate::fx::{Fx, V2};
use crate::map::Map;
use crate::production::COST_PERCENT_BASE;
use crate::replay::{Replay, REPLAY_VERSION};
use crate::world::UnitId;

pub const CLASS_PIKEMAN: u16 = 0;
pub const CLASS_MUSKETEER: u16 = 1;
pub const CLASS_OFFICER: u16 = 2;
pub const CLASS_DRUMMER: u16 = 3;
/// Лучник — единственный в m1-наборе, кто стреляет НАСТОЯЩИМ снарядом
/// (`STRELA`), да ещё и с разбросом; добавлен пакетом Я2 ради сценария
/// `archer_volley` (docs/design/ya2-damage.md §4).
pub const CLASS_ARCHER: u16 = 4;
/// Рейтар — конница m1-набора (пакет Я5): нужен кавалерийским строям
/// `PRUS/TRI/SHER` и шагу сетки 48 px. Приписан В КОНЕЦ: индекс класса едет
/// в командах реплея, вставка в середину сдвинула бы весь корпус голденов.
pub const CLASS_REITER: u16 = 5;

fn ratio(n: i32, d: i32) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// Стартовые ресурсы встроенных сценариев: хватает на любые их армии
/// (Command::Spawn списывает цену; поведение сценариев не должно зависеть
/// от нехватки).
fn rich_sides(n: usize) -> Vec<[i64; NUM_RESOURCES]> {
    vec![[1_000_000; NUM_RESOURCES]; n]
}

pub fn m1_classes() -> Vec<UnitClass> {
    let speed = ratio(6, 5); // 1.2 тайла/с (см. док модуля)
    let radius = ratio(3, 16); // 10 px
    vec![
        // unit.script:631-636: hp 90, prot (3,2,4,210,6,40), пика 8,
        // 35..100 px (radiusmin < 3.5 тайла обнуляется движком), search 700 px.
        UnitClass {
            sid: "pikeman".into(),
            maxhp: 90,
            speed,
            radius,
            protection: [3, 2, 4, 210, 6, 40],
            price: [25, 0, 0, 3, 20, 0], // units.ron (SetObjBasePrice, unit.script:633)
            weapon: Some(WeaponClass {
                damage: 8,
                // pause 0: цикл `attack0` = 15 кадров (32..46,
                // `animations/aaf/pikeman.aaf:4`) × 41 мс = 615 мс.
                pause_ticks: 12,
                // Замах `prepare0` = 10 кадров (135..144,
                // `animations/aaf/pikeman.aaf:7`) × 41 мс = 410 мс.
                windup_ticks: 8,
                // Ствол у класса ОДИН (`weapons: Vec::new()`), менять его не на
                // что: цена клипа `trans{M}{N}` (N-K90) не читается.
                swap_ticks: [0; 3],
                range_min: Fx::ZERO,
                idle_bonus: Fx::ZERO,
                range_max: ratio(15, 8), // 100 px = 1.875
                detect: ratio(105, 8),   // search 700 px = 13.125
                // detectradiusmin = 0 (шестой аргумент SetObjBaseWeapon,
                // unit.script:632) — мёртвой зоны у пики нет.
                detect_min: Fx::ZERO,
                // detectradiusmax = 100000 px (седьмой аргумент, :632).
                detect_max: ratio(100_000 * 3, 160),
                // `attmask` пике не присваивается — обычный ствол.
                attmask: 0,
                shot_cost: [0; NUM_RESOURCES],
                kind: KIND_PIKE,
                // Пике `weaponsid` не задан: weaponid = 0, урон мгновенный
                // (onaclanimationreachedattack.inc:36-44).
                weapon_type: crate::weapon::WEAPON_NONE,
                dispersion: Fx::ZERO,
            }),
            // buildtime 144 кадра (unit.script:636) = 4.5 с = 90 тиков
            build_ticks: 90,
            usage: 20,   // gc_obj_usage_lightinfantry (units.ron, unit.script:631)
            aiforce: 10, // пикинёр (units.ron, unit.script:639)
            cost_percent: COST_PERCENT_BASE,
            fishing: Default::default(),
            mercenary: false,
            // Лимита по количеству у пехоты нет: в секции UNIT LOCK всего две
            // записи — дипцентр и паром (country.script:3118-3129).
            unit_lock: 0,
            // `SetObjBaseMaterialCanKill(objprop, body, body, woodwall, 0,0,0)`
            // (unit.script:635): пикинёр бьёт тела и ДЕРЕВЯННЫЕ стены, но не
            // каменные и не здания.
            material: MATERIAL_BODY,
            kmask: mmask(MATERIAL_BODY) | mmask(MATERIAL_WOODWALL),
            shield: 0,
            // Не артиллерия (`gc_obj_artind_none`, dmscript.global:449).
            artind: ARTIND_NONE,
            // Пехота: шаг поворота по умолчанию (rotatespeed 5 · 2.225,
            // dmscript.global:622); выстрелу он у нас не мешает — гейт
            // поворота включён только артиллерии (см. combat::aim_at).
            turn_step: Fx::from_num(crate::class::TURN_STEP_DEFAULT_MILLI) / 1000,
            move_turn_step: Fx::from_num(11125) / 1000,
            move_step_interval_ms: 25,
            // objprop.bcapture у пехоты не выставлен — её убивают, а не
            // забирают (unit.script:2094-2098).
            bcapture: false,
            bartprepare: false,
            // Расхода на выстрел у пикинёра нет: `objprop.weapon[i].cost`
            // присваивается только орудиям, стрелкам и лучникам.
            shot_cost: [0; NUM_RESOURCES],
            // `objprop.bturnoff` пехоте не присваивается (unit.script:631-636):
            // без золота пикинёр бьёт как ни в чём не бывало.
            bturnoff: false,
            // `objprop.score` — последний аргумент
            // SetObjBaseSearchBuildVisionScore (unit.script:636).
            score: 10,
            // Слот один — список слотов пуст, `slots()` отдаёт `weapon`
            // (см. [`crate::class::UnitClass::weapons`]).
            weapons: Vec::new(),
            search_min: None,
            // `objprop.vision` = 1, обзор 24 тайлов (unit.script:636).
            vision: 1,
            consume: [0; NUM_RESOURCES],
            nohungry: false,
            bpriest: false,
            sm_interval_ms: 100,
            // Сухопутные бойцы m1-набора: `media = land`, индикатора
            // перезарядки нет (кирпичи N-K68 и N-K72).
            media: crate::class::MEDIA_LAND,
            show_delay: false,
            transport: 0,
            exit_delay_ticks: 0,
            shot_direction: false,
            shot_sectors: 0,
            explradius: crate::fx::Fx::ZERO,
            explmedia: crate::class::EXPLMEDIA_DEFAULT,
            exit_points: Vec::new(),
            custom_aabb: None,
        },
        // unit.script:772-782: hp 70, без защиты и БЕЗ milee-оружия,
        // пуля 12, pause 150 кадров = 94 тика, окно 400..800 px, search 800.
        UnitClass {
            sid: "musketeer".into(),
            maxhp: 70,
            speed,
            radius,
            protection: [0; NUM_KINDS],
            price: [45, 0, 0, 6, 5, 0], // units.ron
            weapon: Some(WeaponClass {
                damage: 12,
                // pause 150 кадров (unit.script:774) = 4.6875 с = 94 тика.
                // Квантование по циклу анимации (кирпич N-K29) СТРЕЛКА не
                // касается: `bAttackPauseOk := melee or attackdelay=0`
                // (unit.script:8181) — дальнобойный с недошедшей паузой
                // выходит из состояния атаки (`:8321-8330`) и ждёт её стоя.
                pause_ticks: 94,
                // Замах `prepare1` = 27 кадров (353..379,
                // `animations/aaf/musketeer.aaf:13`) × 41 мс = 1107 мс.
                windup_ticks: 22,
                // Ствол у класса ОДИН (`weapons: Vec::new()`), менять его не на
                // что: цена клипа `trans{M}{N}` (N-K90) не читается.
                swap_ticks: [0; 3],
                range_min: ratio(15, 2), // 400 px = 7.5
                idle_bonus: ratio(3, 5), // 32 px, unit.script:779
                range_max: Fx::from_num(15),
                detect: Fx::from_num(15),
                // detectradiusmin = 0 (unit.script:774) — мушкетёр видит цель
                // на любой дистанции, окно выстрела режет radiusmin.
                detect_min: Fx::ZERO,
                // detectradiusmax = 100000 px (:774).
                detect_max: ratio(100_000 * 3, 160),
                attmask: 0,
                // `objprop.weapon[1].cost[iron] := 2`, `[coal] := 4`
                // (unit.script:776-777) — РЕШЕНИЕ ВЛАДЕЛЬЦА 2026-08-12:
                // расход введён, долг планки data пакета Я3 закрыт. Он сдвигает
                // `res0` голденов (мушкетёрские сценарии), поэтому корпус
                // перегенерирован тем же пакетом (`m5-perception-weapons.md` §6).
                shot_cost: {
                    let mut c = [0; NUM_RESOURCES];
                    c[crate::economy::RES_IRON as usize] = 2;
                    c[crate::economy::RES_COAL as usize] = 4;
                    c
                },
                kind: KIND_BULLET,
                // `objprop.weapon[1].weaponsid := 'SHOTMUSKET'`
                // (unit.script:779): propagation immediate — пуля бьёт в тот
                // же тик, снаряда нет, разброса нет (`dispertion` мушкетёру
                // не присваивается вовсе, unit.script:771-787).
                weapon_type: crate::weapon::W_SHOTMUSKET,
                dispersion: Fx::ZERO,
            }),
            // buildtime 192 кадра (unit.script:782) = 6 с = 120 тиков
            build_ticks: 120,
            usage: 21,  // gc_obj_usage_shooter (units.ron, unit.script:772)
            aiforce: 3, // мушкетёр (units.ron, unit.script:786)
            cost_percent: COST_PERCENT_BASE,
            fishing: Default::default(),
            mercenary: false,
            // Лимита по количеству у пехоты нет: в секции UNIT LOCK всего две
            // записи — дипцентр и паром (country.script:3118-3129).
            unit_lock: 0,
            // `(body, body, 0,0,0,0)` (unit.script:781) — только тела:
            // мушкетёр не может бить ни здания, ни стены.
            material: MATERIAL_BODY,
            kmask: mmask(MATERIAL_BODY),
            shield: 0,
            // Не артиллерия (`gc_obj_artind_none`, dmscript.global:449).
            artind: ARTIND_NONE,
            // Пехота: шаг поворота по умолчанию (rotatespeed 5 · 2.225,
            // dmscript.global:622); выстрелу он у нас не мешает — гейт
            // поворота включён только артиллерии (см. combat::aim_at).
            turn_step: Fx::from_num(crate::class::TURN_STEP_DEFAULT_MILLI) / 1000,
            move_turn_step: Fx::from_num(11125) / 1000,
            move_step_interval_ms: 25,
            // objprop.bcapture у пехоты не выставлен — её убивают, а не
            // забирают (unit.script:2094-2098).
            bcapture: false,
            bartprepare: false,
            // Зеркало `weapon.shot_cost` для панели (ядро списывает расход
            // ВЫБРАННОГО ствола, см. [`crate::class::UnitClass::shot_cost`]).
            shot_cost: {
                let mut c = [0; NUM_RESOURCES];
                c[crate::economy::RES_IRON as usize] = 2;
                c[crate::economy::RES_COAL as usize] = 4;
                c
            },
            // `objprop.bturnoff` мушкетёру не присваивается: без золота он
            // стреляет (замер судьи на оригинале — 72 урона за 900 тиков).
            bturnoff: false,
            // unit.script:782.
            score: 20,
            // Слот один — список слотов пуст, `slots()` отдаёт `weapon`
            // (см. [`crate::class::UnitClass::weapons`]).
            weapons: Vec::new(),
            search_min: None,
            // `objprop.vision` = 2, обзор 28 тайлов (unit.script:782).
            vision: 2,
            consume: [0; NUM_RESOURCES],
            nohungry: false,
            bpriest: false,
            sm_interval_ms: 100,
            // Сухопутные бойцы m1-набора: `media = land`, индикатора
            // перезарядки нет (кирпичи N-K68 и N-K72).
            media: crate::class::MEDIA_LAND,
            show_delay: false,
            transport: 0,
            exit_delay_ticks: 0,
            shot_direction: false,
            shot_sectors: 0,
            explradius: crate::fx::Fx::ZERO,
            explmedia: crate::class::EXPLMEDIA_DEFAULT,
            exit_points: Vec::new(),
            custom_aabb: None,
        },
        // unit.script:1063-1073: hp 125, prot (2,2,5,200,10,30), пика 30,
        // 35..65 px, search 500 px.
        UnitClass {
            sid: "officer".into(),
            maxhp: 125,
            speed,
            radius,
            protection: [2, 2, 5, 200, 10, 30],
            price: [50, 0, 0, 150, 30, 0], // units.ron
            weapon: Some(WeaponClass {
                damage: 30,
                // pause 0: у офицера схема C — `attack0` (29..42,
                // `officer.aaf:6`) плюс «доигровка» `attackpause0` (166..182,
                // `officer.aaf:10`), вместе 31 кадр
                // (`infantryofficer.acl:1750-1769`): 31 × 41 мс = 1271 мс.
                pause_ticks: 25,
                // Замах `prepare0` = 10 кадров (104..113,
                // `animations/aaf/officer.aaf:7`) × 41 мс = 410 мс.
                windup_ticks: 8,
                // Ствол у класса ОДИН (`weapons: Vec::new()`), менять его не на
                // что: цена клипа `trans{M}{N}` (N-K90) не читается.
                swap_ticks: [0; 3],
                range_min: Fx::ZERO,
                idle_bonus: Fx::ZERO,
                range_max: ratio(39, 32), // 65 px = 1.21875
                detect: ratio(75, 8),     // 500 px = 9.375
                detect_min: Fx::ZERO,     // unit.script:1065
                detect_max: ratio(100_000 * 3, 160),
                attmask: 0,
                shot_cost: [0; NUM_RESOURCES],
                kind: KIND_PIKE,
                // Пике `weaponsid` не задан: weaponid = 0, урон мгновенный
                // (onaclanimationreachedattack.inc:36-44).
                weapon_type: crate::weapon::WEAPON_NONE,
                dispersion: Fx::ZERO,
            }),
            // buildtime 320 кадров (units.ron, unit.script:1063-1073) = 200 тиков
            build_ticks: 200,
            usage: 20,  // gc_obj_usage_lightinfantry (units.ron, unit.script:1063)
            aiforce: 2, // офицер (units.ron, unit.script:1074)
            cost_percent: COST_PERCENT_BASE,
            fishing: Default::default(),
            mercenary: false,
            // Лимита по количеству у пехоты нет: в секции UNIT LOCK всего две
            // записи — дипцентр и паром (country.script:3118-3129).
            unit_lock: 0,
            // `(body, body, woodwall, 0,0,0)` (unit.script:1073).
            material: MATERIAL_BODY,
            kmask: mmask(MATERIAL_BODY) | mmask(MATERIAL_WOODWALL),
            shield: 0,
            // Не артиллерия (`gc_obj_artind_none`, dmscript.global:449).
            artind: ARTIND_NONE,
            // Пехота: шаг поворота по умолчанию (rotatespeed 5 · 2.225,
            // dmscript.global:622); выстрелу он у нас не мешает — гейт
            // поворота включён только артиллерии (см. combat::aim_at).
            turn_step: Fx::from_num(crate::class::TURN_STEP_DEFAULT_MILLI) / 1000,
            move_turn_step: Fx::from_num(11125) / 1000,
            move_step_interval_ms: 25,
            // objprop.bcapture у пехоты не выставлен — её убивают, а не
            // забирают (unit.script:2094-2098).
            bcapture: false,
            bartprepare: false,
            // Расхода на выстрел у офицера нет — он бьёт пикой.
            shot_cost: [0; NUM_RESOURCES],
            // `objprop.bturnoff := True` (unit.script:1071): при золоте меньше
            // 4 офицер не бьёт вовсе, хотя платить ему за удар нечем. Ровно
            // тот случай, ради которого гейт нельзя выражать через `shot_cost`.
            bturnoff: true,
            // unit.script:1068.
            score: 10,
            // Слот один — список слотов пуст, `slots()` отдаёт `weapon`
            // (см. [`crate::class::UnitClass::weapons`]).
            weapons: Vec::new(),
            search_min: None,
            // `objprop.vision` = 2, обзор 28 тайлов (unit.script:1068).
            vision: 2,
            consume: [0; NUM_RESOURCES],
            nohungry: false,
            bpriest: false,
            sm_interval_ms: 100,
            // Сухопутные бойцы m1-набора: `media = land`, индикатора
            // перезарядки нет (кирпичи N-K68 и N-K72).
            media: crate::class::MEDIA_LAND,
            show_delay: false,
            transport: 0,
            exit_delay_ticks: 0,
            shot_direction: false,
            shot_sectors: 0,
            explradius: crate::fx::Fx::ZERO,
            explmedia: crate::class::EXPLMEDIA_DEFAULT,
            exit_points: Vec::new(),
            custom_aabb: None,
        },
        // unit.script:1114-1123: hp 75, оружия нет.
        UnitClass {
            sid: "drummer".into(),
            maxhp: 75,
            speed,
            radius,
            protection: [0; NUM_KINDS],
            price: [60, 0, 0, 20, 0, 0], // units.ron
            weapon: None,
            // buildtime 160 кадров (units.ron, unit.script:1114-1123) = 100 тиков
            build_ticks: 100,
            usage: 20,  // gc_obj_usage_lightinfantry (units.ron, unit.script:1114)
            aiforce: 2, // барабанщик (units.ron, unit.script:1122)
            cost_percent: COST_PERCENT_BASE,
            fishing: Default::default(),
            mercenary: false,
            // Лимита по количеству у пехоты нет: в секции UNIT LOCK всего две
            // записи — дипцентр и паром (country.script:3118-3129).
            unit_lock: 0,
            // `(body, 0,0,0,0,0)` (unit.script:1122) — барабанщик не бьёт
            // никого: все ck-аргументы нулевые.
            material: MATERIAL_BODY,
            kmask: 0,
            shield: 0,
            // Не артиллерия (`gc_obj_artind_none`, dmscript.global:449).
            artind: ARTIND_NONE,
            // Пехота: шаг поворота по умолчанию (rotatespeed 5 · 2.225,
            // dmscript.global:622); выстрелу он у нас не мешает — гейт
            // поворота включён только артиллерии (см. combat::aim_at).
            turn_step: Fx::from_num(crate::class::TURN_STEP_DEFAULT_MILLI) / 1000,
            move_turn_step: Fx::from_num(11125) / 1000,
            move_step_interval_ms: 25,
            // objprop.bcapture у пехоты не выставлен — её убивают, а не
            // забирают (unit.script:2094-2098).
            bcapture: false,
            bartprepare: false,
            shot_cost: [0; NUM_RESOURCES],
            // `objprop.bturnoff := True` (unit.script:1119) — у барабанщика он
            // тоже есть, но оружия у барабанщика нет, и наблюдать гейт не на
            // чем.
            bturnoff: true,
            // unit.script:1118.
            score: 10,
            // Слот один — список слотов пуст, `slots()` отдаёт `weapon`
            // (см. [`crate::class::UnitClass::weapons`]).
            weapons: Vec::new(),
            search_min: None,
            // `objprop.vision` = 6, обзор 44 тайлов (unit.script:1118).
            vision: 6,
            consume: [0; NUM_RESOURCES],
            nohungry: false,
            bpriest: false,
            sm_interval_ms: 100,
            // Сухопутные бойцы m1-набора: `media = land`, индикатора
            // перезарядки нет (кирпичи N-K68 и N-K72).
            media: crate::class::MEDIA_LAND,
            show_delay: false,
            transport: 0,
            exit_delay_ticks: 0,
            shot_direction: false,
            shot_sectors: 0,
            explradius: crate::fx::Fx::ZERO,
            explmedia: crate::class::EXPLMEDIA_DEFAULT,
            exit_points: Vec::new(),
            custom_aabb: None,
        },
        // unit.script:999-1010: hp 40, стрела 15 / pause 75 кадров,
        // окно 400..800 px, search 800 px, разброс 175 px, `weaponsid = STRELA`.
        // Скорость 0.03 · 1000 / 25 = 1.2 тайла/с (walkintervalfactor в шаг не
        // входит — см. док модуля).
        UnitClass {
            sid: "archer".into(),
            maxhp: 40,
            speed: ratio(6, 5),
            radius,
            protection: [0; NUM_KINDS],
            price: [20, 2, 0, 1, 0, 0], // SetObjBasePrice, unit.script:1013
            weapon: Some(WeaponClass {
                damage: 15,
                // pause 75 кадров (unit.script:999) = 2.34375 с = 46.875 →
                // 47 тиков. Лук дальнобойный, и период у него равен паузе:
                // квантование по циклу (N-K29) — только для рукопашной
                // (`melee or attackdelay=0`, unit.script:8181).
                pause_ticks: 47,
                // Замах `prepare0` = 2 кадра (28..29,
                // `animations/aaf/archer.aaf:10`) × 41 мс = 82 мс.
                windup_ticks: 2,
                // Ствол у класса ОДИН (`weapons: Vec::new()`), менять его не на
                // что: цена клипа `trans{M}{N}` (N-K90) не читается.
                swap_ticks: [0; 3],
                range_min: ratio(15, 2), // 400 px
                idle_bonus: ratio(3, 5), // 32 px, unit.script:1002
                range_max: Fx::from_num(15),
                detect: Fx::from_num(15), // searchradius 800 px
                // detectradiusmin = 0 (unit.script:999) — мёртвой зоны нет.
                detect_min: Fx::ZERO,
                detect_max: ratio(100_000 * 3, 160),
                // Огненная стрела (слот 1, `attmask = building|wood|woodwall`)
                // в m1-набор не заведена: у нас у лучника один ствол.
                attmask: 0,
                // `objprop.weapon[0].cost[wood] := 1` (unit.script:1003).
                shot_cost: {
                    let mut c = [0; NUM_RESOURCES];
                    c[crate::economy::RES_WOOD as usize] = 1;
                    c
                },
                kind: KIND_ARROW,
                // `objprop.weapon[0].weaponsid := 'STRELA'` (unit.script:1000):
                // летящий снаряд с `buseownerdamage` (weapon.script:443).
                weapon_type: crate::weapon::W_STRELA,
                // `objbase.weapon[0].dispertion := _misc_PixelsToTiles(175)`
                // (unit.script:1001) — хранится в ТАЙЛАХ.
                dispersion: ratio(175 * 3, 160),
            }),
            // buildtime 1.5*32 = 48 кадров (SetObjBaseSearchBuildVisionScore,
            // unit.script:1015) = 1.5 с = 30 тиков
            build_ticks: 30,
            usage: 30,  // gc_obj_usage_archer
            aiforce: 2, // лучник (units.ron, unit.script:1057)
            cost_percent: COST_PERCENT_BASE,
            fishing: Default::default(),
            mercenary: false,
            unit_lock: 0,
            // `(body, body, 0,0,0,0)` (unit.script:1014) — только тела: своё
            // здание лучник сам не атакует, огненная стрела идёт по attmask,
            // а он в `kmask` намеренно не входит (unit.script:2603-2606).
            material: MATERIAL_BODY,
            kmask: mmask(MATERIAL_BODY),
            shield: 0,
            artind: ARTIND_NONE,
            // Пехота: шаг поворота по умолчанию (rotatespeed 5 · 2.225,
            // dmscript.global:622); выстрелу он у нас не мешает — гейт
            // поворота включён только артиллерии (см. combat::aim_at).
            turn_step: Fx::from_num(crate::class::TURN_STEP_DEFAULT_MILLI) / 1000,
            move_turn_step: Fx::from_num(11125) / 1000,
            move_step_interval_ms: 25,
            // objprop.bcapture у пехоты не выставлен — её убивают, а не
            // забирают (unit.script:2094-2098).
            bcapture: false,
            bartprepare: false,
            // `objprop.weapon[0].cost[gc_resource_type_wood] := 1`
            // (unit.script:1003) — лучник платит за каждую стрелу ОДНО ДЕРЕВО.
            // Расход был пропущен при сборке m1-набора (находка планки data,
            // круг 2 судьи пакета Я3); из-за него сдвинулся `archer_volley`.
            shot_cost: {
                let mut c = [0; NUM_RESOURCES];
                c[crate::economy::RES_WOOD as usize] = 1;
                c
            },
            // `objprop.bturnoff` лучнику не присваивается (unit.script:999-1015).
            bturnoff: false,
            // unit.script:1015.
            score: 15,
            // Слот один — список слотов пуст, `slots()` отдаёт `weapon`
            // (см. [`crate::class::UnitClass::weapons`]).
            weapons: Vec::new(),
            search_min: None,
            // `objprop.vision` = 2, обзор 28 тайлов (unit.script:1015).
            vision: 2,
            consume: [0; NUM_RESOURCES],
            nohungry: false,
            bpriest: false,
            sm_interval_ms: 100,
            // Сухопутные бойцы m1-набора: `media = land`, индикатора
            // перезарядки нет (кирпичи N-K68 и N-K72).
            media: crate::class::MEDIA_LAND,
            show_delay: false,
            transport: 0,
            exit_delay_ticks: 0,
            shot_direction: false,
            shot_sectors: 0,
            explradius: crate::fx::Fx::ZERO,
            explmedia: crate::class::EXPLMEDIA_DEFAULT,
            exit_points: Vec::new(),
            custom_aabb: None,
        },
        // unit.script:1418-1437: рейтар — единственная конница m1-набора,
        // добавлена пакетом Я5 ради кавалерийских строёв (шаг сетки 48 px,
        // маски PRUS/TRI/SHER). hp 300, пика 15 / 20..65 px, поиск 500 px,
        // защита (2,6,6,190,15,40) с поправкой ветки 'reiter' (:1436),
        // цена 120/0/0/10/40/0 (:1435), радиус коня 15 px (:1421).
        // Скорость: `hardhorse.acl` TrackPointMoveStep = 0.0525 за 25 мс =
        // 2.1 тайла/с (`cWalkIntervalHardHorse = 1.25`, :1429, — темп анимации,
        // в шаг не входит; до ночи N-K8 здесь стояло 1.68).
        UnitClass {
            sid: "reiter".into(),
            maxhp: 300,
            speed: ratio(21, 10),
            radius: ratio(9, 32), // 15 px = gc_obj_radius_horse
            protection: [2, 6, 6, 190, 15, 40],
            price: [120, 0, 0, 10, 40, 0],
            weapon: Some(WeaponClass {
                damage: 15,
                // pause 0: цикл `attack0` = 14 кадров (640..653,
                // `animations/aaf/reiter.aaf:9`) × 41 мс = 574 мс.
                pause_ticks: 11,
                // Замах `prepare0` = 2 кадра (504..505,
                // `animations/aaf/reiter.aaf:5`) × 41 мс = 82 мс.
                windup_ticks: 2,
                // Ствол у класса ОДИН (`weapons: Vec::new()`), менять его не на
                // что: цена клипа `trans{M}{N}` (N-K90) не читается.
                swap_ticks: [0; 3],
                // radiusmin 20 px < 3.5 тайла обнуляется движком.
                range_min: Fx::ZERO,
                idle_bonus: Fx::ZERO,
                range_max: ratio(65 * 3, 160), // 65 px = 1.21875
                detect: ratio(500 * 3, 160),   // searchradius 500 px = 9.375
                detect_min: Fx::ZERO,
                detect_max: ratio(100_000 * 3, 160), // unit.script:1422
                attmask: 0,
                shot_cost: [0; NUM_RESOURCES],
                kind: KIND_PIKE,
                weapon_type: crate::weapon::WEAPON_NONE,
                dispersion: Fx::ZERO,
            }),
            // buildtime 768 кадров (unit.script:1426) = 24 с = 480 тиков
            build_ticks: 480,
            usage: 22,   // gc_obj_usage_hardhorse (dmscript.global:329)
            aiforce: 50, // рейтар (units.ron, unit.script:1433)
            cost_percent: COST_PERCENT_BASE,
            fishing: Default::default(),
            mercenary: false,
            unit_lock: 0,
            // `(body, body, woodwall, 0,0,0)` (unit.script:1425).
            material: MATERIAL_BODY,
            kmask: mmask(MATERIAL_BODY) | mmask(MATERIAL_WOODWALL),
            shield: 0,
            artind: ARTIND_NONE,
            turn_step: Fx::from_num(crate::class::TURN_STEP_DEFAULT_MILLI) / 1000,
            move_turn_step: Fx::from_num(11125) / 1000,
            move_step_interval_ms: 25,
            bcapture: false,
            bartprepare: false,
            shot_cost: [0; NUM_RESOURCES],
            bturnoff: false,
            // unit.script:1426.
            score: 50,
            // Слот один — список слотов пуст, `slots()` отдаёт `weapon`
            // (см. [`crate::class::UnitClass::weapons`]).
            weapons: Vec::new(),
            search_min: None,
            // `objprop.vision` = 1, обзор 24 тайлов (unit.script:1426).
            vision: 1,
            // Рейтар — тяжёлая конница: в оригинале `consume[food] = 75`
            // (30·2.5, unit.script:1430). В m1-наборе классы работают только в
            // ПЕСОЧНИЦЕ (голдены), где `upkeep` не исполняется, поэтому
            // содержание на траекторию не влияет; ставим ноль как у прочих
            // заглушек, а числа берёт настоящий `classgen` из данных.
            consume: [0; NUM_RESOURCES],
            nohungry: false,
            bpriest: false,
            sm_interval_ms: 100,
            // Сухопутные бойцы m1-набора: `media = land`, индикатора
            // перезарядки нет (кирпичи N-K68 и N-K72).
            media: crate::class::MEDIA_LAND,
            show_delay: false,
            transport: 0,
            exit_delay_ticks: 0,
            shot_direction: false,
            shot_sectors: 0,
            explradius: crate::fx::Fx::ZERO,
            explmedia: crate::class::EXPLMEDIA_DEFAULT,
            exit_points: Vec::new(),
            custom_aabb: None,
        },
    ]
}

/// Башня `<com>tow` европейцев (unit.script:2223-2240): 20000 hp, ядро
/// `PPOINTTTOW`, пауза 400 кадров = 250 тиков, окно 550..1500 px, разброс
/// 100 px, поиск 1400 px, маска 5×5 полутайлов из `eurtow.prop:45-53`.
///
/// `bslowdeath` у башни включён (значение по умолчанию, unit.script:467) —
/// это единственный класс сценариев, где догорание может сработать.
pub fn m1_tower_class() -> BuildingClass {
    let mask = ["01110", "11111", "11111", "11111", "01110"].map(String::from);
    let mut c = BuildingClass::simple("eurtow", 20_000, crate::Footprint::from_mask(&mask));
    c.price = [0, 100, 100, 150, 0, 0]; // unit.script:2226
    c.usage = 5; // gc_obj_usage_tower
    c.bslowdeath = true;
    c.search_radius = ratio(1400 * 3, 160);
    // `SetObjBaseMaterialCanKill(objprop, building, body, wood, woodwall,
    // iron, building)` (unit.script:2233) — башня бьёт и юнитов, и стены,
    // и здания.
    c.kmask = mmask(MATERIAL_BODY)
        | mmask(crate::class::MATERIAL_WOOD)
        | mmask(MATERIAL_WOODWALL)
        | mmask(crate::class::MATERIAL_IRON)
        | mmask(crate::class::MATERIAL_BUILDING);
    c.weapon = Some(WeaponClass {
        damage: 1000,
        pause_ticks: 250, // 400 кадров = 12.5 с
        // Здания цикла атаки не имеют: ни у одного sid `extracted/buildings.ron`
        // нет ключей `acl.attack*`, и квантование периода (N-K29) с замахом
        // (N-K30) на башню не распространяются.
        windup_ticks: 0,
        // Ствол у класса ОДИН (`weapons: Vec::new()`), менять его не на
        // что: цена клипа `trans{M}{N}` (N-K90) не читается.
        swap_ticks: [0; 3],
        range_min: ratio(550 * 3, 160),
        idle_bonus: Fx::ZERO,
        range_max: ratio(1500 * 3, 160),
        detect: ratio(1400 * 3, 160),
        // detectradiusmin = 550 px = 10.3125 тайла (шестой аргумент
        // SetObjBaseWeapon, unit.script:2227): цель БЛИЖЕ этого башня не
        // выбирает вовсе — иначе один подошедший вплотную юнит глушил бы её.
        detect_min: ratio(550 * 3, 160),
        // detectradiusmax = 50000 px (седьмой аргумент, unit.script:2227).
        detect_max: ratio(50_000 * 3, 160),
        attmask: 0,
        // `objprop.weapon[0].cost[iron] := 10`, `[coal] := 30`
        // (unit.script:2228-2229). Расход зданий ядром пока не списывается
        // (`building_combat::try_attack`, долг `ya2-damage.md` §7) — число
        // стоит здесь, чтобы его не пришлось искать заново.
        shot_cost: {
            let mut c = [0; NUM_RESOURCES];
            c[crate::economy::RES_IRON as usize] = 10;
            c[crate::economy::RES_COAL as usize] = 30;
            c
        },
        kind: crate::class::KIND_CANNONBALL,
        weapon_type: crate::weapon::W_PPOINTTTOW,
        dispersion: ratio(100 * 3, 160),
    });
    c
}

fn ids(from: u32, n: u32) -> Vec<UnitId> {
    (from..from + n)
        .map(|index| UnitId {
            index,
            generation: 0,
        })
        .collect()
}

/// Битва толп: две армии по `per_side` (каждый 4-й ряд — мушкетёры)
/// attack-move навстречу. `expected_hash = 0` — заполняется прогоном.
pub fn battle(per_side: u32, ticks: u64, seed: u64) -> Replay {
    assert!(per_side > 0);
    let side = {
        let s = per_side.isqrt();
        if s * s < per_side {
            s + 1
        } else {
            s
        }
    };
    let gap = 40u32;
    let margin = 8u32;
    let map = Map::open(
        (2 * side + gap + 2 * margin).max(32),
        (side + 2 * margin).max(32),
    );

    let mut commands: Vec<(u64, Command)> = Vec::new();
    for owner in 0u8..2 {
        let x0 = if owner == 0 {
            margin
        } else {
            margin + side + gap
        };
        for k in 0..per_side {
            let row = k / side;
            let col = k % side;
            let class = if row % 4 == 3 {
                CLASS_MUSKETEER
            } else {
                CLASS_PIKEMAN
            };
            commands.push((
                0,
                Command::Spawn {
                    owner,
                    class,
                    pos: Map::tile_center((x0 + col) as i32, (margin + row) as i32),
                },
            ));
        }
    }
    let mid_y = (margin + side / 2) as i32;
    let center_a = Map::tile_center((margin + side / 2) as i32, mid_y);
    let center_b = Map::tile_center((margin + side + gap + side / 2) as i32, mid_y);
    commands.push((
        1,
        Command::Move {
            units: ids(0, per_side),
            goal: center_b,
            attack: true,
            dir: V2::ZERO,
        },
    ));
    commands.push((
        1,
        Command::Move {
            units: ids(per_side, per_side),
            goal: center_a,
            attack: true,
            dir: V2::ZERO,
        },
    ));

    Replay {
        version: REPLAY_VERSION,
        seed,
        map,
        classes: m1_classes(),
        building_classes: Vec::new(),
        nodes: Vec::new(),
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        // Все команды 0 — «каждый сам за себя», раскладка скирмиша по умолчанию.
        teams: Vec::new(),
        start_resources: rich_sides(2),
        // Расстановки партии у боевых сценариев нет: армии ставят команды.
        start: None,
        population_limit: 0,
        balloon: crate::upgrade::balloon::DEFAULT,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        // Встроенные сценарии карту не генерируют (`Map::open` — сухая и
        // плоская), опции генератора им безразличны: умолчания одиночной игры.
        map_options: crate::start::MapOptions::default(),
        ticks,
        commands,
        expected_hash: 0,
    }
}

/// Марш через стену с проходом — тест обхода препятствий flow field-ом.
pub fn march(units: u32, ticks: u64, seed: u64) -> Replay {
    assert!(units > 0);
    let mut map = Map::open(64, 64);
    for y in 0..64 {
        if !(28..36).contains(&y) {
            map.set_blocked(40, y, true);
            map.set_blocked(41, y, true);
        }
    }
    let mut commands: Vec<(u64, Command)> = Vec::new();
    for k in 0..units {
        let row = (k / 10) as i32;
        let col = (k % 10) as i32;
        commands.push((
            0,
            Command::Spawn {
                owner: 0,
                class: CLASS_PIKEMAN,
                pos: Map::tile_center(4 + col, 20 + row),
            },
        ));
    }
    commands.push((
        1,
        Command::Move {
            units: ids(0, units),
            goal: Map::tile_center(56, 24),
            attack: false,
            dir: V2::ZERO,
        },
    ));

    Replay {
        version: REPLAY_VERSION,
        seed,
        map,
        classes: m1_classes(),
        building_classes: Vec::new(),
        nodes: Vec::new(),
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        // Все команды 0 — «каждый сам за себя», раскладка скирмиша по умолчанию.
        teams: Vec::new(),
        start_resources: rich_sides(2),
        // Расстановки партии у боевых сценариев нет: армии ставят команды.
        start: None,
        population_limit: 0,
        balloon: crate::upgrade::balloon::DEFAULT,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        // Встроенные сценарии карту не генерируют (`Map::open` — сухая и
        // плоская), опции генератора им безразличны: умолчания одиночной игры.
        map_options: crate::start::MapOptions::default(),
        ticks,
        commands,
        expected_hash: 0,
    }
}

/// Рыбацкая лодка m1-набора (пакет N-K74): единственный класс корпуса с
/// `media = gc_obj_media_water` (`unit.script:1860`).
///
/// Приписан В КОНЕЦ и НЕ входит в [`m1_classes`]: индекс класса едет в
/// командах реплея, а таблица классов — в самом реплее, поэтому вставка в
/// середину (и даже дописывание в общий набор) сдвинула бы все шесть
/// остальных голденов. Сцена воды берёт свой набор — [`water_classes`].
pub const CLASS_BOAT: u16 = 6;

/// `m1_classes` плюс рыбацкая лодка (`CLASS_BOAT`).
///
/// От пикинёра лодка отличается ровно тем, что нужно морской части: `sid`,
/// `media = water` и материал `wood` — ровно как у оригинала, где
/// `objprop.media := gc_obj_media_water` стои́т при
/// `SetObjBaseMaterialCanKill(objprop, gc_obj_material_wood, …)`
/// (`unit.script:1860-1863`). Скорость, hp и оружие взяты у пикинёра
/// сознательно: сцена меряет ГЕЙТ, а не морской баланс, которого в ядре ещё
/// нет.
pub fn water_classes() -> Vec<UnitClass> {
    let mut v = m1_classes();
    // `CLASS_BOAT` — ХВОСТ набора, и это нигде больше не утверждается:
    // допишет кто-нибудь седьмой СУХОПУТНЫЙ класс в `m1_classes` — константа
    // молча укажет на него, а сцена начнёт мерить не то (нит судьи N-K74).
    debug_assert_eq!(
        v.len(),
        CLASS_BOAT as usize,
        "CLASS_BOAT обязан быть хвостом m1_classes"
    );
    let mut boat = v[CLASS_PIKEMAN as usize].clone();
    boat.sid = "fishboat".into();
    boat.media = crate::class::MEDIA_WATER;
    boat.material = crate::class::MATERIAL_WOOD;
    // `StateMachineInterval` рыбацкой лодки — 60 мс (`fishboat.prop:43`), как
    // у всех водных и артиллерии; признак — `media = water`, а не материал
    // оружия (кирпич N-K63, `classgen::sm_interval`). Клонированный пикинёр
    // принёс бы 100 и увёл каданс сцены от данных.
    boat.sm_interval_ms = 60;
    v.push(boat);
    v
}

/// **Сцена на воде** (кирпич N-K74, расширена N-K81): лодки идут ПО ВОДЕ,
/// пикинёры — по суше, приказ у всех один.
///
/// Зачем: до этой сцены в корпусе не было ни одного класса с `media = water`,
/// поэтому морская механика жила без отпечатка — ни голдены, ни двойной
/// прогон её не видели (находка судьи по N-K73).
///
/// Что пиннит:
///
/// 1. **Гейт `media <> gc_obj_media_water`** в «цель стала недостижима — стоп»
///    (`unit/nothing.inc:538`, кирпич N-K73). Пикинёр бросает приказ на первом
///    же тике сверки регионов и остаётся на месте, лодка — нет.
/// 2. **Локомоцию по классу** (N-K81): вода проходима ТОЛЬКО кораблю
///    (`gc_collisiontag_water = 87`, `squad.script:727-730`), суша — только
///    пехоте. Карта больше не сухая: нижняя треть — вода, поэтому лодки идут
///    своим путём и по своему flow field, а пикинёры в воду не заходят.
/// 3. **Разворот корпуса** по `TrackPointTurnStep` (`refspeed.acl:74-78`,
///    `fishboatwalk` 1.1125 °/тик): лодки спавнятся носом в +X, а идут на
///    восток и вниз — направление приходит к цели постепенно.
/// 4. **«Уплыть на воду»** (`unit.inc/nothing.inc:566-584`): ПЯТАЯ лодка стои́т
///    на суше у самой кромки и приказа не получает — её сдвигает только эта
///    ветка, а с ней в общем потоке ГПСЧ живут её броски угла.
///
/// Чего сцена НЕ покрывает: морских СТАТОВ (лодка — клон пикинёра,
/// [`water_classes`], поэтому регрессию в скорости, прочности или оружии
/// корабля она не заметит) и всего, что живёт в верфи (§3-§4 спеки `naval.md`):
/// зданий в сцене нет вовсе.
pub fn water_march(ticks: u64, seed: u64) -> Replay {
    // Стена рельефа поперёк СУШИ с проходом у нижнего края: та же форма, что
    // в `march`, но без прохода на линии движения — регион за стеной ДРУГОЙ.
    // Ниже `WATER_TOP` стены нет: водный коридор сплошной.
    let mut map = Map::open(48, 32);
    const WATER_TOP: i32 = 20;
    for y in 0..WATER_TOP {
        map.set_blocked(24, y, true);
        map.set_blocked(25, y, true);
    }
    // Вода — нижняя треть карты, оба слоя (`MapDrawCollision(..., 1, True)`,
    // texturemap.inc:83-86).
    for hz in WATER_TOP * 2..64 {
        for hx in 0..96 {
            map.set_tag_both(hx, hz, crate::map::TAG_WATER);
        }
    }
    let mut commands: Vec<(u64, Command)> = Vec::new();
    // Индексы: 0..3 — лодки на воде, 4..7 — пикинёры на суше, 8 — лодка,
    // ВЫБРОШЕННАЯ НА БЕРЕГ (на неё работает ветка «уплыть на воду»).
    for k in 0..4i32 {
        commands.push((
            0,
            Command::Spawn {
                owner: 0,
                class: CLASS_BOAT,
                pos: Map::tile_center(6, 22 + k * 2),
            },
        ));
    }
    for k in 0..4i32 {
        commands.push((
            0,
            Command::Spawn {
                owner: 0,
                class: CLASS_PIKEMAN,
                pos: Map::tile_center(10, 8 + k * 2),
            },
        ));
    }
    // Лодка на берегу: полуклетка 39 (`y ∈ [19.5, 20)`) — суша, соседняя
    // снизу уже вода. Ползёт к кромке и сходит на воду сама.
    commands.push((
        0,
        Command::Spawn {
            owner: 0,
            class: CLASS_BOAT,
            pos: V2::new(Fx::from_num(13) / 2, Fx::from_num(399) / 20),
        },
    ));
    commands.push((
        1,
        Command::Move {
            units: ids(0, 8),
            goal: Map::tile_center(44, 16),
            attack: false,
            dir: V2::ZERO,
        },
    ));

    Replay {
        version: REPLAY_VERSION,
        seed,
        map,
        classes: water_classes(),
        building_classes: Vec::new(),
        nodes: Vec::new(),
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        teams: Vec::new(),
        start_resources: rich_sides(2),
        start: None,
        population_limit: 0,
        balloon: crate::upgrade::balloon::DEFAULT,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        map_options: crate::start::MapOptions::default(),
        ticks,
        commands,
        expected_hash: 0,
    }
}

/// Состав одной стороны formation_battle: 3 «роты» по 36 солдат
/// (пикинёры, пикинёры, мушкетёры), при каждой — офицер и барабанщик.
const COMPANY: u32 = 36;
const COMPANIES: [u16; 3] = [CLASS_PIKEMAN, CLASS_PIKEMAN, CLASS_MUSKETEER];
/// Юнитов на сторону: 3 × (36 + офицер + барабанщик).
pub const FORMATION_SIDE: u32 = (COMPANY + 2) * COMPANIES.len() as u32;

/// «Строй против толпы»: составы сторон идентичны, но сторона 1 собирает
/// свои роты в отряды LINE (бонусы строя), сторона 0 воюет толпой.
/// Проверка боёвки в строю и без строя на одинаковом материале.
pub fn formation_battle(ticks: u64, seed: u64) -> Replay {
    let map = Map::open(128, 64);
    let mut commands: Vec<(u64, Command)> = Vec::new();
    let mut next_index = 0u32;

    let mut spawn_side = |commands: &mut Vec<(u64, Command)>, owner: u8, x0: i32| {
        let mut companies: Vec<(Vec<UnitId>, UnitId, UnitId)> = Vec::new();
        for (c, class) in COMPANIES.iter().enumerate() {
            let y0 = 10 + (c as i32) * 18;
            let mut soldiers = Vec::with_capacity(COMPANY as usize);
            for k in 0..COMPANY {
                let (col, row) = ((k % 6) as i32, (k / 6) as i32);
                commands.push((
                    0,
                    Command::Spawn {
                        owner,
                        class: *class,
                        pos: Map::tile_center(x0 + col, y0 + row),
                    },
                ));
                soldiers.push(UnitId {
                    index: next_index,
                    generation: 0,
                });
                next_index += 1;
            }
            let mut commander = |class: u16, dy: i32| {
                commands.push((
                    0,
                    Command::Spawn {
                        owner,
                        class,
                        pos: Map::tile_center(x0 - 2, y0 + dy),
                    },
                ));
                let id = UnitId {
                    index: next_index,
                    generation: 0,
                };
                next_index += 1;
                id
            };
            let officer = commander(CLASS_OFFICER, 2);
            let drummer = commander(CLASS_DRUMMER, 4);
            companies.push((soldiers, officer, drummer));
        }
        companies
    };

    let side0 = spawn_side(&mut commands, 0, 14);
    let side1 = spawn_side(&mut commands, 1, 108);

    // Сторона 1 — в строи (LINE), сторона 0 остаётся толпой.
    for (soldiers, officer, drummer) in &side1 {
        commands.push((
            1,
            Command::FormSquad {
                officer: *officer,
                drummer: *drummer,
                soldiers: soldiers.clone(),
                kind: FormationKind::Line,
            },
        ));
    }

    // После построения — встречный attack-move.
    let all = |from: u32| ids(from, FORMATION_SIDE);
    commands.push((
        300,
        Command::Move {
            units: all(0),
            goal: Map::tile_center(111, 32),
            attack: true,
            dir: V2::ZERO,
        },
    ));
    commands.push((
        300,
        Command::Move {
            units: all(FORMATION_SIDE),
            goal: Map::tile_center(17, 32),
            attack: true,
            dir: V2::ZERO,
        },
    ));
    let _ = side0;

    Replay {
        version: REPLAY_VERSION,
        seed,
        map,
        classes: m1_classes(),
        building_classes: Vec::new(),
        nodes: Vec::new(),
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        // Все команды 0 — «каждый сам за себя», раскладка скирмиша по умолчанию.
        teams: Vec::new(),
        start_resources: rich_sides(2),
        // Расстановки партии у боевых сценариев нет: армии ставят команды.
        start: None,
        population_limit: 0,
        balloon: crate::upgrade::balloon::DEFAULT,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        // Встроенные сценарии карту не генерируют (`Map::open` — сухая и
        // плоская), опции генератора им безразличны: умолчания одиночной игры.
        map_options: crate::start::MapOptions::default(),
        ticks,
        commands,
        expected_hash: 0,
    }
}

/// Песочница редактора (M3.5): пустая открытая карта, ни одного стартового
/// юнита и ни одной скриптованной команды — армии расставляет игрок
/// командами `Spawn` и `PlaceBuilding` из палитры редактора. Классы
/// передаёт вызывающий (полные наборы из classgen или m1-четвёрка без
/// извлечённых спеков); ресурсы сторон — по 5 000 000, как в редакторе C3.
///
/// Партия песочницы объявлена с опцией лобби **«18 век: включён»**
/// (`century18 = with`, player.script:2620-2639): обеим сторонам даром выдан
/// `<csid>cen.1`. Это гигиена стенда, а не геймплейное решение — сцена
/// `game.hud` снимается именно здесь, а эталон снят с той же настройкой
/// лобби, и без неё клетка казармы XVIII расходится с эталоном на 60 %
/// пикселей сетки построек (coverage/behavior.ron, `client.production-panel`).
pub fn sandbox_with(
    classes: Vec<UnitClass>,
    building_classes: Vec<BuildingClass>,
    ticks: u64,
    seed: u64,
) -> Replay {
    Replay {
        version: REPLAY_VERSION,
        seed,
        map: Map::open(192, 192),
        classes,
        building_classes,
        nodes: Vec::new(),
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        // Все команды 0 — «каждый сам за себя», раскладка скирмиша по умолчанию.
        teams: Vec::new(),
        start_resources: vec![[5_000_000; NUM_RESOURCES]; 2],
        population_limit: 0,
        balloon: crate::upgrade::balloon::DEFAULT,
        // Точек нет — расстановки набора тоже: юнитов сеет игрок. Из всей
        // настройки старта песочнице нужна одна опция лобби.
        start: Some(crate::start::MatchStart {
            points: Vec::new(),
            slots: vec![0, 1],
            // Ботов в песочнице редактора нет: обе стороны водит игрок.
            bots: Vec::new(),
            colors: Vec::new(),
            // Команд в песочнице нет; точек тоже — раздавать нечего.
            teams: Vec::new(),
            spawn_allies: crate::start::SPAWN_ALLIES_AS_IS,
            setting: 0,
            set: None,
            century18: crate::start::Century18::With,
            // Это ПЕСОЧНИЦА, а не партия: опция «18 век» применяется, но матч
            // не объявляется — рамка Я7 не сносит расставленное игроком
            // (журнал 2026-08-09, §9.2; правильное место починки — здесь, а не
            // `r.start = None` в хосте).
            sandbox: true,
        }),
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        // Встроенные сценарии карту не генерируют (`Map::open` — сухая и
        // плоская), опции генератора им безразличны: умолчания одиночной игры.
        map_options: crate::start::MapOptions::default(),
        ticks,
        commands: Vec::new(),
        expected_hash: 0,
    }
}

/// Класс склада для экономического сценария: eursto — 10000 hp, принимает
/// дерево и камень (lib/unit.script:2205-2209), футпринт russto.prop
/// (4 угловые опоры) заменён прямоугольником 4x4 полутайла: сценарию нужна
/// стабильная геометрия, а не конкретная модель.
pub fn m1_store_class() -> BuildingClass {
    let mut c = BuildingClass::simple("eursto", 10_000, crate::Footprint::rect(4, 4));
    c.price = [0, 50, 20, 0, 0, 0]; // unit.script:2206
    c.resource_base[crate::economy::RES_WOOD as usize] = true;
    c.resource_base[crate::economy::RES_STONE as usize] = true;
    c
}

/// Экономика: склад, роща и добытчики — регрессия на цикл «к дереву → удары
/// → на склад → сдача». Деревья с разным запасом, чтобы отработала и смена
/// объекта после истощения.
pub fn gathering(gatherers: u32, ticks: u64, seed: u64) -> Replay {
    let map = Map::open(48, 48);
    let mut nodes = Vec::new();
    for k in 0..12u32 {
        // Запас чередуется: часть рощи кончается за ходку-другую.
        let hits = if k % 3 == 0 { 20 } else { 400 };
        nodes.push(crate::economy::ResourceNode {
            matrix: None,
            generation: 0,
            alive: true,
            kind: crate::economy::RES_WOOD,
            art: 0,
            pos: Map::tile_center(28 + (k % 4) as i32, 18 + (k / 4) as i32),
            hits,
            field: None,
            // Ячейку решётки окружения проставит `World::adopt_nodes`
            // (`_res_ResGridAdd` — свойство карты, а не описания сценария).
            grid_cell: None,
            stump: false,
        });
    }
    let mut commands: Vec<(u64, Command)> = Vec::new();
    commands.push((
        0,
        Command::PlaceBuilding {
            owner: 0,
            class: 0,
            pos: Map::tile_center(16, 20),
        },
    ));
    for k in 0..gatherers {
        commands.push((
            0,
            Command::Spawn {
                owner: 0,
                class: CLASS_PIKEMAN,
                pos: Map::tile_center(20 + (k % 4) as i32, 20 + (k / 4) as i32),
            },
        ));
    }
    // Раздаём добытчиков по деревьям (по кругу).
    for k in 0..gatherers {
        commands.push((
            1,
            Command::Gather {
                units: vec![UnitId {
                    index: k,
                    generation: 0,
                }],
                node: crate::NodeId {
                    index: k % nodes.len() as u32,
                    generation: 0,
                },
            },
        ));
    }
    Replay {
        version: REPLAY_VERSION,
        seed,
        map,
        classes: m1_classes(),
        building_classes: vec![m1_store_class()],
        nodes,
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        // Все команды 0 — «каждый сам за себя», раскладка скирмиша по умолчанию.
        teams: Vec::new(),
        start_resources: rich_sides(2),
        // Расстановки партии у боевых сценариев нет: армии ставят команды.
        start: None,
        population_limit: 0,
        balloon: crate::upgrade::balloon::DEFAULT,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        // Встроенные сценарии карту не генерируют (`Map::open` — сухая и
        // плоская), опции генератора им безразличны: умолчания одиночной игры.
        map_options: crate::start::MapOptions::default(),
        ticks,
        commands,
        expected_hash: 0,
    }
}

/// Стенд экономики для бенча (`headless-runner --bench --scenario economy`).
///
/// `gathering` для замера не годится: карта 48×48 и 12 нод — на ней не
/// проявляются ни цена поля потока (Дейкстра по всей карте), ни трэшинг
/// кэша личными целями. Здесь всё как в партии: карта 320×320, лес в
/// несколько тысяч нод, склад в стороне и добытчики, у каждого СВОЯ нода —
/// то есть свой ключ поля (гипотезы Г2, Г5, Г6, Г8 `perf-plan.md` §5.2).
pub fn economy(gatherers: u32, ticks: u64, seed: u64) -> Replay {
    let map = Map::open(320, 320);
    // Лес полосой в стороне от склада: ходка длинная, как в живой партии.
    let mut nodes = Vec::new();
    for k in 0..4000u32 {
        nodes.push(crate::economy::ResourceNode {
            matrix: None,
            generation: 0,
            alive: true,
            kind: crate::economy::RES_WOOD,
            art: 0,
            pos: Map::tile_center(120 + (k % 60) as i32, 120 + (k / 60) as i32),
            hits: 400,
            field: None,
            grid_cell: None,
            stump: false,
        });
    }
    let mut commands: Vec<(u64, Command)> = Vec::new();
    commands.push((
        0,
        Command::PlaceBuilding {
            owner: 0,
            class: 0,
            pos: Map::tile_center(40, 40),
        },
    ));
    for k in 0..gatherers {
        commands.push((
            0,
            Command::Spawn {
                owner: 0,
                class: CLASS_PIKEMAN,
                pos: Map::tile_center(44 + (k % 40) as i32, 44 + (k / 40) as i32),
            },
        ));
    }
    // У каждого добытчика СВОЯ нода: столько же ключей поля, сколько юнитов.
    for k in 0..gatherers {
        commands.push((
            1,
            Command::Gather {
                units: vec![UnitId {
                    index: k,
                    generation: 0,
                }],
                node: crate::NodeId {
                    index: k % nodes.len() as u32,
                    generation: 0,
                },
            },
        ));
    }
    Replay {
        version: REPLAY_VERSION,
        seed,
        map,
        classes: m1_classes(),
        building_classes: vec![m1_store_class()],
        nodes,
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        teams: Vec::new(),
        start_resources: rich_sides(2),
        start: None,
        population_limit: 0,
        balloon: crate::upgrade::balloon::DEFAULT,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        map_options: crate::start::MapOptions::default(),
        ticks,
        commands,
        expected_hash: 0,
    }
}

/// Песочница на m1-классах (без Steam-копии и units.ron).
pub fn sandbox(ticks: u64, seed: u64) -> Replay {
    sandbox_with(m1_classes(), Vec::new(), ticks, seed)
}

// ---- Настоящая партия (`game.start-layout`) --------------------------------

/// Слот лобби: кто играет, за кого и в чьей команде
/// (`gMap.players[i]`, classes.script:96-104).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchSlot {
    /// Индекс слота = owner юнитов (0..[`crate::MAX_PLAYERS`]).
    pub owner: u8,
    /// Нация (`cid`, `data::nation::COUNTRY_SIDS`).
    pub cid: u8,
    /// Команда лобби; 0 — «сам за себя».
    pub team: u8,
    /// `bai` (classes.script:107) + `aidifficulty` (:105): `Some(уровень 0..4)` —
    /// слотом правит БОТ, `None` — человек. Уровень едет вместе с флагом,
    /// потому что в оригинале он и есть сложность игрока
    /// (`gPlayer[i].difficulty := aidifficulty`, initmapgen.inc:131-133).
    pub bot: Option<u8>,
    /// Цвет игрока (`gMap.players[i].color`, map.script:123): 0..=12, выбор
    /// лобби. Умолчание — номер слота, у наёмника (11) — 12
    /// ([`crate::start::default_color`], map.script:136-137,
    /// `gc_MaxColorCount = 13` dmscript.global:121). Симуляция цвет НЕ читает:
    /// он едет в записи для клиента (onloadfull.inc:28).
    pub color: u8,
}

/// Настройки партии, которые видит ядро (подмножество `gMap.settings`,
/// влияющее на старт; полный список опций — `docs/spec/match-frame.md` §6).
#[derive(Clone, Debug)]
pub struct MatchSetup {
    pub seed: u64,
    pub ticks: u64,
    /// Размер карты в тайлах (`mapsize`: 0→320, 1→480, 2→640, 3→256,
    /// docs/spec/start-layout.md §3.12).
    pub map_size: u32,
    pub slots: Vec<MatchSlot>,
    /// `additional.startingunits` (0..13).
    pub starting_units: u8,
    /// `gen.resourcestart` (0..4; 4 — «Случайно», разыгрывается
    /// [`crate::start::resolve_resource_start`]).
    pub resource_start: u8,
    /// `gen.resourcemines` — «Ресурсы: Мало/Средне/Много» (0..2), 3 —
    /// «Случайно». Управляет ровно одним числом: количеством КОЛЕЦ шахт
    /// ([`crate::start::mine_rounds`], dogenerate.inc:528-532).
    pub resource_mines: u8,
    /// `gen.terraintype` — «Тип карты» (0..8), 9 — «Случайно». Меняет ровно
    /// папку масок (`data::terrainwater::TERRAIN_TYPES`); ядро её не читает,
    /// это вход генератора карты у хоста.
    pub terrain_type: u8,
    /// `gen.relieftype` — «Вид рельефа» (0..4), 5 — «Случайно». Вход
    /// генератора: вероятности плато/гор/холмов (`generator.cfg`,
    /// dogenerate.inc:1624-1660).
    pub relief_type: u8,
    /// `gen.season` — 0 «Лето», 2 «Зима», 3 «Пустыня», отрицательное —
    /// «Случайно» ([`crate::start::resolve_season`]).
    pub season: i8,
    /// `gProfile.lastknowndlcs` (`data::nation::dlc`) — от маски зависит,
    /// какие сезоны участвуют в броске «Случайно» (donewgame.inc:97-98).
    pub dlcs: u8,
    /// `additional.limit` (0..8).
    pub population_limit: u8,
    /// `additional.century18` (dmscript.global:1068–1070).
    pub century18: crate::start::Century18,
    /// `additional.balloon` (0 «как есть», 1 «без шаров», 2 «всем шар») —
    /// [`crate::upgrade::balloon`].
    pub balloon: u8,
    /// Сложность живого игрока (-1..4); по умолчанию `normal` (1). От неё
    /// зависят пороги голода и бунта ([`crate::upkeep`]).
    pub difficulty: i8,
    /// `gProfile.bFamine` — включён ли голод (опция матча).
    pub famine: bool,
    /// `additional.peacetime` — КОД 0..11 ([`crate::peacetime`]).
    pub peacetime: u8,
    /// `additional.cannons` (0/1/2).
    pub cannons: u8,
    /// `additional.marketdip` (0..4).
    pub marketdip: u8,
    /// `additional.capture` (dmscript.global:1072–1075).
    pub capture: u8,
    /// `additional.teams` — опция «Союзники»: `0` «как есть»
    /// ([`crate::start::SPAWN_ALLIES_AS_IS`]), `1` «рядом»
    /// ([`crate::start::SPAWN_ALLIES_NEARBY`], dmscript.global:1086-1087).
    /// Не путать с [`MatchSlot::team`]: там КОМАНДА игрока, здесь — правило
    /// раздачи стартовых точек этим командам (dogenerate.inc:1131).
    pub spawn_allies: u8,
}

impl Default for MatchSetup {
    /// Умолчания одиночной игры: карта 320 тайлов («Маленький»), двое,
    /// Австрия против Франции, набор «По умолчанию», ресурсы «Тысячи»
    /// (map.script:248-255, docs/spec/match-frame.md §6).
    fn default() -> Self {
        MatchSetup {
            seed: 1,
            ticks: 0,
            map_size: 320,
            slots: vec![
                MatchSlot {
                    owner: 0,
                    cid: 0,
                    team: 0,
                    bot: None,
                    // Цвет по умолчанию = номер слота (map.script:123).
                    color: 0,
                },
                MatchSlot {
                    owner: 1,
                    cid: 1,
                    team: 0,
                    bot: None,
                    color: 1,
                },
            ],
            starting_units: 0,
            resource_start: 2,
            // `resourcemines 1` («Средне», 4 кольца), рельеф 3 и лето —
            // умолчания одиночной игры (map.script:250-254; тип карты в
            // `_map_Reset` остаётся нулём).
            resource_mines: 1,
            terrain_type: 0,
            relief_type: crate::start::MapOptions::default().relief_type,
            season: crate::start::SEASON_SUMMER,
            // Умолчание «DLC не куплены»: «Сезон: Случайно» без них — всегда
            // лето (donewgame.inc:126). Настоящую маску приносит клиент.
            dlcs: 0,
            population_limit: 0,
            century18: crate::start::Century18::Default,
            // `initmapsettings.inc` кладёт «как есть»: опция ничего не меняет.
            balloon: crate::upgrade::balloon::DEFAULT,
            // Живому игроку — normal (решение владельца 2026-08-12); голода,
            // мирного времени и запретов по умолчанию нет.
            difficulty: 1,
            famine: false,
            peacetime: 0,
            cannons: 0,
            marketdip: 0,
            capture: 0,
            // «Союзники: рядом» — умолчание оригинала: тот же блок, что сезон,
            // рельеф и «Ресурсы» (`map.settings.additional.teams := 1`,
            // map.script:254).
            spawn_allies: crate::start::SPAWN_ALLIES_NEARBY,
        }
    }
}

impl MatchSetup {
    /// Опции генератора, УЖЕ разыгранные по сиду партии
    /// ([`crate::start::MapOptions::resolve`]).
    ///
    /// Единственная точка розыгрыша «Случайно» в сезоне, типе карты, рельефе и
    /// плотности залежей: и хост (выбор файла маски, число колец шахт), и
    /// реплей берут результат отсюда, поэтому разойтись им негде.
    pub fn map_options(&self) -> crate::start::MapOptions {
        crate::start::MapOptions {
            season: self.season,
            terrain_type: self.terrain_type,
            relief_type: self.relief_type,
            resource_mines: self.resource_mines,
            // «Случайно» разыграет `resolve` тем же сидом, что и остальные
            // опции — то же значение, что уходит в стартовую казну ниже.
            resource_start: self.resource_start,
        }
        .resolve(self.dlcs, self.seed)
    }
}

/// Партия целиком: карта, классы, нации, команды, стартовые ресурсы и
/// расстановка. Это то, из чего клиент делает «Создать игру».
///
/// `points` — стартовые точки карты В МИРОВЫХ КООРДИНАТАХ; их приносит
/// вызывающий (маски `.tga` разбирает `spec-extractor --startpoints`, перевод
/// пикселя в мир — [`crate::start::point_to_world`]). Ядро файлов не читает.
///
/// `set` — выбранный набор расстановки; `None` = умолчание (18 крестьян).
/// Отбор записи по `startid` и версии данных делает
/// [`crate::starting::StartingDb::select`] на стороне вызывающего: в реплее
/// версия своя (`gRecordGeneratorVersion`), и ядру эту развилку знать незачем.
pub fn match_replay(
    setup: &MatchSetup,
    classes: Vec<UnitClass>,
    building_classes: Vec<BuildingClass>,
    upgrades: Vec<crate::UpgradeDef>,
    set: Option<crate::start::StartSet>,
    points: Vec<crate::fx::V2>,
) -> Replay {
    let max = crate::world::MAX_PLAYERS as u8;
    let slots: Vec<MatchSlot> = setup
        .slots
        .iter()
        .copied()
        .filter(|s| s.owner < max)
        .collect();
    let n = slots.iter().map(|s| s.owner).max().map_or(0, |m| m + 1) as usize;
    let mut nations = vec![0u8; n];
    let mut teams = vec![0u8; n];
    let mut start_resources = vec![[0i64; NUM_RESOURCES]; n];
    // «Случайно» разыгрывается ОДИН раз на партию и до раздачи: у всех
    // игроков казна одинаковая (`crate::start::resolve_resource_start`).
    let resource_start = crate::start::resolve_resource_start(setup.resource_start, setup.seed);
    for s in &slots {
        nations[s.owner as usize] = s.cid;
        teams[s.owner as usize] = s.team;
        start_resources[s.owner as usize] =
            crate::start::resources(resource_start, set.as_ref(), s.cid);
    }
    Replay {
        version: REPLAY_VERSION,
        seed: setup.seed,
        map: Map::open(setup.map_size, setup.map_size),
        classes,
        building_classes,
        nodes: Vec::new(),
        decor: Vec::new(),
        upgrades,
        upgrade_effects: crate::classgen::build_upgrade_effects(),
        nations,
        teams,
        start_resources,
        start: Some(crate::start::MatchStart {
            points,
            slots: slots.iter().map(|s| s.owner).collect(),
            // Порядок тот же, что у `slots`: индекс в индекс.
            bots: slots.iter().map(|s| s.bot).collect(),
            // Цвет из лобби (`gMap.players[i].color`, map.script:123) — тем же
            // порядком. Ядро его не читает; он в записи для клиента.
            colors: slots.iter().map(|s| s.color).collect(),
            // Команда ЛОББИ тем же порядком — её читает раздача точек
            // (dogenerate.inc:1137-1140). Хвост `Replay::teams` рядом хранит
            // то же самое, но по номеру СТОРОНЫ (для `setup_teams`).
            teams: slots.iter().map(|s| s.team).collect(),
            spawn_allies: setup.spawn_allies,
            setting: setup.starting_units,
            set,
            century18: setup.century18,
            // Настоящая партия объявляется явно — рамка матча работает.
            sandbox: false,
        }),
        population_limit: setup.population_limit,
        balloon: setup.balloon,
        difficulty: setup.difficulty,
        famine: setup.famine,
        peacetime: setup.peacetime,
        cannons: setup.cannons,
        marketdip: setup.marketdip,
        capture: setup.capture,
        // Опции генератора кладём УЖЕ разыгранными: «Случайно» бросается один
        // раз на партию, и переигровка обязана взять тот же исход.
        map_options: setup.map_options(),
        ticks: setup.ticks,
        // Скриптованных команд у партии нет вовсе: всё делают игроки.
        commands: Vec::new(),
        expected_hash: 0,
    }
}

/// «Залп»: лучники и башня против наступающих пикинёров — единственный
/// сценарий корпуса, где работают СНАРЯДЫ (пакет Я2).
///
/// Что он ловит:
/// * стрела летит в ТОЧКУ и раздаёт урон по площади радиусом 0.375 тайла с
///   потолком в две цели — промах по идущей цели становится наблюдаемым;
/// * разброс `dispertion = 175 px` растёт линейно с дистанцией (два броска
///   [`crate::rng::Rng`] на выстрел, порядок X→Z);
/// * выстрел башни — это цепочка `PPOINTTTOW` из четырёх снарядов
///   (`weapon.script:526`), из которых два дробовых и один ядро;
/// * пикинёр НЕ МОЖЕТ атаковать башню (`kmask` без материала `building`) и
///   обтекает её футпринт, а башня бьёт по нему сама.
pub fn archer_volley(ticks: u64, seed: u64) -> Replay {
    archer_volley_sized(48, ticks, seed)
}

/// Тот же «залп» произвольного размера — для замера цены снарядов
/// (`headless-runner --bench --scenario archer`).
pub fn archer_volley_sized(per_side: u32, ticks: u64, seed: u64) -> Replay {
    assert!(per_side > 0);
    // Квадратные блоки, между ними «ничья земля» шириной чуть больше
    // дальности лучника (15 тайлов) — стороны сходятся за пару секунд, а не
    // маршируют полреплея.
    let cols = {
        let s = per_side.isqrt();
        if s * s < per_side {
            s + 1
        } else {
            s
        }
    } as i32;
    let rows = (per_side as i32 + cols - 1) / cols;
    let margin = 6i32;
    let gap = 18i32;
    let ax = margin;
    let px = margin + cols + gap;
    let map = Map::open(
        (px + cols + margin).max(48) as u32,
        (rows + 2 * margin).max(48) as u32,
    );
    let mid_y = margin + rows / 2;
    let mut commands: Vec<(u64, Command)> = Vec::new();

    // Башня игрока 0 стоит в «ничьей земле» — ставится ПЕРВОЙ командой,
    // чтобы её футпринт не спорил с телами свежих юнитов.
    commands.push((
        0,
        Command::PlaceBuilding {
            owner: 0,
            class: 0,
            pos: Map::tile_center(margin + cols + gap / 2, mid_y),
        },
    ));
    for k in 0..per_side as i32 {
        let (col, row) = (k % cols, k / cols);
        commands.push((
            0,
            Command::Spawn {
                owner: 0,
                class: CLASS_ARCHER,
                pos: Map::tile_center(ax + col, margin + row),
            },
        ));
        commands.push((
            0,
            Command::Spawn {
                owner: 1,
                class: CLASS_PIKEMAN,
                pos: Map::tile_center(px + col, margin + row),
            },
        ));
    }
    // Лучники стоят (bstandground у archer = True, unit.script:1016) и бьют
    // всё, что войдёт в 15 тайлов; пикинёры идут в атаку.
    let archers: Vec<UnitId> = (0..per_side)
        .map(|k| UnitId {
            index: k * 2,
            generation: 0,
        })
        .collect();
    let pikes: Vec<UnitId> = (0..per_side)
        .map(|k| UnitId {
            index: k * 2 + 1,
            generation: 0,
        })
        .collect();
    commands.push((
        1,
        Command::StandGround {
            units: archers,
            on: true,
        },
    ));
    commands.push((
        1,
        Command::Move {
            units: pikes,
            goal: Map::tile_center(ax + cols / 2, mid_y),
            attack: true,
            dir: V2::ZERO,
        },
    ));

    Replay {
        version: REPLAY_VERSION,
        seed,
        map,
        classes: m1_classes(),
        building_classes: vec![m1_tower_class()],
        nodes: Vec::new(),
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        teams: Vec::new(),
        start_resources: rich_sides(2),
        // Расстановки партии у боевых сценариев нет: армии ставят команды.
        start: None,
        population_limit: 0,
        balloon: crate::upgrade::balloon::DEFAULT,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        // Встроенные сценарии карту не генерируют (`Map::open` — сухая и
        // плоская), опции генератора им безразличны: умолчания одиночной игры.
        map_options: crate::start::MapOptions::default(),
        ticks,
        commands,
        expected_hash: 0,
    }
}

/// Класс казармы для стенда «поздняя партия»: умеет нанимать пикинёра и даёт
/// жильё. Числа взяты не из оригинала — это стенд быстродействия, а не
/// перенос: ему нужна ОЧЕРЕДЬ НАЙМА у многих зданий сразу, чтобы стали видны
/// пересчёты «население/живые/арта» на каждое здание (`perf-plan.md` §4).
pub fn m1_barracks_class() -> BuildingClass {
    let mut c = BuildingClass::simple("eurbar", 3_000, crate::Footprint::rect(6, 6));
    c.produces = vec![crate::production::ProduceEntry::new(CLASS_PIKEMAN, 0, 0)];
    c.farm = 1;
    c
}

/// Стенд «поздняя партия» (`perf-plan.md` §2.2 п. 1-2, §2.4): много юнитов,
/// много объектов окружения И много зданий с непустой очередью найма —
/// то, чего нет ни в `battle` (нет зданий и нод), ни в `economy` (нет очередей),
/// ни в `match` без кэша масок (нет нод).
///
/// Стенд СТАЦИОНАРЕН намеренно: `farm` казармы равен 1, живых юнитов
/// заведомо больше, поэтому гейт `bFarmOk` не пускает ни одного рождения
/// (`doprogressorders.inc:142`) — состав мира не меняется, и два прогона
/// сравнимы. Меряется ровно цена ПЕРЕСЧЁТА производных: `population::used`
/// на каждое здание очереди, `Occupancy` на весь список нод, пересборка
/// `NodeGrid`.
///
/// Стороны стоят по углам и друг друга не видят: бой и поле потока в этом
/// стенде не при чём.
pub fn late(per_side: u32, ticks: u64, seed: u64) -> Replay {
    late_inner(per_side, ticks, seed, false)
}

/// Тот же поздний стенд, но с ОБЪЯВЛЕННОЙ партией (кирпич N-P8).
///
/// Нужен потому, что содержание армии — часть прогресс-тика игрока, а обе
/// половины [`crate::upkeep`] выходят первой строкой в
/// [`crate::MatchStage::Sandbox`] (гейты `upkeep::run` и `upkeep::rolls`), и
/// [`late`] с `start = None` остаётся ровно в этой стадии. В оригинале сами
/// вызовы `_player_ProcessResourceIncome` / `_player_ProcessResourceConsume`
/// стоят на `progress.inc:146-147` СИБЛИНГОМ блока `lastcheckexists`
/// (`progress.inc:54-142`), то есть гейтом песочницы `not gScenario.bactive`
/// (`progress.inc:54`) НЕ накрыты: над ними только
/// `not (_net_IsClient or _net_IsReplay)` (`progress.inc:46`).
///
/// Из-за нашего гейта бенч не видел ни одного из ~23 проходов по объектам,
/// которые фаза содержания делала за тик (`perf-plan.md` §5.1 Г4: «сейчас бенч
/// это вообще не меряет»).
///
/// Партия объявляется САМЫМ ДЕШЁВЫМ способом: [`crate::start::MatchStart`] с
/// двумя слотами и ПУСТЫМ списком стартовых точек — тогда
/// [`crate::start::deploy`] зовёт `start_match` и выходит, не высаживая ни
/// одного набора (`start.rs`, ветка `points.is_empty()`). Состав мира,
/// команды и порядок ГПСЧ те же, что у [`late`]; отличается только рамка
/// матча, поэтому стенды сравнимы между собой.
///
/// Голод выключен (`famine = false`), наёмников в `m1_classes` нет — значит
/// вторая половина содержания ([`crate::upkeep::rolls`]) не делает ни одного
/// броска, состав мира не меняется и стенд остаётся стационарным.
pub fn late_match(per_side: u32, ticks: u64, seed: u64) -> Replay {
    late_inner(per_side, ticks, seed, true)
}

fn late_inner(per_side: u32, ticks: u64, seed: u64, started: bool) -> Replay {
    assert!(per_side > 0);
    let map = Map::open(320, 320);
    // Роща масштаба mapgen: 40 000 деревьев (`perf-plan.md` §5.1 Г2).
    let mut nodes = Vec::new();
    for k in 0..40_000u32 {
        nodes.push(crate::economy::ResourceNode {
            matrix: None,
            generation: 0,
            alive: true,
            kind: crate::economy::RES_WOOD,
            art: 0,
            pos: Map::tile_center(120 + (k % 200) as i32, 100 + (k / 200) as i32),
            hits: 400_000,
            field: None,
            grid_cell: None,
            stump: false,
        });
    }
    let side = per_side.isqrt().max(1) + 1;
    let mut commands: Vec<(u64, Command)> = Vec::new();
    for owner in 0u8..2 {
        let x0 = if owner == 0 { 8 } else { 320 - 8 - side as i32 };
        for k in 0..per_side {
            commands.push((
                0,
                Command::Spawn {
                    owner,
                    class: CLASS_PIKEMAN,
                    pos: Map::tile_center(x0 + (k % side) as i32, 8 + (k / side) as i32),
                },
            ));
        }
    }
    // Склад и казармы игрока 0. Казарм столько, сколько их в поздней партии у
    // живого игрока; каждая держит бесконечный приказ найма.
    const BARRACKS: u32 = 40;
    commands.push((
        0,
        Command::PlaceBuilding {
            owner: 0,
            class: 0,
            pos: Map::tile_center(100, 40),
        },
    ));
    for b in 0..BARRACKS {
        commands.push((
            0,
            Command::PlaceBuilding {
                owner: 0,
                class: 1,
                pos: Map::tile_center(110 + 8 * (b % 20) as i32, 40 + 8 * (b / 20) as i32),
            },
        ));
    }
    commands.push((
        1,
        Command::Produce {
            buildings: (1..=BARRACKS)
                .map(|b| crate::building::BuildingId {
                    index: b,
                    generation: 0,
                })
                .collect(),
            class: CLASS_PIKEMAN,
            amount: -(BARRACKS as i32),
        },
    ));
    // Добытчики: `Occupancy` строится по всему списку нод каждый тик, значит
    // цена зависит от РОЩИ, а не от числа крестьян — их довольно немного.
    // Больше сотни брать нельзя: личные поля потока к своим деревьям съедают
    // фазу движения и прячут под собой то, ради чего стенд заведён.
    let gatherers = per_side.min(20);
    for k in 0..gatherers {
        commands.push((
            2,
            Command::Gather {
                units: vec![UnitId {
                    index: k,
                    generation: 0,
                }],
                node: crate::NodeId {
                    index: k * 7 % 40_000,
                    generation: 0,
                },
            },
        ));
    }
    Replay {
        version: REPLAY_VERSION,
        seed,
        map,
        classes: m1_classes(),
        building_classes: vec![m1_store_class(), m1_barracks_class()],
        nodes,
        decor: Vec::new(),
        upgrades: Vec::new(),
        upgrade_effects: Vec::new(),
        nations: Vec::new(),
        teams: Vec::new(),
        start_resources: rich_sides(2),
        start: started.then(|| crate::start::MatchStart {
            slots: vec![0, 1],
            ..Default::default()
        }),
        population_limit: 0,
        balloon: crate::upgrade::balloon::DEFAULT,
        difficulty: 1,
        famine: false,
        peacetime: 0,
        cannons: 0,
        marketdip: 0,
        capture: 0,
        map_options: crate::start::MapOptions::default(),
        ticks,
        commands,
        expected_hash: 0,
    }
}
