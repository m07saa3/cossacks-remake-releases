//! Private Internet rooms for a host with a reachable public IPv4.
use super::*;
use std::io;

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
        label(
            p,
            font,
            "Для создания комнаты укажите свой белый IPv4 · UDP 7778",
        );
        ui::spawn_field(p, ui::font(font, 18.), FieldId::Addr, "", false, 300.);
        ui::spawn_button(
            p,
            ui::font(font, 19.),
            "Создать интернет-комнату",
            320.,
            MenuButton::CreateInternet,
        );
        label(
            p,
            font,
            "Файлы в Invitations рядом с игрой. Каждому другу — свой файл.",
        );
        ui::spawn_button(
            p,
            ui::font(font, 19.),
            "Открыть приглашение…",
            320.,
            MenuButton::JoinInternet,
        );
        ui::spawn_button(p, ui::font(font, 18.), "Назад", 180., MenuButton::Back);
        status_line(p, font);
    });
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
        let root = std::env::current_exe()?.with_file_name("Invitations");
        std::fs::create_dir_all(&root)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_millis();
        let dir = root.join(format!("room-{stamp}"));
        lobby.create_internet(ip, name, random_seed(), &dir)?;
        open(menu, Screen::Custom);
    } else if let Some(path) = open_invitation()? {
        let spent = config::config_path().with_file_name("used-invitations");
        let invitation = net::udp::Invitation::open(&path, spent)?;
        let addr = invitation.address();
        lobby.join_invited(invitation, name)?;
        menu.error = Some(format!("Соединение с {addr}…"));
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
