use super::*;
use crate::perfprobe::{self, VideoOverrides};
use crate::settings::{self, DisplayMode, SettingsScreen, SettingsStore};
use bevy::window::WindowResized;

#[test]
fn all_bench_scenes_fit_the_game_update_order() {
    for name in ["static", "pan", "select", "battle"] {
        let mut app = App::new();
        // Ключевые узлы цепочки main.rs. Строим граф без окна и запуска систем.
        app.insert_resource(FrameProbe {
            threshold_ms: 25.0,
            ..default()
        })
        .add_systems(
            Update,
            (
                input::select_system,
                crate::editor::camera_start,
                perfprobe::mark_camera,
                perfprobe::mark_units,
                crate::loading::hide,
                perfprobe::restart,
            )
                .chain(),
        );
        install(&mut app, name);
        assert!(app.world().resource::<FrameProbe>().bench.is_some());
        app.world_mut().schedule_scope(Update, |world, schedule| {
            schedule
                .initialize(world)
                .unwrap_or_else(|err| panic!("{name}: {err:?}"));
        });
    }
}

fn game_with_unit() -> Game {
    let mut game = Game::new();
    game.map_w = 256.0;
    game.map_h = 116.0;
    game.side = Some(0);
    game.tick = Some(1);
    let mut w = sim::World::new(1, sim::Map::open(256, 116), sim::scenario::m1_classes());
    w.spawn(0, 0, sim::Map::tile_center(8, 8));
    game.units = client::logic::view_units(&w);
    game.interp.resync(game.units.clone());
    game
}

fn sample_app(game: Game) -> (App, Entity) {
    let mut app = App::new();
    app.insert_resource(game)
        .insert_resource(FrameProbe {
            open: true,
            bench: Some(Box::new(Bench::new(Scene::Static))),
            ..default()
        })
        .init_resource::<LoadingRes>()
        .init_resource::<FowRes>()
        .init_resource::<ReliefRes>()
        .init_resource::<SelRes>()
        .init_resource::<CamRig>()
        .add_systems(Startup, camera::setup)
        .add_systems(Update, drive)
        .add_systems(Last, sample);
    let id = app
        .world_mut()
        .spawn((Window::default(), PrimaryWindow))
        .id();
    (app, id)
}

