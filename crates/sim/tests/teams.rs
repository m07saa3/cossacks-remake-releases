//! Стороны и союзы (пакет Ф3, `docs/spec/match-frame.md` §4, разбор —
//! `docs/design/f3-teams.md`).
//!
//! Проверяется одно свойство в трёх видах: «враг ли» решает МАСКА, а не
//! сравнение владельцев. Поэтому половина тестов — про матч 2×2, которого до
//! этого пакета в проекте не было вовсе.

use sim::player::{setup_teams, MERCENARY};
use sim::scenario::{self, CLASS_PIKEMAN};
use sim::snapshot::{load, save, state_hash};
use sim::{Command, Fx, Map, Replay, World, MAX_PLAYERS, V2};

fn ratio(n: i32, d: i32) -> Fx {
    Fx::from_num(n) / Fx::from_num(d)
}

/// Точка в десятых долях тайла: tenths(57, 50) == (5.7, 5.0).
fn tenths(x: i32, y: i32) -> V2 {
    V2::new(ratio(x, 10), ratio(y, 10))
}

// ---------------------------------------------------------------------------
// 1. Раскладка (чистая функция, отдельно от матча)
// ---------------------------------------------------------------------------

/// Матч 2×2 глазами предиката `World::is_enemy`: союзник по команде — не враг,
/// игрок другой команды — враг, и то и другое взаимно
/// (`initmapgen.inc:154-165`).
#[test]
fn allies_are_not_enemies_and_foes_are() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    w.set_teams(&[1, 1, 2, 2]);

    assert!(!w.is_enemy(0, 1), "0 и 1 в одной команде");
    assert!(!w.is_enemy(1, 0));
    assert!(!w.is_enemy(2, 3));
    assert!(!w.is_enemy(3, 2));
    for a in 0..2u8 {
        for b in 2..4u8 {
            assert!(w.is_enemy(a, b), "{a} и {b} из разных команд");
            assert!(w.is_enemy(b, a), "и наоборот");
        }
    }
    assert!(!w.is_enemy(0, 0), "сам себе не враг");
    assert_eq!(w.player(0).team(), w.player(1).team());
    assert_ne!(w.player(0).team(), w.player(2).team());
}

/// «Команда 0 = сам за себя» (`initmapgen.inc:160`): даже два игрока с нулевой
/// командой враги друг другу. Это же — раскладка мира по умолчанию, поэтому
/// проверяется на свежем `World` без единого вызова `set_teams`.
#[test]
fn team_zero_is_everyone_for_himself() {
    let w = World::new(1, Map::open(8, 8), scenario::m1_classes());
    for a in 0..MAX_PLAYERS as u8 {
        for b in 0..MAX_PLAYERS as u8 {
            if a == b {
                continue;
            }
            assert!(w.is_enemy(a, b), "слот {a} обязан считать врагом слот {b}");
        }
    }
    // Единственное исключение из «сам себе не враг» — слот наёмника: у него
    // доживает стартовое значение `_player_Init` (player.script:115,
    // `255 xor (1 shl id)`), потому что присваивание initmapgen.inc:143-144
    // обходит именно этот слот. Наследовано осознанно, разбор — f3-teams.md.
    for i in 0..MAX_PLAYERS as u8 {
        assert_eq!(
            w.is_enemy(i, i),
            i == MERCENARY,
            "слот {i}: сам себе враг только наёмник"
        );
    }
    // Все команды нулевые -> у каждого своя, номера 1..12 подряд.
    for i in 0..MAX_PLAYERS as u8 {
        assert_eq!(w.player(i).team(), i + 1, "перенумерация слота {i}");
    }
}

/// Перенумерация `_player_SetupTeams` (player.script:2155-2172): союзники
/// получают ОДИН номер, безкомандные — каждый свой, нулей не остаётся.
#[test]
fn teamless_players_each_get_their_own_team() {
    let mut w = World::new(1, Map::open(8, 8), scenario::m1_classes());
    // Слоты 0 и 3 в команде лобби 7, слот 1 и 2 — сами за себя.
    w.set_teams(&[7, 0, 0, 7]);
    assert_eq!(w.player(0).team(), w.player(3).team(), "команда лобби 7");
    assert_ne!(w.player(1).team(), w.player(2).team(), "оба безкомандные");
    assert_ne!(w.player(1).team(), w.player(0).team());
    for i in 0..MAX_PLAYERS as u8 {
        assert!(w.player(i).team() >= 1, "слот {i} без команды не остаётся");
    }
    // И маска сходится с командами: 0 и 3 не воюют, 1 и 2 воюют со всеми.
    assert!(!w.is_enemy(0, 3));
    assert!(w.is_enemy(1, 2));
    assert!(w.is_enemy(1, 0));
}

