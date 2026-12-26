//! Тесты экрана лобби: списки и подписи против оригинала, цвета, розыгрыш
//! «Случайно», сборка `HostArgs` и раскладка окна.

use super::*;

fn atlas() -> HudAtlasRes {
    HudAtlasRes::default()
}

/// Список наций: «Случайно» ПЕРВЫМ пунктом, дальше порядок cid, только
/// играбельные. Сценарная `mis` (12) и безлокальные `tat`/`lit` не в списке.
#[test]
fn nation_list_starts_with_random_then_cid_order() {
    let items = nation_items(&atlas(), data::nation::dlc::ALL);
    assert_eq!(
        items[0].0,
        i32::from(RANDOM_CID),
        "первой строкой «Случайно»"
    );
    let cids: Vec<i32> = items[1..].iter().map(|(t, _)| *t).collect();
    assert_eq!(cids[0], 0, "затем Австрия");
    assert!(cids.windows(2).all(|w| w[0] < w[1]), "порядок cid");
    for cid in [12i32, 22, 23] {
        assert!(!cids.contains(&cid), "cid {cid} не играбелен");
    }
    // Без exp1 — 20 наций + «Случайно», с exp1 — 21 + «Случайно» (§5.2).
    assert_eq!(nation_items(&atlas(), data::nation::dlc::NONE).len(), 21);
    assert_eq!(items.len(), 22);
}

/// Уровни ИИ (`lobby-fixes` п.2): «Пусто» + ПЯТЬ уровней, подписи честные —
/// «Невозможный» стоит на `impossible` (4), а не на `veryhard` (3).
#[test]
fn ai_list_has_five_honest_levels() {
    let items = ai_items(&atlas());
    assert_eq!(items.len(), 6, "«Пусто» + пять уровней");
    assert_eq!(items[0].0, 0);
    assert_eq!(items[0].1, "Пусто");
    assert_eq!(
        items[1].1, "Легкий",
        "0 = easy, у оригинала тут «Нормальный»"
    );
    assert_eq!(items[2].1, "Нормальный");
    assert_eq!(items[5].0, 5, "тег пятого уровня");
    assert_eq!(items[5].1, "Невозможный", "= impossible, а не veryhard");
}

/// «Размер карты» — единственный список с тегами не по порядку.
#[test]
fn map_size_tags_are_three_zero_one_two() {
    let items = map_size_items(&atlas());
    assert_eq!(
        items.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        vec![3, 0, 1, 2]
    );
    assert_eq!(map_size_tiles(3), 256);
    assert_eq!(map_size_tiles(0), 320);
    assert_eq!(map_size_tiles(1), 480);
    assert_eq!(map_size_tiles(2), 640);
    assert_eq!(map_size_tiles(99), 320, "неизвестный тег — ветка else");
}

/// Полнота шести списков «Настроек» (§8) и порядок «Случайно» последним.
#[test]
fn settings_lists_are_complete() {
    let a = atlas();
    // Сезон: без DLC два пункта (Лето + Случайно), с обоими — четыре.
    assert_eq!(season_items(&a, false, false).len(), 2);
    let all = season_items(&a, true, true);
    assert_eq!(all.len(), 4);
    assert_eq!(
        all.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        vec![SEASON_SUMMER, SEASON_WINTER, SEASON_DESERT, SEASON_RANDOM]
    );
    // Тип карты: 9 типов + «Случайно» тегом 9.
    let t = terrain_items(&a);
    assert_eq!(t.len(), 10);
    assert_eq!(t[9].0, 9);
    assert_eq!(t[6].1, "Побережье", "6..8 берутся из таблицы new, не gui");
    assert_eq!(t[7].1, "Озера");
    // Рельеф: 5 + «Случайно», «Пустыня» (ключ 5) в списке нет.
    let r = relief_items(&a);
    assert_eq!(r.len(), 6);
    assert!(r.iter().all(|(_, s)| s != "Пустыня"));
    // Ресурсы и залежи.
    assert_eq!(resource_start_items(&a).len(), 5);
    assert_eq!(resource_mines_items(&a).len(), 4);
}

/// Селектор доп. опций: 10 строк без DLC exp1, 11 с ним (§9.1); у «Лимита
/// населения» заголовок несёт хвостовой пробел оригинала.
#[test]
fn additional_selector_counts_and_limit_space() {
    let mut lobby = LobbyState {
        dlcs: data::nation::dlc::NONE,
        ..LobbyState::default()
    };
    assert_eq!(lobby.add_option_count(), ADD_OPTIONS_BASE);
    lobby.dlcs = data::nation::dlc::ALL;
    assert_eq!(lobby.add_option_count(), 11);
    let a = atlas();
    assert_eq!(add_option_title(&a, 8), "Лимит населения ");
    assert!(add_option_row(&a, &Additional::default(), 8, false).starts_with("Лимит населения : "));
}

