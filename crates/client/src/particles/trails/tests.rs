use super::*;
use crate::particles::{sync, FowRes, Game, ProjObject, ProjRes, ReliefRes};
use client::logic::projectiles::{ProjShape, ProjectileView};

const SLOT: Source = Source::Slot(3, 2);

fn render(tracks: &Tracks) -> Batch {
    let mut b = Batch::new(&Transform::IDENTITY);
    tracks.paint(&mut b, |_| true);
    b
}

#[test]
fn fixed_distance_age_clipping_and_retirement() {
    let mut tracks = Tracks::default();
    let mut time = Timeline::default();
    tracks.observe(SLOT, TrailKind::Pale, Vec3::ZERO);
    tracks.observe(SLOT, TrailKind::Pale, Vec3::X * 0.049);
    assert_eq!(render(&tracks).counts(), [0, 0]);
    time.advance(0.1);
    tracks.begin(&time);
    tracks.observe(SLOT, TrailKind::Pale, Vec3::X);
    let b = render(&tracks);
    assert_eq!(b.counts(), [0, 1]);
    let (start, tail) = b.ribbon_vertex(0);
    assert_eq!(start.distance(b.ribbon_vertex(1).0), 0.1);
    assert!((tail[3] - 0.1).abs() < 1e-6);
    assert_eq!(b.ribbon_vertex(2).1, [1., 1., 1., 0.2]);
    time.advance(0.15);
    tracks.begin(&time);
    let b = render(&tracks);
    assert!((b.ribbon_vertex(0).0.x - 0.5).abs() < 1e-6);
    assert_eq!(b.ribbon_vertex(0).1[3], 0.);
    time.advance(0.05);
    tracks.begin(&time);
    assert!(tracks.empty());
}

#[test]
fn recycled_slot_keeps_only_its_own_path_and_resync_clears_both() {
    let mut tracks = Tracks::default();
    let mut time = Timeline::default();
    tracks.observe(SLOT, TrailKind::Ember, Vec3::ZERO);
    tracks.observe(SLOT, TrailKind::Ember, Vec3::X);
    assert_eq!(render(&tracks).counts(), [0, 2]);
    time.advance(0.05);
    tracks.begin(&time);
    tracks.fragment(Source::Slot(3, 3), Vec3::X * 12.);
    assert_eq!(render(&tracks).counts(), [0, 1]);
    time.resync();
    tracks.begin(&time);
    assert!(tracks.empty());
}

#[test]
fn hidden_middle_cuts_ribbon_and_fragments_use_half_width() {
    let mut tracks = Tracks::default();
    tracks.fragment(SLOT, Vec3::ZERO);
    tracks.fragment(SLOT, Vec3::X * 3.);
    let b = render(&tracks);
    assert_eq!(b.ribbon_vertex(0).0.distance(b.ribbon_vertex(1).0), 0.05);
    assert_eq!(b.ribbon_vertex(2).1, [0.5, 0.5, 0.5, 0.1]);
    let mut hidden = Batch::new(&Transform::IDENTITY);
    tracks.paint(&mut hidden, |v| !(1.0..2.0).contains(&v.x));
    assert_eq!(hidden.counts(), [0, 0]);
    tracks.hide(SLOT);
    tracks.fragment(SLOT, Vec3::X * 4.);
    assert_eq!(render(&tracks).counts(), [0, 0]);
}

#[test]
fn immediate_fragment_events_have_independent_visual_sources() {
    use sim::{projectile::ProjectileImpact, weapon::*, Map, V2};
    let mut w = sim::World::new(1, Map::open(8, 8), vec![]);
    for weapon in [W_NUCLMOSKOL, W_DEBRISSTONE, W_DEBRISWOOD] {
        w.projectile_impacts.push(ProjectileImpact {
            source: None,
            at: V2::from_int(3, 4),
            weapon,
            media: sim::class::EXPLMEDIA_GRASS,
            collision_tag: sim::map::TAG_NONE,
        });
    }
    let mut t = Timeline::default();
    t.emit_all(crate::particles::snapshot(&w));
    let mut tracks = Tracks::default();
    for _ in 0..2 {
        t.advance(0.05);
        tracks.begin(&t);
        for e in &t.live {
            assert_eq!(e.event.kind, crate::particles::Kind::Fragment);
            tracks.fragment(Source::Decoration(e.seed), e.fragment_position(Vec3::ZERO));
        }
    }
    assert_eq!(render(&tracks).counts(), [0, 3]);
}

