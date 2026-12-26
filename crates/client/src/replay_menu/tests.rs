use super::*;

#[test]
fn slowest_speed_edges_preserve_the_mode() {
    let mut watching = Watching::default();
    let mut keys = ButtonInput::default();
    keys.press(KeyCode::Minus);
    watching.speed_keys(&keys);
    assert!(watching.manual);
    keys.reset_all();
    keys.press(KeyCode::NumpadAdd);
    watching.speed_keys(&keys);
    assert!(!watching.manual);
    assert_eq!(watching.speed, 0);
}

#[test]
fn perspective_shortcuts_obey_modifiers_and_stop_at_eight_for_alt() {
    use KeyCode::*;
    for (held, expected) in [
        (&[Numpad1][..], Some(0)),
        (&[Numpad0], Some(9)),
        (&[NumpadMultiply], Some(10)),
        (&[AltLeft, Digit8], Some(7)),
        (&[AltRight, ShiftLeft, Digit1], Some(0)),
        (&[AltLeft, Digit9], None),
        (&[ControlLeft, Numpad2], None),
        (&[ShiftLeft, Numpad1], None),
        (&[Digit1], None),
    ] {
        let mut keys = ButtonInput::default();
        for &key in held {
            keys.press(key);
        }
        assert_eq!(side_key(&keys), expected, "{held:?}");
        keys.clear();
        assert_eq!(side_key(&keys), None);
    }
}

#[test]
fn merged_list_retains_exact_paths_for_duplicate_names() {
    use std::{fs, time::SystemTime};
    let base = std::env::temp_dir().join(format!("replay-list-{}", std::process::id()));
    let profile = base.join("replays");
    let auto = base.join("matches");
    assert!(list(&profile, &auto).0.is_empty());
    fs::create_dir(&base).unwrap();
    fs::create_dir(&profile).unwrap();
    fs::create_dir(&auto).unwrap();
    let a = profile.join("Битва.RePlay");
    let b = auto.join("Битва.replay");
    fs::File::create_new(&a)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH)
        .unwrap();
    fs::File::create_new(&b).unwrap();
    let tmp = auto.join("черновик.tmp");
    fs::File::create_new(&tmp).unwrap();
    let (rows, error) = list(&profile, &auto);
    assert!(error.is_none());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].path, b);
    assert_eq!(rows[1].path, a);
    assert!(list(&profile, &tmp).1.is_some());
    for file in [a, b, tmp] {
        fs::remove_file(file).unwrap();
    }
    for dir in [auto, profile, base] {
        fs::remove_dir(dir).unwrap();
    }
}

#[test]
fn failed_verification_never_reports_success() {
    let mut p = crate::simthread::Playback {
        tick: 0,
        ticks: 0,
        paused: true,
        speed: 10,
        expected_hash: 12,
        actual_hash: Some(12),
        error: None,
    };
    assert!(message(&p, 0).contains("хеш совпал"));
    p.error = Some("Нет хеша".into());
    assert!(message(&p, 0).contains("Нет хеша"));
    assert!(!message(&p, 0).contains("хеш совпал"));
}

/// Проверяем именно маршрутизацию мыши после раскладки, в том числе
/// на надписи дочернего элемента кнопки.
fn hover<T: Component + Copy + PartialEq + std::fmt::Debug>(
    app: &mut App,
    window: Entity,
    target: T,
) {
    let world = app.world_mut();
    let (node, tf) = world
        .query::<(&T, &ComputedNode, &UiGlobalTransform)>()
        .iter(world)
        .find_map(|(&b, n, t)| (b == target).then_some((n, t)))
        .unwrap();
    let pos = tf.translation;
    let half = node.size() / 2.;
    let size = world.get::<Window>(window).unwrap().size();
    println!("{target:?} {}: {pos:?} {:?}", size.y, node.size());
    assert!(half.min_element() > 10.);
    assert!((pos - half).min_element() >= 0.);
    assert!((pos + half).cmple(size).all());
    world
        .get_mut::<Window>(window)
        .unwrap()
        .set_cursor_position(Some(pos));
    app.update();
    let world = app.world_mut();
    let hovered: Vec<_> = world
        .query::<(&T, &Interaction)>()
        .iter(world)
        .filter_map(|(b, s)| (*s == Interaction::Hovered).then_some(*b))
        .collect();
    assert_eq!(hovered, [target]);
}

