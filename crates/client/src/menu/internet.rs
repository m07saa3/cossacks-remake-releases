//! Private Internet rooms for a host with a reachable public IPv4.
use super::*;
use std::io;

pub(crate) mod clipboard;

pub(super) fn build(commands: &mut Commands, font: &UiFont, screen: Screen, address: &str) {
    let root = screen_root(commands);
    let personal = screen == Screen::Invitations;
    commands.entity(root).with_children(|p| {
        p.spawn((
            Text::new(if personal {
                "Личные приглашения"
            } else {
                "Прямая игра по белому IP"
            }),
            ui::font(font, 30.),
            TextColor(ui::TEXT_ACCENT),
        ));
        label(p, font, "Имя");
        ui::spawn_field(p, ui::font(font, 18.), FieldId::Name, "", false, 340.);
        label(p, font, "Внешний IPv4 хоста без порта · UDP 7778");
        ui::spawn_field(p, ui::font(font, 18.), FieldId::Addr, address, false, 340.);
        if personal {
            ui::spawn_button(
                p,
                ui::font(font, 19.),
                "Создать комнату с приглашениями",
                340.,
                MenuButton::CreateInvitations,
            );
            label(p, font, "Гость · Приглашение (Ctrl+V)");
            ui::spawn_field(p, ui::font(font, 18.), FieldId::Invitation, "", false, 340.);
            ui::spawn_button(
                p,
                ui::font(font, 19.),
                "Войти",
                340.,
                MenuButton::JoinInvitation,
            );
        } else {
            label(p, font, "Общий пароль комнаты");
            ui::spawn_field(p, ui::font(font, 18.), FieldId::Password, "", false, 340.);
            label(
                p,
                font,
                "Хост задаёт пароль. Гости вводят тот же пароль и IPv4 хоста.",
            );
            p.spawn(Node {
                column_gap: px(12.),
                ..default()
            })
            .with_children(|row| {
                ui::spawn_button(
                    row,
                    ui::font(font, 19.),
                    "Создать комнату",
                    198.,
                    MenuButton::CreateInternet,
                );
                ui::spawn_button(
                    row,
                    ui::font(font, 19.),
                    "Войти по IP",
                    130.,
                    MenuButton::JoinInternet,
                );
            });
        }
        p.spawn(Node {
            column_gap: px(12.),
            ..default()
        })
        .with_children(|row| {
            let (text, button) = if personal {
                ("Открыть .c3join…", MenuButton::OpenInvitation)
            } else {
                ("По приглашению", MenuButton::OpenInvitations)
            };
            ui::spawn_button(row, ui::font(font, 17.), text, 198., button);
            ui::spawn_button(row, ui::font(font, 17.), "Назад", 130., MenuButton::Back);
        });
        status_line(p, font);
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Field(FieldId),
    Button(MenuButton),
}

fn order(screen: Screen) -> &'static [Focus] {
    use Focus::*;
    use MenuButton::*;
    match screen {
        Screen::Network => &[
            Button(OpenHost),
            Button(OpenJoin),
            Button(OpenInternet),
            Button(Back),
        ],
        Screen::Invitations => &[
            Field(FieldId::Name),
            Field(FieldId::Addr),
            Button(CreateInvitations),
            Field(FieldId::Invitation),
            Button(JoinInvitation),
            Button(OpenInvitation),
            Button(Back),
        ],
        _ => &[
            Field(FieldId::Name),
            Field(FieldId::Addr),
            Field(FieldId::Password),
            Button(CreateInternet),
            Button(JoinInternet),
            Button(OpenInvitations),
            Button(Back),
        ],
    }
}

pub(super) fn shortcut(
    keys: &ButtonInput<KeyCode>,
    fields: &mut Query<&mut TextField>,
    menu: &mut MenuState,
    read_clipboard: impl FnOnce() -> io::Result<String>,
) -> Option<MenuButton> {
    let field = fields.iter().find(|f| f.focused).map(|f| f.id);
    let focus = field
        .map(Focus::Field)
        .or_else(|| menu.internet_button.map(Focus::Button));
    let enter = keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]);
    let paste_key = menu.screen != Screen::Network
        && ui::paste_modifier(keys)
        && keys.just_pressed(KeyCode::KeyV);
    if enter {
        if let Some(Focus::Button(button)) = focus {
            return Some(button);
        }
        if menu.screen == Screen::Network {
            return None;
        }
    }
    let next = if paste_key {
        // Даже при фокусе в имени секрет попадает только в скрытое поле.
        let id = if menu.screen == Screen::Invitations {
            FieldId::Invitation
        } else {
            FieldId::Password
        };
        if let Some(mut f) = fields.iter_mut().find(|f| f.id == id) {
            menu.error = paste(&mut f, read_clipboard()).err().map(|e| e.to_string());
        }
        Focus::Field(id)
    } else if enter || keys.just_pressed(KeyCode::Tab) {
        let items = order(menu.screen);
        let backwards = !enter && keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        let index = items.iter().position(|&item| Some(item) == focus);
        let next = match (index, backwards) {
            (Some(i), true) => (i + items.len() - 1) % items.len(),
            (Some(i), false) => (i + 1) % items.len(),
            (None, true) => items.len() - 1,
            (None, false) => 0,
        };
        items[next]
    } else {
        if field.is_some() && menu.internet_button.is_some() {
            menu.internet_button = None;
        }
        return None;
    };
    for mut f in fields.iter_mut() {
        f.focused = next == Focus::Field(f.id);
    }
    menu.internet_button = match next {
        Focus::Button(button) => Some(button),
        Focus::Field(_) => None,
    };
    None
}

