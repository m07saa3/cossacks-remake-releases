//! Экран статистики имеет собственное время жизни. Баннер закрывается один раз,
//! статистику из меню можно вызывать снова (eventmenu.inc:52-55).

use crate::hostctl::HostGuard;
use crate::{menu, modal, pause, AppState};
use bevy::prelude::*;

#[derive(Resource, Default)]
pub struct StatsFlow {
    pub open: bool,
    pub page: u8,
    pub player: usize,
    pub save_open: bool,
    pub save_status: String,
}

impl StatsFlow {
    pub fn open_for_player(&mut self, player: u8) {
        *self = Self {
            open: true,
            player: usize::from(player),
            ..default()
        };
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum StatsAction {
    Prev,
    Next,
    Player(usize),
    Resume,
    Restart,
    SaveReplay,
    Exit,
}

// Bevy проверяет вложенные run_if и в меню, где ещё нет StatsFlow.
pub fn closed(stats: Option<Res<StatsFlow>>) -> bool {
    stats.is_some_and(|s| !s.open)
}

#[test]
fn menu_without_match_does_not_enable_game_input() {
    let mut app = App::new();
    app.add_systems(Update, (|| panic!("game input in menu")).run_if(closed));
    app.update();
}

/// После расчёта UiHover и до Alt+M, камеры и выделения. Верхний PressState
/// поглощает и необработанные шорткаты (onshortcut.inc:142-184).
pub fn capture(
    stats: Res<StatsFlow>,
    mut hover: ResMut<crate::resbar::UiHover>,
    mut selection: ResMut<crate::input::SelRes>,
) {
    if stats.open {
        hover.modal = true;
        hover.over = true;
        selection.drag = None;
    }
}

/// eventendgamestatistics.inc:20-106. Срабатывает только отпускание на кнопке,
/// на которой начался жест. Escape/F10/Backspace сами экран не закрывают.
#[allow(clippy::too_many_arguments)]
pub fn input(
    mut commands: Commands,
    mut stats: ResMut<StatsFlow>,
    pause: Res<pause::PauseRes>,
    mut minimap: ResMut<crate::minimap::MinimapRes>,
    mut clicks: modal::Clicks,
    buttons: Query<(Entity, &Interaction, &StatsAction), Without<crate::ui::UiDisabled>>,
    mut host: Option<ResMut<HostGuard>>,
    session: Option<Res<menu::PendingSession>>,
    watching: Option<Res<crate::replay_menu::Watching>>,
    mut next: ResMut<NextState<AppState>>,
) {
    if !stats.open || stats.save_open || host.as_ref().is_some_and(|h| h.0.stopping()) {
        return;
    }
    clicks.begin();
    let Some(action) = buttons
        .iter()
        .find_map(|(entity, &state, &action)| clicks.released_on(entity, state).then_some(action))
    else {
        return;
    };
    match action {
        StatsAction::Prev if stats.page > 0 => stats.page -= 1,
        StatsAction::Next if stats.page < 2 => stats.page += 1,
        StatsAction::Player(slot) if stats.page == 2 => stats.player = slot,
        StatsAction::Resume => {
            stats.open = false;
            // Под меню миникарту скрывает minimap::visibility. При прямом
            // входе из итога пауза сохраняется до Escape, в меню остаётся
            // его собственная пауза (eventendgamestatistics.inc:77-91).
            minimap.visible = true;
            if let Some(h) = host
                .as_mut()
                .filter(|h| !pause.open && !h.0.manual_paused())
            {
                h.0.toggle_manual_pause();
            }
        }
        StatsAction::Restart if watching.is_none() => {
            let Some(args) = host.as_ref().and_then(|h| h.0.restart_args()).cloned() else {
                return;
            };
            let Some(session) = session.filter(|s| !s.editor) else {
                return;
            };
            let finished = pause::leave(&mut commands, host.as_deref_mut(), &mut next);
            commands.insert_resource(menu::Restart {
                finished,
                args,
                name: session.name.clone(),
                colors: session.colors.clone(),
            });
            stats.open = false;
        }
        StatsAction::Exit => {
            if let Err(err) = pause::leave(&mut commands, host.as_deref_mut(), &mut next) {
                warn!("Ошибка завершения партии: {err}");
            }
            stats.open = false;
        }
        StatsAction::SaveReplay if watching.is_none() => {
            stats.save_open = true;
            stats.save_status.clear();
        }
        _ => {}
    }
}