/// Списки значений всех одиннадцати опций (§9.2): длины, вставка 15 минут
/// третьей строкой, скорость фиксирована в LAN (ADR-0009).
#[test]
fn additional_value_lists_match_original() {
    let a = atlas();
    let len = |o: usize, online: bool| add_value_items(&a, o, online).len();
    assert_eq!(len(0, false), 14, "стартовые опции");
    assert_eq!(len(1, false), 3);
    assert_eq!(len(2, false), 3);
    assert_eq!(len(3, false), 11, "время мира");
    assert_eq!(len(4, false), 3);
    assert_eq!(len(5, false), 4);
    assert_eq!(len(6, false), 5);
    assert_eq!(len(7, false), 2);
    assert_eq!(len(8, false), 9, "лимит населения: «без ограничения» + 8");
    assert_eq!(len(9, false), 3, "скорость оффлайн — без «Регулируемой»");
    assert_eq!(len(9, true), 3, "в сети три фиксированных режима");
    assert_eq!(len(10, false), 2);
    let peace = add_value_items(&a, 3, false);
    assert_eq!(
        peace.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        vec![0, 1, 11, 2, 3, 4, 5, 6, 7, 8, 9],
        "15 минут вставлены после 10, кода 10 в списке нет"
    );
    let speed = add_value_items(&a, 9, true);
    assert_eq!(
        speed.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    let limit = add_value_items(&a, 8, false);
    assert_eq!(limit[8].1, "8000 юнитов");
    assert_eq!(limit[0].1, "Без ограничения");
}

/// Мирное время: минуты по возрастанию, «зарезервированного» кода 10 нет.
#[test]
fn peacetime_order_inserts_fifteen_after_ten() {
    assert_eq!(PEACETIME_ORDER[2], 11, "15 минут сразу за 10");
    assert!(!PEACETIME_ORDER.contains(&10), "reserved-код не показываем");
    let mins: Vec<u64> = PEACETIME_ORDER
        .iter()
        .map(|c| sim::peacetime::minutes(*c))
        .collect();
    assert_eq!(mins[..3], [0, 10, 15]);
    assert!(mins.windows(2).all(|w| w[0] < w[1]), "{mins:?}");
    assert_eq!(*mins.last().unwrap(), 240);
}

/// Команда: «-» — это ПЕРСОНАЛЬНАЯ команда `12 + ind + 1`, показывается
/// как «-» при любом `team > 4` (§6).
#[test]
fn dash_team_is_personal_number() {
    let mut lobby = LobbyState::default();
    apply_pick(&mut lobby, Combo::Team(3), 0);
    assert_eq!(lobby.slots[3].team, 16, "12 + 3 + 1");
    assert_eq!(team_label(16), "-");
    assert_eq!(team_index(16), 0);
    apply_pick(&mut lobby, Combo::Team(3), 2);
    assert_eq!(lobby.slots[3].team, 2);
    assert_eq!(team_label(2), "2");
    assert_eq!(team_index(2), 2);
    assert_eq!(team_label(0), "-", "обнулённая запись тоже «сам за себя»");
}

/// Уникальность цвета (§7): ЛКМ — вперёд по кругу 0..11, ПКМ — назад,
/// занятые перескакиваются, после нормализации дублей нет.
#[test]
fn colors_stay_unique_around_the_ring() {
    let mut slots: Vec<Slot> = (0..MAX_PLAYER_COUNT).map(Slot::empty).collect();
    for s in slots.iter_mut().take(3) {
        s.exists = true;
    }
    // Слот 0 (цвет 0) вперёд: 1 и 2 заняты, свободен 3.
    assert_eq!(check_double_color(&slots, 0, 0, true, true), 3);
    // Он же назад: 11 свободен.
    assert_eq!(check_double_color(&slots, 0, 0, true, false), 11);
    // Круг ровно 12 цветов: с 11 вперёд — на 0, но 0 занят слотом 0.
    slots[3].exists = true;
    slots[3].color = 11;
    assert_eq!(check_double_color(&slots, 3, 11, true, true), 3);
    // Нормализация разводит дубликаты.
    let mut dup: Vec<Slot> = (0..MAX_PLAYER_COUNT).map(Slot::empty).collect();
    for s in dup.iter_mut().take(4) {
        s.exists = true;
        s.color = 5;
    }
    normalize_colors(&mut dup);
    let used: Vec<u8> = dup.iter().filter(|s| s.exists).map(|s| s.color).collect();
    let mut sorted = used.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), used.len(), "дублей нет: {used:?}");
    assert!(used.iter().all(|c| *c < playercolor::SELECTABLE_COLORS));
}

/// Потолок в 8 играющих (§4.5): девятый ИИ не добавляется.
#[test]
fn ninth_player_cannot_be_added() {
    let mut lobby = LobbyState::default();
    for i in 2..MAX_NON_SPECTATORS {
        apply_pick(&mut lobby, Combo::Ai(i), 1);
    }
    assert_eq!(lobby.playing(), MAX_NON_SPECTATORS);
    assert!(!lobby.can_add_player());
    // Девятая строка оффлайн не показывается вовсе, но и через модель
    // добавить нельзя.
    apply_pick(&mut lobby, Combo::Ai(8), 1);
    assert_eq!(lobby.playing(), MAX_NON_SPECTATORS);
    // Уровень уже существующего ИИ меняется при полном лобби.
    apply_pick(&mut lobby, Combo::Ai(2), 5);
    assert_eq!(lobby.slots[2].ai_difficulty, 4);
}

