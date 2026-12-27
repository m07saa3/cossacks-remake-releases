//! Главное меню, локальная сеть, формы параметров,
//! экран первого запуска (путь к Cossacks 3) и запуск матча.
//!
//! Host & play: кнопка «Старт» поднимает хост-поток в этом же процессе
//! ([`crate::hostctl`], bind 0.0.0.0:7777 — друг заходит по IP) и после
//! события Listening клиент сам подключается на 127.0.0.1 со side_hint 0.
//! Сценарий v0 зашит — formation («строй против толпы», состав фиксирован).

use crate::hostctl::{HostEvent, HostGuard, HostHandle};
use crate::ui::{self, FieldId, TextField, UiFont};
use crate::{config, AppState, GameDirRes};
use bevy::prelude::*;
use client::logic::hotkeys;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};

pub(crate) mod address;
mod home;
pub(crate) mod internet;

/// Экран меню.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Main,
    LoadGame,
    Replay,
    Network,
    Returns,
    ProtectedHost,
    Internet,
    Invitations,
    InternetStarting,
    Host,
    Join,
    /// «Своя игра» — старт настоящей партии с выбором нации и опций
    /// ([`crate::lobby`]); дерево этого экрана строит сам модуль лобби.
    Custom,
    /// Первый запуск: папка Cossacks 3 не найдена.
    FirstRun,
}

/// Состояние меню (живёт всю жизнь процесса).
#[derive(Resource)]
pub struct MenuState {
    pub screen: Screen,
    /// Какой экран сейчас построен (None — построить заново).
    shown: Option<Screen>,
    internet_button: Option<MenuButton>,
    adapters: internet::Adapters,
    returns: internet::returns::Returns,
    pub error: Option<String>,
    /// Ждём Listening от свежего хост-потока (кнопка «Старт» нажата).
    pub starting: bool,
    /// Имя игрока для self-connect после Listening.
    pub(crate) pending_name: String,
    /// Стартуемая сессия — редактор (sandbox-хост + палитра).
    pub(crate) pending_editor: bool,
    /// Цвета сторон стартуемой сессии (`gMap.players[i].color`): их выбирает
    /// лобби, а хосту они не нужны — цвет вне симуляции (`player-color.md` §1).
    /// Едут в [`PendingSession`] тем же путём, что имя и флаг редактора.
    pub(crate) pending_colors: Vec<u8>,
}

impl MenuState {
    pub fn new(first_run: bool) -> Self {
        MenuState {
            screen: if first_run {
                Screen::FirstRun
            } else {
                Screen::Main
            },
            shown: None,
            internet_button: None,
            adapters: default(),
            returns: default(),
            error: None,
            starting: false,
            pending_name: String::new(),
            pending_editor: false,
            pending_colors: client::logic::playercolor::default_colors(),
        }
    }
}

/// Параметры подключения для входа в матч (читает OnEnter(Game)).
#[derive(Resource, Clone)]
pub struct PendingSession {
    pub addr: SocketAddr,
    pub label: String,
    pub name: String,
    pub side: Option<u8>,
    /// Сессия редактора: локальный sandbox-хост + палитра расстановки.
    pub editor: bool,
    /// `gMap.players[i].color` по сторонам (индекс = сторона, длина 12).
    /// Ложится в `Game::colors` при входе в матч; в сеть и в ядро не идёт —
    /// цвет вне симуляции (`docs/spec/player-color.md` §1).
    pub colors: Vec<u8>,
}

/// Переживает только переход Game → Menu. Перезапуск происходит после того,
/// как старый хост передал запись и game_exit освободил транспорт.
#[derive(Resource)]
pub struct Restart {
    pub finished: Result<(), String>,
    pub args: server::HostArgs,
    pub name: String,
    pub colors: Vec<u8>,
}

/// На томах без жёстких ссылок резервируем имя до копирования. При ошибке
/// удаляем только созданный нами неполный файл.
#[cfg(test)]
fn copy_replay(path: &Path, archive: &Path) -> std::io::Result<()> {
    let mut source = std::fs::File::open(path)?;
    let mut dest = std::fs::File::create_new(archive)?;
    if let Err(err) = std::io::copy(&mut source, &mut dest).and_then(|_| dest.sync_all()) {
        drop(dest);
        let _ = std::fs::remove_file(archive);
        return Err(err);
    }
    Ok(())
}

/// Сид не меняется. Хост заменяет свой файл через tmp + rename, поэтому
/// отдельное имя прежней записи сохранит её и после следующего матча.
#[cfg(test)]
fn archive_replay(args: &server::HostArgs) -> std::io::Result<()> {
    use std::io::ErrorKind::AlreadyExists;
    let path = server::record_path(args);
    for n in 1u64.. {
        let archive = path.with_file_name(format!("match-{}-{n}.replay", args.seed));
        match std::fs::hard_link(&path, &archive) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == AlreadyExists => continue,
            Err(_) => match copy_replay(&path, &archive) {
                Err(e) if e.kind() == AlreadyExists => continue,
                result => return result,
            },
        }
    }
    unreachable!()
}

