//! Модификаторы количества найма и знак бесконечности на клетке.
//!
//! Источники оригинала:
//!
//! * `gui\menu.inc\eventunitcontrol.inc:517-529` — таблица «модификатор →
//!   `amount`» перед вызовом `_unit_ProduceUnit`;
//! * `scripts\dmscript.global:660` — `gc_obj_order_produce_infinite = -1`;
//! * `scripts\lib\unit.script:10362-10366` — отрицательный `amount` = приказ
//!   БЕСКОНЕЧНЫЙ, а его модуль — в скольких зданиях его поставить;
//! * `gui\menu.inc\showunitcontrol.inc:1336-1352` — знак `sign.infinity`
//!   вместо числа, а число справа — только со второго здания.

use super::*;

/// Таблица оригинала, закреплённая числами (`eventunitcontrol.inc:517-529`).
/// Порядок проверок важен: Ctrl+Alt старше Ctrl+Shift, тот старше Shift.
#[test]
fn produce_amount_table() {
    // (ctrl, shift, alt) → amount при выключенной опции профиля.
    let rows: [(bool, bool, bool, i32); 8] = [
        (false, false, false, 1), // просто клик — одна единица
        (true, false, true, 100), // Ctrl+Alt — сотня
        (true, true, true, 100),  // Alt перебивает Shift при Ctrl
        (true, true, false, -5),  // Ctrl+Shift — бесконечный в пяти зданиях
        (false, true, false, 5),  // Shift — пятеро
        (true, false, false, -1), // Ctrl — бесконечный найм
        (false, false, true, 1),  // Alt сам по себе ничего не значит
        (false, true, true, 5),   // Alt без Ctrl тоже не в счёт
    ];
    for (ctrl, shift, alt, want) in rows {
        assert_eq!(
            systems::produce_amount(ctrl, shift, alt, false),
            want,
            "ctrl={ctrl} shift={shift} alt={alt}"
        );
    }
}

/// `binfiniteonleftclick` инвертирует ПОСЛЕДНЮЮ строку таблицы
/// (`GetGUIShiftStateCtrl <> gProfile.binfiniteonleftclick`, `:527`):
/// простой клик становится бесконечным, а Ctrl — одиночным. Остальные строки
/// опция не трогает — они проверяются раньше.
#[test]
fn produce_amount_option_inverts_ctrl() {
    assert_eq!(systems::produce_amount(false, false, false, true), -1);
    assert_eq!(systems::produce_amount(true, false, false, true), 1);
    // Старшие модификаторы от опции не зависят.
    assert_eq!(systems::produce_amount(true, false, true, true), 100);
    assert_eq!(systems::produce_amount(true, true, false, true), -5);
    assert_eq!(systems::produce_amount(false, true, false, true), 5);
}

/// Отрицательное число — это НЕ «минус пять единиц»: ядро читает его как
/// бесконечный приказ в `|amount|` зданий (`unit.script:10362-10366`,
/// `sim::production::INFINITE`).
#[test]
fn infinite_amount_matches_core_constant() {
    assert_eq!(sim::production::INFINITE, -1);
    assert_eq!(
        systems::produce_amount(true, true, false, false),
        sim::production::INFINITE * 5
    );
}

/// Бесконечный найм подписан ЗНАКОМ, а не текстом: счётчик клетки при одном
/// бесконечном приказе ПУСТ (`:1349-1350` гасит `_t_p`, `:1346` гасит `_t_i`),
/// а видимость знака решает [`OverlayKind::Infinity`] (`:1339`).
#[test]
fn infinite_shows_sign_not_text() {
    // одно здание с бесконечным приказом: оба текста пусты
    assert_eq!(systems::slot_count_text(0, 0, 1, false), "");
    assert_eq!(systems::slot_count_text(0, 0, 1, true), "");
    // текстового «∞» в счётчике нет ни при каком состоянии
    for infinite in 0..4 {
        for queued in 0..4 {
            assert!(!systems::slot_count_text(0, queued, infinite, false).contains('∞'));
            assert!(!systems::slot_count_text(0, queued, infinite, true).contains('∞'));
        }
    }
}

