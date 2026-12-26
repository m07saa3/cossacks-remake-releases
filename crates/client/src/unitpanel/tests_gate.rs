//! Тесты гейта клика по клетке постройки: доступность против цены, отмена
//! режима постановки и соответствие видов оружия номерам оригинала.

use super::*;
use sim::building::{BuildingClass, Footprint};
use sim::Map;

/// Стенд гейта: ратуша бесплатна и доступна, казарме нужна кузница (её
/// никто не строил), рынок доступен, но стоит дороже запаса, дипцентр
/// заперт `unitlock = 1` (country.script:3123).
fn gate_stand() -> sim::World {
    let cen = BuildingClass::simple("eurcen", 1000, Footprint::rect(3, 3));
    let mut bar = BuildingClass::simple("eurbar", 1000, Footprint::rect(3, 3));
    bar.requirements = vec![sim::access::Requirement::building(3)];
    let mut mar = BuildingClass::simple("eurmar", 1000, Footprint::rect(3, 3));
    mar.price = [1_000, 0, 0, 0, 0, 0];
    let bla = BuildingClass::simple("eurbla", 1000, Footprint::rect(3, 3));
    let mut dip = BuildingClass::simple("eurdip", 1000, Footprint::rect(3, 3));
    dip.unit_lock = 1;
    dip.usage = USAGE_DIPCENTER;
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(vec![cen, bar, mar, bla, dip]);
    w.set_nation(0, 0);
    w.set_resources(0, [100; sim::class::NUM_RESOURCES]);
    w
}
/// Классы стенда: доступный, недоступный по требованию, не по деньгам,
/// запираемый счётчиком.
const CEN: u16 = 0;
const BAR: u16 = 1;
const MAR: u16 = 2;
const BLA: u16 = 3;
const DIP: u16 = 4;

/// Панель с уже висящим призраком класса `class`.
fn holding(class: u16) -> PanelRes {
    PanelRes {
        placing: Some(class),
        ..Default::default()
    }
}

/// Гейт — это ровно две проверки оригинала и в том же порядке
/// (`eventunitcontrol.inc:477`, затем `:483`).
#[test]
fn pick_gate_splits_access_and_cost() {
    let w = gate_stand();
    assert_eq!(pick_gate(&w, 0, CEN), PickGate::Ok);
    assert_eq!(pick_gate(&w, 0, BAR), PickGate::Denied, "нет кузницы");
    assert_eq!(pick_gate(&w, 0, MAR), PickGate::NoCost, "нет еды");
}

/// Чек-лист §9.1 и §9.4: клик по клетке с невыполненным требованием не
/// делает НИЧЕГО — ни призрака, ни отмены уже висящего (`:477`).
#[test]
fn denied_slot_neither_places_nor_cancels() {
    let w = gate_stand();
    let mut res = PanelRes::default();
    pick_building(&mut res, pick_gate(&w, 0, BAR), BAR, false, true, false);
    assert_eq!(res.placing, None, "призрак недоступного здания невозможен");
    assert!(res.wall.is_none(), "и ломаной стены тоже не завелось");
    // Повторные клики по той же серой клетке ничего не накапливают.
    pick_building(&mut res, pick_gate(&w, 0, BAR), BAR, false, true, false);
    pick_building(&mut res, pick_gate(&w, 0, BAR), BAR, false, true, false);
    assert_eq!(res.placing, None, "сколько ни жми — режима нет");
    // Тот же клик при живом призраке доступного здания.
    let mut res = holding(CEN);
    pick_building(&mut res, pick_gate(&w, 0, BAR), BAR, false, true, false);
    assert_eq!(res.placing, Some(CEN), "чужой призрак остаётся висеть");
    // ПКМ по недоступной клетке — тоже ничего (:477 до :479 не доходит).
    pick_building(&mut res, pick_gate(&w, 0, BAR), BAR, false, false, false);
    assert_eq!(res.placing, Some(CEN));
}

/// Чек-лист §9.7: `unitlock` запирает класс уже ФУНДАМЕНТОМ (`counter.all`,
/// player.script:368) — второй дипцентр в руку не берётся. В сетке такая
/// клетка ИСЧЕЗАЕТ (фильтр `showunitcontrol.inc:1214` в [`peasant_slots`]),
/// но гейт клика обязан отказывать и сам: между закладкой первого и
/// пересборкой панели клетка ещё висит на экране.
#[test]
fn foundation_locks_the_second_dipcenter() {
    let mut w = gate_stand();
    assert_eq!(
        pick_gate(&w, 0, DIP),
        PickGate::Ok,
        "первый дипцентр берётся"
    );
    w.place_foundation(0, DIP, Map::tile_center(20, 20))
        .expect("фундамент заложен");
    assert_eq!(
        pick_gate(&w, 0, DIP),
        PickGate::Denied,
        "второй заперт `unitlock` ещё до достройки первого"
    );
    let mut res = holding(CEN);
    pick_building(&mut res, pick_gate(&w, 0, DIP), DIP, false, true, false);
    assert_eq!(res.placing, Some(CEN), "чужой призрак не тронут");
    assert!(res.wall.is_none());
}

/// Чек-лист §9.2: клик по клетке с нехваткой ресурсов призрака не даёт, но
/// висящий гасит — отмена стоит ДО проверки цены (`:479-480` против
/// `:483`).
#[test]
fn no_cost_slot_cancels_but_does_not_place() {
    let w = gate_stand();
    let mut res = holding(CEN);
    pick_building(&mut res, pick_gate(&w, 0, MAR), MAR, false, true, false);
    assert_eq!(res.placing, None, "нового призрака нет, старый погашен");
}