pub fn restart(mut commands: Commands, pending: Option<Res<Restart>>, mut menu: ResMut<MenuState>) {
    let Some(pending) = pending else { return };
    commands.remove_resource::<Restart>();
    // Экран старта показывает и ожидание Listening, и причину отказа.
    menu.screen = Screen::Custom;
    if let Err(err) = &pending.finished {
        menu.error = Some(format!("Перезапуск отменён. Ошибка записи повтора: {err}"));
        return;
    }
    #[cfg(test)]
    if !crate::replay_writer::active() {
        if let Err(err) = archive_replay(&pending.args) {
            menu.error = Some(format!(
                "Перезапуск отменён. Не удалось сохранить повтор: {err}"
            ));
            return;
        }
    }
    spawn_host(
        &mut commands,
        &mut menu,
        pending.args.clone(),
        &pending.name,
        false,
        Some(pending.colors.clone()),
    );
}

/// Все сущности меню (сносятся при выходе из state Menu).
#[derive(Component)]
pub struct MenuEnt;

/// Корень текущего экрана (сносится при смене экрана).
#[derive(Component)]
pub struct ScreenRoot;

/// Строка статуса/ошибки экрана.
#[derive(Component)]
pub struct StatusText;

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuButton {
    OpenNetwork,
    OpenReturns,
    NextMatch,
    ReturnToMatch,
    OpenProtectedHost,
    OpenProtectedJoin,
    NextAdapter,
    CreateInternet,
    JoinInternet,
    OpenInvitations,
    CreateInvitations,
    JoinInvitation,
    OpenInvitation,
    OpenGame,
    OpenReplay,
    OpenCustom,
    OpenHost,
    OpenJoin,
    OpenEditor,
    /// «Настройки» (тег 104 главного меню, `eventmainmenu.inc:53-55`).
    OpenSettings,
    Quit,
    CreateRoom,
    StartHost,
    Connect,
    Back,
    PathApply,
    PathSkip,
}

/// Случайный сид по умолчанию (короткий, читаемый в поле).
pub fn random_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_nanos() % 1_000_000) as u64)
        .unwrap_or(42)
}

pub fn enter(mut commands: Commands, mut menu: ResMut<MenuState>) {
    commands.spawn((Camera2d, CompositingSpace::Srgb, MenuEnt));
    // При выходе из партии показываем корневой экран. При первом запуске
    // ждём выбора папки игры.
    if menu.screen != Screen::FirstRun {
        menu.screen = Screen::Main;
    }
    menu.shown = None;
    menu.error = None;
    menu.starting = false;
}

pub fn exit(mut commands: Commands, q: Query<Entity, With<MenuEnt>>) {
    for e in &q {
        commands.entity(e).despawn();
    }
}

/// Пересборка экрана при смене `MenuState::screen`.
#[allow(clippy::too_many_arguments)]
pub fn sync_screen(
    mut commands: Commands,
    ui_font: Res<UiFont>,
    game_dir: Res<GameDirRes>,
    mut lobby: ResMut<crate::lobby::LobbyState>,
    mut menu: ResMut<MenuState>,
    roots: Query<Entity, With<ScreenRoot>>,
    windows: Query<&Window>,
    fonts: Res<crate::bitfont::BitFonts>,
    store: Res<crate::settings::SettingsStore>,
    mut last_view: Local<Vec2>,
) {
    let view = windows.iter().next().map_or(Vec2::ZERO, Window::size);
    if menu.shown == Some(menu.screen) && (menu.screen != Screen::Main || *last_view == view) {
        return;
    }
    *last_view = view;
    for e in &roots {
        commands.entity(e).despawn();
    }
    let screen = menu.screen;
    menu.shown = Some(screen);
    if screen != Screen::Returns {
        menu.internet_button = None;
    }
    match screen {
        Screen::Main => home::build(&mut commands, &ui_font, &fonts, game_dir.0.as_deref(), view),
        Screen::Replay | Screen::LoadGame => {}
        Screen::ProtectedHost | Screen::Internet | Screen::Invitations => {
            if screen == Screen::ProtectedHost && !cfg!(test) {
                menu.adapters = internet::Adapters::detect();
            }
            internet::build(
                &mut commands,
                &ui_font,
                &menu,
                address::initial(&store, screen),
            );
        }
        Screen::Network => build_network(&mut commands, &ui_font),
        Screen::Returns => internet::returns::build(&mut commands, &ui_font, &menu.returns),
        Screen::InternetStarting => {
            let root = screen_root(&mut commands);
            commands
                .entity(root)
                .with_children(|p| status_line(p, &ui_font));
        }
        Screen::Host => build_host(&mut commands, &ui_font),
        Screen::Join => build_join(
            &mut commands,
            &ui_font,
            store.last_lan.as_deref().unwrap_or(address::DEFAULT_LAN),
        ),
        // Экран «Своя игра» собирает [`crate::lobby::sync`]: он пересобирается
        // на каждую правку выбора, а не только на смене экрана.
        Screen::Custom if !lobby.online => lobby.open_solo(),
        Screen::Custom => {}
        Screen::FirstRun => build_firstrun(&mut commands, &ui_font),
    }
}

