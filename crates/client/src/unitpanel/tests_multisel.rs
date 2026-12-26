//! Тесты МНОЖЕСТВЕННОГО выделения зданий в панели: представитель левого блока,
//! счётчик типа, ветка `bmorethenonetype` и кнопки ворот.
//!
//! Источник — `showunitcontrol.inc`: `:364, 476-483, 551-559` (кто становится
//! представителем), `:379, 718` (счётчик `gSelection[cid][id].count`),
//! `:388-389, 644-651` (`bmorethenonetype` гасит сетку и включает список
//! типов), `:1710-1718` (кнопки `unit|opengate` / `unit|closegate`).

use super::tests_upgrades::def;
use super::*;

use client::logic::BuildingView;
use sim::building::{BuildingClass, Footprint};
use sim::Map;

fn bview(id: BuildingId, class: u16) -> BuildingView {
    BuildingView {
        inside: Vec::new(),
        absorb_free: false,
        id,
        alive: true,
        owner: 0,
        class,
        x: 0.0,
        y: 0.0,
        min_x: 0.0,
        min_y: 0.0,
        max_x: 1.0,
        max_y: 1.0,
        hp: 100,
        maxhp: 100,
        built: true,
        progress: 1.0,
        variation: 0,
        rally: (0.0, 0.0),
        rally_set: false,
        can_rally: false,
        is_wall: false,
        gate_pick_box: None,
        pick_box: None,
    }
}

/// Стенд: две казармы `ausaca` и одна `ausbla` того же игрока.
fn stand() -> (sim::World, Game, Vec<BuildingId>) {
    let aca = BuildingClass::simple("ausaca", 1000, Footprint::rect(3, 3));
    let bla = BuildingClass::simple("ausbla", 1000, Footprint::rect(3, 3));
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(vec![aca, bla])
        .with_upgrades(vec![def(0, "ausaca.1", 1, 0, 0)]);
    w.set_nation(0, 0);
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    let ids = vec![
        w.place_building(0, 0, Map::tile_center(10, 10)).expect("1"),
        w.place_building(0, 0, Map::tile_center(20, 10)).expect("2"),
        w.place_building(0, 1, Map::tile_center(30, 10)).expect("3"),
    ];
    let mut game = Game::new();
    game.side = Some(0);
    game.buildings = vec![bview(ids[0], 0), bview(ids[1], 0), bview(ids[2], 1)];
    (w, game, ids)
}

/// `gSelection[cid][id].count` (`:379`) — типы и их количества в порядке
/// набора; мёртвые и переиспользованные слоты в счёт не идут.
#[test]
fn building_types_count_by_country_and_class_in_pick_order() {
    let (mut w, _, ids) = stand();
    let got = building_types(&ids, &w);
    assert_eq!(
        got.iter().map(|(c, n, _)| (*c, *n)).collect::<Vec<_>>(),
        vec![((0, 0), 2), ((0, 1), 1)],
        "две академии и одна другая постройка: {got:?}"
    );
    // Снесённое здание выпадает из счёта.
    w.buildings[1].alive = false;
    let got = building_types(&ids, &w);
    assert_eq!(
        got.iter().map(|(c, n, _)| (*c, *n)).collect::<Vec<_>>(),
        vec![((0, 0), 1), ((0, 1), 1)]
    );
}

/// Представитель: ПЕРВЫМ приоритетом — ПОСЛЕДНИЙ в списке достроенный и не
/// занятый апгрейдом (`freeGoHnd`, `showunitcontrol.inc:476`, обход с конца
/// `:364`). ВТОРЫМ — ПЕРВЫЙ ЖИВОЙ в порядке списка (`:245-257`), а не
/// `freeGoHndTemp`/`freeGoHndAny`: ветка `:556-559` закрыта сторожем
/// `:554 if (goHnd=0)`, а `goHnd` к этой строке уже заполнен обходом `:245-257`.
#[test]
fn building_rep_is_the_last_free_one_then_the_first_alive() {
    let (mut w, _game, ids) = stand();
    // Две академии: представитель — ПОСЛЕДНЯЯ в списке.
    let both = [ids[0], ids[1]];
    assert_eq!(
        building_rep(&w, &both),
        Some(ids[1]),
        "без помех берётся последняя в списке"
    );
    // Последняя занята апгрейдом — представителем становится предыдущая.
    let upg = sim::upgrade::def_index(&w.upgrade_defs, 0, "ausaca.1").expect("апгрейд есть");
    w.step(&[sim::Command::Upgrade {
        buildings: vec![ids[1]],
        upgrade: upg,
    }]);
    assert!(
        w.building(ids[1]).is_some_and(|b| b.upgrade.is_some()),
        "апгрейд встал именно в последнюю постройку"
    );
    assert_eq!(
        building_rep(&w, &both),
        Some(ids[0]),
        "занятая апгрейдом уступает место следующей достроенной"
    );
    // Одни НЕДОСТРОИ — свободного (достроенного) нет вовсе, и берётся ПЕРВЫЙ
    // В СПИСКЕ, а не последний: сторож `:554` не пускает в ветку
    // `freeGoHndTemp`, потому что `goHnd` уже заполнен обходом `:245-257`.
    let f1 = w
        .place_foundation(0, 0, Map::tile_center(40, 10))
        .expect("фундамент 1");
    let f2 = w
        .place_foundation(0, 0, Map::tile_center(50, 10))
        .expect("фундамент 2");
    assert!(w.building(f1).is_some_and(|b| !b.built), "это недострой");
    assert_eq!(
        building_rep(&w, &[f1, f2]),
        Some(f1),
        "из одних недостроев — ПЕРВЫЙ в списке"
    );
    assert_eq!(
        building_rep(&w, &[f2, f1]),
        Some(f2),
        "решает порядок СПИСКА, а не номер слота"
    );
    // Достроенное в том же наборе всё равно перебивает недострои.
    assert_eq!(building_rep(&w, &[f1, ids[0], f2]), Some(ids[0]));
    // Пустой список — представителя нет.
    assert_eq!(building_rep(&w, &[]), None);
}

