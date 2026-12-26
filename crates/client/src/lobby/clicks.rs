//! Реакции на клик: комбобоксы, «Начать игру», «В главное меню» и флажок
//! цвета слота.

use super::*;

/// Клики экрана: комбобоксы, «Начать игру», «В главное меню».
#[allow(clippy::too_many_arguments)]
pub fn buttons(
    mut commands: Commands,
    clicks: Query<(&Interaction, &LobbyClick), Changed<Interaction>>,
    mut shortcuts: crate::modal::Clicks,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut lobby: ResMut<LobbyState>,
    mut menu: ResMut<MenuState>,
    game_dir: Res<GameDirRes>,
    settings: Res<crate::settings::SettingsStore>,
    windows: Query<&bevy::window::RawHandleWrapper, With<bevy::window::PrimaryWindow>>,
) {
    // registershortcuts.inc:31-32, onshortcut.inc:144-145,157-184.
    // Сличение идёт и вне лобби. R и Enter в один кадр не должны начать
    // партию, пока лобби ещё не появилось.
    let [enter, escape] = keys
        .as_deref()
        .map_or([false; 2], |k| shortcuts.released_keys(k));
    if menu.screen != Screen::Custom || menu.starting {
        return;
    }
    // eventcustomgame.inc:285-306. В сетевом режиме эти клавиши отключены.
    let action = clicks
        .iter()
        .find_map(|(it, click)| (*it == Interaction::Pressed).then_some(*click))
        .or_else(|| {
            if lobby.internet() && !lobby.guest() && lobby.open.is_none() && !lobby.chat_draft.1 {
                if let Some(keys) = keys.as_deref() {
                    return invitation_shortcut(keys);
                }
            }
            if lobby.online || !menu.showing(Screen::Custom) {
                None
            } else if enter {
                Some(LobbyClick::Start)
            } else if escape {
                Some(LobbyClick::Back)
            } else {
                None
            }
        });
    if let Some(click) = action {
        match click {
            LobbyClick::CopyInvitation(_) | LobbyClick::ExportInvitations => {
                lobby.invitation_action(click, windows.single().ok());
            }
            LobbyClick::Open(c) => {
                if !lobby.can_change(c) {
                    return;
                }
                lobby.open = if lobby.open == Some(c) { None } else { Some(c) };
                lobby.touch();
            }
            LobbyClick::Pick(c, tag) => {
                if !lobby.can_change(c) {
                    return;
                }
                lobby.pick(c, tag);
                lobby.open = None;
                lobby.touch();
            }
            LobbyClick::Leave => {
                lobby.leave_room();
                menu.screen = Screen::Network;
                menu.error = None;
            }
            LobbyClick::Back => {
                lobby.leave_room();
                menu.screen = Screen::Main;
                menu.error = None;
            }
            LobbyClick::Start => {
                if lobby.online {
                    lobby.start_lan(&mut commands, &mut menu, &game_dir);
                    return;
                }
                // eventcustomgame.inc:383-393. До DoNewGame сохраняем
                // выбранные параметры для следующего входа в лобби.
                if !lobby.online {
                    lobby.last_started = Some((lobby.slots.clone(), lobby.gen, lobby.add));
                }
                prepare_match(&game_dir);
                // Свежий ключ на партию — `GenerateMapRandKey`
                // (`map.script:322`, `donewgame.inc:16`); поля сида у оригинала
                // на экране нет.
                let args = start_args(
                    &lobby,
                    7777,
                    menu::random_seed(),
                    &settings,
                    &crate::settings::settings_path(),
                );
                // Цвет в ядро не едет (см. [`match_colors`]) — он уходит рядом
                // с хостом, клиентской дорогой, и ложится в `Game::colors`.
                let colors = match_colors(&lobby);
                menu::spawn_host(
                    &mut commands,
                    &mut menu,
                    args,
                    "player",
                    false,
                    Some(colors),
                );
            }
        }
    }
}

fn invitation_shortcut(keys: &ButtonInput<KeyCode>) -> Option<LobbyClick> {
    if !keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]) {
        return None;
    }
    if keys.just_pressed(KeyCode::KeyE) {
        return Some(LobbyClick::ExportInvitations);
    }
    [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::Digit0,
    ]
    .into_iter()
    .position(|key| keys.just_pressed(key))
    .map(|index| LobbyClick::CopyInvitation(index as u8 + 1))
}

