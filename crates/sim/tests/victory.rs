//! Рамка партии и условия победы (`sim.victory`, спека
//! `docs/spec/match-frame-victory.md`): живость игрока `gPlayer[i].bexists`,
//! аннигиляция, сдача, добивание пачками по квотам и `_misc_CheckEndGame`.
//!
//! Планка сверки — **data**: каждое число со ссылкой `файл:строка` (пути от
//! `data\` Steam-копии), допуск ноль. Разбор — `docs/design/ya7-victory.md`.

use sim::building::{BuildingClass, BuildingId, Footprint, USAGE_CENTER, USAGE_MINE};
use sim::class::{UnitClass, NUM_KINDS};
use sim::production::COST_PERCENT_BASE;
use sim::victory::{
    building_quota, mine_quota, unit_quota, ARMY_THRESHOLD, CHECK_PERIOD_ALIVE, CHECK_PERIOD_DEAD,
    FIRST_CHECK_STAGGER, TIME_CHECK_EXISTS,
};
use sim::{Command, Fx, Map, MatchStage, UnitId, Victory, World, V2};

// ---- строительные леса ----------------------------------------------------

const WARRIOR: u16 = 0;
const PEASANT: u16 = 1;
const CANNON: u16 = 2;

const B_CENTER: u16 = 0;
const B_MINE: u16 = 1;
const B_HOUSE: u16 = 2;
const B_TOWER: u16 = 3;

