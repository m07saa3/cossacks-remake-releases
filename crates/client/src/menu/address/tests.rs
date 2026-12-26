use super::*;
use crate::settings::{self, SettingsScreen};
use bevy::ecs::system::RunSystemOnce;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::ButtonState;

#[derive(Resource, Default)]
struct Probe {
    input: Option<String>,
    reads: usize,
    copies: Vec<String>,
    writes: usize,
    fail_copy: bool,
    path: Option<PathBuf>,
}

fn app(screen: Screen, store: SettingsStore) -> App {
    let mut app = App::new();
    app.insert_resource(MenuState {
        screen,
        ..MenuState::new(false)
    })
    .insert_resource(GameDirRes(None))
    .insert_resource(UiFont(default()))
    .insert_resource(store)
    .init_resource::<crate::bitfont::BitFonts>()
    .init_resource::<crate::lobby::LobbyState>()
    .init_resource::<SettingsScreen>()
    .init_resource::<ButtonInput<KeyCode>>()
    .init_resource::<Probe>()
    .add_message::<KeyboardInput>()
    .add_systems(
        Update,
        (
            sync_screen,
            ui::field_click,
            ui::field_input,
            probe,
            ui::field_render,
        )
            .chain(),
    );
    app.update();
    app
}

fn probe(
    mut history: Local<History>,
    mut fields: Query<&mut TextField>,
    mut menu: ResMut<MenuState>,
    mut store: ResMut<SettingsStore>,
    keys: Res<ButtonInput<KeyCode>>,
    mut probe: ResMut<Probe>,
    settings: Res<SettingsScreen>,
) {
    if !is_form(menu.screen) || !menu.showing(menu.screen) || menu.starting || settings.open {
        return;
    }
    let Probe {
        input,
        reads,
        copies,
        writes,
        fail_copy,
        path,
    } = &mut *probe;
    let mut read = || {
        *reads += 1;
        input.take().ok_or_else(|| io::Error::other("занято"))
    };
    let handled = history.apply(
        &mut fields,
        &mut menu,
        &mut store,
        Some(&keys),
        &mut read,
        |value| {
            copies.push(value.to_owned());
            if *fail_copy {
                Err(io::Error::other("занято"))
            } else {
                Ok(())
            }
        },
        |store| {
            *writes += 1;
            if let Some(path) = path {
                server::saves::write_atomic(path, settings::to_ron(store)?.as_bytes())?;
            }
            Ok(())
        },
    );
    if !handled && menu.screen != Screen::Join {
        internet::shortcut(&keys, &mut fields, &mut menu, read);
    }
}

fn field(app: &mut App, id: FieldId) -> Mut<'_, TextField> {
    let world = app.world_mut();
    world
        .query::<&mut TextField>()
        .iter_mut(world)
        .find(|f| f.id == id)
        .unwrap()
}

fn event(app: &mut App, key_code: KeyCode, text: &str, repeat: bool) {
    app.world_mut().write_message(KeyboardInput {
        window: Entity::PLACEHOLDER,
        key_code,
        logical_key: Key::Character(text.into()),
        state: ButtonState::Pressed,
        text: Some(text.into()),
        repeat,
    });
}

fn chord(app: &mut App, control: KeyCode, key: KeyCode, text: Option<&str>, release: bool) {
    let world = app.world_mut();
    world.resource_mut::<Probe>().input = text.map(str::to_owned);
    let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
    keys.reset_all();
    keys.press(control);
    keys.press(key);
    if release {
        keys.release(control);
    }
    event(app, key, "ы", false);
    event(app, key, "ы", true);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .clear();
    if !release {
        event(app, key, "ы", true);
    }
    app.update();
}

fn change_screen(app: &mut App, screen: Screen) {
    app.world_mut().resource_mut::<MenuState>().screen = screen;
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();
    app.update();
}