/// M4-S3. Создаём дерево экрана без окна и подаём нажатия на его реальные
/// кнопки. Проверяем также, что место LAN после выбора остаётся редактируемым.
#[test]
fn lan_role_button_reaches_match_and_stays_editable() {
    fn press(app: &mut App, predicate: impl Fn(&LobbyClick) -> bool) {
        let world = app.world_mut();
        let mut query = world.query_filtered::<(&LobbyClick, &mut Interaction), With<Button>>();
        let mut hits = 0;
        for (click, mut state) in query.iter_mut(world) {
            if predicate(click) {
                *state = Interaction::Pressed;
                hits += 1;
            }
        }
        assert_eq!(hits, 1);
        app.update();
    }

    let mut menu = MenuState::new(false);
    menu.screen = Screen::Custom;
    let mut app = App::new();
    app.insert_resource(menu)
        .insert_resource(GameDirRes(None))
        .insert_resource(UiFont(default()))
        .init_resource::<BitFonts>()
        .init_resource::<HudAtlasRes>()
        .init_resource::<Assets<Image>>()
        .init_resource::<LobbyState>()
        .init_resource::<crate::settings::SettingsStore>()
        .add_systems(Update, (buttons, sync).chain());
    app.update();
    let open = |c: &LobbyClick| matches!(c, LobbyClick::Open(Combo::Ai(1)));
    press(&mut app, open);
    press(&mut app, |c| {
        matches!(c, LobbyClick::Pick(Combo::Ai(1), LAN_PLAYER))
    });
    let world = app.world_mut();
    let lobby = world.resource::<LobbyState>();
    let args = to_host_args(lobby, 7777, 12345);
    assert!(!lobby.online);
    assert!(args.lan);
    assert_eq!(args.scenario, server::Scenario::Match);
    assert_eq!(args.lobby.slots.len(), 2);
    for (i, slot) in args.lobby.slots.iter().enumerate() {
        assert_eq!(usize::from(slot.owner), i);
        assert_eq!(slot.bot, None);
    }
    let mut labels = world.query::<&crate::bitfont::BitText>();
    assert!(labels.iter(world).any(|s| s.text == "Игрок LAN"));
    let mut actions = world.query_filtered::<&LobbyClick, With<Button>>();
    assert!(!actions
        .iter(world)
        .any(|c| matches!(c, LobbyClick::Open(Combo::Ai(0)))));
    assert!(actions.iter(world).any(|c| matches!(c, LobbyClick::Start)));
    press(&mut app, open);
    press(&mut app, |c| matches!(c, LobbyClick::Pick(Combo::Ai(1), 5)));
    let args = to_host_args(app.world().resource::<LobbyState>(), 7777, 12345);
    assert_eq!(args.lobby.slots[1].bot, Some(4));
}

/// Штатные раскладка, стек и фокус Bevy без Winit и GPU. Проверяем, что
/// седьмой пункт раскрытого списка получает клик поверх соседних кнопок.
#[test]
fn lan_role_is_reachable_by_mouse_in_second_and_last_rows() {
    use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
    use bevy::input::{mouse::MouseButtonInput, ButtonState, InputPlugin};
    use bevy::window::{PrimaryWindow, WindowPlugin};

    let mut menu = MenuState::new(false);
    menu.screen = Screen::Custom;
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        InputPlugin,
        WindowPlugin {
            primary_window: Some(Window {
                resolution: (1920, 1023).into(),
                ..default()
            }),
            ..default()
        },
        AssetPlugin::default(),
        ImagePlugin::default(),
        bevy::mesh::MeshPlugin,
        bevy::camera::CameraPlugin,
        bevy::text::TextPlugin,
        bevy::ui::UiPlugin,
        DefaultPickingPlugins,
    ))
    .init_resource::<Assets<TextureAtlasLayout>>()
    .insert_resource(menu)
    .insert_resource(GameDirRes(None))
    .insert_resource(UiFont(default()))
    .init_resource::<BitFonts>()
    .init_resource::<HudAtlasRes>()
    .init_resource::<LobbyState>()
    .init_resource::<crate::settings::SettingsStore>()
    .add_systems(Update, (buttons, sync).chain());
    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    world.spawn((
        Camera2d,
        Camera {
            computed: ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(1920, 1023),
                    scale_factor: 1.0,
                }),
                ..default()
            },
            ..default()
        },
    ));
    app.update();
    let click = |app: &mut App, y: f32| {
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(623.0, y)));
        for state in [ButtonState::Pressed, ButtonState::Released] {
            app.world_mut().write_message(MouseButtonInput {
                window,
                state,
                button: MouseButton::Left,
            });
            app.update();
        }
    };
    for (i, y) in [(1, 280.0), (7, 454.0)] {
        for (dy, role) in [
            (179.0, LAN_PLAYER),
            (154.0, 5),
            (29.0, 0),
            (179.0, LAN_PLAYER),
        ] {
            click(&mut app, y);
            assert_eq!(
                app.world().resource::<LobbyState>().open,
                Some(Combo::Ai(i))
            );
            click(&mut app, y + dy);
            let lobby = app.world().resource::<LobbyState>();
            assert_eq!(lobby.open, None);
            assert_eq!(role_tag(&lobby.slots[i]), role);
        }
    }
    let args = to_host_args(app.world().resource::<LobbyState>(), 7777, 12345);
    let roles: Vec<_> = args.lobby.slots.iter().map(|s| (s.owner, s.bot)).collect();
    assert_eq!(roles, [(0, None), (1, None), (7, None)]);
}