/// Чек-лист §9.3: доступная клетка даёт призрак, повторный ЛКМ режим НЕ
/// выключает (тумблера в оригинале нет: `:479-480` гасит и `:490` тут же
/// создаёт заново), ПКМ — выключает.
#[test]
fn available_slot_places_and_has_no_toggle() {
    let w = gate_stand();
    let mut res = PanelRes::default();
    for n in 1..=4 {
        pick_building(&mut res, pick_gate(&w, 0, CEN), CEN, false, true, false);
        assert_eq!(
            res.placing,
            Some(CEN),
            "клик №{n} по той же клетке режим не снимает"
        );
    }
    // Смена класса в руке — тем же кликом, без промежуточной отмены.
    pick_building(&mut res, pick_gate(&w, 0, BLA), BLA, false, true, false);
    assert_eq!(res.placing, Some(BLA), "в руке новое здание");
    pick_building(&mut res, pick_gate(&w, 0, BLA), BLA, false, false, false);
    assert_eq!(res.placing, None, "ПКМ по доступной клетке снимает режим");
}

/// Чек-лист §9.5: у хоткея отмена стоит ДО проверки доступности
/// (`onshortcut.inc:272-273`) — призрак пропадает даже там, где клик его
/// оставил бы.
#[test]
fn hotkey_cancels_before_the_check() {
    let w = gate_stand();
    let mut res = holding(CEN);
    pick_building(&mut res, pick_gate(&w, 0, BAR), BAR, false, true, true);
    assert_eq!(res.placing, None, "хоткей недоступного гасит призрак");
    let mut res = holding(CEN);
    pick_building(&mut res, pick_gate(&w, 0, MAR), MAR, false, true, true);
    assert_eq!(res.placing, None, "и хоткей без денег — тоже");
    pick_building(&mut res, pick_gate(&w, 0, CEN), CEN, false, true, true);
    assert_eq!(res.placing, Some(CEN), "доступное здание берётся в руку");
}

/// Клетка стены идёт через тот же гейт: вход в режим ломаной оригинал
/// проверяет теми же `:477` и `:483`.
#[test]
fn wall_slot_uses_the_same_gate() {
    let w = gate_stand();
    let mut res = PanelRes::default();
    pick_building(&mut res, pick_gate(&w, 0, MAR), MAR, true, true, false);
    assert!(res.wall.is_none(), "на стену не хватает — режима нет");
    pick_building(&mut res, pick_gate(&w, 0, CEN), CEN, true, true, false);
    assert!(res.wall.is_some(), "доступная стена режим включает");
    assert_eq!(res.placing, None, "две руки одновременно не заняты");
    pick_building(&mut res, pick_gate(&w, 0, CEN), CEN, true, true, false);
    assert!(res.wall.is_some(), "повторный клик и у стены не тумблер");
    pick_building(&mut res, pick_gate(&w, 0, CEN), CEN, true, false, false);
    assert!(res.wall.is_none(), "ПКМ по клетке стены режим снимает");
}

/// Вид оружия ядра → номер иконки оригинала (`icons.weapon.<kind>`).
#[test]
fn weapon_kind_maps_to_original_numbers() {
    assert_eq!(KIND_TO_ORIGINAL[sim::class::KIND_PIKE as usize], 1);
    assert_eq!(KIND_TO_ORIGINAL[sim::class::KIND_SWORD as usize], 2);
    assert_eq!(KIND_TO_ORIGINAL[sim::class::KIND_BULLET as usize], 3);
    assert_eq!(KIND_TO_ORIGINAL[sim::class::KIND_CANNISTER as usize], 4);
    assert_eq!(KIND_TO_ORIGINAL[sim::class::KIND_ARROW as usize], 5);
    assert_eq!(KIND_TO_ORIGINAL[sim::class::KIND_CANNONBALL as usize], 7);
}

// ---------------------------------------------------------------------------
// Клавиатурный вход в постройку (`build|<маска>`, hotkeys.cfg:3-74)
// ---------------------------------------------------------------------------

/// Стенд клавиатуры: нация 0 — `aus` (`nation::COUNTRY_SIDS[0]`), поэтому
/// `%nat%cen` разрешается в `auscen`, а `%com%mil` — в `eurmil` (общий
/// вариант). Ратуша бесплатна, конюшня стоит дороже запаса, деревянная стена
/// доступна; мельница В МИРЕ есть, но в сетке панели её не будет.
fn key_stand() -> sim::World {
    let cen = BuildingClass::simple("auscen", 1000, Footprint::rect(3, 3));
    let mut sta = BuildingClass::simple("aussta", 1000, Footprint::rect(3, 3));
    sta.price = [1_000, 0, 0, 0, 0, 0];
    let mil = BuildingClass::simple("eurmil", 1000, Footprint::rect(3, 3));
    let wwa = BuildingClass::simple("ukrwwa", 1000, Footprint::rect(1, 1));
    let mut w = sim::World::new(1, Map::open(64, 64), Vec::new())
        .with_building_classes(vec![cen, sta, mil, wwa]);
    w.set_nation(0, 0);
    w.set_resources(0, [100; sim::class::NUM_RESOURCES]);
    w
}