/// Колонка-корень экрана по центру окна.
fn screen_root(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            MenuEnt,
            ScreenRoot,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(12.0),
                ..default()
            },
        ))
        .id()
}

fn label(p: &mut ChildSpawnerCommands, ui_font: &UiFont, text: &str) {
    p.spawn((
        Text::new(text),
        ui::font(ui_font, 15.0),
        TextColor(ui::TEXT_DIM),
    ));
}

fn status_line(p: &mut ChildSpawnerCommands, ui_font: &UiFont) {
    p.spawn((
        StatusText,
        Text::new(""),
        ui::font(ui_font, 16.0),
        TextColor(ui::TEXT_DIM),
        Node {
            max_width: Val::Px(560.0),
            ..default()
        },
    ));
}

fn build_network(commands: &mut Commands, ui_font: &UiFont) {
    let root = screen_root(commands);
    commands.entity(root).with_children(|p| {
        p.spawn((
            Text::new("Сетевая игра"),
            ui::font(ui_font, 46.0),
            TextColor(ui::TEXT_ACCENT),
        ));
        // Только LAN доступна. Подписи вкладок не участвуют в обработке ввода.
        p.spawn(Node {
            column_gap: px(4.),
            margin: UiRect::bottom(px(12.)),
            ..default()
        })
        .with_children(|tabs| {
            for (title, color, background) in [
                ("LAN", ui::TEXT_ACCENT, ui::BTN_BG),
                ("Online", Color::srgb(0.55, 0.55, 0.55), ui::BTN_BG_DISABLED),
            ] {
                tabs.spawn((
                    Node {
                        width: px(168.),
                        height: px(40.),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(background),
                ))
                .with_children(|tab| {
                    tab.spawn((Text::new(title), ui::font(ui_font, 20.), TextColor(color)));
                });
            }
        });
        label(
            p,
            ui_font,
            "Локальная сеть, VPN или интернет · UDP 7778 · Общий пароль",
        );
        p.spawn(Node {
            column_gap: px(12.),
            margin: UiRect::bottom(px(16.)),
            ..default()
        })
        .with_children(|row| {
            ui::spawn_button(
                row,
                ui::font(ui_font, 20.),
                "Создать игру",
                190.,
                MenuButton::OpenProtectedHost,
            );
            ui::spawn_button(
                row,
                ui::font(ui_font, 20.),
                "Войти по IP",
                190.,
                MenuButton::OpenProtectedJoin,
            );
        });
        label(
            p,
            ui_font,
            "LAN или VPN без пароля · UDP 7777 · Только для доверенной сети",
        );
        p.spawn(Node {
            column_gap: px(12.),
            ..default()
        })
        .with_children(|row| {
            ui::spawn_button(
                row,
                ui::font(ui_font, 16.),
                "Создать без пароля",
                190.,
                MenuButton::OpenHost,
            );
            ui::spawn_button(
                row,
                ui::font(ui_font, 16.),
                "Войти без пароля",
                190.,
                MenuButton::OpenJoin,
            );
        });
        ui::spawn_button(
            p,
            ui::font(ui_font, 17.),
            "Личные приглашения · UDP 7778",
            340.,
            MenuButton::OpenInvitations,
        );
        ui::spawn_button(
            p,
            ui::font(ui_font, 17.),
            "Вернуться в матч",
            340.,
            MenuButton::OpenReturns,
        );
        ui::spawn_button(p, ui::font(ui_font, 17.), "Назад", 340., MenuButton::Back);
        status_line(p, ui_font);
    });
}

fn build_host(commands: &mut Commands, ui_font: &UiFont) {
    let root = screen_root(commands);
    commands.entity(root).with_children(|p| {
        p.spawn((
            Text::new("Создать игру"),
            ui::font(ui_font, 30.0),
            TextColor(ui::TEXT_MAIN),
        ));
        p.spawn((
            Text::new("Комната — случайная карта. Быстрый бой — готовый сценарий без лобби."),
            ui::font(ui_font, 14.0),
            TextColor(ui::TEXT_DIM),
        ));
        label(p, ui_font, "Имя игрока");
        ui::spawn_field(
            p,
            ui::font(ui_font, 18.0),
            FieldId::Name,
            "player",
            false,
            300.0,
        );
        label(p, ui_font, "Сид матча");
        ui::spawn_field(
            p,
            ui::font(ui_font, 18.0),
            FieldId::Seed,
            &random_seed().to_string(),
            true,
            300.0,
        );
        p.spawn((
            Text::new("LAN или VPN · UDP 7777 · Без пароля. Передайте гостям свой IP."),
            ui::font(ui_font, 14.0),
            TextColor(ui::TEXT_DIM),
            Node {
                margin: UiRect::vertical(Val::Px(6.0)),
                ..default()
            },
        ));
        p.spawn((Node {
            column_gap: Val::Px(12.0),
            ..default()
        },))
            .with_children(|row| {
                ui::spawn_button(
                    row,
                    ui::font(ui_font, 20.0),
                    "Создать комнату",
                    220.0,
                    MenuButton::CreateRoom,
                );
                ui::spawn_button(
                    row,
                    ui::font(ui_font, 20.0),
                    "Быстрый бой",
                    170.0,
                    MenuButton::StartHost,
                );
                ui::spawn_button(
                    row,
                    ui::font(ui_font, 20.0),
                    "Назад",
                    170.0,
                    MenuButton::Back,
                );
            });
        status_line(p, ui_font);
    });
}

fn build_join(commands: &mut Commands, ui_font: &UiFont, address: &str) {
    let root = screen_root(commands);
    commands.entity(root).with_children(|p| {
        p.spawn((
            Text::new("Войти по IP"),
            ui::font(ui_font, 30.0),
            TextColor(ui::TEXT_MAIN),
        ));
        label(p, ui_font, "Имя игрока");
        ui::spawn_field(
            p,
            ui::font(ui_font, 18.0),
            FieldId::Name,
            "guest",
            false,
            300.0,
        );
        label(p, ui_font, "LAN или VPN · Без пароля");
        label(p, ui_font, "Адрес хоста (IP:порт; без порта — 7777)");
        ui::spawn_field(
            p,
            ui::font(ui_font, 18.0),
            FieldId::Addr,
            address,
            false,
            300.0,
        );
        p.spawn((Node {
            column_gap: Val::Px(12.0),
            margin: UiRect::top(Val::Px(8.0)),
            ..default()
        },))
            .with_children(|row| {
                ui::spawn_button(
                    row,
                    ui::font(ui_font, 20.0),
                    "Подключиться",
                    190.0,
                    MenuButton::Connect,
                );
                ui::spawn_button(
                    row,
                    ui::font(ui_font, 20.0),
                    "Назад",
                    150.0,
                    MenuButton::Back,
                );
            });
        status_line(p, ui_font);
    });
}

fn build_firstrun(commands: &mut Commands, ui_font: &UiFont) {
    let root = screen_root(commands);
    commands.entity(root).with_children(|p| {
        p.spawn((
            Text::new("Первый запуск"),
            ui::font(ui_font, 30.0),
            TextColor(ui::TEXT_MAIN),
        ));
        p.spawn((
            Text::new(
                "Папка Cossacks 3 не найдена. Модели и текстуры юнитов берутся из вашей \
                 Steam-копии игры (в ремейке ассетов нет). Укажите путь к папке игры — внутри \
                 должна быть data\\actors. Альтернатива: переменная окружения COSSACKS3_DIR.",
            ),
            ui::font(ui_font, 16.0),
            TextColor(ui::TEXT_MAIN),
            Node {
                max_width: Val::Px(620.0),
                ..default()
            },
        ));
        label(
            p,
            ui_font,
            r"Например: D:\SteamLibrary\steamapps\common\Cossacks 3",
        );
        ui::spawn_field(
            p,
            ui::font(ui_font, 16.0),
            FieldId::GamePath,
            "",
            false,
            620.0,
        );
        p.spawn((Node {
            column_gap: Val::Px(12.0),
            margin: UiRect::top(Val::Px(8.0)),
            ..default()
        },))
            .with_children(|row| {
                ui::spawn_button(
                    row,
                    ui::font(ui_font, 19.0),
                    "Сохранить путь",
                    220.0,
                    MenuButton::PathApply,
                );
                ui::spawn_button(
                    row,
                    ui::font(ui_font, 19.0),
                    "Играть без моделей",
                    220.0,
                    MenuButton::PathSkip,
                );
            });
        status_line(p, ui_font);
    });
}

/// Отпускание сочетания определяет общая машинка в PreUpdate. Действие
/// эмулирует доступную кнопку экрана (onshortcut.inc:222-232).
fn hotkeys(item: hotkeys::MenuItem) -> MenuButton {
    use hotkeys::MenuItem;
    match item {
        MenuItem::Multiplayer => MenuButton::OpenNetwork,
        MenuItem::RandomMap => MenuButton::OpenCustom,
        MenuItem::LoadGame => MenuButton::OpenGame,
        MenuItem::LoadReplay => MenuButton::OpenReplay,
        MenuItem::Settings => MenuButton::OpenSettings,
        MenuItem::Editor => MenuButton::OpenEditor,
        MenuItem::Exit => MenuButton::Quit,
    }
}

impl MenuState {
    pub(crate) fn finish_return(&mut self, outcome: crate::simthread::ReturnOutcome) {
        self.returns.finish(outcome);
    }

    pub(crate) fn remember_return(&mut self, entry: net::udp::MatchReturn) {
        self.returns.remember(entry);
    }

    pub(super) fn showing(&self, screen: Screen) -> bool {
        self.screen == screen && self.shown == Some(screen)
    }
}

/// EventMainMenu принимает клик (eventmainmenu.inc:28), клавиши адресуются
/// видимому экрану. За один кадр исполняем только один переход.
#[allow(clippy::too_many_arguments)]
pub fn buttons(
    mut commands: Commands,
    interactions: Query<(Entity, &Interaction, &MenuButton), Changed<Interaction>>,
    mut inputs: ParamSet<(crate::modal::Clicks, Query<&mut TextField>)>,
    fired: Res<crate::input::FiredShortcuts>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut menu: ResMut<MenuState>,
    mut game_dir: ResMut<GameDirRes>,
    mut lobby: ResMut<crate::lobby::LobbyState>,
    mut exit: MessageWriter<AppExit>,
    mut settings: ResMut<crate::settings::SettingsScreen>,
    mut store: ResMut<crate::settings::SettingsStore>,
    windows: Query<&bevy::window::RawHandleWrapper, With<bevy::window::PrimaryWindow>>,
    mut history: Local<address::History>,
    mut next: ResMut<NextState<AppState>>,
) {
    let mut clicks = inputs.p0();
    let [_, escape] = clicks.released_keys(&keyboard);
    clicks.begin();
    if settings.open || menu.starting || !menu.showing(menu.screen) {
        return;
    }
    let clicked = interactions
        .iter()
        .find_map(|(entity, &state, &button)| clicks.released_on(entity, state).then_some(button));
    let internet = matches!(
        menu.screen,
        Screen::ProtectedHost | Screen::Internet | Screen::Invitations
    );
    if internet && lobby.internet() && !lobby.online {
        if escape || clicked == Some(MenuButton::Back) {
            lobby.leave_room();
            menu.error = None;
        }
        return;
    }
    let mut fields = inputs.p1();
    let shortcuts = !escape && clicked.is_none();
    let address_key = (internet || menu.screen == Screen::Join)
        && history.update(
            &mut fields,
            &mut menu,
            &mut store,
            shortcuts.then_some(&*keyboard),
            &windows,
        );
    let form_key = if (internet || matches!(menu.screen, Screen::Network | Screen::Returns))
        && shortcuts
        && !address_key
    {
        internet::shortcut(&keyboard, &mut fields, &mut menu, address::read_clipboard)
    } else {
        None
    };
    let shortcut = || match menu.screen {
        Screen::Main => fired.iter().find_map(|action| match action {
            hotkeys::Action::MainMenu(item) => Some(hotkeys(item)),
            _ => None,
        }),
        Screen::ProtectedHost
        | Screen::Internet
        | Screen::Invitations
        | Screen::Network
        | Screen::Returns
        | Screen::Host
        | Screen::Join
            if escape =>
        {
            Some(MenuButton::Back)
        }
        _ => None,
    };
    let Some(button) = clicked.or_else(shortcut).or(form_key) else {
        return;
    };
    menu.internet_button = None;
    if internet && button == MenuButton::Back {
        internet::clear_password(&mut fields);
    }
    let fields = fields.as_readonly();
    match button {
        MenuButton::OpenCustom => open(&mut menu, Screen::Custom),
        MenuButton::OpenGame => open(&mut menu, Screen::LoadGame),
        MenuButton::OpenReplay => open(&mut menu, Screen::Replay),
        MenuButton::OpenNetwork => open(&mut menu, Screen::Network),
        MenuButton::OpenReturns => {
            open(&mut menu, Screen::Returns);
            menu.error = menu.returns.refresh();
        }
        MenuButton::NextMatch => {
            menu.returns.advance();
            menu.internet_button = Some(MenuButton::NextMatch);
            menu.shown = None;
            menu.error = None;
        }
        MenuButton::ReturnToMatch => {
            if let Err(err) = menu.returns.connect(&mut commands, &mut next) {
                menu.error = Some(format!("Не удалось вернуться в матч: {err}"));
            }
        }
        MenuButton::OpenSettings => settings.enter(&store, false),
        MenuButton::OpenProtectedHost => open(&mut menu, Screen::ProtectedHost),
        MenuButton::OpenProtectedJoin => open(&mut menu, Screen::Internet),
        MenuButton::NextAdapter => menu.adapters.advance(),
        MenuButton::OpenInvitations => open(&mut menu, Screen::Invitations),
        MenuButton::CreateInternet
        | MenuButton::JoinInternet
        | MenuButton::CreateInvitations
        | MenuButton::JoinInvitation
        | MenuButton::OpenInvitation => {
            if let Err(err) = internet::action(button, &fields, &mut menu, &mut lobby) {
                menu.error = Some(err.to_string());
            } else if matches!(
                button,
                MenuButton::CreateInternet | MenuButton::JoinInternet
            ) {
                internet::clear_password(&mut inputs.p1());
            }
        }
        MenuButton::OpenHost => open(&mut menu, Screen::Host),
        MenuButton::OpenJoin => open(&mut menu, Screen::Join),
        MenuButton::OpenEditor => start_editor(&mut commands, &mut menu, &game_dir),
        MenuButton::Back => {
            lobby.leave_room();
            let parent = match menu.screen {
                Screen::ProtectedHost
                | Screen::Internet
                | Screen::Invitations
                | Screen::Returns
                | Screen::Host
                | Screen::Join => Screen::Network,
                _ => Screen::Main,
            };
            open(&mut menu, parent);
        }
        // eventmainmenu.inc:175 — без подтверждения.
        MenuButton::Quit => {
            exit.write(AppExit::Success);
        }
        MenuButton::CreateRoom => {
            match ui::field_value(&fields, FieldId::Seed)
                .filter(|s| !s.is_empty())
                .map_or_else(|| Ok(random_seed()), |s| s.parse())
            {
                Ok(seed) => match lobby.create_room(7777, player_name(&fields), seed) {
                    Ok(()) => open(&mut menu, Screen::Custom),
                    Err(err) => menu.error = Some(format!("Комната не создана: {err}")),
                },
                Err(_) => menu.error = Some("Сид: нужно число".into()),
            }
        }
        MenuButton::StartHost => start_host(&mut commands, &fields, &mut menu),
        MenuButton::Connect => connect(&fields, &mut menu, &mut lobby),
        MenuButton::PathApply => path_apply(&fields, &mut menu, &mut game_dir),
        MenuButton::PathSkip => open(&mut menu, Screen::Main),
    }
}

fn open(menu: &mut MenuState, screen: Screen) {
    menu.screen = screen;
    menu.error = None;
}

fn player_name(fields: &Query<&TextField>) -> String {
    ui::field_value(fields, FieldId::Name)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "player".into())
}

