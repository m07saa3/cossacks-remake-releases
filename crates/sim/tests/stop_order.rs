//! Кирпич N-K114: приказ «стоп» по ОТРЯДУ.
//!
//! Оригинал (`_player_StopSelectedUnits`, `data/scripts/lib/player.script:559-605`)
//! на каждый выделенный отряд делает три вызова подряд:
//! `_squad_GetCentralPosAndDir` (`:581`), `_player_SetSquadPosition(...,
//! bCenter = True, ...)` (`:582`) и `_player_StopSquad` (`:583`). Второй
//! выдаёт бойцам приказы движения (`units/global.inc/writemove.inc:125`),
//! третий их немедленно стирает (`_unit_Stop` → `_unit_ClearOrders`,
//! `data/scripts/lib/unit.script:4769`), поэтому НАБЛЮДАЕМОЕ у «стопа» — не
//! марш, а новое состояние отряда: фронт, флаги и клетки строя.
//!
//! Спека — `docs/spec/stop-order.md` §3, §9; разбор перенесённого и
//! оставленного — `docs/design/nk114-stop-order.md`.

use sim::formation::FormationKind;
use sim::scenario::{self, CLASS_DRUMMER, CLASS_OFFICER, CLASS_PIKEMAN};
use sim::{Command, Fx, Map, Order, UnitId, World, V2};

/// Отряд из `n` пикинёров, собранный и достроившийся (все `arrived`).
/// Повторяет помощник `tests/squad.rs`: общего модуля у интеграционных тестов
/// нет.
fn formed_squad(n: u32) -> (World, Vec<UnitId>) {
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let soldiers: Vec<UnitId> = (0..n)
        .map(|k| {
            w.spawn(
                0,
                CLASS_PIKEMAN,
                Map::tile_center(30 + (k % 8) as i32, 30 + (k / 8) as i32),
            )
        })
        .collect();
    let officer = w.spawn(0, CLASS_OFFICER, Map::tile_center(28, 30));
    let drummer = w.spawn(0, CLASS_DRUMMER, Map::tile_center(28, 32));
    w.step(&[Command::FormSquad {
        officer,
        drummer,
        soldiers: soldiers.clone(),
        kind: FormationKind::Line,
    }]);
    for _ in 0..600 {
        w.step(&[]);
        let done = w.squads[0]
            .members(&w)
            .all(|id| matches!(w.unit(id).unwrap().order, Order::Move { arrived: true, .. }));
        if done {
            break;
        }
    }
    assert!(w.squads[0].alive, "отряд обязан сформироваться");
    (w, soldiers)
}

fn members(w: &World) -> Vec<UnitId> {
    w.squads[0].members(w).collect()
}

fn positions(w: &World) -> Vec<V2> {
    members(w)
        .iter()
        .map(|id| w.unit(*id).unwrap().pos)
        .collect()
}

/// Средний разворот живых членов, нормированный — `_squad_GetCentralPosAndDir`
/// (`data/scripts/lib/squad.script:626-639`): сумма делится на число членов и
/// лишь потом нормируется, при нулевой сумме — восток `(1, 0)`.
fn mean_facing(w: &World) -> V2 {
    let (mut sum, mut n) = (V2::ZERO, 0i32);
    for id in members(w) {
        sum = sum + w.unit(id).unwrap().facing;
        n += 1;
    }
    let inv = Fx::from_num(n);
    let dir = V2::new(sum.x / inv, sum.y / inv).norm();
    if dir == V2::ZERO {
        V2::new(Fx::ONE, Fx::ZERO)
    } else {
        dir
    }
}

fn face_all(w: &mut World, dir: V2) {
    for id in members(w) {
        w.units[id.index as usize].facing = dir;
    }
}

