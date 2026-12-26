//! Общий список ShowLoadGame для продолжения Solo и просмотра журнала хоста.
use crate::{
    game::NetRes,
    menu::{MenuState, Screen},
    save_replay::{storage, view, Action, Form, Load, ROWS},
    settings::{GameOptions, GAME_SPEED_COUNT, GAME_SPEED_FACTORS},
    AppState, GameEnt,
};
use bevy::{
    ecs::system::SystemParam,
    input::mouse::MouseWheel,
    prelude::*,
    tasks::{block_on, poll_once, IoTaskPool, Task},
};
use std::path::Path;

/// В переход попадает уже проверенная запись. Ошибки создания мира
/// показываем в списке, пока ещё можно выбрать другую строку.
#[derive(Resource)]
pub(crate) struct PendingReplay(pub NetRes);

#[derive(Resource, Default)]
pub(crate) struct Watching {
    pub(crate) manual: bool,
    speed: u8,
}

pub(crate) fn playing(watching: Option<Res<Watching>>) -> bool {
    watching.is_none()
}

#[derive(SystemParam)]
pub(crate) struct Session<'w> {
    host: Option<Res<'w, crate::hostctl::HostGuard>>,
    link: Option<Res<'w, crate::lobby::RoomLink>>,
    lobby: Res<'w, crate::lobby::LobbyState>,
    pending: Option<Res<'w, crate::menu::PendingSession>>,
    net: Option<Res<'w, NetRes>>,
}

impl Session<'_> {
    fn busy(&self) -> bool {
        self.host.is_some()
            || self.link.is_some()
            || self.lobby.online
            || self.pending.is_some()
            || self.net.is_some()
    }
}

type Listing = (Vec<storage::Entry>, Option<String>);

fn saved_games() -> Listing {
    let saves =
        server::saves::SaveDir::new(crate::settings::settings_path().with_file_name("saves"));
    match saves.list() {
        Ok(rows) => (
            rows.into_iter()
                .map(|row| storage::Entry {
                    path: saves
                        .root()
                        .join(format!("{}.{}", row.name, server::saves::SAVE_EXT)),
                    stem: row.name,
                    modified: row.modified,
                })
                .collect(),
            None,
        ),
        Err(e) => (
            vec![],
            Some(format!("Не удалось прочитать сохранения: {e}")),
        ),
    }
}

enum Loaded {
    Replay(Box<sim::Replay>),
    Game(Box<server::SoloResume>),
}

fn read_game(path: &Path, autosave: bool) -> anyhow::Result<Loaded> {
    let dir = path.parent().unwrap();
    let saves = server::saves::SaveDir::new(dir);
    let name = path.file_name().and_then(|s| s.to_str()).unwrap();
    anyhow::ensure!(
        saves.path(name)? == path && path.symlink_metadata()?.is_file(),
        "Выберите обычный файл сохранения"
    );
    Ok(Loaded::Game(Box::new(saves.load_solo(name, 0, autosave)?)))
}

fn list(profile: &Path, matches: &Path) -> Listing {
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    for (dir, label) in [(profile, "Профиль"), (matches, "Автозаписи")] {
        match storage::list(dir) {
            Ok(files) => entries.extend(files),
            Err(e) => errors.push(format!("{label}: {e}")),
        }
    }
    entries.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
    entries.dedup_by(|a, b| a.path == b.path);
    (entries, (!errors.is_empty()).then(|| errors.join("\n")))
}

pub(crate) struct Browser {
    form: Form,
    status: String,
    listing: Option<Task<Listing>>,
    reading: Option<Task<Result<Loaded, String>>>,
}

impl Browser {
    fn new(game: bool) -> Self {
        let mut form = Form::default();
        form.load = Some(Load {
            busy: true,
            selected: None,
            game,
        });
        Self {
            form,
            status: String::new(),
            listing: Some(IoTaskPool::get().spawn(async move {
                if game {
                    return saved_games();
                }
                let file = server::record_path(&default());
                list(&storage::directory(), file.parent().unwrap())
            })),
            reading: None,
        }
    }