#[test]
fn empty_start_waits_for_the_first_displayed_army_and_keeps_its_first_frame() {
    for scene in [Scene::Static, Scene::Pan, Scene::Select] {
        let mut game = game_with_unit();
        let mut unit = game.units[0];
        unit.x = 58.0;
        unit.y = 58.0;
        game.units.clear();
        game.interp.resync(Vec::new());
        game.tick = Some(0);
        let (mut app, _) = sample_app(game);
        app.insert_resource(FrameProbe {
            threshold_ms: 1e9,
            bench: Some(Box::new(Bench::new(scene))),
            ..default()
        })
        .init_resource::<FiredShortcuts>()
        .add_systems(First, perfprobe::begin)
        .add_systems(Update, perfprobe::restart.after(drive))
        .add_systems(Last, perfprobe::end.after(sample));
        if scene == Scene::Select {
            app.add_systems(Update, select_once.before(drive));
        }
        app.world_mut().resource_mut::<CamRig>().focus = Vec2::new(128.0, 58.0);
        app.world_mut().resource_mut::<LoadingRes>().shown = true;
        app.update();
        app.world_mut().resource_mut::<LoadingRes>().shown = false;
        app.update();
        app.update();
        let p = app.world().resource::<FrameProbe>();
        assert_eq!(p.bench.as_ref().unwrap().anchor, None);
        assert_eq!((p.frames, p.intervals), (0, 0));

        // Чужие юниты не запускают ни серию, ни SelectAll.
        let mut enemy = unit;
        enemy.owner = 1;
        enemy.x = 198.0;
        app.world_mut().resource_mut::<Game>().units.push(enemy);
        app.update();
        assert_eq!(app.world().resource::<FiredShortcuts>().iter().count(), 0);
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.tick = Some(10);
            game.units = vec![unit];
        }
        app.update();
        assert_eq!(app.world().resource::<FrameProbe>().frames, 0);
        assert_eq!(app.world().resource::<FiredShortcuts>().iter().count(), 0);
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.interp.resync(vec![unit]);
            game.craters.resync(8);
            game.alpha = 0.5;
        }
        app.update();
        let p = app.world().resource::<FrameProbe>();
        let s = &p.bench.as_ref().unwrap().stats;
        assert_eq!((s.samples, p.frames, p.intervals), (1, 1, 0));
        assert_eq!(s.focus, Vec2::splat(58.0));
        assert_eq!((s.tick_first, s.display_tick_first), (10, 8));
        {
            let mut game = app.world_mut().resource_mut::<Game>();
            game.tick = Some(90);
            game.craters.resync(88);
            game.units[0].x += 20.0;
            game.interp.resync(Vec::new());
        }
        app.update();
        let p = app.world().resource::<FrameProbe>();
        let s = &p.bench.as_ref().unwrap().stats;
        assert_eq!((s.samples, p.frames, p.intervals), (2, 2, 1));
        assert_eq!(s.visible, 0);
        let distance = if scene == Scene::Pan { 48.0 } else { 0.0 };
        assert_eq!(s.focus, Vec2::new(58.0 + distance, 58.0));
        assert_eq!(s.distance, distance);
        assert_eq!(
            app.world().resource::<FiredShortcuts>().iter().count(),
            usize::from(scene == Scene::Select)
        );
    }
}

#[test]
fn snapshot_includes_hidden_living_units_and_can_lead_display() {
    let mut game = game_with_unit();
    let mut hidden = game.units[0];
    hidden.id.index = 1;
    hidden.hidden = true;
    let mut dead = game.units[0];
    dead.id.index = 2;
    dead.alive = false;
    game.units.extend([hidden, dead]);
    game.tick = Some(12);
    game.craters.resync(10);
    game.interp.resync(game.units.clone());
    let (mut app, _) = sample_app(game);
    app.world_mut().resource_mut::<FrameProbe>().units = 1;
    app.update();
    {
        let mut game = app.world_mut().resource_mut::<Game>();
        game.craters.push(11, Vec::new());
        game.tick = Some(13);
    }
    app.update();
    let p = app.world().resource::<FrameProbe>();
    let s = &p.bench.as_ref().unwrap().stats;
    assert_eq!((s.units, p.units), (2, 1));
    assert_eq!((s.tick_first, s.tick_last), (12, 13));
    assert_eq!((s.display_tick_first, s.display_tick_last), (10, 11));
    assert!(s.output.is_some());
}

#[test]
fn temporary_window_changes_invalidate_the_whole_series() {
    let changes: [fn(&mut Window); 3] = [
        |w| w.resolution.set_physical_resolution(800, 600),
        |w| w.mode = WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Primary),
        |w| w.present_mode = PresentMode::Immediate,
    ];
    for change in changes {
        let (mut app, id) = sample_app(game_with_unit());
        app.update();
        change(&mut app.world_mut().get_mut::<Window>(id).unwrap());
        app.update();
        app.world_mut().entity_mut(id).insert(Window::default());
        app.update();
        let p = app.world().resource::<FrameProbe>();
        let s = &p.bench.as_ref().unwrap().stats;
        assert_eq!(s.samples, 3);
        assert!(s.output.is_none());
    }
}