fn unit_class(sid: &str, usage: i64, artind: i8) -> UnitClass {
    UnitClass {
        sid: sid.into(),
        maxhp: 100,
        speed: Fx::ONE,
        radius: Fx::ONE / 4,
        protection: [0; NUM_KINDS],
        price: [0; sim::NUM_RESOURCES],
        weapon: None,
        build_ticks: 0,
        cost_percent: COST_PERCENT_BASE,
        fishing: Default::default(),
        mercenary: false,
        usage,
        aiforce: 0,
        shield: 0,
        material: sim::class::MATERIAL_BODY,
        kmask: sim::class::mmask(sim::class::MATERIAL_BODY),
        unit_lock: 0,
        artind,
        turn_step: Fx::from_num(11125) / 1000,
        move_turn_step: Fx::from_num(11125) / 1000,
        move_step_interval_ms: 25,
        bcapture: false,
        bartprepare: false,
        shot_cost: [0; sim::NUM_RESOURCES],
        bturnoff: false,
        score: 0,
        weapons: Vec::new(),
        search_min: None,
        vision: 0,
        consume: [0; sim::NUM_RESOURCES],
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

/// Три класса юнитов — по одному на каждую секцию добивания
/// (dmscript.global:1457-1464): боевые 100, крестьяне 135, артиллерия 60.
fn classes() -> Vec<UnitClass> {
    vec![
        unit_class("warrior", 20, sim::access::ARTIND_NONE),
        // `gc_obj_usage_peasant = 23` (dmscript.global:330).
        unit_class(
            "peasant",
            sim::class::USAGE_PEASANT,
            sim::access::ARTIND_NONE,
        ),
        // `objprop.bartillery` = `artind >= 0` (doprogressorders.inc:156).
        unit_class("cannon", 10, 0),
    ]
}

fn buildings() -> Vec<BuildingClass> {
    let mut center = BuildingClass::simple("center", 5_000, Footprint::rect(4, 4));
    center.usage = USAGE_CENTER;
    let mut mine = BuildingClass::simple("mine", 3_000, Footprint::rect(2, 2));
    mine.usage = USAGE_MINE;
    let house = BuildingClass::simple("house", 1_000, Footprint::rect(2, 2));
    // Догорающее здание: `bslowdeath = True` по умолчанию (unit.script:467),
    // maxhp выше порога `gc_BuildingSlowDeathHP = 1999` (dmscript.global:129).
    let mut tower = BuildingClass::simple("tower", 5_000, Footprint::rect(2, 2));
    tower.bslowdeath = true;
    vec![center, mine, house, tower]
}

/// Мир ОБЪЯВЛЕННОЙ партии: слоты `slots` играют, команды — из лобби.
fn match_world(slots: &[u8], lobby_teams: &[u8]) -> World {
    let mut w = World::new(7, Map::open(200, 200), classes()).with_building_classes(buildings());
    w.set_teams(lobby_teams);
    w.start_match(slots);
    w
}

/// Мир-ПЕСОЧНИЦА (редактор): партия не объявлена.
fn sandbox() -> World {
    World::new(7, Map::open(200, 200), classes()).with_building_classes(buildings())
}

fn army(w: &mut World, owner: u8, class: u16, n: u32) -> Vec<UnitId> {
    (0..n)
        .map(|k| {
            let (x, y) = ((k % 30) as i32 + 2, (k / 30) as i32 + 2);
            w.spawn(owner, class, V2::from_int(x, y))
        })
        .collect()
}

fn place(w: &mut World, owner: u8, class: u16, k: i32) -> BuildingId {
    let pos = V2::from_int(60 + (k % 20) * 6, 60 + (k / 20) * 6);
    w.place_building_forced(owner, class, pos).expect("здание")
}

fn steps(w: &mut World, n: u64) {
    for _ in 0..n {
        w.step(&[]);
    }
}

/// Догнать мир до тика `tick` (не включая): проверка живости, назначенная на
/// тик `t`, срабатывает В ТИКЕ `t` (условие `gametime > lasttime`), поэтому
/// «после проверки на `t`» — это `advance_to(w, t + 1)`.
fn advance_to(w: &mut World, tick: u64) {
    while w.tick < tick {
        w.step(&[]);
    }
}

/// Тик, в котором срабатывает первая проверка слота `i`: срок
/// `2 с + 0.25·i` (player.script:138) плюс один тик на строгое `>`.
fn first_fire(i: u64) -> u64 {
    TIME_CHECK_EXISTS + FIRST_CHECK_STAGGER * i + 1
}

/// Тик, на котором игрок получил `lose` (None — не получил за `limit` тиков).
fn lose_tick(w: &mut World, owner: u8, limit: u64) -> Option<u64> {
    for _ in 0..limit {
        w.step(&[]);
        if w.player(owner).victory() == Victory::Lose {
            return w.player(owner).victory_tick();
        }
    }
    None
}

// ---- 1. Песочница: рамки матча нет --------------------------------------

/// Гейт progress.inc:54 — в редакторе (`gamemode = editor`) тик живости не
/// исполняется вовсе, а `_misc_CheckEndGame` выходит на первой строке, потому
/// что `initmap.inc:26-68` не ставит `gMap.players[i].bexists` НИ ОДНОМУ
/// слоту. Отсюда: без [`World::start_match`] ядро ведёт себя ровно как до
/// пакета — этим и держится неизменность корпуса голденов.
#[test]
fn sandbox_has_no_match_frame_at_all() {
    let mut w = sandbox();
    army(&mut w, 0, WARRIOR, 30);
    army(&mut w, 1, WARRIOR, 30);
    steps(&mut w, 700);
    assert_eq!(w.stage(), MatchStage::Sandbox);
    assert_eq!(w.alive_by_owner(0), 30, "никого не добивают");
    assert_eq!(w.alive_by_owner(1), 30);
    for owner in 0..2 {
        assert_eq!(w.victory(owner), Victory::None, "итога в песочнице нет");
        assert!(!w.player(owner).present(), "слот не объявлен играющим");
    }
    assert!(!w.match_over());
}

// ---- 2. Живость игрока (progress.inc:89-123) ----------------------------

/// Спека §10.1: армия без крестьян и без достроенной ратуши при населении
/// меньше 100 считается ПРОИГРАВШЕЙ (progress.inc:89-123). Это правило
/// оригинала, а не наша вольность.
#[test]
fn army_without_peasants_and_town_hall_is_annihilated() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, WARRIOR, 30);
    army(&mut w, 1, PEASANT, 1);
    let t = lose_tick(&mut w, 0, 200).expect("игрок 0 обязан проиграть");
    // Первый срок = 2 с + 0.25·i (player.script:138) = 40 тиков; проверка
    // срабатывает при `gametime > lasttime`, то есть на следующем тике.
    assert_eq!(t, TIME_CHECK_EXISTS + 1, "первая проверка — тик 41");
    assert!(!w.player(0).in_game());
    assert_eq!(w.alive_by_owner(0), 0, "квота 100 съедает всю малую армию");
    assert_eq!(w.victory(1), Victory::Win, "противник победил");
}

