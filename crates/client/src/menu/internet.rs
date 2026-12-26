//! Private Internet rooms for a host with a reachable public IPv4.
use super::*;
use std::io;

pub(crate) mod clipboard;

pub(super) fn build(commands: &mut Commands, font: &UiFont) {
    let root = screen_root(commands);
    commands.entity(root).with_children(|p| {
        p.spawn((
            Text::new("Игра через интернет"),
            ui::font(font, 30.),
            TextColor(ui::TEXT_ACCENT),
        ));
        label(p, font, "Имя игрока (у каждого своё)");
        ui::spawn_field(p, ui::font(font, 18.), FieldId::Name, "", false, 300.);
        label(p, font, "Хост · Ваш белый IPv4 · UDP 7778");
        ui::spawn_field(p, ui::font(font, 18.), FieldId::Addr, "", false, 300.);
        ui::spawn_button(
            p,
            ui::font(font, 19.),
            "Создать комнату",
            300.,
            MenuButton::CreateInternet,
        );
        label(p, font, "Гость · Приглашение (Ctrl+V)");
        ui::spawn_field(p, ui::font(font, 18.), FieldId::Invitation, "", false, 300.);
        ui::spawn_button(
            p,
            ui::font(font, 19.),
            "Войти",
            300.,
            MenuButton::JoinInternet,
        );
        p.spawn(Node {
            column_gap: px(12.),
            ..default()
        })
        .with_children(|row| {
            ui::spawn_button(
                row,
                ui::font(font, 17.),
                "Открыть .c3join…",
                178.,
                MenuButton::OpenInvitation,
            );
            ui::spawn_button(row, ui::font(font, 17.), "Назад", 110., MenuButton::Back);
        });
        status_line(p, font);
    });
}

pub(super) fn shortcut(
    keys: &ButtonInput<KeyCode>,
    fields: &mut Query<&mut TextField>,
    menu: &mut MenuState,
    read_clipboard: impl FnOnce() -> io::Result<String>,
) -> Option<MenuButton> {
    let focus = fields.iter().find(|f| f.focused).map(|f| f.id);
    if keys.just_pressed(KeyCode::Tab) {
        let next = match focus {
            Some(FieldId::Name) => FieldId::Addr,
            Some(FieldId::Addr) => FieldId::Invitation,
            _ => FieldId::Name,
        };
        for mut field in fields.iter_mut() {
            field.focused = field.id == next;
        }
    } else if keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
        && keys.just_pressed(KeyCode::KeyV)
    {
        let target = if focus == Some(FieldId::Addr) {
            FieldId::Addr
        } else {
            FieldId::Invitation
        };
        for mut field in fields.iter_mut() {
            field.focused = field.id == target;
        }
        if let Some(mut field) = fields.iter_mut().find(|f| f.id == target) {
            menu.error = paste(&mut field, read_clipboard())
                .err()
                .map(|e| e.to_string());
        }
    } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]) {
        return match focus {
            Some(FieldId::Addr) => Some(MenuButton::CreateInternet),
            Some(FieldId::Invitation) => Some(MenuButton::JoinInternet),
            _ => None,
        };
    }
    None
}

fn paste(field: &mut TextField, text: io::Result<String>) -> io::Result<()> {
    if field.id == FieldId::Invitation {
        field.value.clear();
    }
    let text = text?;
    if field.id == FieldId::Addr {
        let ip = text
            .trim()
            .parse::<std::net::Ipv4Addr>()
            .map_err(|_| io::Error::other("Вставьте внешний IPv4 без порта"))?;
        field.value = ip.to_string();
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
fn internet_ctrl_v_never_inserts_the_invitation_into_name_or_address() {
    use bevy::input::keyboard::{Key, KeyboardInput};
    use bevy::input::ButtonState;
    for focus in [FieldId::Name, FieldId::Addr, FieldId::Invitation] {
        let mut app = App::new();
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::ControlLeft);
        keys.press(KeyCode::KeyV);
        app.insert_resource(keys)
            .insert_resource(MenuState::new(false))
            .add_message::<KeyboardInput>()
            .add_systems(
                Update,
                (
                    ui::field_input,
                    move |keys: Res<ButtonInput<KeyCode>>,
                          mut fields: Query<&mut TextField>,
                          mut menu: ResMut<MenuState>| {
                        let _ = shortcut(&keys, &mut fields, &mut menu, || {
                            Ok(if focus == FieldId::Addr {
                                " 8.8.8.8\n".into()
                            } else {
                                "C3I1-test".into()
                            })
                        });
                    },
                )
                    .chain(),
            );
        for (id, value) in [
            (FieldId::Name, "Друг"),
            (FieldId::Addr, ""),
            (FieldId::Invitation, ""),
        ] {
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
                FieldId::Invitation if focus != FieldId::Addr => "C3I1-test",
                _ => "",
            };
            assert!(field.value == expected);
            assert_eq!(
                field.focused,
                field.id
                    == if focus == FieldId::Addr {
                        FieldId::Addr
                    } else {
                        FieldId::Invitation
                    }
            );
        }
    }
}

pub(super) fn action(
    button: MenuButton,
    fields: &Query<&TextField>,
    menu: &mut MenuState,
    lobby: &mut crate::lobby::LobbyState,
) -> io::Result<()> {
    let name = ui::field_value(fields, FieldId::Name)
        .unwrap_or_default()
        .trim()
        .to_string();
    if name.is_empty() {
        return Err(io::Error::other("Укажите имя игрока"));
    }
    if button == MenuButton::CreateInternet {
        let ip = ui::field_value(fields, FieldId::Addr)
            .unwrap_or_default()
            .trim()
            .parse()
            .map_err(|_| io::Error::other("Введите внешний IPv4 без порта"))?;
        lobby.create_internet(ip, name, random_seed())?;
        open(menu, Screen::Custom);
    } else {
        let spent = config::config_path().with_file_name("used-invitations");
        let invitation = if button == MenuButton::OpenInvitation {
            let Some(path) = open_invitation()? else {
                return Ok(());
            };
            net::udp::Invitation::open(&path, spent)?
        } else {
            let code = ui::field_value(fields, FieldId::Invitation).unwrap_or_default();
            if code.is_empty() {
                return Err(io::Error::other("Вставьте приглашение через Ctrl+V"));
            }
            net::udp::Invitation::from_code(&code, spent)?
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