/// §9.1. Отряд, идущий маршем, по «стопу» ОСТАЁТСЯ НА МЕСТЕ с пустой
/// очередью: приказы, выданные раскладкой (`writemove.inc:125`), стирает
/// `_player_StopSquad` строкой ниже (`player.script:583` → `:482-491`).
/// Именно этим кирпич расходится со своей постановкой, где ожидался марш в
/// строй.
#[test]
fn stop_leaves_the_squad_standing_where_it_was() {
    let (mut w, soldiers) = formed_squad(36);
    w.step(&[Command::Move {
        units: soldiers.clone(),
        goal: Map::tile_center(60, 60),
        dir: V2::ZERO,
        attack: false,
    }]);
    for _ in 0..20 {
        w.step(&[]);
    }
    let before = positions(&w);
    assert!(
        members(&w)
            .iter()
            .any(|id| !matches!(w.unit(*id).unwrap().order, Order::Idle)),
        "до «стопа» отряд обязан быть на марше"
    );

    w.step(&[Command::Stop {
        units: soldiers.clone(),
    }]);

    for id in members(&w) {
        let u = w.unit(id).unwrap();
        assert!(
            matches!(u.order, Order::Idle) && u.queue.is_empty(),
            "«стоп» обязан оставить очередь пустой"
        );
    }
    assert_eq!(
        positions(&w),
        before,
        "бойцы не сдвигаются: приказы раскладки стёрты в том же вызове"
    );
    // И на следующих тиках тоже никто никуда не идёт.
    for _ in 0..10 {
        w.step(&[]);
    }
    assert_eq!(
        positions(&w),
        before,
        "после «стопа» марш не возобновляется"
    );
}

/// §9.2. Фронт отряда после «стопа» — нормированное среднее РАЗВОРОТОВ бойцов
/// (`_squad_GetCentralPosAndDir`, `squad.script:622-634`, запись фронта —
/// `writemove.inc:51-52`), а не прежний `TSquad.fDirX/fDirZ`.
#[test]
fn stop_turns_the_squad_where_its_soldiers_look() {
    let (mut w, soldiers) = formed_squad(36);
    let was = w.squads[0].dir;
    // Бойцы смотрят на юго-восток, отряд числится развёрнутым иначе.
    let look = V2::new(Fx::from_num(3) / 5, Fx::from_num(4) / 5);
    face_all(&mut w, look);
    let expected = mean_facing(&w);
    assert_ne!(expected, was, "иначе тест ничего не проверяет");

    w.step(&[Command::Stop { units: soldiers }]);
    assert_eq!(
        w.squads[0].dir, expected,
        "фронт обязан стать средним разворотом бойцов"
    );
}

/// §9.2, запасной вектор. Нулевая сумма разворотов (бойцы стоят попарно
/// навстречу) даёт восток `(1, 0)` — `squad.script:636-640`.
#[test]
fn stop_with_zero_facing_sum_falls_back_to_east() {
    let (mut w, soldiers) = formed_squad(36);
    let (east, west) = (V2::from_int(1, 0), V2::from_int(-1, 0));
    for (k, id) in members(&w).into_iter().enumerate() {
        w.units[id.index as usize].facing = if k % 2 == 0 { east } else { west };
    }
    w.step(&[Command::Stop { units: soldiers }]);
    assert_eq!(
        w.squads[0].dir, east,
        "нулевая сумма разворотов — запасной восток"
    );
}

/// §9.3. «Стоп» гасит «держать позицию» и «удержание» у отряда
/// (`writemove.inc:42-44`) и личный `bstandground` у каждого поставленного
/// бойца (`:120`).
#[test]
fn stop_clears_hold_and_stand_ground() {
    let (mut w, soldiers) = formed_squad(36);
    w.step(&[Command::StandGround {
        units: soldiers.clone(),
        on: true,
    }]);
    // Отстояться, чтобы поднялся `fHoldMode` (бонус строя за неподвижность).
    for _ in 0..(sim::squad::HOLD_TICKS as usize + 5) {
        w.step(&[]);
    }
    assert!(w.squads[0].stand_ground, "флаг обязан взвестись");
    assert!(w.squads[0].hold, "удержание обязано накопиться");

    w.step(&[Command::Stop {
        units: soldiers.clone(),
    }]);

    assert!(!w.squads[0].stand_ground, "fStandGround := False");
    assert!(!w.squads[0].hold, "fHoldMode := False");
    assert_eq!(w.squads[0].hold_progress, 0, "fHoldModeProgress := 0");
    for id in members(&w) {
        assert!(
            !w.unit(id).unwrap().stand_ground,
            "bstandground := False у каждого бойца сетки"
        );
    }
}