/// Число справа — количество ЗДАНИЙ с бесконечным приказом, и оно
/// появляется только со второго (`:1346-1347`). Обычный счёт очереди при этом
/// молчит целиком (`arrProduceInfinite[i]=0` в условии `:1349`).
#[test]
fn infinite_count_from_second_building() {
    assert_eq!(systems::slot_count_text(0, 0, 2, true), "2");
    assert_eq!(systems::slot_count_text(0, 7, 3, true), "3");
    // конечная очередь у клетки с бесконечным приказом не показывается
    assert_eq!(systems::slot_count_text(0, 7, 3, false), "");
}

#[test]
fn selected_producer_draws_queue_on_first_frame() {
    let mut world = bevy::ecs::world::World::new();
    let root = world.spawn(Node::default()).id();
    let mut atlas = HudAtlasRes::default();
    let mut images = Assets::<Image>::default();
    let font = TextFont::default();
    for (queue, count, width) in [
        ((Some(0.5), 0, 2), "2", 20.0),
        ((Some(0.001), 0, 1), "", 0.0),
        ((Some(0.75), 3, 0), "", 30.0),
        ((None, 0, 0), "", 0.0),
    ] {
        let model = PanelModel {
            columns: 1,
            slots: vec![Slot {
                gx: 0,
                gy: 0,
                icon: None,
                action: SlotAction::Produce(0),
                blend: 1.0,
                dim: 1.0,
                level: 0,
                picked: false,
                queue,
                count: 0,
                number: 0,
                enabled: true,
            }],
            ..default()
        };
        rebuild(
            &mut world.commands(),
            root,
            &model,
            &mut atlas,
            &mut images,
            &font,
            &font,
            &font,
            None,
        );
        world.flush();
        let mut overlays = world.query::<(&SlotOverlay, &Visibility, &Node)>();
        let (_, visibility, sign) = overlays
            .iter(&world)
            .find(|(o, _, _)| o.kind == OverlayKind::Infinity)
            .unwrap();
        assert_eq!(*visibility, visible(queue.2 > 0));
        assert_eq!((sign.left, sign.top), (Val::Px(1.0), Val::Px(2.0)));
        assert_eq!((sign.width, sign.height), (Val::Px(20.0), Val::Px(10.0)));
        let mut counters = world.query::<(&SlotCount, &Node, &Children)>();
        let (_, node, children) = counters.iter(&world).find(|(c, _, _)| c.infinite).unwrap();
        assert_eq!(node.justify_content, JustifyContent::FlexEnd);
        assert_eq!(node.padding.right, Val::Px(3.0));
        assert_eq!(node.top, Val::Px(-1.0));
        assert_eq!(world.get::<Text>(children[0]).unwrap().0, count);
        assert_eq!(
            world.get::<TextShadow>(children[0]).unwrap().offset,
            Vec2::ONE
        );
        let (_, frame, _) = overlays
            .iter(&world)
            .find(|(o, _, _)| o.kind == OverlayKind::Progress)
            .unwrap();
        assert_eq!(*frame, visible(queue.0.is_some()));
        let (meter, visibility, image) = world
            .query_filtered::<(&Node, &Visibility, &ImageNode), With<SlotMeter>>()
            .single(&world)
            .unwrap();
        assert_eq!(meter.width, Val::Px(width));
        assert_eq!(*visibility, visible(width > 0.0));
        assert_ne!(image.color, Color::NONE);
    }
}

/// Без бесконечного приказа счётчик работает как раньше: сумма `amount` по
/// приказам класса (`:1348-1350`), а счётчик выделенных этого типа (ветка
/// списка типов, `:718`) старше очереди.
#[test]
fn finite_queue_and_selected_count() {
    assert_eq!(systems::slot_count_text(0, 4, 0, false), "4");
    assert_eq!(systems::slot_count_text(0, 0, 0, false), "");
    assert_eq!(systems::slot_count_text(12, 4, 0, false), "12");
    // коробка знака при этом пуста всегда
    assert_eq!(systems::slot_count_text(12, 4, 0, true), "");
}