/// `bmorethenonetype` (`:388-389`): типов больше одного — панель показывает
/// СПИСОК ТИПОВ (`bshowunitslist`, `:644`), а портрет, параметры, сетка найма
/// и апгрейдов выключаются (`:645-651`).
#[test]
fn more_than_one_building_type_switches_the_panel_to_a_type_list() {
    let (w, _, ids) = stand();
    let atlas = HudAtlasRes::default();
    let types = building_types(&ids, &w);
    let model = type_list_model(&w, &types, &atlas, SlotAction::SelectBuildingType, 6, 0);
    assert!(model.left.is_none(), "левый блок свёрнут");
    assert_eq!(model.slots.len(), 2, "по клетке на тип: {:?}", model.slots);
    assert_eq!(
        model.slots[0].action,
        SlotAction::SelectBuildingType((0, 0))
    );
    assert_eq!(model.slots[0].count, 2, "две академии в одной клетке");
    assert_eq!(
        model.slots[1].action,
        SlotAction::SelectBuildingType((0, 1))
    );
    assert_eq!(model.slots[1].count, 1);
    assert_eq!((model.slots[1].gx, model.slots[1].gy), (1, 0));
    // Порядок клеток — КАТАЛОЖНЫЙ (`:978-985` идёт по справочнику), а не
    // порядок набора: перевёрнутое выделение даёт ту же раскладку.
    let mut back = ids.clone();
    back.reverse();
    let reversed = type_list_model(
        &w,
        &building_types(&back, &w),
        &atlas,
        SlotAction::SelectBuildingType,
        6,
        0,
    );
    assert_eq!(
        reversed.slots.iter().map(|s| s.action).collect::<Vec<_>>(),
        model.slots.iter().map(|s| s.action).collect::<Vec<_>>(),
        "порядок клеток не зависит от порядка кликов"
    );
}

/// Кнопки ворот (`:1712-1718`): две клетки в ряду 0, галка
/// `icons.control.frame.active.3` — у той, что описывает ТЕКУЩЕЕ состояние.
/// У не-ворот кнопок нет вовсе (`bgateexists`, `:495`).
#[test]
fn gate_buttons_show_the_current_state() {
    let mut gate = BuildingClass::simple("eurswa_gate", 1000, Footprint::rect(2, 2));
    gate.bgate = true;
    let house = BuildingClass::simple("aushou", 1000, Footprint::rect(2, 2));
    let mut w =
        sim::World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![gate, house]);
    w.set_nation(0, 0);
    let g = w
        .place_building(0, 0, Map::tile_center(10, 10))
        .expect("ворота");
    let h = w
        .place_building(0, 1, Map::tile_center(20, 10))
        .expect("дом");
    let atlas = HudAtlasRes::default();
    let got = gate_slots(&w, g, &atlas);
    assert_eq!(got.len(), 2, "две кнопки: {got:?}");
    assert_eq!(got[0].action, SlotAction::Gate(true));
    assert_eq!((got[0].gx, got[0].gy), (0, 0));
    assert_eq!(got[1].action, SlotAction::Gate(false));
    assert_eq!((got[1].gx, got[1].gy), (1, 0));
    // Ворота закрыты: галка у «закрыть».
    assert!(!got[0].picked, "«открыть» не отмечена у закрытых ворот");
    assert!(got[1].picked);
    sim::building_combat::set_gate(&mut w, g, true);
    let got = gate_slots(&w, g, &atlas);
    assert!(got[0].picked, "открытые ворота отмечают «открыть»");
    assert!(!got[1].picked);
    // У обычного здания кнопок ворот нет.
    assert!(gate_slots(&w, h, &atlas).is_empty());
}