#[test]
fn full_lobby_switches_lan_role_without_resetting_player_choices() {
    let mut lobby = LobbyState::default();
    let host = lobby.slots[0].clone();
    for tag in [0, 1, LAN_PLAYER] {
        apply_pick(&mut lobby, Combo::Ai(0), tag);
    }
    assert_eq!(lobby.slots[0], host);
    for i in 2..MAX_NON_SPECTATORS {
        apply_pick(&mut lobby, Combo::Ai(i), LAN_PLAYER);
    }
    assert!(!lobby.can_add_player());
    apply_pick(&mut lobby, Combo::Ai(8), LAN_PLAYER);
    assert!(!lobby.slots[8].exists);
    apply_pick(&mut lobby, Combo::Nation(7), 5);
    apply_pick(&mut lobby, Combo::Team(7), 2);
    lobby.slots[7].color = 9;
    for (tag, bot) in [(3, Some(2)), (LAN_PLAYER, None)] {
        apply_pick(&mut lobby, Combo::Ai(7), tag);
        assert_eq!(lobby.playing(), MAX_NON_SPECTATORS);
        let args = to_host_args(&lobby, 7777, 42);
        let slot = &args.lobby.slots[7];
        assert_eq!((slot.owner, slot.cid, slot.team, slot.color), (7, 5, 2, 9));
        assert_eq!(slot.bot, bot);
    }
    apply_pick(&mut lobby, Combo::Ai(7), 0);
    assert_eq!(lobby.slots[7], Slot::empty(7));
    assert!(lobby.can_add_player());
}

/// Умолчания первого запуска (§12): слот 0 — человек, слот 1 — ИИ, нации
/// «Случайно», цвет = индекс, рельеф 3, ресурсы 2, залежи 1, союзники 1.
#[test]
fn defaults_match_the_original() {
    let l = LobbyState::default();
    assert_eq!(l.rows(), OFFLINE_ROWS);
    assert!(l.slots[0].exists && !l.slots[0].ai);
    assert!(l.slots[1].exists && l.slots[1].ai);
    assert_eq!(l.slots[1].ai_difficulty, 0);
    assert!(!l.slots[2].exists);
    assert!(l.slots.iter().all(|s| s.cid == RANDOM_CID));
    assert!(l.slots.iter().enumerate().all(|(i, s)| s.color == i as u8));
    assert_eq!(l.gen.season, SEASON_SUMMER);
    assert_eq!(l.gen.terrain_type, 0);
    assert_eq!(l.gen.relief_type, 3);
    assert_eq!(l.gen.resource_start, 2);
    assert_eq!(l.gen.resource_mines, 1);
    assert_eq!(l.gen.map_size, 0);
    assert_eq!(l.add.teams, 1);
    assert_eq!(l.add.active_option, 0);
    assert_eq!(l.add.gamespeed, 2);
    assert!(!l.online, "сетевой слой построен, но выключен (§23.4)");
}

/// Цвет, выбранный флажком лобби, доезжает до партии: [`match_colors`]
/// отдаёт таблицу на 12 сторон, строки экрана — как на экране, хвост и
/// наёмник — умолчанием карты (`map.script:123, 136-137`).
#[test]
fn chosen_colors_travel_to_the_match() {
    let mut lobby = LobbyState::default();
    // Умолчание — «цвет = индекс» у всех 12 сторон.
    assert_eq!(match_colors(&lobby), playercolor::default_colors());
    // Клик ЛКМ по флажку слота 0: занят цвет 1 (слот 1 существует), значит
    // 0 → 2, и в партию уезжает именно 2.
    color_step(&mut lobby, 0, true);
    let colors = match_colors(&lobby);
    assert_eq!(colors.len(), usize::from(playercolor::MAX_PLAYERS));
    assert_eq!(colors[0], 2, "цвет слота 0 после шага через занятый 1");
    assert_eq!(colors[1], 1, "чужой слот не сдвинулся");
    // Строк оффлайн 8: стороны 8..11 держат умолчание, наёмник — 12.
    assert_eq!(&colors[8..], &[8, 9, 10, 12]);
    assert_eq!(
        colors[usize::from(playercolor::MERCENARY_SIDE)],
        12,
        "наёмник коричневый всегда"
    );
}