/// §9.5. «Стоп» пересобирает клетки строя (`_squad_RebuildGrid`,
/// `writemove.inc:46`), а не только сносит приказы: дыра от павшего бойца в
/// передней шеренге затыкается юнитом из последней занятой
/// (`squad.script:419-423`). До кирпича N-K114 «стоп» сетку не трогал вовсе, и
/// дыра оставалась до следующего приказа движения.
#[test]
fn stop_rebuilds_the_grid_and_plugs_the_hole() {
    let (mut w, soldiers) = formed_squad(36);
    // Жертва — из передней шеренги; сзади заведомо есть кем заткнуть.
    let victim = *soldiers
        .iter()
        .find(|id| w.squads[0].cell_of(**id).is_some_and(|(row, _)| row == 0))
        .expect("кто-то стоит в передней шеренге");
    let (row, col) = w.squads[0].cell_of(victim).unwrap();
    assert!(
        soldiers
            .iter()
            .any(|id| w.squads[0].cell_of(*id).is_some_and(|(r, _)| r > row)),
        "за передней шеренгой обязана быть ещё одна"
    );
    w.kill(victim);
    assert_eq!(
        w.squads[0].at(row, col),
        Some(victim),
        "сетка чистится лениво — до приказа клетка помнит павшего"
    );

    w.step(&[Command::Stop { units: soldiers }]);

    let plug = w.squads[0].at(row, col);
    assert_ne!(plug, Some(victim), "клетка павшего обязана освободиться");
    assert!(
        plug.is_some_and(|id| w.unit(id).is_some()),
        "дыра в передней шеренге затыкается живым бойцом, а не остаётся пустой"
    );
}

/// §9.6. Повторный «стоп» подряд ничего не ломает: мир, получивший «стоп»
/// дважды, совпадает по юнитам и отрядам с миром, получившим его один раз и
/// простоявшим тик впустую. Сравниваются юниты и отряды, а не state-hash:
/// с кирпича N-K121 раскладка, как и в оригинале, тратит ГПСЧ (два броска на
/// бойца, `writemove.inc:112-114`), и на пути «стопа» это единственный след
/// (`docs/design/nk114-stop-order.md` §4.2).
#[test]
fn stop_is_idempotent() {
    let stop = |again: bool| {
        let (mut w, soldiers) = formed_squad(36);
        w.step(&[Command::Stop {
            units: soldiers.clone(),
        }]);
        if again {
            w.step(&[Command::Stop { units: soldiers }]);
        } else {
            w.step(&[]);
        }
        (w.units.clone(), w.squads.clone())
    };
    assert_eq!(
        stop(true),
        stop(false),
        "второй «стоп» обязан быть пустым действием"
    );
}

/// §9.7 и одиночки. Пустой список — молчаливый no-op (тело оригинала
/// выполняется и при пустом выделении, `player.script:561` закомментирована),
/// а юнит ВНЕ отряда по-прежнему получает `_unit_Stop` (`:570`).
#[test]
fn stop_handles_empty_selection_and_loners() {
    // Контроль — тот же мир, прошедший тик без команды вовсе.
    let mut w = World::new(3, Map::open(96, 96), scenario::m1_classes());
    let mut control = World::new(3, Map::open(96, 96), scenario::m1_classes());
    w.step(&[Command::Stop { units: Vec::new() }]);
    control.step(&[]);
    assert_eq!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&control),
        "пустой список ничего не меняет"
    );

    let loner = w.spawn(0, CLASS_PIKEMAN, Map::tile_center(30, 30));
    w.step(&[Command::Move {
        units: vec![loner],
        goal: Map::tile_center(60, 60),
        dir: V2::ZERO,
        attack: false,
    }]);
    assert!(!matches!(w.unit(loner).unwrap().order, Order::Idle));
    w.step(&[Command::Stop { units: vec![loner] }]);
    let u = w.unit(loner).unwrap();
    assert!(
        matches!(u.order, Order::Idle) && u.queue.is_empty() && u.chase.is_none(),
        "одиночка обязан остановиться"
    );
}

