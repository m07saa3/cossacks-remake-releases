//! Real UI layout and focus in a virtual window, without Winit, GPU or assets.
use super::*;
use crate::{hudatlas::HudAtlasRes, lobby, settings};
use bevy::{
    camera::{ComputedCameraValues, RenderTargetInfo},
    input::{
        keyboard::{Key, KeyboardInput},
        mouse::MouseButtonInput,
        ButtonState, InputPlugin,
    },
    window::PrimaryWindow,
};

fn app(width: u32, height: u32, dpi: f32) -> (App, Entity) {
    let mut app = App::new();
    let mut resolution = bevy::window::WindowResolution::new(width, height);
    resolution.set_scale_factor_override(Some(dpi));
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        InputPlugin,
        WindowPlugin {
            primary_window: Some(Window {
                resolution,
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
    .insert_resource(MenuState::new(false))
    .insert_resource(GameDirRes(None))
    .insert_resource(UiFont(default()))
    .init_resource::<BitFonts>()
    .init_resource::<HudAtlasRes>()
    .init_resource::<NextState<AppState>>()
    .init_resource::<settings::SettingsStore>()
    .init_resource::<settings::SettingsScreen>()
    .init_resource::<lobby::LobbyState>()
    .init_resource::<crate::input::FiredShortcuts>()
    .add_systems(
        PreUpdate,
        crate::input::shortcuts
            .after(bevy::input::InputSystems)
            .after(bevy::ui::UiSystems::Focus),
    )
    .add_systems(
        Update,
        (
            sync_screen,
            lobby::sync,
            ui::field_click,
            ui::field_input,
            buttons,
            internet::button_focus,
            lobby::buttons,
            ui::field_render,
            status_text,
        )
            .chain(),
    );
    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    // Without the renderer, supply the physical target dimensions that its camera system sets.
    world.spawn((
        Camera2d,
        Camera {
            computed: ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(width, height),
                    scale_factor: dpi,
                }),
                ..default()
            },
            ..default()
        },
    ));
    app.update();
    app.update();
    (app, window)
}

fn cursor(app: &mut App, window: Entity, pos: Vec2) {
    app.world_mut()
        .get_mut::<Window>(window)
        .unwrap()
        .set_physical_cursor_position(Some(pos.as_dvec2()));
    app.update();
}

fn button(app: &mut App, window: Entity, state: ButtonState) {
    app.world_mut().write_message(MouseButtonInput {
        window,
        state,
        button: MouseButton::Left,
    });
    app.update();
}

fn hover(app: &mut App, window: Entity, target: MenuButton, offset: f32) -> Entity {
    let world = app.world_mut();
    let (entity, pos) = world
        .query::<(Entity, &MenuButton, &ComputedNode, &UiGlobalTransform)>()
        .iter(world)
        .find_map(|(e, &b, node, transform)| {
            (b == target).then(|| {
                (
                    e,
                    transform.transform_point2(Vec2::new(node.size().x * offset, 0.)),
                )
            })
        })
        .unwrap();
    cursor(app, window, pos);
    let world = app.world_mut();
    let hovered: Vec<_> = world
        .query::<(&MenuButton, &Interaction)>()
        .iter(world)
        .filter_map(|(&b, &state)| (state == Interaction::Hovered).then_some(b))
        .collect();
    assert_eq!(hovered, [target], "cursor {pos:?}");
    entity
}

fn key(app: &mut App, window: Entity, key_code: KeyCode, logical_key: Key, state: ButtonState) {
    app.world_mut().write_message(KeyboardInput {
        window,
        key_code,
        logical_key,
        state,
        text: None,
        repeat: false,
    });
    app.update();
}