/// Достроенная ратуша (`usage = gc_obj_usage_center`, dmscript.global:310)
/// держит игрока в игре без единого крестьянина (progress.inc:107-120).
#[test]
fn built_town_hall_keeps_the_player_alive() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, WARRIOR, 30);
    place(&mut w, 0, B_CENTER, 0);
    army(&mut w, 1, PEASANT, 1);
    steps(&mut w, 700);
    assert_eq!(w.victory(0), Victory::None);
    assert!(w.player(0).in_game());
    assert_eq!(w.alive_by_owner(0), 30);
}

/// Ратуша В ПОСТРОЙКЕ не считается: требуется `TObj(pobj).bbuilt`
/// (progress.inc:114). Спека §10.3.
#[test]
fn unbuilt_town_hall_does_not_count() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, WARRIOR, 30);
    w.place_foundation(0, B_CENTER, V2::from_int(60, 60))
        .expect("фундамент");
    army(&mut w, 1, PEASANT, 1);
    assert!(lose_tick(&mut w, 0, 200).is_some(), "фундамент не спасает");
}

/// Порог `farmused < 100` (progress.inc:89): при населении 100 и больше
/// обхода не делается вовсе и игрок жив «по населению» (спека §10.2).
#[test]
fn hundred_units_keep_the_player_alive_without_a_town_hall() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, WARRIOR, ARMY_THRESHOLD as u32);
    army(&mut w, 1, PEASANT, 1);
    steps(&mut w, 300);
    assert_eq!(w.victory(0), Victory::None, "100 юнитов — жив");

    // На единицу меньше — уже мёртв.
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, WARRIOR, ARMY_THRESHOLD as u32 - 1);
    army(&mut w, 1, PEASANT, 1);
    assert!(lose_tick(&mut w, 0, 200).is_some(), "99 юнитов — мёртв");
}

/// Крестьянин ВНУТРИ шахты спасает игрока: у оригинала это ветка
/// `gMap.players[i].bhuman and (TObj(pobj).insideofuid<>0)`
/// (progress.inc:100), у нас — единственная, потому что деления
/// «человек/ИИ» в ядре нет (ya7-victory.md §4).
#[test]
fn peasant_hidden_inside_a_mine_keeps_the_player_alive() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    let mine = place(&mut w, 0, B_MINE, 0);
    let p = w.spawn(0, PEASANT, V2::from_int(60, 60));
    w.units[p.index as usize].inside = Some(mine);
    w.buildings[mine.index as usize].inside.push(p);
    army(&mut w, 1, PEASANT, 1);
    steps(&mut w, 300);
    assert_eq!(w.victory(0), Victory::None);
    assert!(w.player(0).in_game());
}

/// Спека §14.2: между гибелью последнего объекта и пометкой `lose` проходит
/// целый период проверки — до 160 тиков у живого (progress.inc:57-58).
/// Момент фиксируется РОВНО один раз (:131-132).
#[test]
fn defeat_is_noticed_only_at_the_next_check() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    let p = army(&mut w, 0, PEASANT, 1)[0];
    army(&mut w, 1, PEASANT, 1);
    steps(&mut w, 100);
    assert!(w.player(0).in_game(), "с крестьянином игрок жив");
    // Первая проверка была на тике 41 и назначила следующую на 41+160.
    assert_eq!(
        w.player(0).next_check(),
        TIME_CHECK_EXISTS + 1 + CHECK_PERIOD_ALIVE
    );
    w.kill(p);
    let t = lose_tick(&mut w, 0, 400).expect("поражение обязано прийти");
    assert_eq!(t, TIME_CHECK_EXISTS + 2 + CHECK_PERIOD_ALIVE, "тик 202");
    // Ещё 500 тиков — время фиксации не меняется.
    steps(&mut w, 500);
    assert_eq!(w.player(0).victory_tick(), Some(t));
}