/// Кирпич N-K120, путь «загрузка сохранения».
///
/// Постановка кирпича ждала, что загрузка сейва разложит отряд так же, как
/// «стоп»: в таблице спеки (`docs/spec/stop-order.md` §4.1) строка «загрузка
/// сохранения» ссылается на `serial.script:352-353`. Проверка по файлу
/// оригинала эту строку НЕ подтверждает: пара
/// `_player_SetSquadPosition(..., bCenter = True, ..., mode =
/// gc_obj_order_move_mode_default, ...)` + `_player_StopSquad` стои́т внутри
/// `if (gSerialVersion<41) and (gScenario.bexists)`
/// (`data/scripts/lib/serial.script:340`) — это разовая ПОЧИНКА сейвов
/// формата старше 41 в цепочке таких же починок (`:221` `<9`, `:239` `<15`,
/// `:259` `<20`, `:269` `<26`, `:282` `<28`, `:285` `<31`, `:359` `<42`,
/// `:362` `<43`, `:487` `=73`, `:509` `<91`, `:520` `<92`). Формат, который
/// пишет сама игра, — 92
/// (`gDataVersion := 92`, `serial.script:27`; `gSerialVersion := gDataVersion`,
/// `:28` и `:534`), и до этой ветки он не доходит НИКОГДА: сетка строя
/// приезжает из файла как есть.
///
/// У нас старых форматов не бывает вовсе: [`sim::saveload::load`] отвергает
/// файл с чужой версией (`SaveError::Version`), поэтому переносить нечего.
/// Тест закрепляет поведение оригинала для ЖИВОГО формата: загрузка отряд НЕ
/// перекладывает — ни одна клетка не получает НОВОГО жильца, — тогда как
/// «стоп» на тех же позициях клетку павшего как раз перераздаёт (контраст в
/// конце теста, им же тест защищён от вырождения).
///
/// Чего этот тест НЕ утверждает: что клетка павшего обязана и дальше помнить
/// его. Так ведём себя МЫ, а не оригинал: там `TSquad.Remove`
/// (`data/scripts/lib/classes.script:1010-1026`) обнуляет клетку
/// (`arGrid[i, j] := 0`, `:1016-1019`) тем же вызовом, которым снимает
/// `TObj.squad` (`:1023`), и зовётся он в том числе на смерти
/// (`_unit_RemoveObjFromPlayerCounters`, `unit.script:3869` → `:3902` →
/// `:3916`). Владелец утвердил очистку при следующей пересборке сетки
/// (`cc10cb2`, `squad-slot-lazy-cleanup`).
#[test]
fn loading_a_save_keeps_the_grid_instead_of_relaying_the_squad() {
    let (mut w, soldiers) = formed_squad(36);
    // Та же заготовка, что у `stop_rebuilds_the_grid_and_plugs_the_hole`:
    // павший в передней шеренге — дыра, которую видно и в сетке, и в поведении.
    let victim = *soldiers
        .iter()
        .find(|id| w.squads[0].cell_of(**id).is_some_and(|(row, _)| row == 0))
        .expect("кто-то стоит в передней шеренге");
    let (row, col) = w.squads[0].cell_of(victim).unwrap();
    w.kill(victim);

    let bytes = sim::saveload::save(&w).expect("сейв обязан записаться");
    let back = sim::saveload::load(&bytes).expect("сейв обязан прочитаться");

    assert_eq!(
        sim::snapshot::state_hash(&back),
        sim::snapshot::state_hash(&w),
        "загрузка ничего не пересчитывает"
    );
    assert_eq!(
        back.squads[0].grid, w.squads[0].grid,
        "клетки строя приезжают из файла как есть (инвариант нашего формата)"
    );
    // Утверждение кирпича — только «раскладки не было»: ни одна клетка не
    // сменила жильца на другого. Пустая клетка такой проверке не мешает —
    // именно так её оставил бы оригинал (`classes.script:1016-1019`).
    for (cell, (now, was)) in back.squads[0]
        .grid
        .iter()
        .zip(w.squads[0].grid.iter())
        .enumerate()
    {
        assert!(
            now.is_none() || now == was,
            "клетка {cell} получила нового жильца — значит загрузка отряд разложила"
        );
    }
    let cell = back.squads[0].at(row, col);
    assert!(
        cell.is_none() || cell == Some(victim),
        "клетка павшего НЕ перераздана живому: раскладки на загрузке нет"
    );
    assert_eq!(
        back.squads[0].dir, w.squads[0].dir,
        "фронт отряда на загрузке не пересчитывается"
    );

    // Контраст: «стоп» на тех же позициях ту же клетку латает — значит
    // равенство выше не тождество «сетка и так не менялась бы».
    let mut stopped = w.clone();
    stopped.step(&[Command::Stop { units: soldiers }]);
    assert_ne!(
        stopped.squads[0].at(row, col),
        Some(victim),
        "«стоп» обязан переприсвоить клетку — иначе тест вырожден"
    );
}

// ---- N-K122: две дырки в доказательстве строя -------------------------------

