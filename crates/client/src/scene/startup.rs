//! N-P27. Измеряем создание сущностей до снятия загрузки и после,
//! включая применение Commands и распространение Transform.
use super::*;
use crate::loading::LoadingRes;
use crate::render::{tests::bare_batch, ClassParts};

fn ready() -> ClassVisual {
    ClassVisual::Ready(Box::new(ClassParts {
        parts: vec![bare_batch(None)],
    }))
}

fn setup(count: usize, visual: ClassVisual) -> App {
    use sim::{Fx, V2};
    let mut w = sim::World::new(1, sim::Map::open(32, 32), sim::scenario::m1_classes());
    w.spawn(0, 0, V2::new(Fx::from_num(10), Fx::from_num(10)));
    let v = client::logic::view_units(&w)[0];
    let mut game = Game::new();
    game.side = Some(0);
    let mut mats = Assets::default();
    let brushes = BrushRes::for_unit_tests(&mut mats);
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin))
        .insert_resource(game)
        .insert_resource(mats)
        .insert_resource(brushes)
        .init_resource::<Assets<Mesh>>()
        .init_resource::<SceneRes>()
        .init_resource::<ReliefRes>()
        .init_resource::<VatRes>()
        .init_resource::<FowRes>()
        .init_resource::<SelRes>()
        .init_resource::<BrushSettings>()
        .init_resource::<LoadingRes>()
        .init_resource::<crate::camera::CamRig>()
        .init_resource::<crate::perfprobe::FrameProbe>()
        .add_systems(Update, (sync_units, sync_unit_shadows).chain());
    app.update();
    let world = app.world_mut();
    world.resource_mut::<LoadingRes>().shown = true;
    world.resource_mut::<VatRes>().classes.push(visual);
    world.resource_mut::<Game>().interp.resync(
        (0..count)
            .map(|i| {
                let mut unit = v;
                unit.id.index = i as u32;
                unit.x = (i % 200) as f32;
                unit.y = (i / 200) as f32;
                unit
            })
            .collect(),
    );
    app
}

fn roots(app: &mut App) -> usize {
    let w = app.world_mut();
    w.query_filtered::<Entity, With<UnitRoot>>().iter(w).count()
}

fn pending_replacements(app: &App) -> usize {
    let w = app.world();
    w.resource::<SceneRes>()
        .pending_replacements(w.resource::<Game>(), w.resource::<VatRes>())
}

#[test]
fn unit_input_gate_from_menu_to_game() {
    use crate::AppState;
    use bevy::ecs::system::RunSystemOnce;

    #[derive(Resource, Default)]
    struct Runs(u32);

    let mut app = App::new();
    app.add_plugins(bevy::state::app::StatesPlugin)
        .init_state::<AppState>()
        .init_resource::<LoadingRes>()
        .init_resource::<Runs>()
        .add_systems(OnEnter(AppState::Game), |mut commands: Commands| {
            commands.insert_resource(SceneRes::default());
        })
        .add_systems(
            Update,
            (
                || {},
                (|mut runs: ResMut<Runs>| runs.0 += 1, || {})
                    .chain()
                    .run_if(unit_input_ready),
            )
                .chain()
                .run_if(in_state(AppState::Game)),
        );
    app.update();
    assert!(!app.world().contains_resource::<SceneRes>());
    assert!(!app.world_mut().run_system_once(unit_input_ready).unwrap());
    assert_eq!(app.world().resource::<Runs>().0, 0);
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(AppState::Game);
    app.update();
    assert_eq!(app.world().resource::<Runs>().0, 1);
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(AppState::Menu);
    app.update();
    assert_eq!(app.world().resource::<Runs>().0, 1);
}

#[test]
fn empty_map_is_ready_without_a_script() {
    let mut app = setup(0, ready());
    app.update();
    assert!(app.world().resource::<SceneRes>().units_ready());
}