/// Разнос по слотам: первый срок `id*0.25 + 2 с` (player.script:138) —
/// 5 тиков на номер слота, поэтому одновременно погибшие игроки узнают об
/// этом в порядке слотов (спека §10.6).
#[test]
fn first_check_is_staggered_by_slot_index() {
    // Третий слот (с крестьянином) нужен, чтобы матч не кончился на первой же
    // гибели: иначе `_misc_CheckEndGame` выдал бы уцелевшему `win` раньше, чем
    // дойдёт очередь до его собственной проверки.
    let mut w = match_world(&[0, 3, 7], &[0, 0, 0]);
    assert_eq!(w.player(0).next_check(), TIME_CHECK_EXISTS);
    assert_eq!(
        w.player(3).next_check(),
        TIME_CHECK_EXISTS + 3 * FIRST_CHECK_STAGGER
    );
    army(&mut w, 0, WARRIOR, 5);
    army(&mut w, 3, WARRIOR, 5);
    army(&mut w, 7, PEASANT, 1);
    advance_to(&mut w, first_fire(0) + 1);
    assert_eq!(w.victory(0), Victory::Lose, "слот 0 узнал первым");
    assert_eq!(w.victory(3), Victory::None, "слот 3 ещё нет");
    advance_to(&mut w, first_fire(3) + 1);
    assert_eq!(w.victory(3), Victory::Lose);
    assert_eq!(w.victory(7), Victory::Win, "уцелел последним");
}

// ---- 3. Сдача (miscext2.script:3849-3896) -------------------------------

/// Спека §14.4: сдача ставит `lose` и `bleave` и даёт противнику `win` НА ТОМ
/// ЖЕ ТИКЕ, но армию не убивает.
#[test]
fn surrender_gives_the_enemy_win_the_same_tick_without_killing_the_army() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, WARRIOR, 250);
    army(&mut w, 1, PEASANT, 1);
    w.step(&[Command::Surrender { owner: 0 }]);
    assert_eq!(w.victory(0), Victory::Lose);
    assert!(w.player(0).left(), "bleave");
    assert_eq!(w.victory(1), Victory::Win, "победа на том же тике");
    assert_eq!(w.stage(), MatchStage::Over);
    assert_eq!(w.alive_by_owner(0), 250, "армия ещё жива");
    assert_eq!(w.player(0).victory_tick(), Some(0));
}

/// `victorystategametime` фиксируется один раз (miscext2.script:3892-3893):
/// повторная сдача время не двигает.
#[test]
fn surrender_fixes_the_time_only_once() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, PEASANT, 1);
    army(&mut w, 1, PEASANT, 1);
    steps(&mut w, 10);
    w.step(&[Command::Surrender { owner: 0 }]);
    let t = w.player(0).victory_tick();
    assert_eq!(t, Some(10));
    steps(&mut w, 5);
    w.step(&[Command::Surrender { owner: 0 }]);
    assert_eq!(w.player(0).victory_tick(), t);
}

/// Слот вне партии команду игнорирует: у оригинала сдаётся `plInd =
/// GetPlayerIndexInterfaceIO`, то есть заведомо играющий слот.
#[test]
fn surrender_of_an_absent_slot_is_ignored() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, PEASANT, 1);
    army(&mut w, 1, PEASANT, 1);
    w.step(&[Command::Surrender { owner: 5 }]);
    assert_eq!(w.victory(5), Victory::None);
    assert!(!w.player(5).left());
    assert_eq!(w.stage(), MatchStage::Running, "матч не кончился");
}

/// В песочнице сдаваться некому: рамки матча нет.
#[test]
fn surrender_in_sandbox_does_nothing() {
    let mut w = sandbox();
    army(&mut w, 0, WARRIOR, 5);
    w.step(&[Command::Surrender { owner: 0 }]);
    assert_eq!(w.victory(0), Victory::None);
    assert_eq!(w.stage(), MatchStage::Sandbox);
}

// ---- 4. Добивание пачками (miscext.script:1299-1425) --------------------

