//! Поля ручного подключения. История хранит только проверенные числовые адреса.
use super::*;
use crate::settings::SettingsStore;
use bevy::window::{PrimaryWindow, RawHandleWrapper};
use net::udp::{is_private_ipv4, is_public_ipv4, INTERNET_PORT};
use std::io;
use std::net::Ipv4Addr;

#[cfg(test)]
mod tests;

pub(super) const DEFAULT_LAN: &str = "127.0.0.1:7777";

pub(crate) fn is_form(screen: Screen) -> bool {
    matches!(
        screen,
        Screen::Join | Screen::ProtectedHost | Screen::Internet | Screen::Invitations
    )
}

fn trimmed(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty() && text.chars().count() <= 96).then_some(text)
}

fn lan(text: &str) -> Option<&str> {
    let text = trimmed(text)?;
    // Connect добавляет :7777 только к строке без двоеточия.
    if text.parse::<Ipv4Addr>().is_ok() || text.parse::<SocketAddr>().is_ok_and(|a| a.port() != 0) {
        Some(text)
    } else {
        None
    }
}

fn external(text: &str) -> Option<Ipv4Addr> {
    trimmed(text)?.parse().ok()
}

fn pasted_external(text: &str) -> Option<Ipv4Addr> {
    let text = trimmed(text)?;
    if let Some((ip, port)) = text.split_once(':') {
        if port.parse::<u16>().ok()? != INTERNET_PORT || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        external(ip).filter(|_| ip == ip.trim())
    } else {
        external(text)
    }
}

pub(super) fn initial(store: &SettingsStore, screen: Screen) -> &str {
    match screen {
        Screen::ProtectedHost => store.last_host_public.as_deref(),
        Screen::Internet => store
            .last_protected
            .as_deref()
            .or(store.last_external.as_deref()),
        _ => store.last_external.as_deref(),
    }
    .unwrap_or_default()
}

fn public(text: &str) -> Option<&str> {
    external(text)
        .filter(|&ip| is_public_ipv4(ip))
        .map(|_| text.trim())
}

fn protected(text: &str) -> Option<&str> {
    external(text)
        .filter(|&ip| is_public_ipv4(ip) || is_private_ipv4(ip))
        .map(|_| text.trim())
}

pub(crate) fn validate_saved(store: &mut SettingsStore) {
    store.last_lan = store.last_lan.as_deref().and_then(lan).map(str::to_owned);
    store.last_external = store
        .last_external
        .as_deref()
        .and_then(public)
        .map(str::to_owned);
    store.last_protected = store
        .last_protected
        .as_deref()
        .and_then(protected)
        .map(str::to_owned);
    store.last_host_public = store
        .last_host_public
        .as_deref()
        .and_then(public)
        .map(str::to_owned);
}

// И старые тесты menu::buttons с настоящими системами ввода изолированы от ОС.
pub(super) fn read_clipboard() -> io::Result<String> {
    if cfg!(test) {
        return Err(io::Error::other("Буфер обмена недоступен"));
    }
    internet::clipboard::read()
}

#[derive(Default)]
pub(crate) struct History {
    // Сравнение до разбора исключает повторные проверки даже для неверного ввода.
    previous: Option<(Screen, String)>,
}

impl History {
    pub(super) fn update(
        &mut self,
        fields: &mut Query<&mut TextField>,
        menu: &mut MenuState,
        store: &mut SettingsStore,
        keys: Option<&ButtonInput<KeyCode>>,
        windows: &Query<&RawHandleWrapper, With<PrimaryWindow>>,
    ) -> bool {
        self.apply(
            fields,
            menu,
            store,
            keys,
            read_clipboard,
            |value| {
                if cfg!(test) {
                    return Err(io::Error::other("Буфер обмена недоступен"));
                }
                internet::clipboard::copy(windows.single().ok(), value)
            },
            |store| {
                if cfg!(test) {
                    return Ok(());
                }
                crate::settings::save(store)
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(
        &mut self,
        fields: &mut Query<&mut TextField>,
        menu: &mut MenuState,
        store: &mut SettingsStore,
        keys: Option<&ButtonInput<KeyCode>>,
        read: impl FnOnce() -> io::Result<String>,
        copy: impl FnOnce(&str) -> io::Result<()>,
        save: impl FnOnce(&SettingsStore) -> anyhow::Result<()>,
    ) -> bool {
        let Some(mut field) = fields.iter_mut().find(|f| f.id == FieldId::Addr) else {
            return false;
        };
        let keys = keys.filter(|keys| field.focused && ui::paste_modifier(keys));
        let mut handled = false;
        if let Some(keys) = keys {
            if keys.just_pressed(KeyCode::KeyC) {
                handled = true;
                if !field.value.is_empty() && copy(&field.value).is_err() {
                    menu.error = Some("Не удалось скопировать адрес в буфер обмена".into());
                }
            }
            if keys.just_pressed(KeyCode::KeyV) {
                handled = true;
                let value = read().ok().and_then(|text| {
                    if menu.screen == Screen::Join {
                        lan(&text).map(str::to_owned)
                    } else {
                        pasted_external(&text).map(|ip| ip.to_string())
                    }
                });
                if let Some(value) = value {
                    field.value = value;
                    menu.error = None;
                } else {
                    menu.error = Some("Не удалось вставить адрес. Проверьте IP и порт".into());
                }
            }
        }
        if handled {
            menu.internet_button = None;
        }
        if self
            .previous
            .as_ref()
            .is_some_and(|(screen, value)| *screen == menu.screen && value == &field.value)
        {
            return handled;
        }
        self.previous = Some((menu.screen, field.value.clone()));
        let (slot, value, fallback) = match menu.screen {
            Screen::Join => (&mut store.last_lan, lan(&field.value), DEFAULT_LAN),
            Screen::ProtectedHost => (&mut store.last_host_public, public(&field.value), ""),
            Screen::Internet => (
                &mut store.last_protected,
                protected(&field.value),
                store.last_external.as_deref().unwrap_or_default(),
            ),
            _ => (&mut store.last_external, public(&field.value), ""),
        };
        if let Some(value) = value {
            if slot.as_deref().unwrap_or(fallback) != value {
                *slot = Some(value.to_owned());
                if menu.screen == Screen::Internet && public(value).is_some() {
                    store.last_external = Some(value.to_owned());
                }
                if save(store).is_err() {
                    menu.error = Some("Не удалось сохранить адрес в настройках".into());
                }
            }
        }
        handled
    }
}