/// Бит наёмника кладётся всем, кроме одиннадцатого слота
/// (`initmapgen.inc:143-144`, `gc_player_mercenaryind = 11` —
/// dmscript.global:776). Проверяется на раскладке «все в одной команде», где
/// попарный цикл не добавляет ни бита.
#[test]
fn mercenary_bit_for_everyone_but_slot_eleven() {
    let mut w = World::new(1, Map::open(8, 8), scenario::m1_classes());
    w.set_teams(&[3; MAX_PLAYERS]);
    for i in 0..MAX_PLAYERS as u8 {
        assert!(
            w.is_enemy(i, MERCENARY) || i == MERCENARY,
            "слот {i} обязан считать врагом наёмника"
        );
        if i != MERCENARY {
            assert_eq!(
                w.player(i).enemy_mask(),
                1u16 << MERCENARY,
                "слот {i}: одна команда на всех — в маске только наёмник"
            );
        }
    }
    assert_eq!(
        w.player(MERCENARY).enemy_mask(),
        255 ^ (1u16 << MERCENARY),
        "у наёмника — стартовое значение player.script:115"
    );
}

/// Хост восстанавливает реплей из текущего мира и пишет туда УЖЕ
/// перенумерованные команды (`host.rs::replay`). Это корректно только потому,
/// что перенумерованный набор — неподвижная точка раскладки: подать его на
/// вход `setup_teams` значит получить ровно ту же раскладку.
#[test]
fn setup_teams_is_a_fixed_point_of_its_own_output() {
    for lobby in [
        vec![],
        vec![1, 1, 2, 2],
        vec![0, 0, 0],
        vec![7, 0, 0, 7],
        vec![3; MAX_PLAYERS],
        vec![5, 5, 5, 0, 9, 9, 0, 0],
    ] {
        let first = setup_teams(&lobby);
        let renumbered: Vec<u8> = first.iter().map(|d| d.team).collect();
        let second = setup_teams(&renumbered);
        assert_eq!(first, second, "раскладка {lobby:?} не воспроизводится");
    }
}

// ---------------------------------------------------------------------------
// 2. Бой
// ---------------------------------------------------------------------------

/// Ключевой тест пакета: союзник СТОИТ БЛИЖЕ врага, и всё равно целью не
/// становится. До Ф3 `combat::acquire` брал ближайшего «чужого владельца» и
/// выбрал бы именно союзника.
#[test]
fn ally_in_range_is_never_a_target() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    w.set_teams(&[1, 1, 2, 2]);
    // Пикинёр: range_max 1.875, detect 13.125 — оба соседа в поле зрения,
    // оба в пределах удара.
    let me = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let ally = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50)); // 0.7 тайла
    let foe = w.spawn(2, CLASS_PIKEMAN, tenths(65, 50)); // 1.5 тайла
                                                         // Фаза рождения самопоиска (`initial.inc:325`, N-K126) снята: тест про
                                                         // выбор цели, старт обязан быть одновременным.
    for u in w.units.iter_mut() {
        u.search_timer = 0;
    }

    // Врагу запрещено отвечать: тест про ВЫБОР цели, а не про перестрелку.
    // С пакета N-K5 все трое ищут цель на первом же своём тике
    // (`lastsearchenemy` при рождении нулевой, `nothing.inc:171`), и живой
    // враг успевал ударить более близкого к нему СОЮЗНИКА — что к «по
    // союзнику не стреляют» отношения не имеет.
    w.step(&[Command::SearchEnemy {
        units: vec![foe],
        on: false,
    }]);
    assert_eq!(
        w.unit(me).unwrap().chase,
        Some(foe.into()),
        "целью обязан стать враг, а не более близкий союзник"
    );
    assert_eq!(w.unit(ally).unwrap().hp, 90, "по союзнику не стреляют");
    // Замах пикинёра (`prepare0` 10 кадров × 41 мс = 410 мс, кирпичи N-K30 и
    // N-K139) — 8 тиков до первого удара; тик входа в контакт уже прошёл.
    for _ in 0..8 {
        w.step(&[]);
    }
    assert_eq!(
        w.unit(foe).unwrap().hp,
        90 - 10,
        "враг получил по (8 - prot 3) от ОБОИХ союзников: ищут все и сразу"
    );

    for _ in 0..60 {
        w.step(&[]);
    }
    assert_eq!(
        w.unit(ally).unwrap().hp,
        90,
        "за 60 тиков боя союзник не получил ни очка урона"
    );
    assert!(
        w.unit(foe).unwrap().hp < 90 - 5,
        "враг под огнём двух союзников"
    );
    // Союзник тоже нашёл врага сам — и это враг, а не сосед по команде.
    let ally_target = w
        .unit(ally)
        .unwrap()
        .chase
        .and_then(|t| t.unit())
        .expect("союзник ищет цель-юнита");
    assert_eq!(w.unit(ally_target).unwrap().owner, 2);
}