/// Поднять хост-поток host & play и ждать Listening: [`host_poll`] по нему
/// сделает self-connect стороной 0. Общая точка для всех экранов старта
/// («Создать игру», «Своя игра», редактор).
///
/// `colors` — `gMap.players[i].color` по сторонам; `None` = умолчание
/// `_map_ResetMapPlayer` (цвет = индекс, наёмник → 12, `map.script:123, 136-137`).
/// Свой набор передаёт только лобби ([`crate::lobby::match_colors`]): у
/// редактора и «Создать игру» выбора цвета на экране нет.
pub fn spawn_host(
    commands: &mut Commands,
    menu: &mut MenuState,
    args: server::HostArgs,
    name: &str,
    editor: bool,
    colors: Option<Vec<u8>>,
) {
    if menu.starting {
        return;
    }
    menu.pending_name = name.to_string();
    menu.pending_editor = editor;
    menu.pending_colors = colors.unwrap_or_else(client::logic::playercolor::default_colors);
    menu.starting = true;
    menu.error = None;
    let mode = crate::hostctl::HostMode::from_menu(&args);
    commands.insert_resource(HostGuard(HostHandle::spawn(args, mode)));
}

/// Редактор: локальный sandbox-хост (порт 7778, только 127.0.0.1) и
/// self-connect стороной 0 — как host & play, но без формы параметров.
fn start_editor(commands: &mut Commands, menu: &mut MenuState, game_dir: &GameDirRes) {
    if menu.starting {
        return;
    }
    crate::editor::ensure_specs(&game_dir.0);
    let args = server::HostArgs {
        port: 7778,
        saves: None,
        scenario: server::Scenario::Sandbox,
        game_speed: 1,
        per_side: 0,
        set: 0,
        ticks: 0,
        seed: random_seed(),
        auto: false,
        record: PathBuf::from("matches"),
        lan: false, // редактор локальный, наружу не слушаем
        lobby: server::MatchLobby::default(),
    };
    spawn_host(commands, menu, args, "editor", true, None);
}