/// Оба экрана рендерятся без Winit и физического ввода.
/// Для проверки выбора CR_LOOPBACK_ONLY=1 и CR_RECORD_DIR указывают на каталог матчей.
#[test]
#[ignore = "M4-D4: GPU и локальный атлас"]
fn render_replay_menu() {
    use crate::statistics::tests::{swap_target, FocusTarget};
    use crate::{bitfont, hudatlas::HudAtlasRes, menu, ui};
    use bevy::ui::UiSystems;
    use bevy::{
        camera::RenderTarget,
        render::{
            render_resource::{TextureFormat, TextureUsages},
            view::screenshot::{save_to_disk, Screenshot},
        },
        ui::IsDefaultUiCamera,
    };
    let game = importer::find_game_dir(None).unwrap();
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
    ui::insert_font(&mut app);
    bitfont::insert_fonts(&mut app, Some(&game));
    let window = app.world_mut().spawn(Window::default()).id();
    app.insert_resource(HudAtlasRes::load(Some(&game)))
        .insert_resource(crate::GameDirRes(Some(game)))
        .insert_resource(MenuState::new(false))
        .init_resource::<crate::settings::SettingsStore>()
        .init_resource::<crate::lobby::LobbyState>()
        .init_resource::<NextState<AppState>>()
        .add_systems(
            PreUpdate,
            (
                swap_target.before(UiSystems::Focus),
                swap_target.after(UiSystems::Focus),
            ),
        )
        .add_systems(Update, (menu::sync_screen, input, bitfont::rebuild).chain());
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    std::fs::create_dir_all(&dir).unwrap();
    for (width, height) in [(1280, 720), (1920, 1080), (2560, 1369)] {
        let mut image =
            Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .resolution
            .set_physical_resolution(width, height);
        let camera = app
            .world_mut()
            .spawn((
                Camera2d,
                CompositingSpace::Srgb,
                IsDefaultUiCamera,
                RenderTarget::Image(target.clone().into()),
                FocusTarget(RenderTarget::Window(bevy::window::WindowRef::Entity(
                    window,
                ))),
            ))
            .id();
        for (screen, slug) in [
            (Screen::Main, "main"),
            (Screen::LoadGame, "saves"),
            (Screen::Replay, "list"),
        ] {
            app.world_mut().resource_mut::<MenuState>().screen = screen;
            let path = dir.join(format!("m4-d4.{height}.{slug}.ours.png"));
            let start = std::time::SystemTime::now();
            for i in 0..180 {
                app.update();
                if i == 25 {
                    if screen == Screen::Main {
                        hover(&mut app, window, menu::MenuButton::OpenReplay);
                    } else {
                        hover(&mut app, window, Action::Close);
                        if screen == Screen::Replay && std::env::var_os("CR_RECORD_DIR").is_some() {
                            use bevy::input::{mouse::MouseButtonInput, ButtonState};
                            hover(&mut app, window, Action::Select(0));
                            for state in [ButtonState::Pressed, ButtonState::Released] {
                                app.world_mut().write_message(MouseButtonInput {
                                    state,
                                    window,
                                    button: MouseButton::Left,
                                });
                                app.update();
                            }
                            app.update();
                            hover(&mut app, window, Action::Load);
                        }
                    }
                }
                if i == 35 {
                    app.world_mut()
                        .spawn(Screenshot::image(target.clone()))
                        .observe(save_to_disk(path.clone()));
                }
                if i > 35
                    && path
                        .metadata()
                        .and_then(|m| m.modified())
                        .is_ok_and(|t| t >= start)
                {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(path
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t >= start));
        }
        app.world_mut().despawn(camera);
    }
}