/// Обратное свойство того же предиката: без команд (раскладка по умолчанию)
/// сосед с другим владельцем — враг, и бой идёт как раньше. Тест держит
/// прежнее поведение ядра, чтобы «союзники» не выключили войну вообще.
#[test]
fn without_teams_any_other_owner_is_an_enemy() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    let me = w.spawn(0, CLASS_PIKEMAN, tenths(50, 50));
    let foe = w.spawn(1, CLASS_PIKEMAN, tenths(57, 50));
    w.step(&[]);
    assert_eq!(w.unit(me).unwrap().chase, Some(foe.into()));
    // Первому удару предшествует замах `prepare0` (8 тиков, кирпичи N-K30 и
    // N-K139).
    for _ in 0..8 {
        w.step(&[]);
    }
    assert_eq!(w.unit(foe).unwrap().hp, 90 - 5);
}

/// Приказ attack-move не отменяет дипломатию: юнит проходит СКВОЗЬ строй
/// союзника и не останавливается на бой (`Order::Move { attack: true }` —
/// та же ветка `seeks`, что и Idle, поэтому цели он ищет всю дорогу).
#[test]
fn attack_move_walks_past_an_ally() {
    let mut w = World::new(1, Map::open(32, 32), scenario::m1_classes());
    w.set_teams(&[1, 1]);
    let me = w.spawn(0, CLASS_PIKEMAN, tenths(50, 100));
    let ally = w.spawn(1, CLASS_PIKEMAN, tenths(90, 100));
    w.step(&[Command::Move {
        units: vec![me],
        goal: tenths(250, 100),
        attack: true,
        dir: V2::ZERO,
    }]);
    for _ in 0..400 {
        w.step(&[]);
        assert_eq!(
            w.unit(me).unwrap().chase,
            None,
            "союзник целью не становится ни на одном тике"
        );
    }
    assert_eq!(w.unit(ally).unwrap().hp, 90, "союзник по пути цел");
    assert!(
        w.unit(me).unwrap().pos.x > Fx::from_num(20),
        "марш дошёл до цели, а не увяз в драке с союзником"
    );
}

/// Юнит не выбирает целью себя, даже когда его собственный бит стоит в маске
/// врагов: `(trgHnd<>goHnd)` (unit.script:4879) — отдельная проверка, а не
/// побочный эффект сравнения владельцев. До Ф3 самоисключение держалось на
/// `t.owner == my_owner`, и с маской наёмника юнит взял бы целью себя.
#[test]
fn a_unit_never_targets_itself() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    assert!(
        w.is_enemy(MERCENARY, MERCENARY),
        "у слота наёмника свой бит в маске — это и есть ловушка"
    );
    let lone = w.spawn(MERCENARY, CLASS_PIKEMAN, tenths(50, 50));
    for _ in 0..20 {
        w.step(&[]);
    }
    assert_eq!(
        w.unit(lone).unwrap().chase,
        None,
        "цели нет — драться не с кем"
    );
    assert_eq!(w.unit(lone).unwrap().hp, 90, "и себя он не бил");
}

/// Предикат спрашивается в ОДНУ сторону — маской того, кто выбирает цель
/// (`enemyplmask(ищущий) and myplmask(кандидат)`, unit.script:4812; контратака
/// в miscext2.script:480 берёт маску СТРЕЛЯВШЕГО, а не жертвы). Направление
/// видно только на асимметричной маске, а она в оригинале ровно одна: бит
/// наёмника кладётся всем (initmapgen.inc:143-144), но сам слот 11 этот шаг
/// обходит — поэтому «слот 9 считает 11 врагом, а 11 его нет», если лобби
/// посадило их в одну команду.
///
/// Тест закрывает валидацию уже выданной цели: жертва получает контратаку по
/// маске обидчика, но своей маской обидчика врагом не считает — и цель
/// сбрасывается на следующем же тике, до удара.
#[test]
fn target_validation_asks_the_attacker_mask() {
    let mut w = World::new(1, Map::open(16, 16), scenario::m1_classes());
    let mut lobby = [0u8; MAX_PLAYERS];
    lobby[9] = 3;
    lobby[MERCENARY as usize] = 3;
    w.set_teams(&lobby);
    assert!(w.is_enemy(9, MERCENARY), "бит наёмника стоит у слота 9");
    assert!(
        !w.is_enemy(MERCENARY, 9),
        "а слот 11 этого бита не получал: команда общая"
    );

    let attacker = w.spawn(9, CLASS_PIKEMAN, tenths(50, 50));
    let victim = w.spawn(MERCENARY, CLASS_PIKEMAN, tenths(57, 50));
    for _ in 0..40 {
        w.step(&[]);
    }
    assert!(
        w.unit(victim).unwrap().hp < 90,
        "слот 9 бьёт: он считает врагом"
    );
    assert_eq!(
        w.unit(attacker).unwrap().hp,
        90,
        "ответа нет: контратака сбрасывается валидацией по маске жертвы"
    );
    assert_eq!(w.unit(victim).unwrap().chase, None);
}