#[test]
fn network_lan_actions_and_inert_online_tab() {
    use MenuButton::*;
    for (w, h, dpi) in [(1280, 720, 1.), (1920, 1080, 1.5), (3840, 2160, 2.)] {
        let (mut app, window) = app(w, h, dpi);
        ui::insert_font(&mut app);
        let click = |app: &mut App, target| {
            hover(app, window, target, 0.);
            button(app, window, ButtonState::Pressed);
            button(app, window, ButtonState::Released);
            app.update();
        };
        click(&mut app, OpenNetwork);
        let world = app.world_mut();
        let mut online = None;
        let mut lan = false;
        for (entity, text, color, node, transform) in world
            .query::<(Entity, &Text, &TextColor, &ComputedNode, &UiGlobalTransform)>()
            .iter(world)
        {
            let pos = transform.translation;
            let half = node.size() / 2.;
            assert!((pos - half).cmpge(Vec2::ZERO).all(), "{}", text.0);
            assert!(
                (pos + half).cmple(Vec2::new(w as f32, h as f32)).all(),
                "{}",
                text.0
            );
            match text.0.as_str() {
                "LAN" => lan = color.0 == ui::TEXT_ACCENT,
                "Online" => {
                    let gray = color.0.to_srgba();
                    assert_eq!(gray.red, gray.green);
                    assert_eq!(gray.red, gray.blue);
                    assert!(world.get::<Interaction>(entity).is_none());
                    online = Some(pos);
                }
                _ => {}
            }
        }
        assert!(lan);
        cursor(&mut app, window, online.unwrap());
        button(&mut app, window, ButtonState::Pressed);
        button(&mut app, window, ButtonState::Released);
        for (code, logical) in [
            (KeyCode::KeyO, Key::Character("o".into())),
            (KeyCode::Enter, Key::Enter),
        ] {
            key(
                &mut app,
                window,
                code,
                logical.clone(),
                ButtonState::Pressed,
            );
            key(&mut app, window, code, logical, ButtonState::Released);
        }
        let menu = app.world().resource::<MenuState>();
        assert_eq!(menu.screen, Screen::Network);
        assert_eq!(menu.internet_button, None);
        for (target, screen, action) in [
            (OpenHost, Screen::Host, CreateRoom),
            (OpenJoin, Screen::Join, Connect),
            (OpenProtectedHost, Screen::ProtectedHost, CreateInternet),
            (OpenProtectedJoin, Screen::Internet, JoinInternet),
            (OpenInvitations, Screen::Invitations, JoinInvitation),
        ] {
            click(&mut app, target);
            assert_eq!(app.world().resource::<MenuState>().screen, screen);
            let world = app.world_mut();
            assert_eq!(
                world
                    .query::<&TextField>()
                    .iter(world)
                    .any(|f| f.id == FieldId::Password),
                matches!(screen, Screen::ProtectedHost | Screen::Internet)
            );
            hover(&mut app, window, action, 0.);
            if screen == Screen::Join {
                let world = app.world_mut();
                let mut address = world
                    .query::<&mut TextField>()
                    .iter_mut(world)
                    .find(|f| f.id == FieldId::Addr)
                    .unwrap();
                assert_eq!(address.value, "127.0.0.1:7777");
                address.value.clear();
                click(&mut app, Connect);
                assert_eq!(
                    app.world().resource::<MenuState>().error.as_deref(),
                    Some("Адрес пуст")
                );
            }
            click(&mut app, Back);
            assert_eq!(app.world().resource::<MenuState>().screen, Screen::Network);
        }
        click(&mut app, OpenReturns);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Returns);
        click(&mut app, Back);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Network);
    }
}