/// Классы стенда клавиатуры.
const K_CEN: u16 = 0;
const K_STA: u16 = 1;
const K_MIL: u16 = 2;
const K_WWA: u16 = 3;

/// Панель, показывающая сетку построек с этими клетками.
fn grid(slots: &[SlotAction]) -> PanelRes {
    PanelRes {
        built: Some(PanelKey {
            left: None,
            slots: slots
                .iter()
                .enumerate()
                .map(|(i, a)| (i as i8, 0u8, None, *a, 0i32, 0i32))
                .collect(),
            columns: 6,
        }),
        ..Default::default()
    }
}

/// Маска записи `build|…`, которую поднимает эта клавиша. Берётся из ТАБЛИЦЫ
/// раскладки — тест обязан ломаться, если запись уедет на другую букву.
fn mask_of(key: client::logic::hotkeys::Key) -> &'static str {
    client::logic::hotkeys::actions(key, client::logic::hotkeys::Mods::default())
        .into_iter()
        .find_map(|a| match a {
            client::logic::hotkeys::Action::Build(m) => Some(m),
            _ => None,
        })
        .expect("у клавиши есть запись build|…")
}

/// От КЛАВИШИ до призрака: `C` — ратуша (hotkeys.cfg:3-6), `S` — конюшня
/// (:23-26). Проверяются данные, а не разбор: маска берётся из таблицы, класс
/// — из справочника нации, а результат — рука игрока.
#[test]
fn build_key_puts_the_ghost_of_its_own_building() {
    let w = key_stand();
    let mut res = grid(&[SlotAction::Construct(K_CEN), SlotAction::Construct(K_STA)]);
    let (class, gate) = build_press(&w, 0, 0, mask_of(client::logic::hotkeys::Key::C), &mut res)
        .expect("C — ратуша");
    assert_eq!((class, gate), (K_CEN, PickGate::Ok));
    assert_eq!(res.placing, Some(K_CEN), "призрак ратуши в руке");

    // Конюшня доступна, но не по деньгам: призрака нет, а висевший погашен
    // (`onshortcut.inc:272-273` гасит ДО проверок).
    let (class, gate) = build_press(&w, 0, 0, mask_of(client::logic::hotkeys::Key::S), &mut res)
        .expect("S — конюшня");
    assert_eq!((class, gate), (K_STA, PickGate::NoCost));
    assert_eq!(res.placing, None, "не по деньгам — руки пусты");
}

/// Гейт ветки — КЛЕТКА В СЕТКЕ: `bshowproduce` плюс «выбранный объект умеет
/// это строить» (`onshortcut.inc:237, 255-270`). Мельница в мире есть, в
/// сетке её нет — клавиша `I` молчит и УЖЕ ВЗЯТЫЙ призрак не роняет: гашение
/// стоит внутри ветки «умеет» (`:270-273`).
#[test]
fn build_key_is_gated_by_the_grid_not_by_the_world() {
    let w = key_stand();
    let mut res = grid(&[SlotAction::Construct(K_CEN)]);
    assert!(build_press(&w, 0, 0, mask_of(client::logic::hotkeys::Key::C), &mut res).is_some());
    assert_eq!(res.placing, Some(K_CEN));
    assert!(
        build_press(&w, 0, 0, mask_of(client::logic::hotkeys::Key::I), &mut res).is_none(),
        "мельницы в сетке нет — ветка выходит молча"
    );
    assert_eq!(res.placing, Some(K_CEN), "чужая клавиша призрак не роняет");
    let _ = K_MIL;

    // Панели нет вовсе (никого не выделено) — молчат все клавиши.
    let mut empty = PanelRes::default();
    assert!(build_press(
        &w,
        0,
        0,
        mask_of(client::logic::hotkeys::Key::C),
        &mut empty
    )
    .is_none());
    assert_eq!(empty.placing, None);
}

/// Стена берётся в ЛОМАНУЮ, а не в одно здание: клетка та же, режим другой
/// (`SetWallBuildMode`, eventunitcontrol.inc:495-496). Клавиши у деревянной
/// стены в файле нет (`Key = ` пусто, hotkeys.cfg:75-78) — маска берётся
/// напрямую, ровно как её взял бы `nohotkey`-шорткат.
#[test]
fn wall_mask_enters_the_polyline_mode() {
    let w = key_stand();
    let mut res = grid(&[SlotAction::Wall(K_WWA)]);
    let (class, gate) = build_press(&w, 0, 0, "%com%wwa", &mut res).expect("стена в сетке есть");
    assert_eq!((class, gate), (K_WWA, PickGate::Ok));
    assert!(res.wall.is_some(), "режим ломаной взведён");
    assert_eq!(res.placing, None, "две руки одновременно не заняты");
}

/// Система клавиш постройки зарегистрирована и слушает НАЖАТИЕ: без этого всё
/// вышеописанное — мёртвый код (ровно в таком виде ветка `from_hotkey`
/// [`pick_building`] и пролежала от N-C2b до N-C40).
#[test]
fn build_hotkey_system_is_scheduled() {
    let main = include_str!("../main.rs");
    assert!(
        main.contains("unitpanel::build_hotkey,"),
        "система не в расписании Update"
    );
    let sys = include_str!("systems.rs")
        .split("pub fn build_hotkey(")
        .nth(1)
        .expect("система есть")
        .split(
            "
}
",
        )
        .next()
        .expect("система закрыта")
        .to_string();
    assert!(
        sys.contains("for act in fired.iter()"),
        "фронты считает машинка сличения `input::shortcuts`, а не эта система"
    );
    assert!(
        !sys.contains("just_pressed") && !sys.contains("LAYOUT_KEYS"),
        "ни фронта клавиши, ни второго перевода раскладки здесь быть не должно"
    );
}