/// `cMaxControlBtnCount = Min((GetViewerWidth-270-220-2) div (cIconSize+cIconMarginX), 35)`
/// (`showunitcontrol.inc:53`; `cIconSize = 46` — `:49`, `cIconMarginX = 0` —
/// `:51`). `GetViewerWidth` — ширина области вывода, ею же растягивается
/// корень HUD (`doinitialize.inc:34`).
#[test]
fn control_columns_are_counted_from_the_window_width() {
    // (1920−492) div 46 = 1428 div 46 = 31 (остаток 2).
    assert_eq!(max_control_btn_count(1920.0), 31);
    // (1280−492) div 46 = 788 div 46 = 17 (остаток 6).
    assert_eq!(max_control_btn_count(1280.0), 17);
    // (1024−492) div 46 = 532 div 46 = 11 (остаток 26).
    assert_eq!(max_control_btn_count(1024.0), 11);
    // Шаг столбца ровно 46 px, и добирается он полностью.
    assert_eq!(max_control_btn_count(492.0 + 46.0 * 7.0), 7);
    assert_eq!(max_control_btn_count(492.0 + 46.0 * 7.0 - 1.0), 6);
    // Потолок `Min(…, 35)`: с 492 + 46·35 = 2102 px ширина столбцов не добавляет.
    assert_eq!(max_control_btn_count(2102.0), 35);
    assert_eq!(max_control_btn_count(3840.0), 35);
    // Ниже 538 px оригинал даёт 0 и меньше и вырождается; у нас пол — 1.
    assert_eq!(max_control_btn_count(538.0), 1);
    assert_eq!(max_control_btn_count(537.0), 1);
    assert_eq!(max_control_btn_count(0.0), 1);
}

/// Перенос списка типов: `x = ind mod cMaxControlBtnCount`,
/// `y = ind div cMaxControlBtnCount`, и клетка со строкой `y > 1` не
/// рисуется вовсе (`showunitcontrol.inc:948-951`, `:982-985`).
#[test]
fn type_list_wraps_by_control_columns_and_keeps_two_rows() {
    let (w, ..) = stand();
    let atlas = HudAtlasRes::default();
    let types = |n: u16| (0..n).map(|c| (c, 1i64, ())).collect::<Vec<_>>();
    let list = |n: u16, cols: usize| {
        type_list_model(&w, &types(n), &atlas, SlotAction::SelectType, cols, 0)
    };

    // 1920 → 31 столбец: 31 тип встаёт в ОДИН ряд.
    let cols = max_control_btn_count(1920.0);
    let one = list(31, cols);
    assert_eq!(one.slots.len(), 31);
    assert!(one.slots.iter().all(|s| s.gy == 0), "второго ряда нет");
    assert_eq!(one.slots[30].gx, 30);
    assert_eq!(one.columns, 31);
    // Ширина правого блока — `(controlBtnMaxX+1)*46 + 11` (`:1997`).
    assert_eq!(one.control_width(), 31.0 * 46.0 + 11.0);

    // На один больше — перенос: клетка 31 начинает второй ряд.
    let two = list(32, cols);
    assert_eq!(two.slots.len(), 32);
    assert_eq!((two.slots[31].gx, two.slots[31].gy), (0, 1));
    assert_eq!(two.columns, 31, "ширина панели от переноса не растёт");

    // Два ряда — потолок: 62 типа влезают, 63-й пропадает (`y > 1`).
    assert_eq!(list(62, cols).slots.len(), 62);
    let over = list(63, cols);
    assert_eq!(over.slots.len(), 62, "лишний тип не рисуется");
    assert!(over.slots.iter().all(|s| s.gy <= 1));

    // 1280 → 17 столбцов: те же 32 типа ложатся 17 + 15.
    let narrow = list(32, max_control_btn_count(1280.0));
    assert_eq!(narrow.columns, 17);
    assert_eq!((narrow.slots[16].gx, narrow.slots[16].gy), (16, 0));
    assert_eq!((narrow.slots[17].gx, narrow.slots[17].gy), (0, 1));
    assert_eq!(narrow.slots.len(), 32);

    // Узкое окно (пол 1): один столбец, два ряда — два типа и обрыв.
    let tiny = list(5, max_control_btn_count(500.0));
    assert_eq!(tiny.columns, 1);
    assert_eq!(tiny.slots.len(), 2);
    assert_eq!((tiny.slots[1].gx, tiny.slots[1].gy), (0, 1));
}

#[test]
fn captured_building_has_no_panel_data_after_snapshot_prune() {
    let (mut w, mut game, ids) = stand();
    let id = ids[0];
    let mut sel = SelRes::default();
    sel.buildings.push(id);
    let render_model = |w: &sim::World, game: &Game, sel: &SelRes| {
        build_model(
            w,
            game,
            sel,
            &mut PanelRes::default(),
            &HudAtlasRes::default(),
            1920.0,
            false,
            false,
            &crate::resbar::IdleRes::default(),
        )
    };
    assert!(!render_model(&w, &game, &sel).is_empty());
    w.buildings[id.index as usize].owner = 1;
    game.buildings = client::logic::view_buildings(&w);
    let mut app = App::new();
    app.insert_resource(game)
        .insert_resource(sel)
        .add_systems(Update, crate::input::prune_selection);
    app.update();
    let game = app.world().resource::<Game>();
    let sel = app.world().resource::<SelRes>();
    assert!(sel.has_building(id));
    assert!(render_model(&w, game, sel).is_empty());
}
