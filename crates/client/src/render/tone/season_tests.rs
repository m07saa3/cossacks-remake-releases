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

fn check_gpu(contrast: bool) {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>()
            .disable::<bevy::audio::AudioPlugin>(),
    );
    let mut settings: crate::settings::SettingsStore = ron::from_str("(video: ())").unwrap();
    settings.video.post.contrast = contrast;
    app.insert_resource(settings)
        .insert_resource(Game::new())
        .insert_resource(crate::GameDirRes(importer::find_game_dir(None).ok()))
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