#[test]
fn waiting_only_for_live_models_and_draining_batches() {
    use bevy::ecs::system::RunSystemOnce;
    #[derive(Resource, Default)]
    struct Orders(u32);
    let mut app = setup(UNIT_BATCH + 5, ClassVisual::Pending);
    // Другой класс не нужен ни одному видимому юниту.
    app.world_mut()
        .resource_mut::<VatRes>()
        .classes
        .push(ClassVisual::Pending);
    app.update();
    assert_eq!(roots(&mut app), 0);
    assert!(!app.world().resource::<SceneRes>().units_ready());
    app.init_resource::<Orders>().add_systems(
        Update,
        (|mut orders: ResMut<Orders>| orders.0 += 1)
            .run_if(unit_input_ready)
            .before(sync_units),
    );
    app.world_mut().resource_mut::<VatRes>().classes[0] = ready();
    app.update();
    assert_eq!(roots(&mut app), UNIT_BATCH);
    assert!(!app.world().resource::<SceneRes>().units_ready());
    let first = app.world().resource::<SceneRes>().ents[0].unwrap().root;
    {
        let mut game = app.world_mut().resource_mut::<Game>();
        game.interp.curr[0].id.generation += 1;
        game.interp.curr[1].alive = false;
        game.interp.curr[UNIT_BATCH].hidden = true;
        game.interp.curr[UNIT_BATCH].class = 1;
    }
    app.update();
    assert!(app.world().get_entity(first).is_err());
    assert_eq!(roots(&mut app), UNIT_BATCH + 3);
    let scene = app.world().resource::<SceneRes>();
    assert!(scene.units_ready());
    assert!(scene.ents[1].is_none() && scene.ents[UNIT_BATCH].is_none());
    assert!(scene
        .ents
        .iter()
        .flatten()
        .all(|e| matches!(e.body, Body::Vat { .. })));
    assert_eq!(app.world().resource::<Orders>().0, 0);
    // Корни собраны, но земля и лес ещё не готовы. Ввод в этом кадре
    // обрабатывается до синхронизации сцены и снятия экрана.
    app.add_systems(Update, crate::loading::hide.after(sync_units));
    app.update();
    assert!(app.world().resource::<LoadingRes>().shown);
    assert_eq!(app.world().resource::<Orders>().0, 0);
    app.world_mut()
        .run_system_once(crate::loading::clear)
        .unwrap();
    assert!(!app.world().resource::<LoadingRes>().shown);
    app.update();
    assert_eq!(app.world().resource::<Orders>().0, 1);
}

#[test]
fn slow_bake_keeps_visible_disks_until_their_replacement() {
    let n = 20_000;
    let mut app = setup(n, ClassVisual::Pending);
    app.world_mut().resource_mut::<SceneRes>().first_batch =
        Some(std::time::Instant::now() - MODEL_GRACE);
    for _ in 0..n.div_ceil(UNIT_BATCH) {
        app.update();
    }
    assert_eq!(roots(&mut app), n);
    assert!(app.world().resource::<SceneRes>().units_ready());
    app.world_mut().resource_mut::<LoadingRes>().shown = false;
    app.world_mut().resource_mut::<VatRes>().classes[0] = ready();
    assert_eq!(pending_replacements(&app), n);
    for batch in 1..=n.div_ceil(UNIT_BATCH) {
        app.update();
        assert_eq!(roots(&mut app), n);
        let disks = n.saturating_sub(batch * UNIT_BATCH);
        assert_eq!(app.world().resource::<VatRes>().baked(), 1);
        assert_eq!(pending_replacements(&app), disks);
        assert_eq!(
            app.world()
                .resource::<SceneRes>()
                .ents
                .iter()
                .flatten()
                .filter(|e| matches!(e.body, Body::Disk { .. }))
                .count(),
            disks
        );
    }
}

#[test]
fn failed_models_do_not_wait_and_live_spawns_remain_immediate() {
    for (loading, visual) in [(true, ClassVisual::Failed), (false, ClassVisual::Pending)] {
        let mut app = setup(UNIT_BATCH + 1, visual);
        app.world_mut().resource_mut::<LoadingRes>().shown = loading;
        app.update();
        assert_eq!(
            roots(&mut app),
            if loading { UNIT_BATCH } else { UNIT_BATCH + 1 }
        );
        app.update();
        let scene = app.world().resource::<SceneRes>();
        assert!(scene.units_ready());
        assert_eq!(pending_replacements(&app), 0);
        assert!(scene
            .ents
            .iter()
            .all(|e| e.is_some_and(|e| matches!(e.body, Body::Disk { .. }))));
    }
}

#[test]
#[ignore = "локальный замер старта 20 тысяч юнитов в release"]
fn startup_20k() {
    for run in 0..4 {
        for (name, visual) in [
            ("pending", ClassVisual::Pending),
            ("ready", ready()),
            ("failed", ClassVisual::Failed),
        ] {
            let mut app = setup(20_000, visual);
            let mut timings = Vec::new();
            let mut counts = Vec::new();
            for frame in 0..14 {
                if name == "pending" && frame == 2 {
                    app.world_mut().resource_mut::<VatRes>().classes[0] = ready();
                }
                let start = std::time::Instant::now();
                app.update();
                timings.push(start.elapsed().as_secs_f64() * 1000.0);
                counts.push(roots(&mut app));
            }
            assert_eq!(counts.last(), Some(&20_000));
            let total = timings.iter().sum::<f64>();
            let max = timings.iter().copied().fold(0.0, f64::max);
            println!("N-P27 {run} {name} total={total:.3} peak={max:.3} ms={timings:.2?} roots={counts:?}");
        }
    }
}
