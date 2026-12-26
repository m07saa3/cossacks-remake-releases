use super::*;
use crate::{
    fow::FowRes,
    game::Game,
    particles::{sync, RibbonMaterial},
    projectiles::ProjRes,
    scene::ReliefRes,
    worldfx::{spawn_building_death, DeathCtx, WorldFxRes},
};

#[test]
fn independent_frames_and_delayed_ring() {
    let start = Duration::from_secs(68);
    let flash = DeathFlash::new((5., 6.), start);
    let sample = |ms| {
        let mut batch = Batch::new(&Transform::IDENTITY);
        flash.paint(&mut batch, Vec3::ZERO, start + Duration::from_millis(ms));
        (batch.counts(), batch.flash_quad())
    };
    for ms in [0, 49] {
        assert_eq!(sample(ms), ([0, 1], Some((5.12, 0.1))));
    }
    for ms in [50, 99, 200, 350] {
        assert_eq!(sample(ms), ([0, 0], None));
    }
    for (ms, width, alpha) in [
        (100, 1.28, 0.025),
        (150, 64.64, 0.0125),
        (199, 126.7328, 0.00025),
    ] {
        let (counts, quad) = sample(ms);
        assert_eq!(counts, [1, 0]);
        let (w, a) = quad.unwrap();
        assert!((w - width).abs() < 0.0001 && (a - alpha).abs() < 1e-6);
    }
}

#[test]
fn single_pair_for_the_whole_building_and_no_leak_under_fog() {
    let mut app = App::new();
    app.insert_resource(Game::new())
        .init_resource::<Time>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<RibbonMaterial>>()
        .init_resource::<ProjRes>()
        .init_resource::<FowRes>()
        .init_resource::<ReliefRes>()
        .add_systems(
            Startup,
            |mut commands: Commands,
             mut meshes: ResMut<Assets<Mesh>>,
             mut materials: ResMut<Assets<StandardMaterial>>| {
                spawn_building_death(
                    &mut commands,
                    &mut WorldFxRes::default(),
                    DeathCtx {
                        relief: &crate::scene::ReliefRes::default(),
                        pos: (2., 2.),
                        started: Duration::ZERO,
                        cells: &[(0, 0), (1, 0), (0, 1), (1, 1)],
                        aabb_h: 1.,
                        map_w: 8.,
                        map_h: 8.,
                        seed: 1,
                    },
                    &mut meshes,
                    &mut materials,
                );
            },
        )
        .add_systems(Update, sync);
    app.world_mut().spawn((
        Camera3d::default(),
        Projection::Orthographic(OrthographicProjection::default_3d()),
        Transform::from_xyz(2., 0., 4.),
    ));
    app.world_mut().resource_mut::<FowRes>().fow = client::logic::fow::Fow::new(8., 8.);
    for (ms, hidden, layer, live) in [
        (0, false, Some(AlphaMode::Add), 1),
        (10, true, None, 1),
        (50, false, None, 1),
        (100, false, Some(AlphaMode::Blend), 1),
        (199, true, None, 1),
        (200, false, None, 0),
    ] {
        app.world_mut().resource_mut::<Game>().world_time = Duration::from_millis(ms);
        app.world_mut()
            .resource_mut::<FowRes>()
            .fow
            .set_enabled(hidden);
        app.update();
        let w = app.world_mut();
        assert_eq!(w.query::<&DeathFlash>().iter(w).count(), live);
        let mut query = w.query::<&MeshMaterial3d<RibbonMaterial>>();
        let layers = query
            .iter(w)
            .map(|h| {
                w.resource::<Assets<RibbonMaterial>>()
                    .get(h)
                    .unwrap()
                    .base
                    .alpha_mode
            })
            .collect::<Vec<_>>();
        assert_eq!(layers, layer.into_iter().collect::<Vec<_>>(), "time {ms}");
    }
}

#[test]
#[ignore = "N-R1-h: время построения двух пакетов в release"]
fn flash_cost() {
    let now = Duration::from_secs(1);
    let flashes: Vec<_> = (0..1024)
        .map(|i| {
            DeathFlash::new(
                (i as f32, 0.),
                now - Duration::from_millis(if i % 2 == 0 { 20 } else { 105 }),
            )
        })
        .collect();
    let start = std::time::Instant::now();
    for _ in 0..1000 {
        let mut b = Batch::new(&Transform::IDENTITY);
        for f in &flashes {
            f.paint(&mut b, f.origin.extend(0.), now);
        }
        assert_eq!(std::hint::black_box(b).counts(), [512, 512]);
    }
    println!(
        "1024 effects: {:.3} us",
        start.elapsed().as_secs_f64() * 1000.
    );
}

#[test]
#[ignore = "N-R1-h: внеэкранная серия Vulkan"]
fn flash_capture() {
    crate::render::vat_views::capture_views(2048, "_nr1h.flash", |app| {
        let now = Duration::from_secs(1);
        for (x, ms) in [(-15., 20), (-5., 50), (5., 105), (15., 200)] {
            app.world_mut()
                .spawn(DeathFlash::new((x, 0.), now - Duration::from_millis(ms)));
        }
        app.insert_resource(Game::new())
            .init_resource::<ProjRes>()
            .init_resource::<FowRes>()
            .init_resource::<ReliefRes>()
            .add_systems(
                Startup,
                |mut cam: Single<&mut Projection, With<Camera3d>>| {
                    if let Projection::Orthographic(o) = &mut **cam {
                        o.scaling_mode = bevy::camera::ScalingMode::FixedVertical {
                            viewport_height: 10.,
                        };
                    }
                },
            )
            .add_systems(
                Update,
                (
                    move |mut game: ResMut<Game>| {
                        game.world_time = now;
                    },
                    sync,
                )
                    .chain(),
            );
    });
}