#[test]
fn address_chords_are_physical_and_once_per_press() {
    for screen in [
        Screen::Join,
        Screen::ProtectedHost,
        Screen::Internet,
        Screen::Invitations,
    ] {
        let (input, expected) = if screen == Screen::Join {
            (" 192.168.1.23:4567\r\n", "192.168.1.23:4567")
        } else {
            (" 8.8.8.8:7778\n", "8.8.8.8")
        };
        for ctrl in [KeyCode::ControlLeft, KeyCode::ControlRight] {
            for release in [false, true] {
                let mut app = app(screen, default());
                field(&mut app, FieldId::Addr).focused = true;
                for _ in 0..2 {
                    chord(&mut app, ctrl, KeyCode::KeyV, Some(input), release);
                    chord(&mut app, ctrl, KeyCode::KeyC, None, release);
                }
                let addr = field(&mut app, FieldId::Addr);
                assert_eq!(addr.value, expected);
                assert!(addr.focused);
                let probe = app.world().resource::<Probe>();
                assert_eq!(probe.reads, 2);
                assert_eq!(probe.copies, [expected, expected]);
                assert_eq!(probe.writes, 1);
            }
        }
    }
}

#[test]
fn address_rejects_invalid_paste_and_keeps_last_public_ip() {
    for screen in [
        Screen::Join,
        Screen::ProtectedHost,
        Screen::Internet,
        Screen::Invitations,
    ] {
        let mut app = app(screen, default());
        let ctrl = KeyCode::ControlLeft;
        field(&mut app, FieldId::Addr).focused = true;
        if screen != Screen::Join {
            chord(&mut app, ctrl, KeyCode::KeyC, None, false);
            assert!(app.world().resource::<Probe>().copies.is_empty());
        }
        chord(&mut app, ctrl, KeyCode::KeyV, Some("8.8.8.8"), false);
        let long = "1".repeat(97);
        let mut bad = vec![
            "",
            "  ",
            "8.8.8.8:0",
            "8.8.8.8:65536",
            "8.8.8.8\n1.2.3.4",
            "8.8.8.8:",
            "8.8.8.8:7778:1",
            "::1",
            "2001:db8::abcd",
            "host",
            "C3I1-secret",
            "8.8.8.256",
            &long,
        ];
        if screen == Screen::Join {
            bad.extend(["[::1]:0", "[::1]:65536"]);
        } else {
            bad.extend([
                "8.8.8.8:7777",
                "8.8.8.8:8888",
                "8.8.8.8 :7778",
                "[::1]:7778",
            ]);
        }
        for text in bad.into_iter().map(Some).chain([None]) {
            chord(&mut app, ctrl, KeyCode::KeyV, text, false);
            assert_eq!(field(&mut app, FieldId::Addr).value, "8.8.8.8");
            let error = app
                .world()
                .resource::<MenuState>()
                .error
                .as_deref()
                .unwrap();
            assert!(error.contains("адрес") && !error.contains("secret"));
        }
        if screen == Screen::Join {
            assert_eq!(
                app.world().resource::<SettingsStore>().last_lan.as_deref(),
                Some("8.8.8.8")
            );
        }
        app.world_mut().resource_mut::<Probe>().fail_copy = true;
        chord(&mut app, ctrl, KeyCode::KeyC, None, false);
        assert!(app
            .world()
            .resource::<MenuState>()
            .error
            .as_deref()
            .unwrap()
            .contains("скопировать адрес"));
        if screen != Screen::Join {
            for ip in [
                "127.0.0.1",
                "192.168.1.1",
                "100.64.0.1",
                "169.254.0.1",
                "198.19.0.1",
                "192.0.2.1",
                "0.0.0.1",
                "224.0.0.1",
            ] {
                if screen == Screen::Internet && is_private_ipv4(ip.parse().unwrap()) {
                    continue;
                }
                chord(&mut app, ctrl, KeyCode::KeyV, Some(ip), false);
                assert_eq!(field(&mut app, FieldId::Addr).value, ip);
                assert!(app.world().resource::<MenuState>().error.is_none());
                assert_eq!(
                    initial(app.world().resource::<SettingsStore>(), screen),
                    "8.8.8.8"
                );
            }
        }
        assert_eq!(app.world().resource::<Probe>().writes, 1);
    }
}