/// `showunitcontrol.inc:421-426`: при обходе выделения с конца больший
/// прогресс заменяет накопленный, а равный или меньший добавляет 0.001.
#[test]
fn selected_buildings_queue_progress() {
    use sim::building::{BuildingClass, Footprint};
    use sim::production::ProduceOrder;

    let mut center = BuildingClass::simple("algcen", 1000, Footprint::rect(3, 3));
    center.produces = vec![sim::production::ProduceEntry::new(0, 0, 0)];
    let mut classes = sim::scenario::m1_classes();
    classes[0].build_ticks = 100;
    let mut w =
        sim::World::new(1, sim::Map::open(64, 64), classes).with_building_classes(vec![center]);
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    let a = w
        .place_building(0, 0, sim::Map::tile_center(10, 10))
        .unwrap();
    let b = w
        .place_building(0, 0, sim::Map::tile_center(20, 10))
        .unwrap();
    let selected = [a, b];
    let atlas = HudAtlasRes::default();

    for (a_progress, b_progress, expected) in [
        (50, 50, 0.5 + 0.001),
        (25, 75, 0.75 + 0.001),
        (75, 25, 0.75),
    ] {
        for (id, progress) in [(a, a_progress), (b, b_progress)] {
            w.buildings[id.index as usize].orders = vec![ProduceOrder {
                class: 0,
                amount: 1,
                restype: 0,
                progress,
            }];
        }
        let representative = building_rep(&w, &selected).unwrap();
        let slot = &building_slots(&w, 0, representative, &selected, &atlas, None, 6)[0];
        assert_eq!(
            slot.queue.0,
            Some(expected),
            "a={a_progress}, b={b_progress}"
        );
    }
}

#[test]
fn infinite_recruitment_clicks_fill_selected_centers_one_at_a_time() {
    use sim::building::{BuildingClass, Footprint};
    let mut center = BuildingClass::simple("algcen", 1000, Footprint::rect(3, 3));
    center.farm = 150;
    center.produces = vec![sim::production::ProduceEntry::new(0, 0, 0)];
    let mut w = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes())
        .with_building_classes(vec![center]);
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    let a = w
        .place_building(0, 0, sim::Map::tile_center(10, 10))
        .unwrap();
    let b = w
        .place_building(0, 0, sim::Map::tile_center(20, 10))
        .unwrap();
    let atlas = HudAtlasRes::default();
    let click = |w: &mut sim::World, buildings: &[BuildingId]| {
        w.step(&[sim::Command::Produce {
            buildings: buildings.to_vec(),
            class: 0,
            amount: produce_amount(false, false, false, true),
        }]);
    };
    let infinite = |w: &sim::World, selected: &[BuildingId]| {
        let representative = building_rep(w, selected).unwrap();
        building_slots(w, 0, representative, selected, &atlas, None, 6)[0]
            .queue
            .2
    };
    let both = [a, b];
    // Food below the reserve leaves an accepted infinite order displayed even
    // while its progress is paused (doprogressorders.inc:199-200).
    w.set_resources(0, [499, 100_000, 100_000, 100_000, 100_000, 100_000]);
    click(&mut w, &both);
    for _ in 0..10 {
        w.step(&[]);
    }
    let representative = building_rep(&w, &both).unwrap();
    let slot = &building_slots(&w, 0, representative, &both, &atlas, None, 6)[0];
    assert_eq!(w.building(a).unwrap().orders[0].progress, 0);
    assert_eq!(slot.queue.0, Some(0.001));
    assert_eq!(infinite(&w, &both), 1);
    assert_eq!(slot_count_text(0, 0, infinite(&w, &both), true), "");
    assert_eq!(slot_count_text(0, 0, infinite(&w, &[a]), true), "");
    assert_eq!(infinite(&w, &[a]), 1);
    assert_eq!(infinite(&w, &[b]), 0);
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    click(&mut w, &[a]);
    assert!(w.building(a).unwrap().orders[0].progress > 0);
    assert_eq!(infinite(&w, &[a]), 1);
    click(&mut w, &both);
    assert_eq!(infinite(&w, &both), 2);
    assert_eq!(infinite(&w, &[a]), 1);
    assert_eq!(infinite(&w, &[b]), 1);
    click(&mut w, &both);
    assert_eq!(infinite(&w, &both), 2);
    assert_eq!(slot_count_text(0, 0, infinite(&w, &both), true), "2");
    for remaining in [1, 0] {
        w.step(&[sim::Command::CancelProduce {
            buildings: both.to_vec(),
            class: 0,
            amount: produce_amount(false, false, false, true),
        }]);
        assert_eq!(infinite(&w, &both), remaining);
    }
    for option in [true, false] {
        w.step(&[sim::Command::Produce {
            buildings: both.to_vec(),
            class: 0,
            amount: produce_amount(true, true, false, option),
        }]);
        assert_eq!(infinite(&w, &both), 2);
        w.step(&[sim::Command::CancelProduce {
            buildings: both.to_vec(),
            class: 0,
            amount: produce_amount(true, true, false, option),
        }]);
        assert_eq!(infinite(&w, &both), 0);
    }
}