/// Квота живой секции — `Max(100, n div 6)` с `break` при `processed >`
/// (miscext.script:1348), то есть за проход гибнет **квота + 1**.
/// Сдавшийся при этом остаётся `bexists = true` (живость больше не
/// пересчитывается, progress.inc:137-139), поэтому период остаётся 8 с.
#[test]
fn surrendered_army_melts_in_batches_of_quota_plus_one() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, WARRIOR, 250);
    army(&mut w, 1, PEASANT, 1);
    w.step(&[Command::Surrender { owner: 0 }]);

    // Первая проверка — тик 41 (2 с плюс тик на строгое `>`).
    advance_to(&mut w, first_fire(0) + 1);
    assert_eq!(unit_quota(250), 100, "Max(100, 250 div 6)");
    assert_eq!(w.alive_by_owner(0), 250 - 101, "квота 100 + 1");
    // Следующая — через 160 тиков (живой период: bexists не сбрасывался).
    advance_to(&mut w, first_fire(0) + CHECK_PERIOD_ALIVE + 2);
    assert_eq!(w.alive_by_owner(0), 250 - 202);
    advance_to(&mut w, first_fire(0) + 2 * CHECK_PERIOD_ALIVE + 3);
    assert_eq!(w.alive_by_owner(0), 0, "остаток меньше квоты — гибнет весь");
}

/// Секции считаются РАЗДЕЛЬНО (dmscript.global:1457-1464): крестьяне 135,
/// боевые 100, артиллерия 60 — у каждой свой счётчик и своя квота, поэтому за
/// один проход гибнет по 101 из каждой.
#[test]
fn sections_have_independent_quotas() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, WARRIOR, 150);
    army(&mut w, 0, PEASANT, 150);
    army(&mut w, 0, CANNON, 150);
    army(&mut w, 1, PEASANT, 1);
    w.step(&[Command::Surrender { owner: 0 }]);
    advance_to(&mut w, first_fire(0) + 1);
    let alive_of = |w: &World, class: u16| {
        w.units
            .iter()
            .filter(|u| u.alive && u.owner == 0 && u.class == class)
            .count()
    };
    assert_eq!(alive_of(&w, WARRIOR), 49);
    assert_eq!(alive_of(&w, PEASANT), 49);
    assert_eq!(alive_of(&w, CANNON), 49);
}

/// У шахт сравнение `>=`, а не `>` (miscext.script:1399), поэтому за проход
/// гибнет РОВНО квота `Max(3, n div 4)`, а не квота+1. Спека §11 (уточнение
/// к разведке).
#[test]
fn mines_die_exactly_by_quota_not_quota_plus_one() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, PEASANT, 1);
    army(&mut w, 1, PEASANT, 1);
    for k in 0..20 {
        place(&mut w, 0, B_MINE, k);
    }
    w.step(&[Command::Surrender { owner: 0 }]);
    advance_to(&mut w, first_fire(0) + 1);
    assert_eq!(mine_quota(20), 5, "Max(3, 20 div 4)");
    let mines = w
        .buildings
        .iter()
        .filter(|b| b.alive && b.owner == 0 && b.class == B_MINE)
        .count();
    assert_eq!(mines, 15, "ровно 5 шахт, без +1");
}

/// Квота зданий — `Max(7, n div 5)` с `break` при `processed >`
/// (miscext.script:1422): гибнет 8 из 20.
#[test]
fn buildings_die_by_their_own_quota() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, PEASANT, 1);
    army(&mut w, 1, PEASANT, 1);
    for k in 0..20 {
        place(&mut w, 0, B_HOUSE, k);
    }
    w.step(&[Command::Surrender { owner: 0 }]);
    advance_to(&mut w, first_fire(0) + 1);
    assert_eq!(building_quota(20), 7);
    let houses = w
        .buildings
        .iter()
        .filter(|b| b.alive && b.owner == 0 && b.class == B_HOUSE)
        .count();
    assert_eq!(houses, 12, "квота 7 + 1");
}

/// Здание с `bslowdeath` и `bbuilt` НЕ убивают — ему срезают hp до
/// `1999 - floor(RandomExt*300)` (miscext.script:1410-1415), дальше оно
/// догорает само (спека §14.5).
#[test]
fn slow_death_buildings_are_cut_to_hp_and_burn_instead_of_dying() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, PEASANT, 1);
    army(&mut w, 1, PEASANT, 1);
    let tower = place(&mut w, 0, B_TOWER, 0);
    assert_eq!(w.building(tower).unwrap().hp, 5_000);
    w.step(&[Command::Surrender { owner: 0 }]);
    advance_to(&mut w, first_fire(0) + 1);
    let hp = w.building(tower).expect("башня жива, а не снесена").hp;
    assert!(
        (1_700..=1_999).contains(&hp),
        "hp = 1999 - rand·300, получили {hp}"
    );
    // Догорание: −5 hp за тик (`bld/nothing.inc:458`, наш такт 50 мс).
    steps(&mut w, 1);
    assert_eq!(w.building(tower).unwrap().hp, hp - 5);
}