#[test]
fn frame_slot_reaches_the_live_render_sample() {
    use client::logic::projectiles::{impacts, view, ProjInterp};
    use sim::{scenario, weapon::W_PPOINTTFRAME, Map, V2};
    let mut classes = scenario::m1_classes();
    let source = &mut classes[scenario::CLASS_ARCHER as usize];
    source.weapon.as_mut().unwrap().weapon_type = W_PPOINTTFRAME;
    let mut w = sim::World::new(1, Map::open(64, 64), classes);
    w.set_resources(0, [1000; 6]);
    w.spawn(0, scenario::CLASS_ARCHER, V2::from_int(10, 10));
    w.spawn(1, scenario::CLASS_PIKEMAN, V2::from_int(22, 10));
    let mut interp = ProjInterp::new();
    for _ in 0..60 {
        w.step(&[]);
        interp.push(view(&w), &impacts(&w));
        if let Some((slot, p)) = interp
            .curr
            .iter()
            .enumerate()
            .find(|(_, p)| p.alive && p.obj == ProjObject::Grenade)
        {
            assert_eq!(p.trail, Some(TrailKind::Pale));
            assert!(interp.sample(slot, 0.5).is_some());
            return;
        }
    }
    panic!("PPOINTTFRAME did not reach the renderer");
}

#[test]
fn same_time_samples_obey_vertex_limit_and_ember_pulses() {
    let mut tracks = Tracks::default();
    for i in 0..200 {
        tracks.observe(SLOT, TrailKind::Pale, Vec3::X * i as f32);
    }
    assert_eq!(render(&tracks).counts()[1] * 4, 148);
    for (t, a) in [(0., 0.1), (0.05, 1.), (0.055, 1.), (0.105, 0.1)] {
        assert!((pulse(t) - a).abs() < 1e-6);
    }
}

#[test]
#[ignore = "N-C73: CPU-построение лент, release"]
fn trail_cost() {
    let mut tracks = Tracks::default();
    let mut time = Timeline::default();
    let start = std::time::Instant::now();
    for f in 0..200 {
        time.advance(1. / 60.);
        tracks.begin(&time);
        for i in 0..1024 {
            tracks.observe(
                Source::Slot(i, 0),
                TrailKind::Pale,
                Vec3::X * (f as f32 * 0.25),
            );
        }
        let b = render(&tracks);
        if f == 199 {
            println!(
                "1024 trails, {} quads, CPU {:.3} ms/frame",
                b.counts()[1],
                start.elapsed().as_secs_f64() * 5.
            );
        }
        std::hint::black_box(b);
    }
}

#[test]
#[ignore = "N-C73: внеэкранная съёмка Vulkan"]
fn trail_capture() {
    crate::render::vat_views::capture_views(920, "_nc73.gpu", |app| setup_trails(app, false));
}

fn setup_trails(app: &mut App, occluded: bool) {
    let mut game = Game::new();
    let mut scene = ProjRes::default();
    let tracks = &mut scene.particles.trails;
    let rows = [TrailKind::Pale, TrailKind::Fragment, TrailKind::Ember];
    for i in 0..=12 {
        game.particles.advance(1. / 60.);
        tracks.begin(&game.particles);
        for (slot, kind) in rows.into_iter().enumerate() {
            let pos = Vec3::new(-1.2 + i as f32 * 0.2, 1.74 - slot as f32 * 0.75, 0.);
            tracks.observe(Source::Slot(slot, 0), kind, pos);
        }
    }
    game.projs.curr = rows
        .into_iter()
        .enumerate()
        .map(|(i, kind)| ProjectileView {
            generation: 0,
            alive: true,
            trail: Some(kind),
            obj: ProjObject::Arrow,
            shape: ProjShape::Arrow,
            tangent: true,
            start: [-1.2, 0.],
            tower_start_y: None,
            burst: [1.2, 0.],
            progress: 1.,
            height: 1.74 - i as f32 * 0.75,
            slope: 0.,
            blast: 0.,
            child_impact_fx: false,
            release: None,
        })
        .collect();
    if occluded {
        // Один блик N-C72 закрыт непрозрачной стенкой, другой виден слева.
        for x in [0., -0.9] {
            game.projs.curr.push(ProjectileView {
                obj: ProjObject::Point,
                trail: None,
                height: 1.365,
                burst: [x, 0.],
                ..game.projs.curr[0]
            });
        }
        app.add_systems(
            Startup,
            |mut commands: Commands,
             mut meshes: ResMut<Assets<Mesh>>,
             mut mats: ResMut<Assets<StandardMaterial>>| {
                commands.spawn((
                    Mesh3d(meshes.add(Cuboid::new(1., 4., 0.1))),
                    MeshMaterial3d(mats.add(StandardMaterial {
                        base_color: Color::srgb(0.1, 0.1, 0.1),
                        unlit: true,
                        ..default()
                    })),
                    Transform::from_xyz(0., 2., 0.6),
                ));
            },
        );
    }
    app.insert_resource(game)
        .insert_resource(scene)
        .init_resource::<FowRes>()
        .init_resource::<ReliefRes>()
        .add_systems(Update, sync);
}