/// Гейты DLC в списке наций (`nations.md` §4): без `exp1` Шотландии нет,
/// с ним есть; `dlc2/3/4` в обычной игре не гейтят ничего (ветка
/// `or (not _net_IsReplay)`), а `mis`, `tat`, `lit` не играбельны никогда.
#[test]
fn dlc_gates_only_scotland_in_a_normal_game() {
    let none = playable_nations(data::nation::dlc::NONE);
    let all = playable_nations(data::nation::dlc::ALL);
    assert!(!none.contains(&21), "sco требует exp1 обязательно");
    assert!(all.contains(&21));
    assert_eq!(none.len() + 1, all.len(), "разница ровно в Шотландии");
    // Только exp1 — и Шотландия уже доступна, остальные DLC ни при чём.
    assert!(playable_nations(data::nation::dlc::EXP1).contains(&21));
    for cid in [12u8, 22, 23] {
        assert!(!all.contains(&cid), "cid {cid} не играбелен ни с чем");
    }
    // Нации 13..20 (DLC-шные) доступны и без единого DLC.
    for cid in 13..=20u8 {
        assert!(none.contains(&cid), "cid {cid} доступен без DLC");
    }
    // 24 нации всего, из них играбельных с полным набором — 21.
    assert_eq!(data::nation::NUM_COUNTRIES, 24);
    assert_eq!(all.len(), 21);
}

/// «Случайно» в нациях разыгрывается ЧЕСТНО и детерминированно от сида:
/// один бросок на слот, только играбельные, повторы допускаются.
#[test]
fn random_nations_are_rolled_for_real() {
    let mut lobby = LobbyState::default();
    for i in 2..6 {
        apply_pick(&mut lobby, Combo::Ai(i), 1);
    }
    let avail = playable_nations(lobby.dlcs);
    let a = resolve_random_nations(&lobby.slots, lobby.dlcs, 7);
    let b = resolve_random_nations(&lobby.slots, lobby.dlcs, 7);
    assert_eq!(a, b, "один сид — один результат");
    for (i, cid) in a.iter().enumerate() {
        match cid {
            Some(c) => {
                assert!(lobby.slots[i].exists);
                assert!(avail.contains(c), "нация {c} играбельна");
            }
            None => assert!(!lobby.slots[i].exists),
        }
    }
    // Разные сиды дают разные раскладки (иначе это заглушка).
    let seeds: Vec<Vec<Option<u8>>> = (0..8)
        .map(|s| resolve_random_nations(&lobby.slots, lobby.dlcs, s))
        .collect();
    assert!(seeds.windows(2).any(|w| w[0] != w[1]), "не константа");
    // Явно выбранная нация не трогается.
    lobby.slots[0].cid = 5;
    assert_eq!(
        resolve_random_nations(&lobby.slots, lobby.dlcs, 7)[0],
        Some(5)
    );
}

/// «Случайно» в типе карты, рельефе, залежах, сезоне И стартовых ресурсах
/// разыгрывает ЯДРО: лобби через себя пропускает сырые теги (П23).
/// Проверяем именно сквозной путь «экран → HostArgs → MatchSetup».
#[test]
fn random_generator_settings_are_rolled_by_the_core() {
    let mut lobby = LobbyState {
        gen: GenSettings {
            season: SEASON_RANDOM,
            terrain_type: TERRAIN_TYPES as u8,
            relief_type: RELIEF_TYPES as u8,
            resource_start: RESOURCE_STARTS as u8,
            resource_mines: RESOURCE_MINES as u8,
            map_size: 0,
        },
        // Без DLC сезон всегда лето (donewgame.inc:126).
        dlcs: 0,
        ..LobbyState::default()
    };
    for seed in 0..64u64 {
        let args = to_host_args(&lobby, 7777, seed);
        let setup = args.lobby.to_setup(args.seed, args.ticks, args.set);
        let r = setup.map_options();
        assert!((r.terrain_type as usize) < TERRAIN_TYPES);
        assert!((r.relief_type as usize) < RELIEF_TYPES);
        assert!((r.resource_mines as usize) < RESOURCE_MINES);
        assert_eq!(
            setup.resource_start, RESOURCE_STARTS as u8,
            "тег стартовых ресурсов уезжает ядру нетронутым"
        );
        assert_eq!(r.season, sim::start::SEASON_SUMMER, "без DLC — лето");
    }
    // Ядро действительно бросает: все четыре набора казны достижимы.
    let starts: std::collections::BTreeSet<u8> = (0..200u64)
        .map(|s| sim::start::resolve_resource_start(RESOURCE_STARTS as u8, s))
        .collect();
    assert_eq!(
        starts,
        [0u8, 1, 2, 3].into_iter().collect(),
        "ресурсы «Случайно» — не константа «Миллионы»"
    );
    // С обоими DLC выпадают все три сезона.
    lobby.dlcs = data::nation::dlc::ALL;
    let seasons: std::collections::BTreeSet<i8> = (0..200u64)
        .map(|s| {
            let args = to_host_args(&lobby, 7777, s);
            args.lobby
                .to_setup(args.seed, args.ticks, args.set)
                .map_options()
                .season
        })
        .collect();
    assert_eq!(seasons.len(), 3, "{seasons:?}");
    // Выбранное игроком значение не трогается ни лобби, ни ядром.
    lobby.gen = GenSettings::default();
    let args = to_host_args(&lobby, 7777, 1);
    let fixed = args
        .lobby
        .to_setup(args.seed, args.ticks, args.set)
        .map_options();
    assert_eq!(fixed.terrain_type, GenSettings::default().terrain_type);
    assert_eq!(fixed.relief_type, GenSettings::default().relief_type);
    assert_eq!(fixed.resource_mines, GenSettings::default().resource_mines);
    assert_eq!(i32::from(fixed.season), GenSettings::default().season);
}