/// §6.2 спеки и `onmousedown.inc:255`: Shift держит режим постановки, обычный
/// клик его гасит. Это вся серийная стройка — фундаменты подряд, панель
/// заново не открывается.
#[test]
fn shift_keeps_placing_plain_click_ends_it() {
    let w = gate_stand();
    assert!(
        !placing_ends(&w, 0, CEN, true),
        "с Shift призрак остаётся висеть"
    );
    assert!(
        placing_ends(&w, 0, CEN, false),
        "без Shift режим гаснет после первой закладки"
    );
}

/// Второе слагаемое условия — `CheckAccessControlRequirements <> ok`: доступ
/// пропал, и цепочка рвётся ДАЖЕ при зажатом Shift. Проверяем обе причины:
/// невыполненное требование и `unitlock`, добранный самим фундаментом
/// цепочки.
#[test]
fn lost_access_ends_the_chain_even_with_shift() {
    let mut w = gate_stand();
    assert!(
        placing_ends(&w, 0, BAR, true),
        "нет кузницы — Shift не спасает"
    );
    // Пока казарм не запрещает счётчик, а требование выполнено, цепочка жива.
    let mut bla = w.building_classes[BLA as usize].clone();
    bla.unit_lock = 1;
    w.building_classes[BLA as usize] = bla;
    assert!(!placing_ends(&w, 0, BLA, true), "первый — цепочка держится");
    w.place_foundation(0, BLA, Map::tile_center(20, 20))
        .expect("фундамент заложен");
    assert!(
        placing_ends(&w, 0, BLA, true),
        "`unitlock` добран фундаментом — режим гаснет"
    );
}

/// Тонкость, которую легко переврать: проверка цены в условии оригинала
/// ЗАКОММЕНТИРОВАНА (`{or (not _unit_CanApplyCostByID(...))}`,
/// `onmousedown.inc:255`). Деньги кончились — призрак висит дальше, клики
/// просто не доходят до закладки (гейт цены — player.script:1484).
#[test]
fn empty_treasury_does_not_break_the_chain() {
    let mut w = gate_stand();
    assert_eq!(
        pick_gate(&w, 0, MAR),
        PickGate::NoCost,
        "рынок не по карману"
    );
    assert!(
        !placing_ends(&w, 0, MAR, true),
        "нехватка денег цепочку не рвёт"
    );
    w.set_resources(0, [0; sim::class::NUM_RESOURCES]);
    assert!(
        !placing_ends(&w, 0, CEN, true),
        "пустая казна — режим всё равно остаётся"
    );
}

/// Третье слагаемое: `(_net_IsClient) and (usage = gc_obj_usage_dipcenter)`.
/// Клиент у нас сетевой всегда, поэтому дипцентр цепочки не даёт.
#[test]
fn dipcenter_never_chains() {
    let w = gate_stand();
    assert!(placing_ends(&w, 0, DIP, true), "дипцентр рвёт цепочку сам");
}

/// Сама система: Shift читается из `keys`, команда уходит через
/// `orders::queued`, а гашение режима — через [`placing_ends`], а не
/// безусловным `res.placing = None`.
#[test]
fn place_system_reads_shift() {
    let sys = include_str!("systems.rs")
        .split("pub fn place(")
        .nth(1)
        .expect("система есть")
        .split(
            "
}
",
        )
        .next()
        .expect("система закрыта")
        .to_string();
    assert!(
        sys.contains("keys.pressed(KeyCode::ShiftLeft)")
            && sys.contains("keys.pressed(KeyCode::ShiftRight)"),
        "Shift читается с обеих клавиш"
    );
    assert!(
        sys.contains("if shift { orders::queued(cmd) }"),
        "с Shift закладка ложится в очередь приказов крестьян"
    );
    assert!(
        sys.contains("if placing_ends(world, side, plan.class, shift)"),
        "режим гаснет по условию оригинала, а не всегда"
    );
    assert!(
        sys.contains("uisnd.construct();"),
        "звук закладки — на каждом успешном клике (`onmousedown.inc:252`)"
    );
}

// Настоящие системы панели и тот же порядок модального гейта, что в Update.
fn panel_modal_app() -> App {
    use crate::{input, pause, resbar};
    let mut game = Game::new();
    game.side = Some(0);
    let mut app = App::new();
    app.insert_resource(game)
        .insert_resource(NetRes::for_test_world(key_stand()))
        .insert_resource(grid(&[SlotAction::Construct(K_CEN)]))
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<input::FiredShortcuts>()
        .init_resource::<input::OrderModes>()
        .init_resource::<SelRes>()
        .init_resource::<crate::settings::SettingsStore>()
        .init_resource::<crate::settings::SettingsScreen>()
        .init_resource::<crate::settings::GameOptions>()
        .init_resource::<crate::order_feedback::OrderBrush>()
        .init_resource::<crate::sound::UiSoundQueue>()
        .init_resource::<crate::minimap::MinimapRes>()
        .init_resource::<crate::stats_flow::StatsFlow>()
        .init_resource::<crate::hud::BannerRes>()
        .init_resource::<pause::PauseRes>()
        .init_resource::<pause::trade::Dialog>()
        .init_resource::<resbar::UiHover>()
        .init_resource::<LogRes>()
        .add_systems(PreUpdate, input::shortcuts)
        .add_systems(
            Update,
            (
                crate::game_input_gate(),
                pause::toggle,
                input::modal_world_gate,
                click,
                build_hotkey,
            )
                .chain(),
        );
    let mut window = Window {
        resolution: (1280, 720).into(),
        ..default()
    };
    window.set_cursor_position(Some(Vec2::new(60., 60.)));
    app.world_mut().spawn(window);
    app.world_mut().spawn((
        GridSlot {
            index: 0,
            action: SlotAction::Construct(K_CEN),
            gx: 0,
            gy: 0,
            enabled: true,
            blend: 1.,
        },
        ComputedNode {
            size: Vec2::splat(40.),
            ..default()
        },
        UiGlobalTransform::from_xy(60., 60.),
        InheritedVisibility::VISIBLE,
        resbar::HudUi,
    ));
    app
}

