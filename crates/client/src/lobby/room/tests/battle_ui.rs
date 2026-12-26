//! Два сетевых клиента. После старта комнаты ввод идёт через виртуальные окна Bevy.
use super::*;
use crate::{
    camera, endgame, fow,
    game::{self, Game, NetRes},
    input, pause, resbar, stats_flow,
    unitpanel::{self, GridSlot, SlotAction},
    AppState,
};
use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo},
    ecs::system::RunSystemOnce,
    input::{
        keyboard::{Key, KeyboardInput},
        mouse::MouseButtonInput,
        ButtonState, InputPlugin,
    },
    window::{PrimaryWindow, WindowPlugin},
};
use sim::economy::{RES_FOOD, RES_WOOD};
use std::{env, fs, process, time::SystemTime};

fn pick(app: &mut App, combo: Combo, tag: i32) {
    for open in [true, false] {
        let w = app.world_mut();
        let mut q = w.query::<(&LobbyClick, &mut Interaction)>();
        let (_, mut it) = q
            .iter_mut(w)
            .find(|(button, _)| match **button {
                LobbyClick::Open(c) => open && c == combo,
                LobbyClick::Pick(c, t) => !open && c == combo && t == tag,
                _ => false,
            })
            .unwrap_or_else(|| panic!("нет {combo:?} {tag} open={open}"));
        *it = Interaction::Pressed;
        app.update();
        app.update();
    }
}