/// `lobby-fixes` п.3: готовность нулевого слота считается (оригинал начинал
/// проверку с первого и стартовал без готовности хоста).
#[test]
fn readiness_counts_slot_zero() {
    let mut slots: Vec<Slot> = (0..MAX_PLAYER_COUNT).map(Slot::empty).collect();
    for s in slots.iter_mut().take(3) {
        s.exists = true;
    }
    slots[1].ready = true;
    slots[2].ready = true;
    assert!(!all_ready(&slots, OFFLINE_ROWS), "слот 0 не готов");
    slots[0].ready = true;
    assert!(all_ready(&slots, OFFLINE_ROWS));
    // ИИ в проверке не участвует.
    slots[3].exists = true;
    slots[3].ai = true;
    assert!(all_ready(&slots, OFFLINE_ROWS));
}

/// Обрезка длинной строки селектора (`:988-1002`): режем с конца и
/// дописываем «...».
#[test]
fn selector_row_is_truncated_with_ellipsis() {
    // Ширина «символ = 10 px» — считать проще, суть та же.
    let m = |s: &str| s.chars().count() as f32 * 10.0;
    assert_eq!(truncate_to_width("коротко", 100.0, m), "коротко");
    let long = "Стартовые опции: Множество крестьян";
    let cut = truncate_to_width(long, 100.0, m);
    assert!(cut.ends_with("..."), "{cut}");
    assert_eq!(cut.chars().count(), 13, "10 символов + «...»");
    assert!(long.starts_with(&cut[..cut.len() - 3]));
}

#[test]
fn century18_solo_preserves_all_tags_across_reopening_and_start() {
    use sim::start::Century18;

    let mut lobby = LobbyState::default();
    lobby.open_solo();
    let settings = crate::settings::SettingsStore::default();
    assert_eq!(lobby.add.century18, 0);
    assert_eq!(
        add_value_items(&atlas(), 4, false)[1],
        (1, "Никогда".into())
    );
    for (tag, expected) in [
        (1, Century18::No),
        (2, Century18::With),
        (0, Century18::Default),
    ] {
        lobby.pick(Combo::AddSelector, 4);
        lobby.pick(Combo::AddValue, tag);
        assert_eq!(add_value_tag(&lobby.add, 4), tag);
        let args = start_args(&lobby, 7777, 42, &settings, "settings.ron".as_ref());
        assert_eq!(args.lobby.century18, expected);
        let setup = args.lobby.to_setup(args.seed, args.ticks, args.set);
        assert_eq!(setup.century18, expected);

        lobby.last_started = Some((lobby.slots.clone(), lobby.gen, lobby.add));
        lobby.open_solo();
        assert_eq!(add_value_tag(&lobby.add, 4), tag);
    }
}

#[test]
fn capture_and_allies_picks_reach_match_setup() {
    let mut lobby = LobbyState::default();
    let settings = crate::settings::SettingsStore::default();
    assert_eq!(lobby.add.capture, 0);
    // Переключаем обе строки на каждом шаге, включая возврат к нулю.
    for capture in [1, 2, 3, 0] {
        for allies in [0, 1] {
            apply_pick(&mut lobby, Combo::AddSelector, 5);
            apply_pick(&mut lobby, Combo::AddValue, capture);
            apply_pick(&mut lobby, Combo::AddSelector, 7);
            apply_pick(&mut lobby, Combo::AddValue, allies);
            let args = start_args(&lobby, 7777, 12345, &settings, "settings.ron".as_ref());
            let setup = args.lobby.to_setup(args.seed, args.ticks, args.set);
            assert_eq!(i32::from(setup.capture), capture);
            assert_eq!(i32::from(setup.spawn_allies), allies);
        }
    }
}

