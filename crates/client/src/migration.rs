//! Статус передачи матча и подтверждение аварийного продолжения.
use crate::game::NetRes;
use crate::modal::{self, Dialog, Tag};
use crate::simthread::MigrationStatus;
use crate::{resbar, ui, GameEnt};
use bevy::prelude::*;

#[derive(Component)]
pub struct MigrationPanel;

#[derive(Component)]
pub struct ContinueHere;

#[derive(Component)]
pub struct MigrationMessage;

pub fn setup(mut commands: Commands, font: Res<ui::UiFont>) {
    commands
        .spawn((
            MigrationPanel,
            GameEnt,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(52.0),
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(8.0),
                ..default()
            },
            Visibility::Hidden,
        ))
        .with_children(|panel| {
            panel.spawn((
                MigrationMessage,
                Node {
                    max_width: Val::Percent(80.0),
                    ..default()
                },
                Text::new(""),
                ui::font(&font, 19.0),
                TextColor(ui::TEXT_MAIN),
            ));
            ui::spawn_button(
                panel,
                ui::font(&font, 18.0),
                "Продолжить на этом ПК",
                280.0,
                (ContinueHere, resbar::HudUi),
            );
        });
}

/// Доступность объявления проверяется в sim-потоке ещё раз при принятии.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn input(
    mut commands: Commands,
    net: Res<NetRes>,
    keys: Res<ButtonInput<KeyCode>>,
    mut clicks: modal::Clicks,
    mut hover: ResMut<resbar::UiHover>,
    pause: Res<crate::pause::PauseRes>,
    settings: Res<crate::settings::SettingsScreen>,
    stats: Option<Res<crate::stats_flow::StatsFlow>>,
    editor: Option<Res<crate::editor::EditorRes>>,
    dialogs: Query<(Entity, &Dialog)>,
    mut panel: Query<&mut Visibility, (With<MigrationPanel>, Without<ContinueHere>)>,
    mut button: Query<(Entity, &Interaction, &mut Visibility), With<ContinueHere>>,
    mut message: Query<&mut Text, With<MigrationMessage>>,
) {
    let released = clicks.released_keys(&keys);
    let state = net.migration();
    let allowed = !net.is_replay() && editor.is_none() && !net.closed();
    let covered = pause.open || settings.open || stats.is_some_and(|s| s.open);
    let can_confirm = allowed && !covered && state.can_confirm();
    let mut confirm = false;
    if let Some((entity, _)) = dialogs
        .iter()
        .find(|(_, dialog)| **dialog == Dialog::MigrateHost)
    {
        hover.modal = true;
        hover.over = true;
        if !can_confirm {
            commands.entity(entity).despawn();
        } else if let Some(tag) = clicks.answer(Dialog::MigrateHost, released) {
            commands.entity(entity).despawn();
            if tag == Tag::MigrateHost {
                net.confirm_migration();
            }
        }
    } else if can_confirm && dialogs.is_empty() {
        clicks.begin();
        if let Ok((entity, interaction, _)) = button.single_mut() {
            confirm = clicks.released_on(entity, *interaction);
        }
    }
    if confirm {
        commands.spawn((GameEnt, Dialog::MigrateHost));
        hover.modal = true;
        hover.over = true;
    }

    let label = match state {
        MigrationStatus::Unavailable | MigrationStatus::Available => String::new(),
        MigrationStatus::Starting => "Восстановление партии и запуск LAN-хоста…".into(),
        MigrationStatus::Internet { label, .. } => label.clone(),
        MigrationStatus::Failed { reason, .. } => format!("Перенос хоста: {reason}"),
        MigrationStatus::Hosted { .. } => state.host_label().unwrap_or_default(),
    };
    if let Ok(mut text) = message.single_mut() {
        if text.0 != label {
            text.0 = label;
        }
    }
    let visible = (allowed
        || (net.closed()
            && matches!(state, MigrationStatus::Internet { .. })
            && !net.is_replay()
            && editor.is_none()))
        && !covered
        && !matches!(state, MigrationStatus::Unavailable)
        && !(matches!(state, MigrationStatus::Hosted { .. })
            && net.state() == net::ClientState::Live);
    if let Ok(mut vis) = panel.single_mut() {
        *vis = if visible {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    if let Ok((_, _, mut vis)) = button.single_mut() {
        *vis = if can_confirm {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
}

/// На том же экране устанавливается владелец нового хоста.
pub fn adopt(
    mut commands: Commands,
    net: Res<NetRes>,
    mut sel: ResMut<crate::input::SelRes>,
    mut modes: ResMut<crate::input::OrderModes>,
    mut panel: ResMut<crate::unitpanel::PanelRes>,
) {
    if let Some(handle) = net.take_migrated_host() {
        commands.insert_resource(crate::hostctl::HostGuard(handle));
        *sel = default();
        *modes = default();
        *panel = default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let world = sim::World::new(1, sim::Map::open(64, 64), sim::scenario::m1_classes());
        let mut app = App::new();
        app.insert_resource(NetRes::for_test_world(world))
            .insert_resource(ui::UiFont(default()))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<resbar::UiHover>()
            .init_resource::<crate::pause::PauseRes>()
            .init_resource::<crate::settings::SettingsScreen>()
            .add_systems(Startup, setup)
            .add_systems(Update, input);
        app.update();
        app
    }

    fn button(app: &mut App) -> Entity {
        let world = app.world_mut();
        world
            .query_filtered::<Entity, With<ContinueHere>>()
            .single(world)
            .unwrap()
    }

    fn dialog(app: &mut App) -> bool {
        let world = app.world_mut();
        world
            .query::<&Dialog>()
            .iter(world)
            .any(|d| *d == Dialog::MigrateHost)
    }

    fn status(app: &mut App, state: MigrationStatus, closed: bool) {
        app.world_mut()
            .resource_mut::<NetRes>()
            .test_set_migration(state, closed);
        app.update();
    }

    fn click(app: &mut App, id: Entity) {
        let world = app.world_mut();
        let mut mouse = world.resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        mouse.press(MouseButton::Left);
        world.entity_mut(id).insert(Interaction::Pressed);
        app.update();
        let world = app.world_mut();
        let mut mouse = world.resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        mouse.release(MouseButton::Left);
        world.entity_mut(id).insert(Interaction::Hovered);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
    }

    fn key(app: &mut App, code: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(code);
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.clear();
        keys.release(code);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
    }

    #[test]
    fn migration_ui_shows_actual_ip_port_and_address_fallback() {
        let mut app = app();
        for (ip, expected) in [
            (
                Some(std::net::Ipv4Addr::new(192, 168, 31, 12)),
                "Новый хост: 192.168.31.12:39123",
            ),
            (
                None,
                "Новый хост: порт 39123. Сообщите игроку LAN IPv4 этого ПК",
            ),
        ] {
            status(&mut app, MigrationStatus::Hosted { ip, port: 39123 }, false);
            let world = app.world_mut();
            let text = world
                .query_filtered::<&Text, With<MigrationMessage>>()
                .single(world)
                .unwrap();
            assert_eq!(text.0, expected);
        }
    }

    #[test]
    fn handoff_notice_displays_route_without_automatic_confirmation() {
        let mut app = app();
        let id = button(&mut app);
        let label = "Преемник: Иван. Маршрут UDP проверен".to_owned();
        status(
            &mut app,
            MigrationStatus::Internet {
                label: label.clone(),
                confirm: false,
            },
            false,
        );
        let world = app.world_mut();
        let text = world
            .query_filtered::<&Text, With<MigrationMessage>>()
            .single(world)
            .unwrap();
        assert_eq!(text.0, label);
        assert_eq!(world.get::<Visibility>(id), Some(&Visibility::Hidden));

        status(
            &mut app,
            MigrationStatus::Internet {
                label: label.clone(),
                confirm: true,
            },
            false,
        );
        click(&mut app, id);
        assert!(dialog(&mut app));
        status(
            &mut app,
            MigrationStatus::Internet {
                label,
                confirm: false,
            },
            false,
        );
        assert!(!dialog(&mut app));
        key(&mut app, KeyCode::Enter);
        assert!(!app.world().resource::<NetRes>().test_migration_requested());
    }

    #[test]
    fn migration_ui_initial_cancel_reconnect_confirm_and_closing() {
        let mut app = app();
        let id = button(&mut app);
        let requested = |app: &App| app.world().resource::<NetRes>().test_migration_requested();
        assert_eq!(app.world().get::<Visibility>(id), Some(&Visibility::Hidden));
        click(&mut app, id);
        assert!(!dialog(&mut app));
        assert!(!requested(&app));

        status(&mut app, MigrationStatus::Available, false);
        assert_eq!(
            app.world().get::<Visibility>(id),
            Some(&Visibility::Inherited)
        );
        click(&mut app, id);
        assert!(dialog(&mut app));
        assert!(app.world().resource::<resbar::UiHover>().modal);
        assert!(!requested(&app));
        key(&mut app, KeyCode::Escape);
        assert!(!dialog(&mut app));
        assert!(!requested(&app));

        click(&mut app, id);
        assert!(dialog(&mut app));
        status(&mut app, MigrationStatus::Unavailable, false);
        assert!(!dialog(&mut app));
        key(&mut app, KeyCode::Enter);
        assert!(!requested(&app));

        status(&mut app, MigrationStatus::Available, false);
        click(&mut app, id);
        key(&mut app, KeyCode::Enter);
        assert!(requested(&app));
        assert!(!dialog(&mut app));
        status(&mut app, MigrationStatus::Starting, false);
        click(&mut app, id);
        assert!(!dialog(&mut app));
        assert!(!requested(&app));

        status(&mut app, MigrationStatus::Available, true);
        click(&mut app, id);
        assert_eq!(app.world().get::<Visibility>(id), Some(&Visibility::Hidden));
        assert!(!dialog(&mut app));
        assert!(!requested(&app));
    }
}