pub(crate) fn button_focus(
    menu: Res<MenuState>,
    buttons: Query<(&MenuButton, &Children)>,
    mut text: Query<&mut TextColor>,
) {
    if !menu.is_changed()
        || !matches!(
            menu.screen,
            Screen::Network | Screen::Internet | Screen::Invitations
        )
    {
        return;
    }
    for (button, children) in &buttons {
        for child in children {
            if let Ok(mut color) = text.get_mut(*child) {
                color.0 = if menu.internet_button == Some(*button) {
                    ui::TEXT_ACCENT
                } else {
                    ui::TEXT_MAIN
                };
            }
        }
    }
}

pub(super) fn clear_password(fields: &mut Query<&mut TextField>) {
    if let Some(mut f) = fields.iter_mut().find(|f| f.id == FieldId::Password) {
        f.value.clear();
    }
}

fn password(value: &str) -> io::Result<&str> {
    if value.trim().is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
        return Err(io::Error::other(
            "Введите пароль комнаты (1–128 байт, без управляющих символов)",
        ));
    }
    Ok(value)
}

fn paste(field: &mut TextField, text: io::Result<String>) -> io::Result<()> {
    if matches!(field.id, FieldId::Invitation | FieldId::Password) {
        field.value.clear();
    }
    let text = text?;
    if field.id == FieldId::Password {
        password(&text)?;
        field.value = text;
        return Ok(());
    }
    let code = text.trim();
    if code.is_empty() || code.len() > field.max_len || !code.is_ascii() {
        return Err(io::Error::other("Вставьте приглашение целиком"));
    }
    field.value.push_str(code);
    Ok(())
}

#[test]
fn invitation_paste_replaces_and_never_truncates() {
    let mut field = TextField {
        id: FieldId::Invitation,
        value: String::new(),
        focused: true,
        max_len: 96,
        numeric: false,
    };
    let code = format!("C3I1-{}", "Ab_-".repeat(16));
    paste(&mut field, Ok(format!("  {code}\r\n"))).unwrap();
    assert!(field.value == code);
    assert!(paste(&mut field, Ok(format!("{code}{}", "a".repeat(99)))).is_err());
    assert!(field.value.is_empty());
    assert!(paste(&mut field, Ok("  ".into())).is_err());
    assert!(paste(&mut field, Err(io::Error::other("Буфер обмена занят"))).is_err());
    assert!(field.value.is_empty());
}

#[test]
fn password_paste_preserves_spaces_and_rejects_bad_lengths() {
    let mut field = TextField {
        id: FieldId::Password,
        value: String::new(),
        focused: true,
        max_len: 129,
        numeric: false,
    };
    let value = " ".to_owned() + &"я".repeat(63) + " ";
    paste(&mut field, Ok(value.clone())).unwrap();
    assert!(field.value == value);
    for bad in [value + " ", "  ".into(), "x\r\n".into(), "".into()] {
        assert!(paste(&mut field, Ok(bad)).is_err());
        assert!(field.value.is_empty());
    }
}