/// Спека §3.1: ресурсы проигравшего не трогаются добиванием, союзнику ничего
/// не переходит (`_misc_KillPlayerUnits` не обращается к `res` ни разу).
///
/// Единственный, кто их убавляет, — СОДЕРЖАНИЕ его же армии ([`sim::upkeep`],
/// пакет «Ядро-2»): 30 воинов едят по 30 еды, поэтому падает только `food`, и
/// падает НА СВОЁ содержание, а не «переходит» кому-то. Прочие пять ресурсов
/// воины не потребляют — они обязаны остаться прежними, и это ровно тот факт,
/// что стережёт §3.1: добивание к казне не прикасается.
#[test]
fn the_loser_keeps_his_resources_and_nothing_is_transferred() {
    let mut w = match_world(&[0, 1, 2], &[1, 1, 2]);
    w.set_resources(0, [10_000, 222, 333, 444, 555, 666]);
    let before_ally = w.resources(1);
    army(&mut w, 0, WARRIOR, 30);
    army(&mut w, 1, PEASANT, 1);
    army(&mut w, 2, PEASANT, 1);
    assert!(lose_tick(&mut w, 0, 200).is_some());
    let after = w.resources(0);
    // Пять ресурсов, которых воин не ест, — бит-в-бит прежние: добивание к
    // казне не прикасается (§3.1).
    assert_eq!(&after[1..], &[222, 333, 444, 555, 666]);
    // Еда лишь убавилась на СВОЁ содержание (не обнулена, не передана).
    assert!(
        after[0] < 10_000 && after[0] > 0,
        "еда ушла на содержание: {}",
        after[0]
    );
    assert_eq!(w.resources(1), before_ally, "союзнику ничего не досталось");
}

// ---- 5. Конец матча (miscext2.script:3770-3845) -------------------------

/// Шаг 1 (:3776-3790): если в лобби все в одной команде, матч не кончается
/// НИКОГДА — даже когда все, кроме одного, погибли (спека §10.5).
#[test]
fn a_single_team_match_never_ends() {
    let mut w = match_world(&[0, 1], &[4, 4]);
    assert_eq!(w.player(0).team(), w.player(1).team());
    army(&mut w, 0, PEASANT, 1);
    army(&mut w, 1, WARRIOR, 5);
    assert!(
        lose_tick(&mut w, 1, 200).is_some(),
        "слот 1 всё же проиграл"
    );
    steps(&mut w, 500);
    assert_eq!(w.victory(0), Victory::None, "победы никому");
    assert_eq!(w.stage(), MatchStage::Running);
}

/// Шаг 2 союзников: победа приходит команде, а не игроку. Союзник
/// победителя, погибший раньше, ОСТАЁТСЯ проигравшим — шаги 4-5 оригинала
/// требуют `lanid > 0` и в оффлайне не работают (спека §10.7).
#[test]
fn victory_goes_to_the_surviving_team() {
    let mut w = match_world(&[0, 1, 2], &[1, 1, 2]);
    army(&mut w, 0, PEASANT, 1);
    army(&mut w, 1, WARRIOR, 5); // погибнет: ни крестьян, ни ратуши
    army(&mut w, 2, WARRIOR, 5); // и он тоже
    steps(&mut w, 300);
    assert_eq!(w.victory(2), Victory::Lose, "вражеская сторона выбита");
    assert_eq!(w.victory(0), Victory::Win, "выживший из команды 1 победил");
    assert_eq!(
        w.victory(1),
        Victory::Lose,
        "погибший союзник победителя остаётся проигравшим (шаг 4 требует lanid>0)"
    );
    assert!(w.match_over());
}