#[test]
fn battle_waits_for_display_tick_then_counts_every_frame_at_center() {
    let mut game = game_with_unit();
    game.tick = Some(1252);
    game.craters.resync(1249);
    let (mut app, _) = sample_app(game);
    app.insert_resource(FrameProbe {
        threshold_ms: 1e9,
        bench: Some(Box::new(Bench::new(Scene::Battle))),
        ..default()
    })
    .add_systems(First, perfprobe::begin)
    .add_systems(Last, perfprobe::end.after(sample));
    app.update();
    app.update();
    let p = app.world().resource::<FrameProbe>();
    assert_eq!((p.frames, p.intervals), (0, 0));
    app.world_mut().resource_mut::<Game>().craters.resync(1250);
    app.update();
    app.update();
    let p = app.world().resource::<FrameProbe>();
    let stats = &p.bench.as_ref().unwrap().stats;
    assert_eq!((p.frames, p.intervals, stats.contact_ticks), (2, 1, 0));
    assert_eq!(stats.display_tick_first, 1250);
    assert_eq!(stats.focus, Vec2::new(128., 58.));
}

#[test]
fn battle_contact_requires_a_visible_strike_and_two_sides_in_a_crowd() {
    let mut game = game_with_unit();
    let mut unit = game.units[0];
    unit.x = 0.0;
    unit.y = 0.5;
    game.interp.resync(
        (0..201)
            .map(|i| UnitView {
                naval: Default::default(),
                id: sim::UnitId {
                    index: i,
                    ..unit.id
                },
                ..unit
            })
            .collect(),
    );
    let fow = FowRes::default();
    let relief = ReliefRes::default();
    let contact = |game: &Game| projected(game, &fow, &relief, Mat4::IDENTITY, true).1;
    game.interp.curr[0].strike_seq = 1;
    assert!(!contact(&game));
    game.interp.curr[1].owner = 1;
    assert!(contact(&game));
    game.interp.curr[0].hidden = true;
    assert!(!contact(&game));
    game.interp.curr[0].hidden = false;
    game.interp.curr[0].strike_seq = 0;
    game.interp.curr[0].cooldown = 12;
    assert!(!contact(&game));
    game.interp.prev[0].strike_seq = u16::MAX;
    assert!(contact(&game));
    game.interp.prev[0].id.index = 202;
    assert!(!contact(&game));
    game.interp.prev[0].id.index = 0;
    game.interp.curr.truncate(199);
    assert!(!contact(&game));
}

#[test]
fn battle_projection_counts_visible_units_not_army_size() {
    // Старт battle(10000) из sim::scenario::battle. Достаточно своего
    // квадрата 100×100, противник стоит ещё на 40 тайлов дальше.
    let mut game = game_with_unit();
    let first = game.units[0];
    game.units = (0..10_000)
        .map(|i| {
            let mut unit = first;
            unit.id.index = i;
            unit.x += (i % 100) as f32;
            unit.y += (i / 100) as f32;
            unit
        })
        .collect();
    game.interp.resync(game.units.clone());
    let center = army_center(&game).unwrap();
    assert_eq!(center, Vec2::splat(58.0));
    let mut app = App::new();
    app.add_systems(Startup, camera::setup);
    app.update();
    let world = app.world_mut();
    let mut q = world.query_filtered::<&mut Projection, With<Camera3d>>();
    let mut projection = q.single_mut(world).unwrap();
    projection.update(1920.0, 1080.0);
    let focus = Vec3::new(center.x, 0.0, center.y);
    let eye = focus + Vec3::new(0.0, HEIGHT_MAX, camera::ground_offset(HEIGHT_MAX));
    let clip = projection.get_clip_from_view() * Mat4::look_at_rh(eye, focus, Vec3::Y);
    let mut fow = FowRes::default();
    let relief = ReliefRes::default();
    let count = visible_units(&game, &fow, &relief, clip);
    println!("battle(10000), 1920x1080, focus={center}, visible={count}");
    // Независимая проверка по трапеции пересечения фрустума с землёй.
    let [far, _, near, _] = camera::ground_corners(HEIGHT_MAX, 1920.0 / 1080.0, 0.0);
    let expected = game
        .units
        .iter()
        .filter(|u| {
            let t = (u.y - center.y - far.y) / (near.y - far.y);
            (0.0..=1.0).contains(&t) && (u.x - center.x).abs() <= far.x + (near.x - far.x) * t
        })
        .count();
    assert_eq!(count, expected);
    assert!(count > 0 && count < game.units.len());
    game.interp.curr[5050].hidden = true;
    game.interp.curr[5049].alive = false;
    assert_eq!(visible_units(&game, &fow, &relief, clip), count - 2);
    fow.fow = client::logic::fow::Fow::new(game.map_w, game.map_h);
    assert_eq!(visible_units(&game, &fow, &relief, clip), 0);
}