/// Применить выбор строки комбобокса (`eventcustomgame.inc:59-175`).
pub fn apply_pick(lobby: &mut LobbyState, combo: Combo, tag: i32) {
    match combo {
        Combo::Ai(i) => {
            if i == 0 || (tag == LAN_PLAYER && lobby.online) {
                return;
            }
            let can_add = lobby.can_add_player();
            let Some(slot) = lobby.slots.get_mut(i) else {
                return;
            };
            if tag == LAN_PLAYER || (1..=AI_LEVELS.len() as i32).contains(&tag) {
                // Смена роли не занимает дополнительного места и сохраняет
                // нацию, цвет и команду даже при восьми игроках.
                if slot.exists || can_add {
                    slot.closed = false;
                    slot.exists = true;
                    slot.ai = tag != LAN_PLAYER;
                    slot.ai_difficulty = if slot.ai { (tag - 1) as u8 } else { 0 };
                }
            } else if tag == 0 || tag == -2 {
                *slot = Slot::empty(i);
            }
        }
        Combo::Nation(i) => {
            if lobby.spectator_only(i) {
                return;
            }
            if let Some(s) = lobby.slots.get_mut(i) {
                s.cid = tag.clamp(
                    0,
                    i32::from(if lobby.online && !s.ai {
                        SPECTATOR
                    } else {
                        RANDOM_CID
                    }),
                ) as u8;
            }
        }
        Combo::Team(i) => {
            // `_misc_SetClLanTeamByIndex` (misc.script:5812-5837): «-» — это
            // ПЕРСОНАЛЬНАЯ команда `gc_MaxPlayerCount + ind + 1`, а не ноль.
            if let Some(s) = lobby.slots.get_mut(i) {
                s.team = if tag == 0 {
                    (MAX_PLAYER_COUNT + i + 1) as u8
                } else {
                    tag.clamp(0, i32::from(MAX_TEAM)) as u8
                };
            }
        }
        Combo::Season => lobby.gen.season = tag,
        Combo::Terrain => lobby.gen.terrain_type = tag.clamp(0, TERRAIN_TYPES as i32) as u8,
        Combo::Relief => lobby.gen.relief_type = tag.clamp(0, RELIEF_TYPES as i32) as u8,
        Combo::ResourceStart => {
            lobby.gen.resource_start = tag.clamp(0, RESOURCE_STARTS as i32) as u8
        }
        Combo::ResourceMines => {
            lobby.gen.resource_mines = tag.clamp(0, RESOURCE_MINES as i32) as u8
        }
        Combo::MapSize => lobby.gen.map_size = tag,
        Combo::AddSelector => lobby.add.active_option = tag.max(0) as usize,
        Combo::AddValue => {
            let option = lobby.add.active_option.min(ADD_OPTIONS.len() - 1);
            set_add_value(&mut lobby.add, option, tag);
        }
    }
}

/// Клик по флажку цвета (`eventcustomgame.inc:193-241`, `press = 'd'` — по
/// НАЖАТИЮ): ЛКМ — следующий цвет по кругу, любая другая кнопка — предыдущий.
/// Ловим геометрией (`ComputedNode::contains_point`), потому что `Interaction`
/// знает только левую кнопку.
pub fn color_clicks(
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    menu: Res<MenuState>,
    mut lobby: ResMut<LobbyState>,
    flags: Query<(
        &ColorFlag,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
    )>,
) {
    if menu.screen != Screen::Custom || menu.starting {
        return;
    }
    let lmb = mouse.just_pressed(MouseButton::Left);
    let rmb = mouse.just_pressed(MouseButton::Right);
    if !lmb && !rmb {
        return;
    }
    let Some(cursor) = windows
        .iter()
        .next()
        .and_then(|w| w.physical_cursor_position())
    else {
        return;
    };
    let Some(slot) = flags
        .iter()
        .find(|(_, n, tf, vis)| vis.get() && n.contains_point(**tf, cursor))
        .map(|(f, _, _, _)| f.0)
    else {
        return;
    };
    if lobby.can_change(Combo::Team(slot)) {
        color_step(&mut lobby, slot, lmb);
        lobby.publish_slot(slot);
    }
}

/// Шаг цвета слота по кольцу (тело обработчика флажка, `eventcustomgame.inc:224`):
/// `forward` — вперёд (ЛКМ), иначе назад. Вынесено из [`color_clicks`], чтобы
/// дорога «клик → цвет партии» проверялась тестом целиком, а не с середины.
pub fn color_step(lobby: &mut LobbyState, slot: usize, forward: bool) {
    let Some(color) = lobby.slots.get(slot).map(|s| s.color) else {
        return;
    };
    let next = check_double_color(&lobby.slots, slot, color, true, forward);
    lobby.slots[slot].color = next;
    lobby.touch();
}