/// Победу шаг 3 (:3810-3818) раздаёт ВСЕМ живым и не ушедшим — то есть всей
/// уцелевшей команде сразу, а «одна команда осталась» проверяется по
/// `gPlayer[i].team` (шаг 2, :3798), а не по владельцу. Двое союзников,
/// доживших до конца, побеждают одновременно.
#[test]
fn allies_win_together_when_the_last_enemy_falls() {
    let mut w = match_world(&[0, 1, 2], &[1, 1, 2]);
    army(&mut w, 0, PEASANT, 1);
    army(&mut w, 1, PEASANT, 1);
    army(&mut w, 2, WARRIOR, 5); // ни крестьян, ни ратуши — обречён
    steps(&mut w, 300);
    assert_eq!(w.victory(2), Victory::Lose);
    assert_eq!(w.victory(0), Victory::Win);
    assert_eq!(w.victory(1), Victory::Win, "союзник победил вместе с ним");
    assert!(w.match_over());
}

/// Спека §10.6: если гибнут все, победителя нет — матч «зависает» в
/// состоянии «все проиграли», но `_misc_CheckEndGame` всё равно возвращает
/// `True` (`Result := True` стоит до раздачи побед, :3806).
#[test]
fn everybody_dead_leaves_the_match_without_a_winner() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, WARRIOR, 5);
    army(&mut w, 1, WARRIOR, 5);
    steps(&mut w, 300);
    assert_eq!(w.victory(0), Victory::Lose);
    assert_eq!(w.victory(1), Victory::Lose);
    assert!(w.match_over(), "итог посчитан, победителя нет");
}

/// Пустой слот в проверке не участвует: шаг 1 читает
/// `gMap.players[i].bexists`, а добивание стоит за гейтом
/// `bai or bhuman` (progress.inc:124). Спека §10.10 (спектатор).
#[test]
fn an_absent_slot_never_loses_and_never_wins() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    army(&mut w, 0, PEASANT, 1);
    army(&mut w, 1, PEASANT, 1);
    // Слот 5 в партии не объявлен, но объекты у него есть (сценарная массовка).
    army(&mut w, 5, WARRIOR, 3);
    steps(&mut w, 700);
    assert_eq!(w.victory(5), Victory::None);
    assert_eq!(w.alive_by_owner(5), 3, "массовку никто не добивает");
}

/// `MatchStage::Over` симуляцию НЕ останавливает: в сети партия после итога
/// продолжается, а пауза оффлайна — дело GUI (`doprogress.inc:555-556`).
#[test]
fn the_simulation_keeps_running_after_the_match_is_over() {
    let mut w = match_world(&[0, 1], &[0, 0]);
    let p = army(&mut w, 0, PEASANT, 1)[0];
    army(&mut w, 1, PEASANT, 1);
    w.step(&[Command::Surrender { owner: 1 }]);
    assert!(w.match_over());
    let from = w.unit(p).unwrap().pos;
    w.step(&[Command::Move {
        units: vec![p],
        goal: V2::from_int(40, 40),
        attack: false,
        dir: V2::ZERO,
    }]);
    steps(&mut w, 20);
    assert_ne!(w.unit(p).unwrap().pos, from, "приказы работают после итога");
}

// ---- 6. Детерминизм ------------------------------------------------------

/// Два одинаковых прогона с добиванием (в нём есть бросок ГПСЧ на срез hp
/// догорающего здания) обязаны дать одинаковое состояние.
#[test]
fn melting_is_deterministic() {
    let run = || {
        let mut w = match_world(&[0, 1], &[0, 0]);
        army(&mut w, 0, WARRIOR, 250);
        army(&mut w, 1, PEASANT, 1);
        for k in 0..10 {
            place(&mut w, 0, B_TOWER, k);
        }
        w.step(&[Command::Surrender { owner: 0 }]);
        steps(&mut w, 400);
        sim::snapshot::state_hash(&w)
    };
    assert_eq!(run(), run());
}

/// Периоды проверки — прямо из констант (спека §9).
#[test]
fn check_periods_come_from_the_original_constants() {
    assert_eq!(TIME_CHECK_EXISTS, 40, "gc_global_TimeCheckExists = 2 с");
    assert_eq!(CHECK_PERIOD_ALIVE, 160, "×4 = 8 с");
    assert_eq!(CHECK_PERIOD_DEAD, 480, "×12 = 24 с");
}