fn start_host(commands: &mut Commands, fields: &Query<&TextField>, menu: &mut MenuState) {
    if menu.starting {
        return;
    }
    let seed: u64 = match ui::field_value(fields, FieldId::Seed)
        .filter(|s| !s.is_empty())
        .map_or_else(|| Ok(random_seed()), |s| s.parse())
    {
        Ok(v) => v,
        Err(_) => {
            menu.error = Some("Сид: нужно число".into());
            return;
        }
    };
    let args = server::HostArgs {
        port: 7777,
        saves: None,
        scenario: server::Scenario::Formation,
        game_speed: 1,
        per_side: 60,
        // Партию предлагает отдельный экран «Своя игра» ([`crate::lobby`]):
        // там же живут нации, набор расстановки и опции лобби.
        set: 0,
        ticks: 0,
        seed,
        auto: false, // бой начинают игроки: скриптованные Move отфильтрованы
        record: PathBuf::from("matches"),
        lan: true, // 0.0.0.0 — друг заходит по IP хоста
        lobby: server::MatchLobby::default(),
    };
    let name = player_name(fields);
    spawn_host(commands, menu, args, &name, false, None);
}

fn connect(fields: &Query<&TextField>, menu: &mut MenuState, lobby: &mut crate::lobby::LobbyState) {
    let mut addr_s = ui::field_value(fields, FieldId::Addr).unwrap_or_default();
    if addr_s.is_empty() {
        menu.error = Some("Адрес пуст".into());
        return;
    }
    if !addr_s.contains(':') {
        addr_s.push_str(":7777");
    }
    let addr = match addr_s.to_socket_addrs().map(|mut it| it.next()) {
        Ok(Some(a)) => a,
        _ => {
            menu.error = Some(format!("Адрес «{addr_s}» не разрешился"));
            return;
        }
    };
    if let Err(err) = lobby.join_room(addr, player_name(fields)) {
        menu.error = Some(format!("Подключение не удалось: {err}"));
    } else {
        menu.error = Some("Соединение…".into());
    }
}