fn panel_modal_frame(app: &mut App) {
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .clear();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();
}

#[test]
fn panel_modal_click_does_not_pass_through_menu_or_held_mouse() {
    for key in [KeyCode::F10, KeyCode::Escape] {
        let mut app = panel_modal_app();
        for open in [true, false] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            panel_modal_frame(&mut app);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            panel_modal_frame(&mut app);
            assert_eq!(app.world().resource::<PauseRes>().open, open);
            assert_eq!(app.world().resource::<PanelRes>().placing, None);
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .release(MouseButton::Left);
            panel_modal_frame(&mut app);
        }
        // Новый клик после отпускания должен снова работать.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        panel_modal_frame(&mut app);
        assert_eq!(app.world().resource::<PanelRes>().placing, Some(K_CEN));
    }
}

#[test]
fn panel_modal_build_hotkey_does_not_pass_through_menu() {
    for key in [KeyCode::F10, KeyCode::Escape] {
        let mut app = panel_modal_app();
        for open in [true, false] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            panel_modal_frame(&mut app);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyC);
            panel_modal_frame(&mut app);
            assert_eq!(app.world().resource::<PauseRes>().open, open);
            assert_eq!(app.world().resource::<PanelRes>().placing, None);
            panel_modal_frame(&mut app);
            assert_eq!(app.world().resource::<PanelRes>().placing, None);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::KeyC);
            panel_modal_frame(&mut app);
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyC);
        panel_modal_frame(&mut app);
        assert_eq!(app.world().resource::<PanelRes>().placing, Some(K_CEN));
    }
}

#[test]
fn panel_modal_click_respects_crossed_mouse_capture() {
    let mut app = panel_modal_app();
    // Удержание ПКМ начинается под меню и продолжается после закрытия.
    for open in [true, false] {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F10);
        panel_modal_frame(&mut app);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::F10);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        panel_modal_frame(&mut app);
        assert_eq!(app.world().resource::<PauseRes>().open, open);
    }
    panel_modal_frame(&mut app);
    assert!(!app.world().resource::<crate::resbar::UiHover>().modal);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    panel_modal_frame(&mut app);
    assert_eq!(app.world().resource::<PanelRes>().placing, None);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Right);
    panel_modal_frame(&mut app);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    panel_modal_frame(&mut app);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    panel_modal_frame(&mut app);
    assert_eq!(app.world().resource::<PanelRes>().placing, Some(K_CEN));
}

#[test]
fn naval_port_and_unload_clicks_use_live_grid_slots() {
    let Some(mut w) = tests_upgrades::live_world() else {
        return;
    };
    let atlas = HudAtlasRes::default();
    for z in 0..192 {
        for x in 96..192 {
            w.map.set_tag_both(x, z, sim::map::TAG_WATER);
        }
    }
    let class = sim::classgen::building_index_for(&w.building_classes, 0, "eurpor").unwrap();
    let port = w
        .place_building_forced(0, class, sim::Map::tile_center(43, 40))
        .unwrap();
    w.buildings[port.index as usize].built = true;
    let boat = w
        .classes
        .iter()
        .position(|cl| cl.sid == "fishboat")
        .unwrap() as u16;
    let mut game = Game::new();
    game.side = Some(0);
    game.buildings = client::logic::view_buildings(&w);
    let mut sel = SelRes::default();
    sel.buildings.push(port);
    let lookup = |world: &sim::World, game: &Game, sel: &SelRes, action| {
        let model = build_model(
            world,
            game,
            sel,
            &mut PanelRes::default(),
            &atlas,
            1280.,
            false,
            false,
            &crate::resbar::IdleRes::default(),
        );
        let (index, slot) = model
            .slots
            .iter()
            .enumerate()
            .find(|(_, s)| s.action == action)
            .unwrap();
        GridSlot {
            index,
            action,
            gx: slot.gx,
            gy: slot.gy,
            enabled: slot.enabled,
            blend: slot.blend,
        }
    };
    let slot = lookup(&w, &game, &sel, SlotAction::Produce(boat));
    let mut app = panel_modal_app();
    app.world_mut()
        .insert_resource(NetRes::for_test_world(w.clone()));
    app.world_mut().resource_mut::<SelRes>().buildings = vec![port];
    let click_slot = |app: &mut App, slot: GridSlot| {
        let world = app.world_mut();
        *world.query::<&mut GridSlot>().single_mut(world).unwrap() = slot;
        world
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        panel_modal_frame(app);
    };
    click_slot(&mut app, slot);
    let commands = app.world().resource::<NetRes>().take_test_commands();
    assert!(
        matches!(commands.as_slice(), [Command::Produce { buildings, class, amount: 1 }] if buildings == &[port] && *class == boat)
    );
    w.step(&commands);
    assert_eq!(w.building(port).unwrap().orders[0].class, boat);
    let ferry = w.classes.iter().position(|cl| cl.is_transport()).unwrap() as u16;
    let ship = w.spawn(0, ferry, sim::Map::tile_center(52, 40));
    let passenger = w.spawn(0, 0, sim::Map::tile_center(44, 40));
    w.units[passenger.index as usize].aboard = Some(ship);
    w.units[ship.index as usize].passengers.push(passenger);
    let action = SlotAction::Control(ControlButton::UnloadAll);
    for open in [false, true] {
        w.units[ship.index as usize].rally = open.then(|| sim::Map::tile_center(46, 40));
        game.units = client::logic::view_units(&w);
        sel.buildings.clear();
        sel.current = vec![ship];
        let slot = lookup(&w, &game, &sel, action);
        assert_eq!(slot.enabled, open);
        app.world_mut().resource_mut::<SelRes>().buildings.clear();
        app.world_mut().resource_mut::<SelRes>().current = vec![ship];
        app.world_mut()
            .insert_resource(NetRes::for_test_world(w.clone()));
        assert_eq!(slot.blend, if open { 1. } else { 0.3 });
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        panel_modal_frame(&mut app);
        click_slot(&mut app, slot);
        let fired = app.world().resource::<crate::input::FiredShortcuts>();
        assert_eq!(fired.iter().any(|a| a == hotkeys::Action::UnloadAll), open);
    }
}