#[test]
fn address_lan_connect_by_name() {
    let mut app = app(Screen::Join, default());
    field(&mut app, FieldId::Addr).focused = true;
    field(&mut app, FieldId::Addr).value.clear();
    event(&mut app, KeyCode::KeyL, "localhost", false);
    app.update();
    assert_eq!(field(&mut app, FieldId::Addr).value, "localhost");
    assert!(app.world().resource::<SettingsStore>().last_lan.is_none());
    app.world_mut()
        .run_system_once(
            |fields: Query<&TextField>,
             mut menu: ResMut<MenuState>,
             mut lobby: ResMut<crate::lobby::LobbyState>| {
                connect(&fields, &mut menu, &mut lobby);
            },
        )
        .unwrap();
    assert_eq!(
        app.world().resource::<MenuState>().error.as_deref(),
        Some("Соединение…")
    );
}

#[test]
fn address_lan_ipv6_requires_port() {
    let mut app = app(Screen::Join, default());
    field(&mut app, FieldId::Addr).focused = true;
    let address = "[::1]:65535";
    chord(
        &mut app,
        KeyCode::ControlLeft,
        KeyCode::KeyV,
        Some(address),
        false,
    );
    assert_eq!(field(&mut app, FieldId::Addr).value, address);
    for text in ["::1", "2001:db8::abcd"] {
        field(&mut app, FieldId::Addr).value.clear();
        event(&mut app, KeyCode::Semicolon, text, false);
        app.update();
        assert_eq!(field(&mut app, FieldId::Addr).value, text);
        assert_eq!(
            app.world().resource::<SettingsStore>().last_lan.as_deref(),
            Some(address)
        );
    }
    assert_eq!(app.world().resource::<Probe>().writes, 1);
}

#[test]
fn address_nonfocused_chords_keep_secrets_in_their_fields() {
    for (screen, secret) in [
        (Screen::Join, None),
        (Screen::ProtectedHost, Some(FieldId::Password)),
        (Screen::Internet, Some(FieldId::Password)),
        (Screen::Invitations, Some(FieldId::Invitation)),
    ] {
        for (focus, button) in [
            (Some(FieldId::Name), None),
            (secret, None),
            (None, None),
            (None, Some(MenuButton::Back)),
        ] {
            let mut app = app(screen, default());
            app.world_mut().resource_mut::<MenuState>().internet_button = button;
            let ctrl = KeyCode::ControlRight;
            if let Some(id) = focus {
                field(&mut app, id).focused = true;
            }
            if let Some(id) = secret {
                field(&mut app, id).value = "old".into();
            }
            chord(&mut app, ctrl, KeyCode::KeyC, None, true);
            assert!(app.world().resource::<Probe>().copies.is_empty());
            chord(
                &mut app,
                ctrl,
                KeyCode::KeyV,
                Some("  C3I1-secret  "),
                false,
            );
            if let Some(id) = secret {
                let expected = if id == FieldId::Password {
                    "  C3I1-secret  "
                } else {
                    "C3I1-secret"
                };
                assert_eq!(field(&mut app, id).value, expected);
                assert!(field(&mut app, id).focused);
                assert!(app
                    .world()
                    .resource::<MenuState>()
                    .internet_button
                    .is_none());
                let world = app.world_mut();
                assert!(world
                    .query::<&Text>()
                    .iter(world)
                    .all(|t| !t.0.contains("secret")));
                chord(&mut app, ctrl, KeyCode::KeyV, None, false);
                assert!(field(&mut app, id).value.is_empty());
            } else {
                assert_eq!(app.world().resource::<Probe>().reads, 0);
            }
            assert_eq!(app.world().resource::<Probe>().writes, 0);
        }
    }
}