fn path_apply(fields: &Query<&TextField>, menu: &mut MenuState, game_dir: &mut GameDirRes) {
    let path = ui::field_value(fields, FieldId::GamePath).unwrap_or_default();
    if path.is_empty() {
        menu.error = Some("Путь пуст".into());
        return;
    }
    match importer::find_game_dir(Some(Path::new(&path))) {
        Ok(p) => {
            if let Err(e) = config::save(&config::Config {
                game_dir: Some(p.display().to_string()),
            }) {
                warn!("конфиг не записался: {e:#}");
            }
            game_dir.0 = Some(p);
            open(menu, Screen::Main);
        }
        Err(e) => menu.error = Some(e.to_string()),
    }
}

/// Ожидание Listening от хост-потока после «Старт» → self-connect.
pub fn host_poll(
    mut commands: Commands,
    host: Option<Res<HostGuard>>,
    mut menu: ResMut<MenuState>,
    mut next: ResMut<NextState<AppState>>,
) {
    if !menu.starting {
        return;
    }
    let Some(host) = host else {
        menu.starting = false;
        if menu.screen == Screen::InternetStarting {
            menu.screen = Screen::Network;
            menu.error = Some("Поток хоста недоступен".into());
        }
        return;
    };
    match host.0.try_event() {
        Some(HostEvent::Listening(addr)) => {
            let port = addr.port();
            commands.insert_resource(PendingSession {
                addr: ([127, 0, 0, 1], port).into(),
                label: format!("127.0.0.1:{port}"),
                name: menu.pending_name.clone(),
                side: Some(0), // хостящий игрок — сторона 0
                editor: menu.pending_editor,
                colors: menu.pending_colors.clone(),
            });
            menu.starting = false;
            next.set(AppState::Game);
        }
        Some(HostEvent::Finished(res)) => {
            menu.starting = false;
            if menu.screen == Screen::InternetStarting {
                menu.screen = Screen::Network;
            }
            menu.error = Some(match res {
                Err(e) => format!("Хост не запустился: {e}"),
                Ok(()) => "Хост завершился, не открыв порт".into(),
            });
            commands.remove_resource::<HostGuard>();
        }
        None => {}
    }
}

