use super::*;
use crate::game::Game;
use bevy::{
    camera::RenderTarget,
    ecs::system::RunSystemOnce,
    render::view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured},
};
use std::time::{Duration, Instant};

#[test]
fn extract_rechecks_season_even_if_the_camera_did_not_change() {
    use bevy::render::MainWorld;
    let mut renderer = World::new();
    renderer.init_resource::<SeasonIndex>();
    renderer.init_resource::<MainWorld>();
    for expected in [0, 1, 0, 1] {
        let mut game = Game::new();
        game.winter = expected == 1;
        renderer.resource_mut::<MainWorld>().insert_resource(game);
        renderer.run_system_once(extract_season).unwrap();
        assert_eq!(renderer.resource::<SeasonIndex>().0, expected);
    }
    renderer
        .resource_mut::<MainWorld>()
        .remove_resource::<Game>();
    renderer.run_system_once(extract_season).unwrap();
    assert_eq!(renderer.resource::<SeasonIndex>().0, 0);
}

/// Запускать по одному варианту в процессе, поскольку Bevy инициализирует
/// графический адаптер и очереди задач глобально.
#[test]
#[ignore = "нужен GPU"]
fn season_contrast_and_hud() {
    check_gpu(true);
}

#[test]
#[ignore = "нужен GPU"]
fn contrast_disabled_keeps_both_seasons_equal() {
    check_gpu(false);
}

fn offscreen(
    settings: SettingsStore,
    game_dir: Option<std::path::PathBuf>,
) -> (App, Handle<Image>) {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
            .disable::<bevy::audio::AudioPlugin>(),
    );
    app.insert_resource(settings)
        .insert_resource(Game::new())
        .insert_resource(crate::GameDirRes(game_dir))
        .add_plugins(TonePlugin);
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    world.run_system_once(crate::camera::setup).unwrap();
    let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = world.resource_mut::<Assets<Image>>().add(image);
    for (mut t, mut camera, scene) in world
        .query::<(&mut RenderTarget, &mut Camera, Has<TonePost>)>()
        .iter_mut(world)
    {
        *t = RenderTarget::Image(target.clone().into());
        if scene {
            // Ровный светлый фон. Средняя часть вне виньетки.
            camera.clear_color = ClearColorConfig::Custom(Color::srgb(0.62, 0.62, 0.62));
        }
    }
    world.spawn((
        Node {
            width: px(80.),
            height: px(80.),
            ..default()
        },
        BackgroundColor(Color::srgb_u8(80, 150, 90)),
    ));
    (app, target)
}