#[test]
fn adviser_option_depends_on_expansion_and_role() {
    let mut lobby = LobbyState {
        dlcs: data::nation::dlc::EXP1,
        ..LobbyState::default()
    };
    lobby.open_solo();
    assert_eq!(lobby.add_option_count(), 11);
    apply_pick(&mut lobby, Combo::AddSelector, 10);
    assert_eq!(lobby.add.adviser, 0);
    lobby.last_started = Some((lobby.slots.clone(), lobby.gen, lobby.add));

    // Гость без exp1 видит принятое значение. При открытии Solo тот же
    // профиль должен убрать строку, в том числе при восстановлении выбора.
    lobby.dlcs = data::nation::dlc::NONE;
    lobby.online = true;
    assert_eq!(lobby.add_option_count(), 11);
    assert_eq!(lobby.add.adviser, 0);
    lobby.open_solo();
    assert_eq!(lobby.add_option_count(), 10);
    assert_eq!(lobby.add.adviser, 1);
    assert_eq!(lobby.add.active_option, 9);
    apply_pick(&mut lobby, Combo::AddValue, 2);
    assert_eq!(lobby.add.gamespeed, 2);
    assert_eq!(lobby.add.adviser, 1);
}

#[test]
fn new_match_starts_very_fast_and_obeys_lobby_speed() {
    let mut lobby = LobbyState::default();
    lobby.open_solo();
    assert_eq!(to_host_args(&lobby, 7777, 42).speed_factor(), 14);
    lobby.add.active_option = 9;
    for (index, factor) in [(0, 7), (1, 10), (2, 14)] {
        apply_pick(&mut lobby, Combo::AddValue, index);
        assert_eq!(to_host_args(&lobby, 7777, 42).speed_factor(), factor);
    }
}

/// Выбор игрока доезжает до параметров хоста: сценарий — настоящая партия,
/// слоты по индексам, опции на местах, «Случайно» разрешено в нацию.
#[test]
fn choice_reaches_host_args() {
    let mut lobby = LobbyState::default();
    lobby.slots[0].cid = 5; // ukr
    apply_pick(&mut lobby, Combo::Team(0), 1);
    lobby.slots[1].cid = 10; // tur
    apply_pick(&mut lobby, Combo::Team(1), 2);
    apply_pick(&mut lobby, Combo::Ai(2), 3); // ИИ уровня hard
    lobby.add.starting_units = 4;
    lobby.gen.resource_start = 3;
    lobby.add.peacetime = 11;
    lobby.add.century18 = 2; // «Сразу»
    lobby.add.limit = 5;
    lobby.gen.map_size = 1; // «Большой 2x»
    lobby.gen.terrain_type = 8; // «Реки»
    lobby.gen.relief_type = 2;
    lobby.gen.resource_mines = 0; // «Мало»
    lobby.gen.season = SEASON_WINTER;
    lobby.dlcs = data::nation::dlc::ALL;
    lobby.add.teams = 0; // «Союзники: как есть» — не умолчание «рядом»
    let args = to_host_args(&lobby, 7777, 12345);
    // N-C126: выбор «Союзники» доезжает до генератора
    // (`additional.teams` → `spawn_allies`, dmscript.global:1086-1087).
    assert_eq!(args.lobby.spawn_allies, 0);
    assert_eq!(args.scenario, server::Scenario::Match);
    assert_eq!(args.seed, 12345);
    assert_eq!(args.set, 4);
    assert!(args.lan);
    assert_eq!(args.lobby.slots.len(), 3, "три занятых слота");
    assert_eq!(args.lobby.slots[0].owner, 0);
    assert_eq!(args.lobby.slots[0].cid, 5);
    assert_eq!(args.lobby.slots[0].team, 1);
    assert_eq!(args.lobby.slots[1].cid, 10);
    assert_eq!(args.lobby.slots[2].owner, 2, "третий слот — ИИ");
    assert_eq!(args.lobby.resource_start, 3);
    assert_eq!(args.lobby.peacetime, 11);
    assert_eq!(args.lobby.century18, sim::start::Century18::With);
    assert_eq!(args.lobby.population_limit, 5);
    assert_eq!(args.lobby.map_size, 480);
    // Опции генератора (П23): доезжают до хоста, а не теряются.
    assert_eq!(args.lobby.terrain_type, 8);
    assert_eq!(args.lobby.relief_type, 2);
    assert_eq!(args.lobby.resource_mines, 0);
    assert_eq!(args.lobby.season, 2);
    assert_eq!(args.lobby.dlcs, data::nation::dlc::ALL);
    // Уровень ИИ слота едет флагом бота (решение владельца 13.08: бота в
    // списке лобби нет, но выбранный уровень обязан доехать).
    assert_eq!(args.lobby.slots[0].bot, None);
    // Тег 3 комбобокса ИИ = `aidifficulty` 2 («Тяжелый»): нулевой пункт
    // списка — «Свободный слот», отсюда сдвиг на единицу.
    assert_eq!(args.lobby.slots[2].bot, Some(2), "третий слот — ИИ hard");
    // Тот же путь, что у хоста: опции доезжают до MatchSetup ядра.
    let setup = args.lobby.to_setup(args.seed, args.ticks, args.set);
    assert_eq!(setup.slots[0].cid, 5);
    assert_eq!(setup.starting_units, 4);
    assert_eq!(setup.century18, sim::start::Century18::With);
    assert_eq!(setup.map_size, 480);
    // Выбранное игроком проходит розыгрыш «Случайно» насквозь.
    let gen = setup.map_options();
    assert_eq!(gen.terrain_type, 8);
    assert_eq!(gen.relief_type, 2);
    assert_eq!(gen.resource_mines, 0);
    assert_eq!(gen.season, sim::start::SEASON_WINTER);
}