/// N-K122 п.1. §9.2 с РАЗНОБОЕМ разворотов: среднее нетривиально, и порядок
/// операций `_squad_GetCentralPosAndDir` — сначала поделить на число членов
/// (`squad.script:626-629`), потом нормировать (`:630-634`) — виден в
/// округлении `Fx`. Каждый боец смотрит в свою сторону.
#[test]
fn stop_averages_mixed_facings_by_dividing_first() {
    let (mut w, soldiers) = formed_squad(36);
    let ids = members(&w);
    for (k, id) in ids.iter().enumerate() {
        // 38 разных углов в четверти круга NE — сумма заведомо не нулевая
        // и не коллинеарна ни одному из бойцов.
        let deg = Fx::from_num((k as i64 * 7) % 90);
        let dir = sim::rotate::rotate_y(Fx::ONE, deg);
        w.units[id.index as usize].facing = dir;
    }
    let facings: std::collections::BTreeSet<(i64, i64)> = ids
        .iter()
        .map(|id| {
            let f = w.unit(*id).unwrap().facing;
            (f.x.to_bits(), f.y.to_bits())
        })
        .collect();
    assert!(facings.len() >= 12, "развороты обязаны быть вразнобой");
    let expected = mean_facing(&w);
    // Альтернативный порядок — нормировать сумму, не деля: расходится с
    // ожидаемым в младших битах, и тест обязан выбрать сторону.
    let (mut sum, mut n) = (V2::ZERO, 0i32);
    for id in &ids {
        sum = sum + w.unit(*id).unwrap().facing;
        n += 1;
    }
    let alt = sum.norm();
    assert!(n == 38);

    w.step(&[Command::Stop { units: soldiers }]);
    assert_eq!(
        w.squads[0].dir, expected,
        "фронт = normalize(sum / count), squad.script:626-634"
    );
    if alt != expected {
        assert_ne!(
            w.squads[0].dir, alt,
            "порядок «нормировать, потом делить» — не наш"
        );
    }
}

/// N-K122 п.2. §9.5 ровно тем случаем, что назван в спеке: отряд, у которого
/// после «стопа» ПОМЕНЯЛИСЬ ФЛАНГИ (бойцы смотрят назад → фронт кругом →
/// `reflect`, `squad.script:335-337` → зеркало столбцов `:517-573`), по
/// приказу движения не перекрещивается: в каждой шеренге порядок бойцов
/// вдоль `hdir` по ЦЕЛЯМ совпадает с порядком по ТЕКУЩИМ позициям.
#[test]
fn stop_with_swapped_flanks_does_not_cross_the_ranks() {
    let (mut w, soldiers) = formed_squad(36);
    // Дать строю собраться на своих клетках.
    for _ in 0..400 {
        w.step(&[]);
    }
    let old = w.squads[0].dir;
    let back = V2::new(-old.x, -old.y);
    face_all(&mut w, back);
    w.step(&[Command::Stop {
        units: soldiers.clone(),
    }]);
    let dir = w.squads[0].dir;
    assert!(
        dir.x * old.x + dir.y * old.y < Fx::ZERO,
        "фронт развернулся кругом: {dir:?} против {old:?}"
    );
    // Приказ движения на 6 тайлов вперёд по НОВОМУ фронту.
    let center = {
        let ps = positions(&w);
        let n = Fx::from_num(ps.len() as i64);
        let s = ps.iter().fold(V2::ZERO, |a, p| a + *p);
        V2::new(s.x / n, s.y / n)
    };
    let goal = center + dir.scale(Fx::from_num(6));
    w.step(&[Command::Move {
        units: soldiers,
        goal,
        attack: false,
        dir,
    }]);
    let hdir = V2::new(dir.y, -dir.x);
    let def = w.squads[0].def();
    let (cols, rows) = (def.width(), def.height());
    let mut crossings = 0;
    for row in 0..rows {
        let mut line: Vec<(V2, V2)> = Vec::new();
        for col in 0..cols {
            let Some(id) = w.squads[0].at(row, col) else {
                continue;
            };
            let u = w.unit(id).unwrap();
            let Order::Move { goal, .. } = u.order else {
                panic!("боец без приказа движения: {:?}", u.order);
            };
            line.push((u.pos, goal));
        }
        for a in 0..line.len() {
            for b in (a + 1)..line.len() {
                let dp = line[a].0 - line[b].0;
                let dg = line[a].1 - line[b].1;
                let by_pos = dp.x * hdir.x + dp.y * hdir.y;
                let by_goal = dg.x * hdir.x + dg.y * hdir.y;
                if (by_pos > Fx::ZERO) != (by_goal > Fx::ZERO) {
                    crossings += 1;
                }
            }
        }
    }
    assert_eq!(crossings, 0, "бойцы одной шеренги не идут крест-накрест");
}

// ---- N-K121: разброс раскладки WriteMove ------------------------------------