// ---------------------------------------------------------------------------
// 3. Состояние: снапшот, хэш, реплей
// ---------------------------------------------------------------------------

/// Правило 4 CLAUDE.md: новое поле обязано быть в снапшоте и в state-hash.
/// Два мира, различающиеся ТОЛЬКО раскладкой сторон, обязаны иметь разный
/// хэш, а загруженный снапшот — ту же раскладку.
#[test]
fn teams_are_in_snapshot_and_state_hash() {
    let mut allied = World::new(7, Map::open(16, 16), scenario::m1_classes());
    allied.set_teams(&[1, 1, 2, 2]);
    let free_for_all = World::new(7, Map::open(16, 16), scenario::m1_classes());
    assert_ne!(
        state_hash(&allied),
        state_hash(&free_for_all),
        "раскладка сторон обязана менять state-hash"
    );

    let bytes = save(&allied).expect("снапшот");
    let back = load(&bytes).expect("загрузка");
    assert_eq!(state_hash(&back), state_hash(&allied));
    for i in 0..MAX_PLAYERS as u8 {
        assert_eq!(back.player(i).team(), allied.player(i).team(), "слот {i}");
        assert_eq!(back.player(i).enemy_mask(), allied.player(i).enemy_mask());
    }
    assert!(!back.is_enemy(0, 1), "союз пережил снапшот");
    assert!(back.is_enemy(0, 2));
}

/// Команды лобби — настройка МАТЧА: без них переигровка реплея пошла бы
/// свободной резнёй вместо 2×2 и разошлась бы молча.
#[test]
fn replay_carries_lobby_teams() {
    let mut base: Replay = scenario::battle(4, 10, 3);
    base.teams = vec![1, 1, 2, 2];
    let bytes = base.encode().expect("кодирование");
    let back = Replay::decode(&bytes).expect("декодирование");
    assert_eq!(back.teams, vec![1, 1, 2, 2]);

    let w = back.world();
    assert!(!w.is_enemy(0, 1), "союз восстановлен из реплея");
    assert!(w.is_enemy(0, 2));

    // И тот же реплей без поля `teams` даёт свободную резню.
    let plain: Replay = scenario::battle(4, 10, 3);
    assert!(plain.teams.is_empty());
    assert!(plain.world().is_enemy(0, 1));
}

/// Раскладка сторон меняет ХОД матча, а не только состав снапшота: тот же
/// сценарий, тот же сид, но две стороны в одной команде — и ни одного удара
/// за весь прогон. `battle` сводит армии владельцев 0 и 1 лоб в лоб.
#[test]
fn alliance_stops_the_battle() {
    let ticks = 900; // 40 тайлов разрыва при 0.06 тайла/тик
    let free_for_all: Replay = scenario::battle(6, ticks, 11);
    let mut allied = free_for_all.clone();
    allied.teams = vec![4, 4];

    // «Тронут» = убит ИЛИ ранен. Считать только раненых ЖИВЫХ нельзя: при
    // достаточно долгом прогоне обе шеренги успевают выбить друг друга
    // насухо, живых не остаётся вовсе, и мерка показала бы ноль там, где бой
    // как раз и был.
    let hurt = |w: &World| {
        w.units
            .iter()
            .filter(|u| !u.alive || u.hp < w.classes[u.class as usize].maxhp)
            .count()
    };
    let war = free_for_all.run_with(|_, _| {});
    assert!(hurt(&war) > 0, "без союза армии обязаны сойтись");

    let peace = allied.run_with(|_, _| {});
    assert_eq!(hurt(&peace), 0, "союзники не тронули друг друга ни разу");
    assert!(
        peace.units.iter().all(|u| u.alive),
        "и никто не погиб: маска врагов пуста"
    );
    assert_ne!(
        state_hash(&war),
        state_hash(&peace),
        "исход прогона обязан отличаться"
    );
}