#[test]
fn pan_is_periodic_and_clamped() {
    let center = Vec2::splat(58.0);
    let map = Vec2::new(256.0, 116.0);
    assert_eq!(pan(center, map, 0, 0.0), center);
    assert_eq!(pan(center, map, 80, 0.0), center + Vec2::X * 48.0);
    assert_eq!(pan(center, map, 159, 1.0), center);
    assert_eq!(pan(center, map, 170, 0.5), pan(center, map, 10, 0.5));
    let small = Vec2::splat(32.0);
    let end = pan(small * 0.5, small, 80, 0.0);
    assert_eq!(end, camera::clamp_focus(end, HEIGHT_MAX, small));
}

#[test]
fn selection_runs_once_after_loading_with_no_loading_interval() {
    let mut app = App::new();
    app.insert_resource(game_with_unit())
        .insert_resource(FrameProbe {
            threshold_ms: 1e9,
            bench: Some(Box::new(Bench::new(Scene::Select))),
            ..default()
        })
        .init_resource::<LoadingRes>()
        .init_resource::<FiredShortcuts>()
        .add_systems(First, perfprobe::begin)
        .add_systems(Update, (select_once, perfprobe::restart).chain())
        .add_systems(Last, perfprobe::end);
    app.world_mut().resource_mut::<LoadingRes>().shown = true;
    app.update();
    // Как в клиенте, заставку снимают внутри Update после обработки ввода.
    app.add_systems(
        Update,
        (|mut loading: ResMut<LoadingRes>| loading.shown = false)
            .after(select_once)
            .before(perfprobe::restart),
    );
    app.update();
    assert_eq!(app.world().resource::<FiredShortcuts>().iter().count(), 0);
    assert_eq!(app.world().resource::<FrameProbe>().frames, 0);
    app.update();
    app.update();
    let p = app.world().resource::<FrameProbe>();
    assert_eq!((p.frames, p.intervals), (2, 1));
    assert!(app
        .world()
        .resource::<FiredShortcuts>()
        .iter()
        .eq([Action::SelectAll { military: false }]));
}

#[test]
fn video_overrides_win_over_profile_and_leave_it_intact() {
    let mut app = App::new();
    let mut store = SettingsStore::default();
    store.video.display_mode = DisplayMode::Fullscreen;
    store.video.resolution = Some((1600, 900));
    store.video.vsync = true;
    app.insert_resource(store)
        .init_resource::<SettingsScreen>()
        .insert_resource(VideoOverrides {
            display: Some(DisplayMode::Window),
            present: Some(PresentMode::Immediate),
        })
        .add_message::<WindowResized>()
        .add_systems(Update, settings::apply_video);
    let id = app
        .world_mut()
        .spawn((Window::default(), PrimaryWindow))
        .id();
    app.update();
    let window = app.world().get::<Window>(id).unwrap();
    assert_eq!(window.mode, WindowMode::Windowed);
    assert_eq!(window.physical_size(), Window::default().physical_size());
    assert_eq!(window.present_mode, PresentMode::Immediate);
    let saved = &app.world().resource::<SettingsStore>().video;
    assert_eq!(saved.display_mode, DisplayMode::Fullscreen);
    assert!(saved.vsync);
}