#[test]
fn infinite_counter_updates_in_place_and_keeps_sign_on_left() {
    use sim::building::{BuildingClass, Footprint};
    use sim::production::{ProduceEntry, ProduceOrder, INFINITE};
    let mut center = BuildingClass::simple("algcen", 1000, Footprint::rect(3, 3));
    center.produces = vec![ProduceEntry::new(0, 0, 0), ProduceEntry::new(1, 1, 0)];
    let mut w = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes())
        .with_building_classes(vec![center]);
    w.set_resources(0, [100_000; sim::class::NUM_RESOURCES]);
    let ids = std::array::from_fn::<_, 10, _>(|i| {
        let x = 5 + i as i32 * 6;
        w.place_building(0, 0, sim::Map::tile_center(x, 10))
            .unwrap()
    });
    let order = |class, amount| ProduceOrder {
        class,
        amount,
        restype: 0,
        progress: 0,
    };
    let mut app = super::tests_upgrades::panel_app(&w, HudAtlasRes::default());
    let game_dir = importer::find_game_dir(None).ok();
    crate::bitfont::insert_fonts(&mut app, game_dir.as_deref());
    app.add_systems(Update, crate::bitfont::rebuild.after(systems::update));
    let mut counter = None;
    for (n, right, left) in [
        (1, "", ""),
        (2, "2", ""),
        (3, "3", ""),
        (10, "10", ""),
        (1, "", ""),
        (0, "", "7"),
    ] {
        for (i, id) in ids.iter().enumerate() {
            let orders = &mut w.buildings[id.index as usize].orders;
            orders.clear();
            if i == 1 {
                orders.push(order(1, 3));
            }
            if i < n {
                orders.push(order(0, INFINITE));
            } else if i == 2 {
                orders.push(order(0, 7));
            }
        }
        let cell =
            super::tests_upgrades::panel_frame(&mut app, &w, &ids, SlotAction::Produce(0)).unwrap();
        let world = app.world_mut();
        let (_, sign, node) = world
            .query::<(&SlotOverlay, &Visibility, &Node)>()
            .iter(world)
            .find(|(o, ..)| o.index == cell.index && o.kind == OverlayKind::Infinity)
            .unwrap();
        assert_eq!(*sign, visible(n > 0));
        assert_eq!((node.left, node.top), (Val::Px(1.0), Val::Px(2.0)));
        let mut counts = world.query::<(Entity, &SlotCount, &Node, Option<&BitText>)>();
        for (entity, count, node, bit) in counts
            .iter(world)
            .filter(|(_, c, ..)| c.index == cell.index)
        {
            if count.infinite {
                assert_eq!(*counter.get_or_insert(entity), entity);
                if let Some(bit) = bit {
                    assert_eq!(bit.font, "sans14");
                    assert_eq!(bit.text, right);
                    assert_eq!(bit.shadow, Some(Vec2::ONE));
                    assert_eq!(node.top, Val::Px(-4.0));
                    let width = world.resource::<BitFonts>().text_width("sans14", right);
                    assert_eq!(node.left, Val::Px(44.0 - width));
                    assert_eq!(node.width, Val::Px(width));
                    let glyphs = world.get::<Children>(entity).map_or(0, |c| c.len());
                    assert_eq!(glyphs, 2 * right.len());
                    continue;
                }
            }
            let children = world.get::<Children>(entity).unwrap();
            let text = &world.get::<Text>(children[0]).unwrap().0;
            assert_eq!(text, if count.infinite { right } else { left });
        }
    }
}