/// Без смены фронта сетка уже задана. Каждая занятая клетка должна получить
/// именно свою пару бросков, пустая не расходует ГПСЧ (writemove.inc:79–83).
#[test]
fn write_move_assigns_two_draws_per_occupied_cell_in_reverse_grid_order() {
    let (mut w, soldiers) = formed_squad(36);
    let grid = w.squads[0].grid.clone();
    let dir = w.squads[0].dir;
    let def = w.squads[0].def();
    let (cols, rows) = (def.width(), def.height());
    let goal = Map::tile_center(60, 60);
    let pitch = sim::formation::pitch_px(sim::formation::px(sim::formation::RADIUS_DEFAULT_PX));
    let count = grid.iter().flatten().count();
    assert_eq!(count, 38); // 36 рядовых и два командира
    assert!(grid.contains(&None));

    // Готовим пары заранее, затем снимаем с конца при ПРЯМОМ обходе сетки.
    // Старшие 32 бита как дробь Q32.32 (projectile.rs, random_unit).
    let mut expected_rng = w.rng.clone();
    let mut draw = || Fx::from_bits((expected_rng.next_u64() >> 32) as i64);
    let mut pairs: Vec<_> = (0..count).map(|_| (draw(), draw())).collect();
    w.step(&[Command::Move {
        units: soldiers,
        goal,
        attack: false,
        dir,
    }]);
    assert_eq!(w.squads[0].grid, grid);
    assert_eq!(w.rng, expected_rng, "по два броска на занятую клетку");

    for (index, occupant) in grid.into_iter().enumerate() {
        let Some(id) = occupant else { continue };
        let cell = (index as u32 / cols, index as u32 % cols);
        let unit = w.unit(id).unwrap();
        let Order::Move { goal: actual, .. } = unit.order else {
            panic!("нет приказа движения в клетке {cell:?}");
        };
        // Сначала длина со знаком, затем угол (writemove.inc:100–101,112–116).
        let (distance, angle) = pairs.pop().unwrap();
        let radius = w.classes[unit.class as usize].radius;
        let dx = (Fx::ONE / 2 - distance) * (radius * 11 / 10);
        let deg = angle * 360;
        let offset = V2::new(
            dx * sim::rotate::cos_deg(deg),
            -(dx * sim::rotate::sin_deg(deg)),
        );
        let slot = sim::formation::slot(goal, dir, pitch, cols, rows, cell, false);
        assert_eq!(actual, slot + offset, "клетка {cell:?}");
    }
}

/// Цель каждого бойца отстоит от центра клетки не дальше `0.55·unitradius`
/// (`dispradius := unitradius·1.1`, `dispx := (0.5 − random)·dispradius`,
/// `writemove.inc:101, 112-116`), и разброс есть, а не «ровно центр».
/// Детерминизм: два одинаковых мира дают побитово одинаковую раскладку.
#[test]
fn write_move_disperses_every_soldier_within_half_the_radius() {
    let build = || {
        let (mut w, soldiers) = formed_squad(36);
        for _ in 0..400 {
            w.step(&[]);
        }
        let dir = w.squads[0].dir;
        let goal = Map::tile_center(60, 60);
        w.step(&[Command::Move {
            units: soldiers,
            goal,
            attack: false,
            dir,
        }]);
        (w, goal, dir)
    };
    let (w, goal, dir) = build();
    let (w2, ..) = build();
    assert_eq!(
        sim::snapshot::state_hash(&w),
        sim::snapshot::state_hash(&w2),
        "разброс детерминирован: те же броски в том же порядке"
    );

    let radius = sim::formation::px(sim::formation::RADIUS_DEFAULT_PX);
    let pitch = sim::formation::pitch_px(radius);
    let def = w.squads[0].def();
    let (cols, rows) = (def.width(), def.height());
    let limit = radius * 55 / 100;
    let (mut off_center, mut total) = (0, 0);
    for row in 0..rows {
        for col in 0..cols {
            let Some(id) = w.squads[0].at(row, col) else {
                continue;
            };
            let Order::Move { goal: g, .. } = w.unit(id).unwrap().order else {
                panic!("нет приказа движения");
            };
            let exact = sim::formation::slot(goal, dir, pitch, cols, rows, (row, col), false);
            let d = (g - exact).len();
            assert!(d <= limit, "разброс {d} больше 0.55·radius = {limit}");
            total += 1;
            if d > Fx::ZERO {
                off_center += 1;
            }
        }
    }
    assert!(total >= 36);
    assert!(
        off_center * 4 >= total * 3,
        "разброс есть у большинства: {off_center}/{total}"
    );
}