#[test]
fn network_keyboard_focus_and_actions() {
    use MenuButton::*;
    for (w, h, dpi) in [(1280, 720, 1.), (1920, 1080, 1.5), (3840, 2160, 2.)] {
        let (mut app, window) = app(w, h, dpi);
        ui::insert_font(&mut app);
        app.world_mut().resource_mut::<MenuState>().screen = Screen::Network;
        app.update();
        let press = |app: &mut App, code, logical: Key| {
            key(app, window, code, logical.clone(), ButtonState::Pressed);
            key(app, window, code, logical, ButtonState::Released);
        };
        let check_focus = |app: &mut App, expected| {
            let world = app.world_mut();
            let menu = world.resource::<MenuState>();
            assert_eq!(menu.screen, Screen::Network);
            assert_eq!(menu.internet_button, Some(expected));
            let mut focused = Vec::new();
            for (&button, children) in world.query::<(&MenuButton, &Children)>().iter(world) {
                let color = world.get::<TextColor>(children[0]).unwrap().0;
                if color == ui::TEXT_ACCENT {
                    focused.push(button);
                } else {
                    assert_eq!(color, ui::TEXT_MAIN);
                }
            }
            assert_eq!(focused, [expected]);
            let (_, online) = world
                .query::<(&Text, &TextColor)>()
                .iter(world)
                .find(|(text, _)| text.0 == "Online")
                .unwrap();
            assert_eq!(online.0, Color::srgb(0.55, 0.55, 0.55));
        };
        for expected in [
            OpenProtectedHost,
            OpenProtectedJoin,
            OpenHost,
            OpenJoin,
            OpenInvitations,
            OpenReturns,
            Back,
            OpenProtectedHost,
        ] {
            press(&mut app, KeyCode::Tab, Key::Tab);
            check_focus(&mut app, expected);
        }
        key(
            &mut app,
            window,
            KeyCode::ShiftRight,
            Key::Shift,
            ButtonState::Pressed,
        );
        for expected in [
            Back,
            OpenReturns,
            OpenInvitations,
            OpenJoin,
            OpenHost,
            OpenProtectedJoin,
            OpenProtectedHost,
        ] {
            press(&mut app, KeyCode::Tab, Key::Tab);
            check_focus(&mut app, expected);
        }
        key(
            &mut app,
            window,
            KeyCode::ShiftRight,
            Key::Shift,
            ButtonState::Released,
        );
        for (steps, screen) in [
            (1, Screen::ProtectedHost),
            (2, Screen::Internet),
            (3, Screen::Host),
            (4, Screen::Join),
            (5, Screen::Invitations),
            (6, Screen::Returns),
            (7, Screen::Main),
        ] {
            if steps > 1 {
                for _ in 0..steps {
                    press(&mut app, KeyCode::Tab, Key::Tab);
                }
            }
            press(&mut app, KeyCode::Enter, Key::Enter);
            assert_eq!(app.world().resource::<MenuState>().screen, screen);
            if screen != Screen::Main {
                press(&mut app, KeyCode::Escape, Key::Escape);
                let menu = app.world().resource::<MenuState>();
                assert_eq!(menu.screen, Screen::Network);
                assert_eq!(menu.internet_button, None);
            }
        }
    }
}

#[test]
fn protected_host_adapter_choice_and_keyboard() {
    for (width, height, dpi) in [(1280, 720, 1.), (1920, 1080, 1.5), (3840, 2160, 2.)] {
        let (mut app, window) = app(width, height, dpi);
        ui::insert_font(&mut app);
        let mut menu = app.world_mut().resource_mut::<MenuState>();
        menu.adapters = internet::Adapters::fixture();
        menu.screen = Screen::ProtectedHost;
        app.update();
        let press = |app: &mut App, code, logical: Key| {
            key(app, window, code, logical.clone(), ButtonState::Pressed);
            key(app, window, code, logical, ButtonState::Released);
        };
        for _ in 0..2 {
            press(&mut app, KeyCode::Tab, Key::Tab);
        }
        assert_eq!(
            app.world().resource::<MenuState>().internet_button,
            Some(MenuButton::NextAdapter)
        );
        press(&mut app, KeyCode::Enter, Key::Enter);
        let world = app.world_mut();
        assert!(world
            .query::<&Text>()
            .iter(world)
            .any(|t| t.0.contains("10.0.0.3")));
        hover(&mut app, window, MenuButton::NextAdapter, 0.);
        button(&mut app, window, ButtonState::Pressed);
        button(&mut app, window, ButtonState::Released);
        let world = app.world_mut();
        assert!(world
            .query::<&Text>()
            .iter(world)
            .any(|t| t.0.contains("192.168.1.20")));
        for (text, node, transform) in world
            .query::<(&Text, &ComputedNode, &UiGlobalTransform)>()
            .iter(world)
        {
            let pos = transform.translation;
            assert!(
                (pos - node.size() / 2.).cmpge(Vec2::ZERO).all(),
                "{}",
                text.0
            );
            assert!(
                (pos + node.size() / 2.)
                    .cmple(Vec2::new(width as f32, height as f32))
                    .all(),
                "{}",
                text.0
            );
        }
        press(&mut app, KeyCode::Escape, Key::Escape);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Network);
    }
}