#[test]
fn internet_ctrl_v_never_inserts_secrets_into_name_or_address() {
    use bevy::input::keyboard::{Key, KeyboardInput};
    use bevy::input::ButtonState;
    for (screen, secret) in [
        (Screen::Internet, FieldId::Password),
        (Screen::Invitations, FieldId::Invitation),
    ] {
        for focus in [FieldId::Name, FieldId::Addr, secret] {
            let mut app = App::new();
            let mut keys = ButtonInput::default();
            keys.press(KeyCode::ControlLeft);
            keys.press(KeyCode::KeyV);
            if focus == FieldId::Name {
                keys.release(KeyCode::ControlLeft);
            }
            app.insert_resource(keys)
                .insert_resource(MenuState {
                    screen,
                    shown: Some(screen),
                    ..MenuState::new(false)
                })
                .add_message::<KeyboardInput>()
                .add_systems(
                    Update,
                    (
                        ui::field_input,
                        move |keys: Res<ButtonInput<KeyCode>>,
                              mut fields: Query<&mut TextField>,
                              mut menu: ResMut<MenuState>| {
                            let handled = address::History::default().apply(
                                &mut fields,
                                &mut menu,
                                &mut Default::default(),
                                Some(&keys),
                                || Ok(" 8.8.8.8\n".into()),
                                |_| unreachable!(),
                                |_| Ok(()),
                            );
                            if !handled {
                                let _ = shortcut(&keys, &mut fields, &mut menu, || {
                                    Ok("C3I1-test".into())
                                });
                            }
                        },
                    )
                        .chain(),
                );
            for (id, value) in [(FieldId::Name, "Друг"), (FieldId::Addr, ""), (secret, "")] {
                app.world_mut().spawn(TextField {
                    id,
                    value: value.into(),
                    focused: id == focus,
                    max_len: 96,
                    numeric: false,
                });
            }
            app.world_mut().write_message(KeyboardInput {
                window: Entity::PLACEHOLDER,
                key_code: KeyCode::KeyV,
                logical_key: Key::Character("v".into()),
                state: ButtonState::Pressed,
                text: Some("C3I1-test".into()),
                repeat: false,
            });
            app.update();
            let world = app.world_mut();
            let mut query = world.query::<&TextField>();
            for field in query.iter(world) {
                let expected = match field.id {
                    FieldId::Name => "Друг",
                    FieldId::Addr if focus == FieldId::Addr => "8.8.8.8",
                    id if id == secret && focus != FieldId::Addr => "C3I1-test",
                    _ => "",
                };
                assert!(field.value == expected);
                assert_eq!(
                    field.focused,
                    field.id
                        == if focus == FieldId::Addr {
                            FieldId::Addr
                        } else {
                            secret
                        }
                );
            }
        }
    }
}

pub(super) fn action(
    button: MenuButton,
    fields: &Query<&TextField>,
    menu: &mut MenuState,
    lobby: &mut crate::lobby::LobbyState,
) -> io::Result<()> {
    let name = ui::field_value(fields, FieldId::Name).unwrap_or_default();
    if name.is_empty() {
        return Err(io::Error::other("Укажите имя игрока"));
    }
    if name.len() > 128 || name.chars().any(char::is_control) {
        return Err(io::Error::other(
            "Имя игрока — до 128 байт, без управляющих символов",
        ));
    }
    let ip = || {
        ui::field_value(fields, FieldId::Addr)
            .unwrap_or_default()
            .parse()
            .map_err(|_| io::Error::other("Введите IPv4 хоста без порта"))
    };
    let secret = || {
        let field = fields.iter().find(|f| f.id == FieldId::Password);
        let value = password(field.map_or("", |f| f.value.as_str()))?;
        if name == value.trim() {
            return Err(io::Error::other("Имя игрока должно отличаться от пароля"));
        }
        Ok(value)
    };
    if matches!(
        button,
        MenuButton::CreateInternet | MenuButton::CreateInvitations
    ) {
        let ip = ip()?;
        let password = if button == MenuButton::CreateInternet {
            Some(secret()?)
        } else {
            None
        };
        lobby.create_internet(ip, name, random_seed(), password)?;
        open(menu, Screen::Custom);
    } else {
        let spent = config::config_path().with_file_name("used-invitations");
        let invitation = match button {
            MenuButton::JoinInternet => {
                net::udp::Invitation::from_password(ip()?, secret()?, &name, spent)?
            }
            MenuButton::OpenInvitation => {
                let Some(path) = open_invitation()? else {
                    return Ok(());
                };
                net::udp::Invitation::open(&path, spent)?
            }
            MenuButton::JoinInvitation => {
                let code = ui::field_value(fields, FieldId::Invitation).unwrap_or_default();
                if code.is_empty() {
                    return Err(io::Error::other("Вставьте приглашение через Ctrl+V"));
                }
                net::udp::Invitation::from_code(&code, spent)?
            }
            _ => unreachable!("Кнопка вне экранов подключения"),
        };
        let addr = invitation.address();
        lobby.join_invited(invitation, name)?;
        menu.error = Some(format!("Соединение с {addr}… Esc или «Назад» — отмена"));
    }
    Ok(())
}

#[cfg(windows)]
fn open_invitation() -> io::Result<Option<PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut buf = vec![0u16; 32768];
    let filter: Vec<_> = "Cossacks Remake (*.c3join)\0*.c3join\0\0"
        .encode_utf16()
        .collect();
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_EXPLORER,
        ..default()
    };
    // SAFETY: the buffers outlive this synchronous dialog. Length is in UTF-16 units.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        // SAFETY: read the error on the same thread directly after the failed call.
        let code = unsafe { CommDlgExtendedError() };
        return if code == 0 {
            Ok(None)
        } else {
            Err(io::Error::other(format!("Окно приглашения: {code}")))
        };
    }
    let n = buf
        .iter()
        .position(|&c| c == 0)
        .ok_or_else(|| io::Error::other("Слишком длинный путь"))?;
    Ok(Some(std::ffi::OsString::from_wide(&buf[..n]).into()))
}
#[cfg(not(windows))]
fn open_invitation() -> io::Result<Option<PathBuf>> {
    Ok(Some(PathBuf::from("guest.c3join")))
}