#[test]
fn naval_ferry_upgrade() {
    let (Some(mut w), Ok(dir)) = (tests_upgrades::live_world(), importer::find_game_dir(None))
    else {
        assert!(std::env::var_os("REQUIRE_AUSTRIA_CATALOG").is_none());
        return;
    };
    for z in 0..192 {
        for x in 96..192 {
            w.map.set_tag_both(x, z, sim::map::TAG_WATER);
        }
    }
    let class = w.classes.iter().position(|cl| cl.sid == "ferry").unwrap() as u16;
    let a = w.spawn(0, class, Map::tile_center(60, 40));
    let b = w.spawn(0, class, Map::tile_center(68, 40));
    let enemy = w.spawn(1, class, Map::tile_center(72, 50));
    let def = sim::upgrade::def_index(&w.upgrade_defs, 0, "ferry.1").unwrap();
    let action = SlotAction::UpgradeUnit(def);
    let price = w.upgrade_defs[def as usize].price;
    assert_eq!(price, [1000, 0, 0, 1250, 0, 0]);
    let mut atlas = HudAtlasRes::load(Some(&dir));
    let mut images = Assets::<Image>::default();
    for material in [
        "icons.upg.ferry.1",
        "icons.num.small.2",
        "icons.progress.meter",
    ] {
        assert!(atlas.image(material, &mut images).is_some(), "{material}");
    }
    let mut input = panel_modal_app();
    let frame = |w: &sim::World, selected: &[UnitId], capacity: &str| {
        let mut game = Game::new();
        game.side = Some(0);
        game.units = client::logic::view_units(w);
        let mut sel = SelRes::default();
        sel.current = selected.to_vec();
        let model = build_model(
            w,
            &game,
            &sel,
            &mut PanelRes::default(),
            &atlas,
            1280.,
            false,
            false,
            &crate::resbar::IdleRes::default(),
        );
        let left = model.left.unwrap();
        assert_eq!(left.params.len(), 1);
        assert_eq!(left.params[0].icon, "icons.defence.0");
        assert_eq!((left.params[0].x, left.params[0].y), (81., 12.));
        assert_eq!((left.texts[0].x, left.texts[0].y), (8., 78.));
        let text = &left.texts[0].lines[2];
        assert!(text.ends_with(capacity), "{text}");
        let (index, slot) = model
            .slots
            .iter()
            .enumerate()
            .find(|(_, s)| s.action == action)?;
        assert_eq!((slot.gx, slot.gy, slot.level), (2, 1, 2));
        assert_eq!(slot.icon.as_deref(), Some("icons.upg.ferry.1"));
        assert_eq!(
            model
                .slots
                .iter()
                .filter(|s| (s.gx, s.gy) == (2, 1))
                .count(),
            1
        );
        let cell = GridSlot {
            index,
            action,
            gx: slot.gx,
            gy: slot.gy,
            enabled: slot.enabled,
            blend: slot.blend,
        };
        let fill = (slot.queue.0.unwrap_or_default() * 41.).floor();
        Some((cell, fill))
    };
    let mut click = |w: &mut sim::World, selected: &[UnitId], cell: GridSlot, button| {
        let world = input.world_mut();
        world.insert_resource(NetRes::for_test_world(w.clone()));
        world.resource_mut::<SelRes>().current = selected.to_vec();
        *world.query::<&mut GridSlot>().single_mut(world).unwrap() = cell;
        world
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(button);
        panel_modal_frame(&mut input);
        let commands = input.world().resource::<NetRes>().take_test_commands();
        input
            .world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(button);
        panel_modal_frame(&mut input);
        w.step(&commands);
        commands
    };
    assert!(frame(&w, &[a], "120").is_none());
    let century = sim::upgrade::def_index(&w.upgrade_defs, 0, "auscen.1").unwrap();
    sim::upgrade::apply(&mut w, None, 0, century);
    assert!(frame(&w, &[enemy], "120").is_none());
    for resource in [0, 3] {
        let mut poor = price;
        poor[resource] -= 1;
        w.set_resources(0, poor);
        let (cell, _) = frame(&w, &[a], "120").unwrap();
        assert!(!cell.enabled);
        assert_eq!(cell.blend, 0.2);
        assert!(click(&mut w, &[a], cell, MouseButton::Left).is_empty());
        assert_eq!(w.resources(0), poor);
    }
    w.set_resources(0, price);
    let (cell, _) = frame(&w, &[a, b], "120").unwrap();
    assert!(cell.enabled);
    assert_eq!(cell.blend, 1.);
    let hint = cell_hint(action, true, &w, 0, &atlas).unwrap();
    assert!(
        hint.contains("+200") && hint.contains("1000") && hint.contains("1250"),
        "{hint}"
    );
    let commands = click(&mut w, &[a, b], cell, MouseButton::Left);
    assert!(
        matches!(commands.as_slice(), [Command::UpgradeUnit { units, upgrade }] if units == &[a,b] && *upgrade == def)
    );
    assert_eq!(w.resources(0), [0; 6]);
    assert!(w.unit(a).unwrap().upgrade().is_none());
    assert_eq!(w.unit(b).unwrap().upgrade().unwrap().ticks, 1);
    for _ in 1..160 {
        w.step(&[]);
    }
    let (active, fill) = frame(&w, &[a, b], "120").unwrap();
    assert_eq!(fill, 20.);
    assert!(active.enabled);
    assert!(!frame(&w, &[a], "120").unwrap().0.enabled);
    let commands = click(&mut w, &[a, b], active, MouseButton::Right);
    assert!(
        matches!(commands.as_slice(), [Command::CancelUnitUpgrade { units, upgrade }] if units == &[a,b] && *upgrade == def)
    );
    assert_eq!(w.resources(0), price);
    assert!(w.unit(b).unwrap().upgrade().is_none());
    let (cell, fill) = frame(&w, &[b], "120").unwrap();
    assert_eq!(fill, 0.);
    click(&mut w, &[b], cell, MouseButton::Left);
    for _ in 1..312 {
        w.step(&[]);
    }
    assert_eq!(frame(&w, &[b], "120").unwrap().1, 40.);
    w.step(&[]);
    assert_eq!(sim::transport::capacity(&w, b), 320);
    assert_eq!(sim::transport::capacity(&w, a), 120);
    assert!(frame(&w, &[b], "120+200").is_none());
    w.set_resources(0, price);
    assert!(frame(&w, &[a], "120").unwrap().0.enabled);
    assert!(frame(&w, &[a, b], "120+200").is_none());
    assert!(frame(&w, &[b, a], "120").unwrap().0.enabled);
    println!("ferry.1 {hint} | 160/312: 20/40 px | 313: 120+200, neighbour: 120");
}