fn setup(app: &mut App) {
    app.add_plugins((
        TransformPlugin,
        InputPlugin,
        WindowPlugin {
            primary_window: Some(Window {
                resolution: (1920, 1080).into(),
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
    .init_resource::<Assets<StandardMaterial>>()
    .init_resource::<crate::render::FogVeilRes>()
    .init_resource::<crate::sound::UiSoundQueue>()
    .init_resource::<crate::logmsg::LogRes>()
    .init_resource::<crate::order_feedback::OrderBrush>()
    .init_resource::<crate::settings::GameOptions>()
    .init_resource::<camera::ScrollProfile>()
    .init_resource::<resbar::IdleRes>()
    .init_resource::<crate::minimap::AlarmWatch>()
    .configure_sets(
        PreUpdate,
        bevy::input::InputSystems.before(input::shortcuts),
    )
    .add_systems(
        Update,
        (
            crate::minimap::visibility,
            ((
                (unitpanel::click, unitpanel::place, unitpanel::wall_input)
                    .chain()
                    .run_if(endgame::closed),
                unitpanel::build_hotkey,
            )
                .chain()
                .run_if(crate::replay_menu::playing))
            .run_if(stats_flow::closed)
            .run_if(pause::trade::closed),
            crate::minimap::click
                .run_if(endgame::closed)
                .run_if(stats_flow::closed)
                .run_if(pause::trade::closed),
            resbar::idle_scan,
            input::select_system,
            input::orders_system
                .run_if(stats_flow::closed)
                .run_if(crate::replay_menu::playing),
        )
            .chain()
            .after(endgame::keys)
            .before(game::pump)
            .run_if(in_state(AppState::Game)),
    )
    .add_systems(
        Update,
        (
            fow::update,
            camera::rig,
            crate::minimap::update,
            unitpanel::update,
        )
            .chain()
            .after(game::pump)
            .run_if(in_state(AppState::Game)),
    );
    let w = app.world_mut();
    w.run_system_once(camera::setup).unwrap();
    w.run_system_once(unitpanel::setup).unwrap();
    w.run_system_once(crate::minimap::setup).unwrap();
    // Без RenderPlugin размер окна и матрицу проекции сообщает стенд.
    for (mut c, mut p) in w.query::<(&mut Camera, &mut Projection)>().iter_mut(w) {
        p.update(1920., 1080.);
        c.computed = ComputedCameraValues {
            target_info: Some(RenderTargetInfo {
                physical_size: UVec2::new(1920, 1080),
                scale_factor: 1.,
            }),
            clip_from_view: p.get_clip_from_view(),
            ..default()
        };
    }
    app.update();
    app.update();
}

fn window(w: &mut World) -> Entity {
    w.query_filtered::<Entity, With<PrimaryWindow>>()
        .single(w)
        .unwrap()
}

fn keys(app: &mut App, codes: &[KeyCode]) {
    for state in [ButtonState::Pressed, ButtonState::Released] {
        let w = app.world_mut();
        let window = window(w);
        for &key_code in codes {
            w.write_message(KeyboardInput {
                key_code,
                logical_key: Key::Unidentified(bevy::input::keyboard::NativeKey::Unidentified),
                state,
                text: None,
                repeat: false,
                window,
            });
        }
        app.update();
    }
}

fn mouse(app: &mut App, pos: Vec2, button: MouseButton, ui: bool) {
    assert!(
        (0.0..1920.).contains(&pos.x) && (0.0..1080.).contains(&pos.y),
        "{pos}"
    );
    let w = app.world_mut();
    let window = window(w);
    w.get_mut::<Window>(window)
        .unwrap()
        .set_cursor_position(Some(pos));
    app.update();
    assert_eq!(app.world().resource::<resbar::UiHover>().over, ui, "{pos}");
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(MouseButtonInput {
            window,
            button,
            state,
        });
        app.update();
    }
}

fn slot(app: &mut App, target: SlotAction) {
    let w = app.world_mut();
    let mut q = w.query::<(&GridSlot, &UiGlobalTransform, &InheritedVisibility)>();
    let pos = q
        .iter(w)
        .find(|(s, _, vis)| vis.get() && s.action() == target)
        .map(|(_, tf, _)| tf.translation)
        .unwrap_or_else(|| {
            panic!(
                "нет {target:?}: {:?}",
                q.iter(w).map(|(s, _, _)| s.action()).collect::<Vec<_>>()
            )
        });
    mouse(app, pos, MouseButton::Left, true);
}

fn sim_world(app: &App) -> &sim::World {
    app.world().resource::<NetRes>().world().unwrap()
}

fn workers(app: &mut App) {
    keys(app, &[KeyCode::ControlLeft, KeyCode::Backquote]);
    let sel = app.world().resource::<input::SelRes>();
    assert!(
        !sel.current.is_empty(),
        "нет выделения {:?}",
        app.world().resource::<Game>().log
    );
}

fn build(app: &mut App, sid: &str) -> u16 {
    let class = sim_world(app)
        .building_classes
        .iter()
        .position(|b| b.sid == sid)
        .unwrap() as u16;
    workers(app);
    slot(app, SlotAction::Construct(class));
    assert_eq!(
        app.world().resource::<unitpanel::PanelRes>().placing,
        Some(class),
        "{sid}"
    );
    let w = app.world_mut();
    let mut cam = w.query_filtered::<(&Camera, &GlobalTransform), With<Camera3d>>();
    let camera = cam.single(w).unwrap();
    let game = w.resource::<Game>();
    let world = w.resource::<NetRes>().world().unwrap();
    let from = world
        .unit(w.resource::<input::SelRes>().current[0])
        .unwrap()
        .pos;
    let mut around: Vec<_> = (-16..=16)
        .flat_map(|x| (-16..=16).map(move |y| from + sim::V2::from_int(x, y)))
        .collect();
    around.sort_by_key(|&p| (p - from).len_sq());
    let (pos, plan) = around
        .into_iter()
        .find_map(|p| {
            let pos = camera
                .0
                .world_to_viewport(camera.1, Vec3::new(p.x.to_num(), 0., p.y.to_num()))
                .ok()?;
            if !(40.0..1880.).contains(&pos.x) || !(110.0..800.).contains(&pos.y) {
                return None;
            }
            let plan = crate::buildings::preview_plan(class, game, world, camera, pos)?;
            plan.ok.then_some((pos, plan))
        })
        .unwrap_or_else(|| panic!("нет места {sid} от {from:?}"));
    eprintln!("{} {sid} {:?}", world.tick, plan.pos);
    mouse(app, pos, MouseButton::Left, false);
    assert!(app
        .world()
        .resource::<unitpanel::PanelRes>()
        .placing
        .is_none());
    class
}

fn until(apps: &mut [App; 2], phase: &str, timeout: u64, done: impl Fn(&App, u8) -> bool) {
    let start = Instant::now();
    while !apps.iter().enumerate().all(|(i, app)| done(app, i as u8)) {
        for app in &mut *apps {
            app.update();
            let g = app.world().resource::<Game>();
            assert_eq!(g.state, net::ClientState::Live, "{phase} {:?}", g.log);
            assert!(!g.host_closed || g.match_over);
        }
        if start.elapsed() > Duration::from_secs(timeout) {
            for app in &*apps {
                let g = app.world().resource::<Game>();
                let w = sim_world(app);
                let side = g.play_side().unwrap();
                eprintln!("{side} t={} {:?} {:?} food efficiency={} wood={} built={} units={} alive={} {:?}",w.tick,g.victory,g.log,w.player(side).efficiency(RES_FOOD),w.stat(side).res_total[RES_WOOD as usize],w.stat(side).produced_buildings.values().sum::<u32>(),w.stat(side).produced_units.values().sum::<u32>(),w.alive_by_owner(side),g.resources);
            }
            panic!("таймаут: {phase}");
        }
        std::thread::sleep(Duration::from_millis(24));
    }
    eprintln!(
        "{phase} t={} {:?}",
        sim_world(&apps[0]).tick,
        start.elapsed()
    );
}

fn construct(apps: &mut [App; 2], suffix: &str) -> [u16; 2] {
    let classes = std::array::from_fn(|i| {
        let sid = if suffix == "mil" {
            sim::nation::mill_sid(i as u8)
        } else {
            format!("{}{suffix}", sim::nation::sid_by_cid(i as u8).unwrap())
        };
        build(&mut apps[i], &sid)
    });
    until(apps, suffix, 100, |app, side| {
        let game = app.world().resource::<Game>();
        game.buildings
            .iter()
            .any(|b| b.owner == side && b.alive && b.class == classes[side as usize] && b.built)
    });
    classes
}

fn select_building(app: &mut App, class: u16) {
    keys(app, &[KeyCode::ControlLeft, KeyCode::KeyB]);
    let side = app.world().resource::<Game>().play_side().unwrap();
    let cid = sim_world(app).player(side).nation;
    slot(app, SlotAction::SelectBuildingType((cid, class)));
    let sel = app.world().resource::<input::SelRes>();
    assert_eq!(sel.buildings.len(), 1);
    assert_eq!(
        sim_world(app).building(sel.buildings[0]).unwrap().class,
        class
    );
}

fn gather(app: &mut App) {
    workers(app);
    let w = app.world_mut();
    let mut cam = w.query_filtered::<(&Camera, &GlobalTransform), With<Camera3d>>();
    let (c, tf) = cam.single(w).unwrap();
    let game = w.resource::<Game>();
    let fog = w.resource::<fow::FowRes>();
    let from = &game.units[w.resource::<input::SelRes>().current[0].index as usize];
    let pos = game
        .nodes
        .iter()
        .filter(|n| n.alive && n.kind == RES_WOOD && fog.shows_world(n.x, n.y))
        .filter_map(|n| {
            let p = c.world_to_viewport(tf, Vec3::new(n.x, 0., n.y)).ok()?;
            ((30.0..1890.).contains(&p.x) && (100.0..800.).contains(&p.y))
                .then_some(((n.x - from.x).powi(2) + (n.y - from.y).powi(2), p))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("дерево в поле зрения")
        .1;
    mouse(app, pos, MouseButton::Right, false);
    let log = &app.world().resource::<Game>().log;
    assert!(
        log.back().is_some_and(|s| s.starts_with("gather")),
        "{log:?}"
    );
}

fn develop(apps: &mut [App; 2]) {
    let start = [0, 1].map(|i| sim_world(&apps[i]).alive_by_owner(i as u8));
    let centers = construct(apps, "cen");
    let mills = construct(apps, "mil");
    let upgrades = [0, 1].map(|cid| format!("{}.1", sim::nation::mill_sid(cid)));
    for i in 0..2 {
        let app = &mut apps[i];
        let w = sim_world(app);
        let worker = w
            .units
            .iter()
            .find(|u| u.alive && u.owner == i as u8)
            .unwrap()
            .class;
        let upgrade = sim::upgrade::def_index(&w.upgrade_defs, i as u8, &upgrades[i]).unwrap();
        select_building(app, centers[i]);
        slot(app, SlotAction::Produce(worker));
        select_building(app, mills[i]);
        slot(app, SlotAction::Upgrade(upgrade));
        gather(app);
    }
    until(apps, "wood, hire, upgrade", 120, |app, side| {
        let w = sim_world(app);
        w.has_upgrade(side, &upgrades[side as usize])
            && w.player(side).efficiency(RES_FOOD) == 240
            && w.alive_by_owner(side) == start[side as usize] + 1
            && w.stat(side).res_total[RES_WOOD as usize] > 0
    });
}

fn march(app: &mut App, goal: Vec2, army_only: bool, count: usize) {
    let all = [KeyCode::ControlLeft, KeyCode::KeyA];
    let army = [KeyCode::ControlLeft, KeyCode::AltLeft, KeyCode::KeyA];
    keys(app, if army_only { &army } else { &all });
    assert_eq!(app.world().resource::<input::SelRes>().current.len(), count);
    keys(app, &[KeyCode::KeyA]);
    assert!(app.world().resource::<input::OrderModes>().attack);
    let w = app.world_mut();
    let mut body=w.query_filtered::<(&UiGlobalTransform,&ComputedNode,&InheritedVisibility),With<crate::minimap::MinimapBody>>();
    let (tf, n, visible) = body.single(w).unwrap();
    assert!(visible.get());
    let game = w.resource::<Game>();
    let pos =
        tf.translation + n.size() * (goal / Vec2::new(game.map_w, game.map_h) - Vec2::splat(0.5));
    mouse(app, pos, MouseButton::Right, true);
    let log = &app.world().resource::<Game>().log;
    assert!(
        log.back()
            .is_some_and(|s| s.starts_with("minimap attack-move")),
        "{log:?}"
    );
}

fn battle(apps: &mut [App; 2], starts: [Vec2; 2]) {
    construct(apps, "bla");
    let barracks = construct(apps, "bar");
    let amounts = [30, 3];
    let classes: [u16; 2] = std::array::from_fn(|i| {
        let app = &mut apps[i];
        select_building(app, barracks[i]);
        let w = sim_world(app);
        let class = w.building_classes[barracks[i] as usize]
            .produces
            .iter()
            .find(|entry| w.classes[entry.class as usize].sid == "pikeman")
            .unwrap()
            .class;
        for _ in 0..amounts[i] {
            slot(app, SlotAction::Produce(class));
        }
        class
    });
    until(apps, "troops", 300, |app, side| {
        let i = side as usize;
        // В статистике новобранец уже есть, пока он ещё выходит из казармы.
        // Ctrl+Alt+A должен увидеть весь отряд, включая последнего бойца.
        let visible = app
            .world()
            .resource::<Game>()
            .units
            .iter()
            .filter(|u| {
                u.owner == side && u.class == classes[i] && u.alive && !u.hidden && !u.birth
            })
            .count();
        sim_world(app).stat(side).produced_unit(classes[i]) == amounts[i]
            && visible == amounts[i] as usize
    });
    let world = sim_world(&apps[0]);
    for side in [0, 1] {
        assert!(world.player(side).in_game() && sim::victory::compute_in_game(world, side));
        assert_eq!(world.victory(side), sim::Victory::None);
    }
    // Каждый игрок сообщает только собственную исходную позицию. Цель — точка на карте.
    let defenders = world.alive_by_owner(1);
    march(
        &mut apps[1],
        starts[1].lerp(starts[0], 0.125),
        false,
        defenders,
    );
    march(&mut apps[0], starts[1], true, amounts[0] as usize);
    until(apps, "battle", 390, |app, _| {
        app.world().resource::<crate::hud::BannerRes>().sim_paused()
    });
    for i in [0, 1] {
        let app = &mut apps[i];
        let w = sim_world(app);
        let g = app.world().resource::<Game>();
        assert!(g.match_over);
        assert_eq!(g.victory, [sim::Victory::Win, sim::Victory::Lose][i]);
        assert_eq!(w.alive_by_owner(1), 0);
        assert_eq!(
            w.stat(1).killed_units.values().sum::<u32>() as usize,
            defenders
        );
        assert!(w.player(i as u8).victory_tick().unwrap() < w.tick);
        keys(app, &[KeyCode::Backspace]);
        let w = app.world_mut();
        let stats = w.resource::<stats_flow::StatsFlow>();
        assert!(stats.open);
        assert_eq!(stats.player, i);
        assert!(w
            .query::<(&stats_flow::StatsAction, &InheritedVisibility)>()
            .iter(w)
            .any(|(a, v)| *a == stats_flow::StatsAction::Exit && v.get()));
    }
}

fn verify(apps: [App; 2], dir: &Path, port: u16) {
    // В LAN даже открытая статистика не останавливает хост. Сравниваем каждый
    // показанный срез с повтором на его тике, а финал — с хешем записи.
    let victory_tick = sim_world(&apps[0]).player(0).victory_tick().unwrap();
    let samples = apps.each_ref().map(|app| {
        let w = sim_world(app);
        for side in [0, 1] {
            assert_eq!(w.player(side).victory_tick(), Some(victory_tick));
        }
        (
            w.tick,
            sim::snapshot::state_hash(w),
            [0, 1].map(|side| w.stat(side).clone()),
        )
    });
    // Закрываем оба приложения штатно, дожидаемся сброса записей HostGuard.
    drop(apps);
    let replay = NetRes::open_replay(&dir.join("host/match-42.replay")).unwrap();
    assert_eq!(replay.seed, 42);
    assert_eq!(replay.start.as_ref().unwrap().bots, [None, None]);
    let hash = replay.expected_hash;
    assert_ne!(hash, 0);
    let mut built = 0;
    let mut produced = 0;
    let mut upgrades = 0;
    let mut gather = 0;
    let mut marches = 0;
    for (_, command) in &replay.commands {
        match command {
            sim::Command::Construct { .. } => built += 1,
            sim::Command::Produce { amount, .. } => produced += amount,
            sim::Command::Upgrade { .. } => upgrades += 1,
            sim::Command::Gather { .. } => gather += 1,
            sim::Command::Move { attack: true, .. } => marches += 1,
            other => panic!("лишняя команда {other:?}"),
        }
    }
    assert_eq!(
        (built, produced, upgrades, gather, marches),
        (8, 35, 2, 2, 2)
    );
    let mut checked = [false; 2];
    let w = replay.run_with(|tick, w| {
        if tick == victory_tick {
            assert_eq!(
                [w.victory(0), w.victory(1)],
                [sim::Victory::Win, sim::Victory::Lose]
            );
        }
        for (i, (at, expected, stats)) in samples.iter().enumerate() {
            if w.tick == *at {
                assert_eq!(
                    sim::snapshot::state_hash(w),
                    *expected,
                    "клиент {i}, тик {at}"
                );
                for side in [0, 1] {
                    assert_eq!(w.stat(side), &stats[side as usize]);
                }
                checked[i] = true;
                eprintln!("client {i} tick={at} hash={expected:016x}");
            }
        }
    });
    assert_eq!(checked, [true; 2]);
    let ticks = w.tick;
    assert_eq!(sim::snapshot::state_hash(&w), hash);
    assert_eq!(
        [w.victory(0), w.victory(1)],
        [sim::Victory::Win, sim::Victory::Lose]
    );
    let mut wood = 0;
    for side in [0, 1] {
        assert_eq!(w.player(side).victory_tick(), Some(victory_tick));
        wood += w.stat(side).res_total[RES_WOOD as usize];
    }
    println!("\nM4_D6_UI_OK ticks={ticks} hash={hash:016x} port={port} built={built} produced={produced} upgrades={upgrades} wood={wood} victory_tick={victory_tick}");
}

fn run(dir: &Path) {
    assert_eq!(env::var("CR_LOOPBACK_ONLY").as_deref(), Ok("1"));
    assert_eq!(env::var_os("CR_RECORD_DIR").unwrap(), dir.join("host"));
    assert!(crate::settings::settings_path().starts_with(dir.join("guest")));
    data::SpecDb::load(Path::new("extracted/units.ron")).unwrap();
    assert!(
        !data::patterns::PatternDb::load(&data::patterns::cache_path())
            .unwrap()
            .stamps
            .is_empty()
    );
    let mut host = rematch::client();
    let mut guest = rematch::client();
    let installation = importer::find_game_dir(None).unwrap();
    for app in [&mut host, &mut guest] {
        app.insert_resource(GameDirRes(Some(installation.clone())));
        let atlas = HudAtlasRes::load(Some(&installation));
        assert!(atlas.is_ready());
        app.insert_resource(atlas);
    }
    let addr = rematch::create(&mut host, 0, 42);
    rematch::join(&mut host, &mut guest, addr, "guest");
    pick(&mut host, Combo::Nation(0), 0);
    pick(
        &mut host,
        Combo::Terrain,
        i32::from(sim::start::TERRAIN_TYPE_RANDOM),
    );
    pick(&mut host, Combo::AddSelector, 5);
    pick(&mut host, Combo::AddValue, 1);
    advance(&mut host, &mut guest, |h, g| {
        h.slots == g.slots && g.add.capture == 1
    });
    pick(&mut guest, Combo::Nation(1), 1);
    advance(&mut host, &mut guest, |h, g| {
        h.slots == g.slots && h.slots[1].cid == 1
    });
    rematch::play(&mut host, &mut guest, addr, "guest");
    setup(&mut host);
    setup(&mut guest);
    let mut apps = [host, guest];
    let starts = [0, 1].map(|i| {
        let w = sim_world(&apps[i]);
        assert_eq!(w.player(i as u8).nation, i as u8);
        assert_eq!(w.capture_option(), 1);
        assert!(w.map.water_field_count() > 0);
        apps[i].world().resource::<camera::CamRig>().focus
    });
    develop(&mut apps);
    eprintln!("M4_D6_ECONOMY_OK ticks={}", sim_world(&apps[0]).tick);
    battle(&mut apps, starts);
    verify(apps, dir, addr.port());
}

#[test]
#[ignore = "M4-D6: установленные данные, два клиента Bevy и UDP loopback"]
fn installed_battle_ui() {
    if let Some(dir) = env::var_os("CR_BATTLE_UI_TEST") {
        run(Path::new(&dir));
        return;
    }
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = env::temp_dir().join(format!("cr-battle-ui-{}-{stamp}", process::id()));
    fs::create_dir(&dir).unwrap();
    let result = process::Command::new(env::current_exe().unwrap())
        .current_dir(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap(),
        )
        .env("CR_BATTLE_UI_TEST", &dir)
        .env("CR_LOOPBACK_ONLY", "1")
        .env("CR_RECORD_DIR", dir.join("host"))
        .env("APPDATA", dir.join("guest"))
        .args([
            "--exact",
            "lobby::room::tests::battle_ui::installed_battle_ui",
            "--ignored",
            "--nocapture",
        ])
        .status();
    fs::remove_dir_all(dir).unwrap();
    assert!(result.unwrap().success());
}