#[test]
#[ignore = "Внеэкранная съёмка форм с тестовыми адресами, требуется GPU"]
fn render_protected_forms() {
    use bevy::camera::RenderTarget;
    use bevy::render::render_resource::{TextureFormat, TextureUsages};
    use bevy::render::view::screenshot::{save_to_disk, Screenshot};
    use bevy::ui::IsDefaultUiCamera;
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
    let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    app.world_mut().spawn((
        Camera2d,
        IsDefaultUiCamera,
        RenderTarget::Image(target.clone().into()),
    ));
    let mut menu = MenuState::new(false);
    menu.adapters = internet::Adapters::fixture();
    app.insert_resource(menu)
        .insert_resource(GameDirRes(None))
        .init_resource::<BitFonts>()
        .init_resource::<lobby::LobbyState>()
        .init_resource::<settings::SettingsStore>()
        .add_systems(Update, (sync_screen, ui::field_render).chain());
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../asset-cache/reference");
    for (screen, label) in [
        (Screen::Network, "network"),
        (Screen::ProtectedHost, "host"),
        (Screen::Internet, "guest"),
    ] {
        app.world_mut().resource_mut::<MenuState>().screen = screen;
        let file = dir.join(format!("M4-unified-room.{label}.png"));
        let start = std::time::SystemTime::now();
        for frame in 0..65 {
            app.update();
            if frame == 40 {
                app.world_mut()
                    .spawn(Screenshot::image(target.clone()))
                    .observe(save_to_disk(file.clone()));
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert!(file.metadata().unwrap().modified().unwrap() >= start);
    }
}

#[test]
fn internet_form_focus_error_and_retry() {
    for (w, h, dpi) in [(1280, 720, 1.), (1920, 1080, 1.5), (3840, 2160, 2.)] {
        let (mut app, window) = app(w, h, dpi);
        ui::insert_font(&mut app);
        app.world_mut().resource_mut::<MenuState>().screen = Screen::Internet;
        app.update();
        let press = |app: &mut App, code, logical| {
            key(app, window, code, logical, ButtonState::Pressed);
            key(
                app,
                window,
                code,
                Key::Unidentified(bevy::input::keyboard::NativeKey::Unidentified),
                ButtonState::Released,
            );
        };
        let click = |app: &mut App, target| {
            hover(app, window, target, 0.);
            button(app, window, ButtonState::Pressed);
            button(app, window, ButtonState::Released);
        };
        let error = |app: &App, part: &str| {
            let menu = app.world().resource::<MenuState>();
            assert_eq!(menu.screen, Screen::Internet);
            assert!(menu.error.as_deref().unwrap().contains(part));
        };
        let set_field = |app: &mut App, id, value: &str| {
            let world = app.world_mut();
            let mut field = world
                .query::<&mut TextField>()
                .iter_mut(world)
                .find(|f| f.id == id)
                .unwrap();
            assert!(field.focused);
            field.value = value.into();
        };
        press(&mut app, KeyCode::Tab, Key::Tab);
        set_field(&mut app, FieldId::Name, "Друг");
        press(&mut app, KeyCode::Enter, Key::Enter);
        set_field(&mut app, FieldId::Addr, "127.0.0.1:7778");
        press(&mut app, KeyCode::Tab, Key::Tab);
        press(&mut app, KeyCode::Enter, Key::Enter);
        assert_eq!(
            app.world().resource::<MenuState>().internet_button,
            Some(MenuButton::JoinInternet)
        );
        press(&mut app, KeyCode::NumpadEnter, Key::Enter);
        error(&app, "IPv4");
        let world = app.world_mut();
        let mut query = world.query::<(&TextField, &UiGlobalTransform, &ComputedNode)>();
        let mut password = Vec2::ZERO;
        for (field, transform, node) in query.iter(world) {
            let pos = transform.translation;
            assert!((pos - node.size() / 2.).cmpge(Vec2::ZERO).all());
            assert!((pos + node.size() / 2.)
                .cmple(Vec2::new(w as f32, h as f32))
                .all());
            if field.id == FieldId::Password {
                password = pos;
            }
        }
        let world = app.world_mut();
        let mut query = world.query::<(&MenuButton, &UiGlobalTransform, &ComputedNode)>();
        for (_, transform, node) in query.iter(world) {
            let pos = transform.translation;
            assert!((pos - node.size() / 2.).cmpge(Vec2::ZERO).all());
            assert!((pos + node.size() / 2.)
                .cmple(Vec2::new(w as f32, h as f32))
                .all());
        }
        cursor(&mut app, window, password);
        button(&mut app, window, ButtonState::Pressed);
        button(&mut app, window, ButtonState::Released);
        key(
            &mut app,
            window,
            KeyCode::ShiftLeft,
            Key::Shift,
            ButtonState::Pressed,
        );
        press(&mut app, KeyCode::Tab, Key::Tab);
        key(
            &mut app,
            window,
            KeyCode::ShiftLeft,
            Key::Shift,
            ButtonState::Released,
        );
        set_field(&mut app, FieldId::Addr, "127.0.0.1");
        press(&mut app, KeyCode::Tab, Key::Tab);
        click(&mut app, MenuButton::JoinInternet);
        error(&app, "пароль");
        set_field(&mut app, FieldId::Password, "Друг");
        click(&mut app, MenuButton::JoinInternet);
        error(&app, "Имя");
        set_field(&mut app, FieldId::Password, " ");
        app.world_mut().write_message(KeyboardInput {
            window,
            key_code: KeyCode::KeyS,
            logical_key: Key::Character("с".into()),
            state: ButtonState::Pressed,
            text: Some("секретная фраза".into()),
            repeat: false,
        });
        app.update();
        press(&mut app, KeyCode::Backspace, Key::Backspace);
        let world = app.world_mut();
        let mut query = world.query::<&Text>();
        assert!(query.iter(world).any(|t| t.0.starts_with('•')));
        assert!(!query.iter(world).any(|t| t.0.contains("секретная")));
        // Публичный конструктор отклоняет loopback до открытия сокета.
        click(&mut app, MenuButton::JoinInternet);
        error(&app, "внешний IPv4");
        click(&mut app, MenuButton::Back);
        let world = app.world_mut();
        assert!(world
            .query::<&TextField>()
            .iter(world)
            .find(|f| f.id == FieldId::Password)
            .unwrap()
            .value
            .is_empty());
        app.update();
        click(&mut app, MenuButton::OpenInvitations);
        app.update();
        let world = app.world_mut();
        assert!(!world
            .query::<&TextField>()
            .iter(world)
            .any(|f| f.id == FieldId::Password));
        press(&mut app, KeyCode::Tab, Key::Tab);
        set_field(&mut app, FieldId::Name, "Друг");
        hover(&mut app, window, MenuButton::OpenInvitation, 0.);
        click(&mut app, MenuButton::JoinInvitation);
        assert!(app
            .world()
            .resource::<MenuState>()
            .error
            .as_deref()
            .unwrap()
            .contains("Ctrl+V"));
        press(&mut app, KeyCode::Tab, Key::Tab);
        set_field(&mut app, FieldId::Addr, "127.0.0.1");
        click(&mut app, MenuButton::CreateInvitations);
        assert!(app
            .world()
            .resource::<MenuState>()
            .error
            .as_deref()
            .unwrap()
            .contains("внешний IPv4"));
        press(&mut app, KeyCode::Escape, Key::Escape);
        app.update();
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Network);
    }
}

#[test]
fn ui_picking_home_all_actions_by_mouse_and_keyboard() {
    // The editor host writes its replay on shutdown. Scope the server's
    // recording override to this test, even when other tests run in parallel.
    const CHILD: &str = "CR_HOME_PICKING_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let record = std::path::absolute(std::env::temp_dir())
            .unwrap()
            .join(format!("home-picking-{}", std::process::id()));
        std::fs::create_dir(&record).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .env(CHILD, "1")
            .env("CR_LOOPBACK_ONLY", "1")
            .env("CR_RECORD_DIR", &record)
            .args([
                "--exact",
                "menu::home::picking_tests::ui_picking_home_all_actions_by_mouse_and_keyboard",
                "--nocapture",
            ])
            .output();
        std::fs::remove_dir_all(record).unwrap();
        let output = output.unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("test result: ok. 1 passed;"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    use MenuButton::*;
    for (target, code, letter, expected) in [
        (OpenNetwork, KeyCode::KeyM, "m", Screen::Network),
        (OpenCustom, KeyCode::KeyR, "r", Screen::Custom),
        (OpenGame, KeyCode::KeyL, "l", Screen::LoadGame),
        (OpenReplay, KeyCode::KeyP, "P", Screen::Replay),
        (OpenSettings, KeyCode::KeyS, "s", Screen::Main),
        (OpenEditor, KeyCode::KeyE, "e", Screen::Main),
        (Quit, KeyCode::KeyX, "x", Screen::Main),
    ] {
        for keyboard in [false, true] {
            let (mut app, window) = app(1920, 1080, 1.);
            if keyboard {
                if target == OpenReplay {
                    key(
                        &mut app,
                        window,
                        KeyCode::ShiftLeft,
                        Key::Shift,
                        ButtonState::Pressed,
                    );
                }
                key(
                    &mut app,
                    window,
                    code,
                    Key::Character(letter.into()),
                    ButtonState::Pressed,
                );
            } else {
                hover(&mut app, window, target, 0.);
                button(&mut app, window, ButtonState::Pressed);
            }
            let world = app.world();
            let menu = world.resource::<MenuState>();
            assert_eq!(menu.screen, Screen::Main);
            assert!(!menu.starting && !world.resource::<settings::SettingsScreen>().open);
            assert!(app.should_exit().is_none());
            if keyboard {
                key(
                    &mut app,
                    window,
                    code,
                    Key::Character(letter.into()),
                    ButtonState::Released,
                );
            } else {
                button(&mut app, window, ButtonState::Released);
            }
            let world = app.world();
            let menu = world.resource::<MenuState>();
            assert_eq!(menu.screen, expected, "{target:?}, keyboard={keyboard}");
            assert_eq!(
                world.resource::<settings::SettingsScreen>().open,
                target == OpenSettings
            );
            assert_eq!(menu.starting, target == OpenEditor);
            assert_eq!(menu.pending_editor, target == OpenEditor);
            assert_eq!(world.contains_resource::<HostGuard>(), target == OpenEditor);
            assert_eq!(
                app.should_exit(),
                (target == Quit).then_some(AppExit::Success)
            );
        }
    }
}

#[test]
fn ui_picking_home_navigation_at_window_and_interface_scales() {
    for (w, h, dpi) in [
        (1280, 720, 1.),
        (1920, 1080, 1.),
        (2560, 2160, 1.),
        (3840, 2160, 2.),
    ] {
        let (mut app, window) = app(w, h, dpi);
        let world = app.world_mut();
        let mut rows: Vec<_> = world
            .query::<(
                &MenuButton,
                &UiGlobalTransform,
                &ComputedNode,
                Option<&bevy::ui::CalculatedClip>,
            )>()
            .iter(world)
            .map(|(&button, transform, node, clip)| {
                let half = node.size() / 2.;
                for corner in [-half, half] {
                    let point = transform.transform_point2(corner);
                    assert!(
                        point.cmpge(Vec2::ZERO).all()
                            && point.cmple(Vec2::new(w as f32, h as f32)).all()
                    );
                    assert!(clip.is_none_or(|clip| clip.clip.contains(point)));
                }
                (transform.translation.y, button)
            })
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(
            rows.iter().map(|&(_, button)| button).collect::<Vec<_>>(),
            [
                MenuButton::OpenNetwork,
                MenuButton::OpenCustom,
                MenuButton::OpenGame,
                MenuButton::OpenReplay,
                MenuButton::OpenSettings,
                MenuButton::OpenEditor,
                MenuButton::Quit,
            ]
        );
        assert_eq!(world.query::<&ui::UiDisabled>().iter(world).count(), 0);
        let custom = hover(&mut app, window, MenuButton::OpenCustom, 0.4);
        button(&mut app, window, ButtonState::Pressed);
        assert_eq!(
            app.world().get::<Interaction>(custom),
            Some(&Interaction::Pressed)
        );
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
        cursor(&mut app, window, Vec2::new(5., 5.));
        button(&mut app, window, ButtonState::Released);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
        hover(&mut app, window, MenuButton::OpenCustom, 0.);
        button(&mut app, window, ButtonState::Pressed);
        button(&mut app, window, ButtonState::Released);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Custom);
        app.update();
        let world = app.world_mut();
        assert_eq!(
            world
                .query_filtered::<Entity, With<lobby::LobbyRoot>>()
                .iter(world)
                .count(),
            1
        );
        let back = world
            .query::<(&lobby::LobbyClick, &UiGlobalTransform)>()
            .iter(world)
            .find_map(|(b, t)| matches!(b, lobby::LobbyClick::Back).then_some(t.translation))
            .unwrap();
        cursor(&mut app, window, back);
        button(&mut app, window, ButtonState::Pressed);
        button(&mut app, window, ButtonState::Released);
        app.update();
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);

        hover(&mut app, window, MenuButton::OpenReplay, 0.);
        button(&mut app, window, ButtonState::Pressed);
        button(&mut app, window, ButtonState::Released);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Replay);
        app.update();
        let world = app.world_mut();
        // Browser input is omitted because it enumerates files in the real profile.
        assert_eq!(world.query::<&MenuButton>().iter(world).count(), 0);
        assert_eq!(
            world
                .query_filtered::<Entity, With<lobby::LobbyRoot>>()
                .iter(world)
                .count(),
            0
        );
    }
}