fn capture_shared_port(w: &mut sim::World, builder: u8, captor: u8) -> BuildingId {
    w.set_nation(0, builder);
    w.set_nation(1, captor);
    let sid = sim::nation::port_sid(builder);
    assert_eq!(sid, sim::nation::port_sid(captor));
    let class = sim::classgen::building_index_for(&w.building_classes, builder, &sid).unwrap();
    let port = w
        .place_building_forced(0, class, Map::tile_center(40, 40))
        .unwrap();
    let building = &mut w.buildings[port.index as usize];
    building.built = false;
    building.capture_timer = 1;
    let soldier = w
        .classes
        .iter()
        .position(|cl| cl.bcancapture() && !cl.is_water())
        .unwrap();
    w.spawn(1, soldier as u16, Map::tile_center(43, 40));
    w.step(&[]);
    assert_eq!(w.building(port).unwrap().owner, 1);
    assert_eq!(w.building(port).unwrap().cid, builder);
    w.buildings[port.index as usize].built = true;

    port
}

#[test]
fn naval_captured_shared_ports_keep_their_original_roster() {
    let Some(world) = tests_upgrades::live_world() else {
        return;
    };
    let atlas = HudAtlasRes::default();
    // Недострой захватывается даже при запрете захвата готовой верфи.
    // Проверяем обе стороны каждой пары, где состав общей верфи различается.
    for (builder, captor, ship, visible) in [
        (10, 11, "yachttur", true),
        (11, 10, "yachttur", false),
        (0, 21, "galley", true),
        (21, 0, "galley", false),
    ] {
        let mut w = world.clone();
        let sid = sim::nation::port_sid(builder);
        let port = capture_shared_port(&mut w, builder, captor);
        let mut game = Game::new();
        game.side = Some(1);
        game.buildings = client::logic::view_buildings(&w);
        let mut sel = SelRes::default();
        sel.buildings.push(port);
        let model = build_model(
            &w,
            &game,
            &sel,
            &mut PanelRes::default(),
            &atlas,
            1280.,
            false,
            false,
            &crate::resbar::IdleRes::default(),
        );
        let index = w.classes.iter().position(|cl| cl.sid == ship).unwrap() as u16;
        assert_eq!(
            model
                .slots
                .iter()
                .any(|slot| slot.action == SlotAction::Produce(index)),
            visible,
            "{sid} {builder} -> {captor}: {ship}"
        );
    }
}