#[test]
fn address_history_round_trip_and_tab_resets() {
    let dir = std::env::temp_dir().join(format!("address-history-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("settings.ron");
    let mut app = app(Screen::Join, settings::from_ron("()"));
    assert_eq!(field(&mut app, FieldId::Addr).value, DEFAULT_LAN);
    app.world_mut().resource_mut::<Probe>().path = Some(path.clone());
    field(&mut app, FieldId::Name).value = "GuestValue".into();
    field(&mut app, FieldId::Addr).focused = true;
    for _ in 0..30 {
        app.update();
    }
    assert!(!path.exists());
    field(&mut app, FieldId::Addr).value.clear();
    event(&mut app, KeyCode::Digit1, "192.168.1.23", false);
    app.update();
    assert_eq!(app.world().resource::<Probe>().writes, 1);
    event(&mut app, KeyCode::Period, ".bad", false);
    app.update();
    change_screen(&mut app, Screen::Network);
    change_screen(&mut app, Screen::Join);
    assert_eq!(field(&mut app, FieldId::Addr).value, "192.168.1.23");
    change_screen(&mut app, Screen::Internet);
    assert!(field(&mut app, FieldId::Addr).value.is_empty());
    field(&mut app, FieldId::Password).value = "PasswordValue".into();
    field(&mut app, FieldId::Addr).focused = true;
    chord(
        &mut app,
        KeyCode::ControlRight,
        KeyCode::KeyV,
        Some("8.8.8.8:7778"),
        false,
    );
    change_screen(&mut app, Screen::Invitations);
    assert_eq!(field(&mut app, FieldId::Addr).value, "8.8.8.8");
    field(&mut app, FieldId::Invitation).value = "InvitationValue".into();
    field(&mut app, FieldId::Addr).value.clear();
    app.update();
    change_screen(&mut app, Screen::Custom);
    change_screen(&mut app, Screen::Network);
    change_screen(&mut app, Screen::Internet);
    assert_eq!(field(&mut app, FieldId::Addr).value, "8.8.8.8");
    assert_eq!(app.world().resource::<Probe>().writes, 2);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("Value"));
    let mut store = settings::from_ron(&text);
    let mut settings = SettingsScreen::default();
    settings.enter(&store, false);
    for tab in [
        settings::Tab::Control,
        settings::Tab::Hotkeys,
        settings::Tab::Sound,
        settings::Tab::Video,
    ] {
        settings::defaults_for_tab(&mut settings.draft, tab);
    }
    settings.cancel(&store);
    assert_eq!(store, settings::from_ron(&text));
    settings.enter(&store, false);
    settings::defaults_for_tab(&mut settings.draft, settings::Tab::Sound);
    settings.accept(&mut store);
    let mut fresh = self::app(Screen::Join, store);
    assert_eq!(field(&mut fresh, FieldId::Addr).value, "192.168.1.23");
    change_screen(&mut fresh, Screen::Invitations);
    assert_eq!(field(&mut fresh, FieldId::Addr).value, "8.8.8.8");
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn address_history_validates_independently_and_retries() {
    for invalid in ["host:7777", "::1", "2001:db8::abcd"] {
        let store = settings::from_ron(&format!(
            r#"(last_lan:Some("{invalid}"),last_external:Some("8.8.8.8"))"#
        ));
        assert!(store.last_lan.is_none());
        assert_eq!(store.last_external.as_deref(), Some("8.8.8.8"));
    }
    let store =
        settings::from_ron(r#"(last_lan:Some("[::1]:65535"),last_external:Some("127.0.0.1"))"#);
    assert_eq!(store.last_lan.as_deref(), Some("[::1]:65535"));
    assert!(store.last_external.is_none());
    let dir = std::env::temp_dir().join(format!("address-retry-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("settings.ron");
    std::fs::write(&path, settings::to_ron(&store).unwrap()).unwrap();
    let mut app = app(Screen::Join, store.clone());
    app.world_mut().resource_mut::<Probe>().path = Some(path.join("blocked"));
    field(&mut app, FieldId::Addr).focused = true;
    chord(
        &mut app,
        KeyCode::ControlLeft,
        KeyCode::KeyV,
        Some("10.0.0.1:1"),
        false,
    );
    assert!(app.world().resource::<MenuState>().error.is_some());
    assert_eq!(field(&mut app, FieldId::Addr).value, "10.0.0.1:1");
    assert_eq!(
        settings::from_ron(&std::fs::read_to_string(&path).unwrap()),
        store
    );
    app.world_mut().resource_mut::<Probe>().path = Some(path.clone());
    change_screen(&mut app, Screen::Internet);
    field(&mut app, FieldId::Addr).focused = true;
    chord(
        &mut app,
        KeyCode::ControlLeft,
        KeyCode::KeyV,
        Some("8.8.4.4"),
        false,
    );
    let saved = settings::from_ron(&std::fs::read_to_string(&path).unwrap());
    assert_eq!(saved.last_lan.as_deref(), Some("10.0.0.1:1"));
    assert_eq!(saved.last_external.as_deref(), Some("8.8.4.4"));
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn address_input_guards_and_idle_frame() {
    let mut app = app(Screen::Join, default());
    field(&mut app, FieldId::Addr).focused = true;
    for _ in 0..120 {
        app.update();
    }
    app.world_mut().resource_mut::<MenuState>().starting = true;
    event(&mut app, KeyCode::Digit1, "1", false);
    chord(
        &mut app,
        KeyCode::ControlLeft,
        KeyCode::KeyV,
        Some("10.0.0.1"),
        false,
    );
    app.world_mut().resource_mut::<MenuState>().starting = false;
    app.world_mut().resource_mut::<SettingsScreen>().open = true;
    event(&mut app, KeyCode::Digit2, "2", false);
    chord(&mut app, KeyCode::ControlRight, KeyCode::KeyC, None, false);
    assert_eq!(field(&mut app, FieldId::Addr).value, DEFAULT_LAN);
    let probe = app.world().resource::<Probe>();
    assert_eq!((probe.reads, probe.copies.len(), probe.writes), (0, 0, 0));
    app.world_mut().resource_mut::<SettingsScreen>().open = false;
    for (screen, id, text) in [
        (Screen::Host, FieldId::Seed, "42"),
        (Screen::Host, FieldId::Name, "Имя"),
        (Screen::FirstRun, FieldId::GamePath, "Путь"),
    ] {
        change_screen(&mut app, screen);
        let mut target = field(&mut app, id);
        target.value.clear();
        target.focused = true;
        event(&mut app, KeyCode::KeyC, text, false);
        app.update();
        assert_eq!(field(&mut app, id).value, text);
    }
}

#[test]
fn address_protected_guest_keeps_private_and_public_addresses_separate_from_host() {
    let mut app = app(
        Screen::Internet,
        settings::from_ron(r#"(last_external:Some("8.8.8.8"))"#),
    );
    assert_eq!(field(&mut app, FieldId::Addr).value, "8.8.8.8");
    for ip in ["192.168.1.20", "100.64.0.1"] {
        field(&mut app, FieldId::Addr).focused = true;
        chord(
            &mut app,
            KeyCode::ControlLeft,
            KeyCode::KeyV,
            Some(&format!("{ip}:7778")),
            false,
        );
        assert_eq!(field(&mut app, FieldId::Addr).value, ip);
        let store = app.world().resource::<SettingsStore>();
        assert_eq!(store.last_protected.as_deref(), Some(ip));
        assert_eq!(store.last_external.as_deref(), Some("8.8.8.8"));
    }
    change_screen(&mut app, Screen::ProtectedHost);
    assert!(field(&mut app, FieldId::Addr).value.is_empty());
    field(&mut app, FieldId::Addr).value = "1.1.1.1".into();
    app.update();
    let store = app.world().resource::<SettingsStore>();
    let mut fresh = self::app(
        Screen::Internet,
        settings::from_ron(&settings::to_ron(store).unwrap()),
    );
    assert_eq!(field(&mut fresh, FieldId::Addr).value, "100.64.0.1");
    change_screen(&mut fresh, Screen::ProtectedHost);
    assert_eq!(field(&mut fresh, FieldId::Addr).value, "1.1.1.1");
    change_screen(&mut fresh, Screen::Invitations);
    assert_eq!(field(&mut fresh, FieldId::Addr).value, "8.8.8.8");
}