/// Строка статуса: ошибка (красным) или «запускаю хост…».
pub fn status_text(
    menu: Res<MenuState>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    mut q: Query<(&mut Text, &mut TextColor), With<StatusText>>,
) {
    let (s, color) = if menu.starting {
        ("Запускаю хост...".to_string(), ui::TEXT_DIM)
    } else {
        match &menu.error {
            Some(e)
                if matches!(menu.screen, Screen::Internet | Screen::Invitations)
                    && lobby.is_some_and(|l| l.internet() && !l.online) =>
            {
                (e.clone(), ui::TEXT_DIM)
            }
            Some(e) => (e.clone(), ui::TEXT_ERROR),
            None => (String::new(), ui::TEXT_DIM),
        }
    };
    for (mut t, mut c) in &mut q {
        if t.0 != s {
            t.0 = s.clone();
        }
        c.0 = color;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::FiredShortcuts;
    use crate::lobby::LobbyState;
    use crate::settings::{SettingsScreen, SettingsStore};
    use hotkeys::MenuItem;

    #[test]
    fn endgame_replay_copy_never_replaces_existing_archive() {
        let dir = std::env::temp_dir().join(format!("stats-copy-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("match-77.replay");
        let archive = dir.join("match-77-1.replay");
        std::fs::write(&path, b"first").unwrap();
        copy_replay(&path, &archive).unwrap();
        std::fs::write(&path, b"second").unwrap();
        assert_eq!(
            copy_replay(&path, &archive).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&archive).unwrap(), b"first");
        std::fs::remove_file(archive).unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    fn shell() -> App {
        let mut app = App::new();
        app.insert_resource(MenuState::new(false))
            .insert_resource(GameDirRes(None))
            .insert_resource(UiFont(default()))
            .init_resource::<crate::bitfont::BitFonts>()
            .init_resource::<NextState<AppState>>()
            .init_resource::<SettingsStore>()
            .init_resource::<SettingsScreen>()
            .init_resource::<LobbyState>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<FiredShortcuts>()
            .add_systems(
                Update,
                (sync_screen, buttons, crate::lobby::buttons).chain(),
            );
        app.update();
        app
    }

    fn fire(app: &mut App, items: &[MenuItem]) {
        let mut fired = FiredShortcuts::default();
        for &item in items {
            fired.emulate(hotkeys::Action::MainMenu(item));
        }
        app.insert_resource(fired);
        app.update();
        app.insert_resource(FiredShortcuts::default());
        app.update();
    }

    fn click(app: &mut App, target: MenuButton, release_inside: bool) {
        let w = app.world_mut();
        let entity = w
            .query::<(Entity, &MenuButton)>()
            .iter(w)
            .find(|(_, b)| **b == target)
            .unwrap()
            .0;
        for state in [
            Interaction::Pressed,
            if release_inside {
                Interaction::Hovered
            } else {
                Interaction::None
            },
        ] {
            let w = app.world_mut();
            let mut mouse = w.resource_mut::<ButtonInput<MouseButton>>();
            mouse.clear();
            if state == Interaction::Pressed {
                mouse.press(MouseButton::Left);
            } else {
                mouse.release(MouseButton::Left);
            }
            *w.get_mut::<Interaction>(entity).unwrap() = state;
            app.update();
        }
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        app.update();
    }

    #[test]
    fn menu_hotkeys_are_wired_for_every_implemented_item() {
        let mut app = shell();
        for item in [
            MenuItem::Multiplayer,
            MenuItem::Settings,
            MenuItem::RandomMap,
            MenuItem::LoadGame,
            MenuItem::LoadReplay,
            MenuItem::Editor,
            MenuItem::Exit,
        ] {
            let w = app.world_mut();
            assert_eq!(
                w.query::<&MenuButton>()
                    .iter(w)
                    .filter(|&&b| b == hotkeys(item))
                    .count(),
                1
            );
        }
        fire(&mut app, &[MenuItem::Settings, MenuItem::RandomMap]);
        assert!(app.world().resource::<SettingsScreen>().open);
        click(&mut app, MenuButton::OpenCustom, true);
        fire(&mut app, &[MenuItem::Exit]);
        assert!(app.should_exit().is_none());
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
        app.world_mut().resource_mut::<SettingsScreen>().open = false;
        fire(&mut app, &[MenuItem::Exit]);
        // AppExit — событие кадра, без промежуточного экрана.
        assert!(matches!(app.should_exit(), Some(AppExit::Success)));
    }

    #[test]
    fn returning_from_a_game_resets_navigation_but_keeps_first_run() {
        let mut app = App::new();
        app.insert_resource(MenuState::new(true))
            .add_systems(Update, enter);
        app.update();
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::FirstRun);
        app.world_mut().resource_mut::<MenuState>().screen = Screen::Custom;
        app.update();
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
    }

    #[test]
    fn network_forms_return_to_the_chooser() {
        let mut app = shell();
        fire(&mut app, &[MenuItem::Multiplayer]);
        for (button, screen) in [
            (MenuButton::OpenProtectedHost, Screen::ProtectedHost),
            (MenuButton::OpenProtectedJoin, Screen::Internet),
            (MenuButton::OpenInvitations, Screen::Invitations),
            (MenuButton::OpenHost, Screen::Host),
            (MenuButton::OpenJoin, Screen::Join),
        ] {
            click(&mut app, button, true);
            assert_eq!(app.world().resource::<MenuState>().screen, screen);
            click(&mut app, MenuButton::Back, true);
            assert_eq!(app.world().resource::<MenuState>().screen, Screen::Network);
        }
        click(&mut app, MenuButton::Back, true);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
    }

    #[test]
    fn custom_game_returns_on_escape_edge_and_discards_unstarted_edits() {
        let mut app = shell();
        click(&mut app, MenuButton::OpenCustom, false);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
        fire(&mut app, &[MenuItem::RandomMap]);
        app.world_mut().resource_mut::<LobbyState>().slots[0].color = 4;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Custom);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ShiftLeft);
        app.update();
        app.update();
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Main);
        click(&mut app, MenuButton::OpenCustom, true);
        assert_eq!(app.world().resource::<MenuState>().screen, Screen::Custom);
        assert_eq!(app.world().resource::<LobbyState>().slots[0].color, 0);
    }
}