#[test]
fn naval_captured_port_selection_price_and_limit_use_the_building_country() {
    let Some(mut w) = tests_upgrades::live_world() else {
        return;
    };
    let captured = capture_shared_port(&mut w, 0, 21);
    let class = w.building(captured).unwrap().class;
    let local = w
        .place_building_forced(1, class, Map::tile_center(60, 40))
        .unwrap();
    w.buildings[local.index as usize].built = true;
    assert_eq!(w.building(local).unwrap().cid, 21);
    let ship = |sid: &str| w.classes.iter().position(|cl| cl.sid == sid).unwrap() as u16;
    let (fishboat, ferry) = (ship("fishboat"), ship("ferry"));
    w.spawn(1, fishboat, Map::tile_center(8, 18));
    for n in 0..10 {
        w.spawn(1, ferry, Map::tile_center(8 + n, 20));
    }
    let wood = sim::economy::RES_WOOD as usize;
    let cost = |id| sim::production::unit_cost_at(&w, w.building(id).unwrap(), fishboat)[wood];
    assert_eq!((cost(captured), cost(local)), (600, 630));
    let mut stock = [100_000; sim::class::NUM_RESOURCES];
    stock[wood] = 600;
    w.set_resources(1, stock);

    let mut game = Game::new();
    game.side = Some(1);
    game.buildings = client::logic::view_buildings(&w);
    let atlas = HudAtlasRes::default();
    let panel = |sel: &SelRes| {
        build_model(
            &w,
            &game,
            sel,
            &mut PanelRes::default(),
            &atlas,
            1280.,
            false,
            false,
            &crate::resbar::IdleRes::default(),
        )
    };
    for order in [[captured, local], [local, captured]] {
        let mut sel = SelRes::default();
        sel.buildings = order.to_vec();
        let mixed = panel(&sel);
        assert!(mixed.left.is_none());
        assert_eq!(mixed.slots.len(), 2);
        for (slot, (cid, port, other, blend)) in mixed.slots.iter().zip([
            (0, captured, local, 1.0),
            (21, local, captured, ALPHA_NO_RES),
        ]) {
            let SlotAction::SelectBuildingType(key) = slot.action else {
                panic!("в списке типов появилась кнопка найма");
            };
            assert_eq!(key, (cid, class));
            assert_eq!(slot.count, 1);
            sel.buildings = order.to_vec();
            select_building_type(&w, &mut sel, key, false);
            assert_eq!(sel.buildings, [port]);
            let single = panel(&sel);
            let boat = single
                .slots
                .iter()
                .find(|s| s.action == SlotAction::Produce(fishboat))
                .unwrap();
            assert_eq!(boat.blend, blend);
            assert_eq!(
                single
                    .slots
                    .iter()
                    .any(|s| s.action == SlotAction::Produce(ferry)),
                port == captured
            );
            sel.buildings = order.to_vec();
            select_building_type(&w, &mut sel, key, true);
            assert_eq!(sel.buildings, [other]);
        }
    }
}

#[test]
fn naval_port_rosters_and_ferry_limit_follow_the_live_classes() {
    let Some(mut w) = tests_upgrades::live_world() else {
        return;
    };
    let Ok(dir) = importer::find_game_dir(None) else {
        return;
    };
    let atlas = HudAtlasRes::load(Some(&dir));
    let mut variants = std::collections::BTreeSet::new();
    for nation in sim::nation::all() {
        let sid = nation.port();
        let Some(roster) = nation.produce_of(&sid) else {
            continue;
        };
        let class =
            sim::classgen::building_index_for(&w.building_classes, nation.cid, &sid).unwrap();
        w.set_nation(0, nation.cid);
        let port = w
            .place_building_forced(0, class, sim::Map::tile_center(40, 40))
            .unwrap();
        w.buildings[port.index as usize].built = true;
        let slots = building_slots(&w, 0, port, &[port], &atlas, Some(&nation), 10);
        let mut actual = Vec::new();
        for slot in &slots {
            let SlotAction::Produce(index) = slot.action else {
                continue;
            };
            let cl = &w.classes[index as usize];
            assert!(cl.is_water(), "{}", cl.sid);
            assert!(slot.icon.is_some(), "{}", cl.sid);
            actual.push((cl.sid.as_str(), slot.gx as u8, slot.gy));
            variants.insert(cl.sid.clone());
        }
        let expected: Vec<_> = roster
            .build
            .iter()
            .filter(|e| nation.is_enabled(&e.sid))
            .map(|e| (e.sid.as_str(), e.x, e.y))
            .collect();
        assert_eq!(actual, expected, "{} {}", nation.cid, sid);
        w.buildings[port.index as usize].alive = false;
    }
    assert_eq!(variants.len(), 9, "{variants:?}");
    w.set_nation(0, 0);
    let port = w
        .place_building_forced(
            0,
            sim::classgen::building_index_for(&w.building_classes, 0, "eurpor").unwrap(),
            sim::Map::tile_center(32, 32),
        )
        .unwrap();
    w.buildings[port.index as usize].built = true;
    let ferry = w.classes.iter().position(|c| c.sid == "ferry").unwrap() as u16;
    for n in 0..=10 {
        let slots = building_slots(&w, 0, port, &[port], &atlas, None, 10);
        assert_eq!(
            slots
                .iter()
                .any(|slot| slot.action == SlotAction::Produce(ferry)),
            n < 10
        );
        w.spawn(0, ferry, sim::Map::tile_center(8 + n, 18));
    }
}