#[test]
fn fog_hides_all_trail_kinds_including_ember() {
    let mut fog = FowRes::default();
    fog.fow = client::logic::fow::Fow::new(8., 8.);
    fog.fow.set_enabled(true);
    let mut tracks = Tracks::default();
    for (i, kind) in [TrailKind::Pale, TrailKind::Fragment, TrailKind::Ember]
        .into_iter()
        .enumerate()
    {
        let key = Source::Slot(i, 0);
        tracks.observe(key, kind, Vec3::ONE);
        tracks.observe(key, kind, Vec3::ONE + Vec3::X);
    }
    let draw = |fog: &FowRes| {
        let mut batch = Batch::new(&Transform::IDENTITY);
        tracks.paint(&mut batch, |p| fog.shows_world(p.x, p.z));
        batch.counts()
    };
    assert_eq!(draw(&fog), [0, 0]);
    fog.fow.set_enabled(false);
    assert_eq!(draw(&fog), [0, 4]);
}

#[test]
#[ignore = "N-C73: перекрытие лент на GPU без окна"]
fn trail_depth_capture() {
    use bevy::render::view::screenshot::ScreenshotCaptured;
    use std::sync::{Arc, OnceLock};
    let pixels = Arc::new(OnceLock::new());
    let captured = pixels.clone();
    crate::render::vat_views::capture_views(920, "_nc73.depth", |app| {
        setup_trails(app, true);
        app.add_observer(move |ev: On<ScreenshotCaptured>| {
            let image = &ev.image;
            // Фокус y=0,55, высота кадра 2,5 тайла. Проецируем высоту
            // с учётом наклона камеры, берём максимум R в центре полосы.
            let red = |x: usize, h: f32| {
                let y = (256. - (h - 0.55) * 4. / 4.0f32.hypot(2.5) * 512. / 2.5).round() as usize;
                (y - 4..=y + 4)
                    .map(|j| image.data.as_ref().unwrap()[4 * (j * 920 + x)])
                    .max()
                    .unwrap()
            };
            let _ = captured.set((
                [1.74, 0.99, 0.24].map(|h| red(460, h)),
                red(460, 1.365),
                red(276, 1.365),
            ));
        });
    });
    let &(rows, wall, clear) = pixels.get().unwrap();
    println!("trail R {rows:?}, blocked glint {wall}, visible glint {clear}");
    assert!(wall < 90 && clear > 200);
    assert!(rows.into_iter().all(|r| r > wall + 8));
}

#[test]
fn shared_endpoint_visibility_is_local_to_current_paint() {
    let mut tracks = Tracks::default();
    for x in 0..4 {
        tracks.observe(SLOT, TrailKind::Pale, Vec3::X * (x as f32 * 0.25));
    }
    let calls = std::cell::Cell::new(0);
    let mut batch = Batch::new(&Transform::IDENTITY);
    tracks.paint(&mut batch, |_| {
        calls.set(calls.get() + 1);
        true
    });
    assert_eq!(batch.counts(), [0, 3]);
    assert_eq!(calls.get(), 4);
    let mut hidden = Batch::new(&Transform::IDENTITY);
    tracks.paint(&mut hidden, |v| v.x != 0.5);
    assert_eq!(hidden.counts(), [0, 1]);
    assert_eq!(render(&tracks).counts(), [0, 3]);
}