    fn status(&mut self, message: String, error: bool) {
        self.status = message;
        self.form.error = error;
    }

    fn poll(&mut self) -> Option<Result<Loaded, String>> {
        if let Some((entries, error)) = self.listing.as_mut().and_then(|t| block_on(poll_once(t))) {
            self.listing = None;
            self.form.entries = entries;
            self.form.load.as_mut().unwrap().busy = false;
            if let Some(message) = error {
                self.status(message, true);
            }
        }
        let result = block_on(poll_once(self.reading.as_mut()?))?;
        self.reading = None;
        self.form.load.as_mut().unwrap().busy = false;
        Some(result)
    }

    fn select(&mut self, i: usize) {
        self.form.name = self.form.entries[i].stem.clone();
        self.form.load.as_mut().unwrap().selected = Some(i);
        self.status(String::new(), false);
    }

    fn read(&mut self, autosave: bool) {
        let load = self.form.load.as_mut().unwrap();
        let Some(i) = load.selected else { return };
        let path = self.form.entries[i].path.clone();
        let game = load.game;
        load.busy = true;
        self.status("Проверка записи…".into(), false);
        self.reading = Some(IoTaskPool::get().spawn(async move {
            storage::check_directory(path.parent().unwrap())
                .map_err(|e| format!("Папка недоступна: {e}"))?;
            if game {
                read_game(&path, autosave).map_err(|e| format!("Не удалось загрузить игру: {e:#}"))
            } else {
                NetRes::open_replay(&path).map(|r| Loaded::Replay(Box::new(r)))
            }
        }));
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn input(
    mut commands: Commands,
    mut menu: ResMut<MenuState>,
    mut next: ResMut<NextState<AppState>>,
    session: Session,
    settings: Res<crate::settings::SettingsStore>,
    mut browser: Local<Option<Browser>>,
    mut clicks: crate::modal::Clicks,
    keys: Res<ButtonInput<KeyCode>>,
    mut wheel: MessageReader<MouseWheel>,
    buttons: Query<(Entity, &Interaction, &Action)>,
    roots: Query<Entity, With<view::Screen>>,
    mut view: view::View,
) {
    if !menu.showing(Screen::Replay) && !menu.showing(Screen::LoadGame) {
        *browser = None;
        wheel.clear();
        return;
    }
    let game = menu.screen == Screen::LoadGame;
    if browser
        .as_ref()
        .is_some_and(|b| b.form.loads_game() != game)
    {
        *browser = None;
    }
    let b = browser.get_or_insert_with(|| Browser::new(game));
    let scale = view.scale();
    let was_busy = b.listing.is_some() || b.reading.is_some();
    let [enter, escape] = clicks.released_keys(&keys);
    clicks.begin();
    let action = buttons
        .iter()
        .find_map(|(e, &it, &a)| clicks.released_on(e, it).then_some(a));
    if escape || action == Some(Action::Close) {
        // До Listening восстановление выполняется в потоке хоста.
        // Drop выставляет stop, проверяемый на каждом тике истории.
        if game && menu.starting {
            commands.remove_resource::<crate::hostctl::HostGuard>();
            menu.starting = false;
        }
        *browser = None;
        menu.screen = Screen::Main;
        return;
    }
    if menu.starting {
        wheel.clear();
        return;
    }
    let failed_start = menu.error.take();
    let mut redraw = roots.is_empty() || b.form.scale != scale || failed_start.is_some();
    if let Some(message) = failed_start {
        b.form.load.as_mut().unwrap().busy = false;
        b.status(message, true);
    }
    if let Some(result) = b.poll() {
        if session.busy() {
            b.status("Завершите текущую игру перед загрузкой".into(), true);
        } else {
            match result {
                Ok(Loaded::Game(resume)) => {
                    let mut colors = client::logic::playercolor::default_colors();
                    for slot in &resume.args().lobby.slots {
                        if let Some(color) = colors.get_mut(slot.owner as usize) {
                            *color = slot.color;
                        }
                    }
                    menu.pending_colors = colors;
                    menu.pending_name = "player".into();
                    menu.pending_editor = false;
                    menu.starting = true;
                    b.form.load.as_mut().unwrap().busy = true;
                    b.status("Восстановление партии…".into(), false);
                    commands.insert_resource(crate::hostctl::HostGuard(
                        crate::hostctl::HostHandle::resume(*resume),
                    ));
                }
                Ok(Loaded::Replay(replay)) => match NetRes::from_replay(*replay) {
                    Ok(net) => {
                        commands.insert_resource(PendingReplay(net));
                        next.set(AppState::Game);
                        *browser = None;
                        return;
                    }
                    Err(message) => b.status(message, true),
                },
                Err(message) => b.status(message, true),
            }
        }
    }
    redraw |= was_busy && b.listing.is_none() && b.reading.is_none();
    let mut scroll: isize = wheel.read().map(|e| -e.y.signum() as isize).sum();
    if !was_busy && !menu.starting {
        match action.or(enter.then_some(Action::Load)) {
            Some(Action::Select(i)) => {
                b.select(i);
                redraw = true;
            }
            Some(Action::Load) => {
                b.read(settings.game.autosave);
                redraw = true;
            }
            Some(Action::Scroll(n)) => scroll += n,
            _ => {}
        }
        if scroll != 0 {
            b.form.offset = b
                .form
                .offset
                .saturating_add_signed(scroll)
                .min(b.form.entries.len().saturating_sub(ROWS));
            redraw = true;
        }
    }
    if redraw {
        for root in &roots {
            commands.entity(root).despawn();
        }
        b.form.scale = scale;
        let content = view.draw(&mut commands, &b.form);
        view.populate(&mut commands, content, &b.form, &b.status);
    }
}

// registershortcuts.inc:156–170, onshortcut.inc:1140–1173.
fn side_key(keys: &ButtonInput<KeyCode>) -> Option<u8> {
    use KeyCode::*;
    if keys.any_pressed([ControlLeft, ControlRight]) {
        return None;
    }
    let digit = if keys.any_pressed([AltLeft, AltRight]) {
        &[
            Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8,
        ][..]
    } else if !keys.any_pressed([ShiftLeft, ShiftRight]) {
        &[
            Numpad1,
            Numpad2,
            Numpad3,
            Numpad4,
            Numpad5,
            Numpad6,
            Numpad7,
            Numpad8,
            Numpad9,
            Numpad0,
            NumpadMultiply,
        ][..]
    } else {
        return None;
    };
    digit
        .iter()
        .position(|&k| keys.just_pressed(k))
        .map(|i| i as u8)
}

impl Watching {
    fn speed_keys(&mut self, keys: &ButtonInput<KeyCode>) {
        use KeyCode::*;
        if keys.any_pressed([
            ControlLeft,
            ControlRight,
            ShiftLeft,
            ShiftRight,
            AltLeft,
            AltRight,
        ]) {
            return;
        }
        // onshortcut.inc:1040–1075. Ниже первого темпа — ручная пауза.
        if keys.any_just_pressed([Minus, NumpadSubtract]) {
            if self.speed == 0 {
                self.manual = true;
            } else {
                self.speed -= 1;
            }
        } else if keys.any_just_pressed([Equal, NumpadAdd]) {
            if self.speed == 0 && self.manual {
                self.manual = false;
            } else {
                self.speed = (self.speed + 1).min(GAME_SPEED_COUNT - 1);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn control(
    mut watching: ResMut<Watching>,
    mut net: ResMut<NetRes>,
    keys: Res<ButtonInput<KeyCode>>,
    options: Option<Res<GameOptions>>,
    pause: Res<crate::pause::PauseRes>,
    stats: Res<crate::stats_flow::StatsFlow>,
    hover: Res<crate::resbar::UiHover>,
    mut selection: ResMut<crate::input::SelRes>,
    mut minimap: ResMut<crate::minimap::MinimapRes>,
) {
    if watching.is_added() || options.as_ref().is_some_and(|o| o.is_changed()) {
        watching.speed = options
            .as_ref()
            .map_or(crate::settings::DEFAULT_GAME_SPEED, |o| o.speed)
            .min(GAME_SPEED_COUNT - 1);
    }
    if !hover.modal && !pause.open && !stats.open {
        watching.speed_keys(&keys);
        // control.script:712–720 передаёт индекс и для пустого слота.
        // Это обычная сторона со своим туманом, без прав наблюдателя.
        if let Some(side) = side_key(&keys) {
            net.set_playback_side(side);
            *selection = default();
            minimap.switch_player();
        }
    }
    net.set_playback_speed(GAME_SPEED_FACTORS[watching.speed as usize]);
    net.set_playback_paused(watching.manual || pause.open || stats.open);
}

#[derive(Component)]
pub(crate) struct Notice;

fn message(p: &crate::simthread::Playback, side: u8) -> String {
    if let Some(error) = &p.error {
        return format!(
            "Повтор остановлен · тик {}\n{error}   ·   F10 — меню",
            p.tick
        );
    }
    if let Some(hash) = p.actual_hash {
        return format!(
            "Повтор завершён · тик {} · хеш совпал ({hash:016x})   ·   F10 — меню",
            p.tick
        );
    }
    let state = if p.paused {
        "Пауза"
    } else {
        "Повтор"
    };
    format!(
        "{state}   ·   Игрок {}   ·   Тик {} / {}   ·   ×{:.1}   ·   Pause   − / +   Alt+1…8   F10",
        side + 1,
        p.tick,
        p.ticks,
        p.speed as f32 / 10.
    )
}

/// Итог не перекрывает игру. Последний мир остаётся доступен для осмотра.
pub(crate) fn finish(
    mut commands: Commands,
    watching: Res<Watching>,
    net: Res<NetRes>,
    pause: Res<crate::pause::PauseRes>,
    stats: Res<crate::stats_flow::StatsFlow>,
    font: Option<Res<crate::ui::UiFont>>,
    mut notice: Query<(&mut Text, &mut TextColor, &mut Visibility), With<Notice>>,
) {
    let Some(p) = net.playback() else { return };
    let modal = pause.open || stats.open;
    if p.paused != (watching.manual || modal) {
        net.set_playback_paused(watching.manual || modal);
    }
    let text = message(&p, net.side().unwrap_or(0));
    let color = TextColor(if p.error.is_some() {
        crate::ui::TEXT_ERROR
    } else {
        crate::ui::TEXT_MAIN
    });
    let visibility = if modal {
        Visibility::Hidden
    } else {
        Visibility::Visible
    };
    if let Ok((mut t, mut c, mut v)) = notice.single_mut() {
        if t.0 != text {
            t.0 = text;
        }
        c.set_if_neq(color);
        v.set_if_neq(visibility);
    } else if let Some(font) = font {
        commands.spawn((
            GameEnt,
            Notice,
            Text::new(text),
            crate::ui::font(&font, 16.),
            TextLayout::justify(Justify::Center),
            color,
            visibility,
            BackgroundColor(Color::BLACK.with_alpha(0.7)),
            Node {
                position_type: PositionType::Absolute,
                top: px(68.),
                left: percent(24),
                width: percent(52),
                padding: UiRect::all(px(5.)),
                ..default()
            },
        ));
    }
}

#[cfg(test)]
pub(crate) mod cycle;
#[cfg(test)]
mod tests;