fn check_gpu(contrast: bool) {
    let mut settings: SettingsStore = ron::from_str("(video: ())").unwrap();
    settings.video.post.contrast = contrast;
    let (mut app, target) = offscreen(settings, importer::find_game_dir(None).ok());
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    std::fs::create_dir_all(&dir).unwrap();
    let mut samples = Vec::new();
    for (winter, label) in [(false, "summer"), (true, "winter"), (false, "return")] {
        app.world_mut().resource_mut::<Game>().winter = winter;
        for _ in 0..50 {
            app.update();
            std::thread::sleep(Duration::from_millis(10));
        }
        let start = Instant::now();
        for _ in 0..300 {
            app.update();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.world_mut()
            .spawn(Screenshot::image(target.clone()))
            .observe(save_to_disk(
                dir.join(format!("_nc132.{contrast}.{label}.png")),
            ))
            .observe(move |ev: On<ScreenshotCaptured>| {
                let pixel = |x, y| {
                    ev.image
                        .get_color_at(x, y)
                        .unwrap()
                        .to_srgba()
                        .to_u8_array()
                };
                tx.send((pixel(640, 360), pixel(40, 40))).unwrap();
            });
        let pair = loop {
            app.update();
            if let Ok(sample) = rx.try_recv() {
                break sample;
            }
            assert!(start.elapsed() < Duration::from_secs(60));
        };
        println!(
            "{label}: {pair:?}, 300 frames + readback {:?}",
            start.elapsed()
        );
        samples.push(pair);
    }
    assert_eq!(samples[0], samples[2]);
    let (summer, hud) = samples[0];
    let (winter, hud_winter) = samples[1];
    assert_eq!(hud, hud_winter);
    assert_eq!(hud, [80, 150, 90, 255]);
    assert!(summer[0] > 180);
    assert_eq!(summer[0], summer[2]);
    if contrast {
        assert!(winter[0] < summer[0]);
        assert!((19..=22).contains(&(winter[2] - winter[0])));
    } else {
        assert_eq!(summer, winter);
    }
}

#[test]
#[ignore = "нужен GPU"]
fn window_effects_live() {
    check_effects(true);
}

#[test]
#[ignore = "нужен GPU"]
fn window_effects_without_dof() {
    check_effects(false);
}

fn check_effects(dof: bool) {
    let mut settings = SettingsStore::default();
    settings.video.post.dof = dof;
    let (mut app, target) = offscreen(settings.clone(), None);
    let world = app.world_mut();
    let mut screen = SettingsScreen::default();
    screen.enter(&settings, true);
    world.insert_resource(screen);
    // Ортогональная к взгляду плоскость и наклонное ребро перед ней.
    let mut camera = world.query_filtered::<&mut Transform, With<TonePost>>();
    *camera.single_mut(world).unwrap() = Transform::from_xyz(8., 8., 16.);
    let mut projection = world.query_filtered::<&mut Projection, With<TonePost>>();
    *projection.single_mut(world).unwrap() = Projection::Perspective(PerspectiveProjection {
        fov: 0.8,
        ..default()
    });
    for (center, dimensions, color, angle) in [
        (
            Vec3::new(8., 8., 0.),
            Vec3::new(40., 30., 0.5),
            Color::srgb(0.42, 0.42, 0.42),
            0.,
        ),
        (
            Vec3::new(10., 8., 2.),
            Vec3::new(2., 4., 1.),
            Color::srgb(0.08, 0.08, 0.08),
            0.31,
        ),
    ] {
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::from_size(dimensions));
        let material = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color: color,
                unlit: true,
                ..default()
            });
        world.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform::from_translation(center).with_rotation(Quat::from_rotation_z(angle)),
        ));
    }
    let mut mask = Image::new_target_texture(2, 1, TextureFormat::Rgba8Unorm, None);
    mask.data = Some(vec![0, 0, 0, 255, 0, 0, 0, 0]);
    let mask = world.resource_mut::<Assets<Image>>().add(mask);
    world.insert_resource(crate::render::FogVeilRes {
        mask: Some(mask),
        extent: Vec2::splat(16.),
        enabled: true,
        ..default()
    });
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    std::fs::create_dir_all(&dir).unwrap();
    let mut frames = Vec::new();
    for index in [3, 0, 1, 2, 3, 0, 4] {
        let mut screen = app.world_mut().resource_mut::<SettingsScreen>();
        if index == 4 {
            screen.cancel(&settings);
        } else {
            screen.draft.video.post.ssao = index & 1 != 0;
            screen.draft.video.post.fxaa = index & 2 != 0;
        }
        let start = Instant::now();
        loop {
            app.update();
            let renderer = app.sub_app(RenderApp).world();
            let selection = renderer.resource::<ToneSelection>();
            let cache = renderer.resource::<PipelineCache>();
            let variants = &renderer.resource::<ToneRes>().tone;
            assert_eq!(variants.len(), if dof { 4 } else { 1 });
            let expected = if !dof {
                0
            } else if index == 4 {
                3
            } else {
                index
            };
            if variants
                .iter()
                .all(|id| cache.get_render_pipeline(*id).is_some())
                && selection.ready == expected
                // Финальные варианты могут опередить отрисовку сцены и HUD.
                && cache.waiting_pipelines().next().is_none()
                && start.elapsed() > Duration::from_millis(350)
            {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(10));
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.world_mut()
            .spawn(Screenshot::image(target.clone()))
            .observe(save_to_disk(
                dir.join(format!("_window.{dof}.{}.png", frames.len())),
            ))
            .observe(move |ev: On<ScreenshotCaptured>| {
                tx.send(ev.image.data.clone().unwrap()).unwrap();
            });
        loop {
            app.update();
            if let Ok(frame) = rx.try_recv() {
                frames.push(frame);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(60));
        }
        if dof && index < 4 && frames.len() <= 4 {
            measure_offscreen(&mut app, index);
        }
    }
    assert!(frames[0] == frames[4], "повторный выбор");
    assert!(frames[0] == frames[6], "отмена");
    if !dof {
        assert!(frames.iter().all(|frame| frame == &frames[0]));
        return;
    }
    let differences = |a: usize, b: usize, x: std::ops::Range<usize>, y: std::ops::Range<usize>| {
        let mut count = 0;
        for row in y {
            for col in x.clone() {
                let start = (row * 1280 + col) * 4;
                count += usize::from(frames[a][start..start + 4] != frames[b][start..start + 4]);
            }
        }
        count
    };
    for n in 1..frames.len() {
        assert_eq!(differences(0, n, 0..80, 0..80), 0);
        assert_eq!(differences(0, n, 100..300, 200..480), 0);
    }
    for (a, b) in [(1, 2), (3, 4), (1, 3), (2, 4)] {
        let changed = differences(a, b, 650..920, 180..540);
        println!("variants {a}/{b}: {changed} pixels at edge");
        assert!(changed > 0);
    }
}

// Задержка целого кадра стенда, включая ожидание GPU, без захвата и презентации.
fn measure_offscreen(app: &mut App, index: usize) {
    use bevy::render::render_resource::PollType;

    let device = app
        .sub_app(RenderApp)
        .world()
        .resource::<RenderDevice>()
        .clone();
    let mut samples = Vec::with_capacity(300);
    for frame in 0..320 {
        let start = Instant::now();
        app.update();
        device.poll(PollType::wait_indefinitely()).unwrap();
        if frame >= 20 {
            samples.push(start.elapsed().as_secs_f64() * 1000.);
        }
    }
    assert_eq!(
        app.sub_app(RenderApp)
            .world()
            .resource::<ToneSelection>()
            .ready,
        index
    );
    samples.sort_by(f64::total_cmp);
    println!(
        "offscreen variant {index} ms p50={:.3} p95={:.3} p99={:.3}",
        samples[149], samples[284], samples[296]
    );
}