/// «Случайно» в опциях генератора едет хосту СЫРЫМ тегом: розыгрыш —
/// работа ядра, иначе бросок не попал бы в снапшот и state-hash (П23).
#[test]
fn random_generator_options_travel_raw() {
    let lobby = LobbyState {
        dlcs: data::nation::dlc::ALL,
        gen: GenSettings {
            terrain_type: TERRAIN_TYPES as u8, // «Случайно»
            relief_type: RELIEF_TYPES as u8,
            resource_mines: RESOURCE_MINES as u8,
            season: SEASON_RANDOM,
            ..GenSettings::default()
        },
        ..LobbyState::default()
    };
    let args = to_host_args(&lobby, 7777, 4242);
    assert_eq!(args.lobby.terrain_type, sim::start::TERRAIN_TYPE_RANDOM);
    assert_eq!(args.lobby.relief_type, sim::start::RELIEF_TYPE_RANDOM);
    assert_eq!(args.lobby.resource_mines, sim::start::RESOURCE_MINES_RANDOM);
    assert!(args.lobby.season < 0);
    // А ядро их разыгрывает — и получает настоящие значения.
    let gen = args
        .lobby
        .to_setup(args.seed, args.ticks, args.set)
        .map_options();
    assert!(gen.terrain_type < sim::start::TERRAIN_TYPE_RANDOM);
    assert!(gen.relief_type < sim::start::RELIEF_TYPE_RANDOM);
    assert!(gen.resource_mines < sim::start::RESOURCE_MINES_RANDOM);
    assert!(gen.season >= 0);
}

/// Фон комбобокса детерминирован (ключ 260 оригинала) и лежит в 1..6.
#[test]
fn combobox_background_is_deterministic() {
    let a: Vec<u8> = (0..40).map(combo_background).collect();
    let b: Vec<u8> = (0..40).map(combo_background).collect();
    assert_eq!(a, b);
    assert!(a.iter().all(|n| (1..=6).contains(n)), "{a:?}");
    assert!(a.iter().any(|n| *n != a[0]), "не одна и та же картинка");
}

/// Раскладка окна: строки игроков, правая колонка и пустая панель не
/// выходят за окно 1038×750, шаг строки — 29.
#[test]
fn layout_fits_the_window() {
    assert_eq!(row_y(0), 103.0);
    assert_eq!(row_y(1), 132.0);
    assert_eq!(row_y(OFFLINE_ROWS - 1), 306.0);
    assert_eq!(settings_y(5) - settings_y(4), ROW_STEP);
    assert_eq!(settings_y(7), 306.0, "селектор доп. опций");
    assert_eq!(settings_y(8), 335.0, "список значений");
    let right = |x: f32, w: f32| x + w;
    assert!(right(COL_COLOR_X, COLOR_W) < WINDOW_W);
    assert!(right(SETTINGS_COMBO_X, SETTINGS_COMBO_W) < WINDOW_W);
    assert!(right(ADD_SELECTOR_X, ADD_SELECTOR_W) < WINDOW_W);
    assert!(right(ADD_VALUES_X, ADD_VALUES_W) < WINDOW_W);
    // Пустая панель `s_6` — (674, 384), 303×254 (§18 п. 8).
    assert_eq!(EMPTY_PANEL, (674.0, 384.0, 303.0, 254.0));
    // Центр окна считается ЦЕЛЫМИ, как `_gui_CreateParent`: на клиентской
    // области 1920×1025 оригинал ставит окно ровно в (441, 137) — это
    // измерено на эталоне владельца (металлические линии и флажок цвета).
    assert_eq!(window_origin((1920.0, 1025.0)), (441.0, 137.0));
    assert_eq!(window_origin((1038.0, 750.0)), (0.0, 0.0));
    assert_eq!(
        window_origin((800.0, 600.0)),
        (0.0, 0.0),
        "окно больше экрана"
    );
    assert!(right(EMPTY_PANEL.0, EMPTY_PANEL.2) < WINDOW_W);
    assert!(EMPTY_PANEL.1 + EMPTY_PANEL.3 < WINDOW_H);
    // Нижний ряд кнопок целиком в окне.
    let left = WINDOW_W / 2.0 - BTN_DX - BTN_W / 2.0;
    assert!(left > 0.0 && left + BTN_W < WINDOW_W);
    // Раскрытый список наций (22 строки по 25) помещается под полем.
    let dropdown = widgets::combobox_dropdown_height(25.0, 22, 0);
    assert!(row_y(0) + 24.0 + widgets::COMBOBOX_LIST_OFFSET_Y + dropdown < WINDOW_H);
}
