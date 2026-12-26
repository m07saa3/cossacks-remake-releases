//! Действие 103 статистики. Ввод в eventloadgame.inc:41–121,
//! подтверждение повтора в eventloadgame.inc:122–138.
//! Форма и адрес ответа живут не дольше одного матча.
pub(crate) mod storage;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod view;

use crate::{game::NetRes, modal, simthread::ReplayResult, stats_flow::StatsFlow};
use bevy::{
    input::{
        keyboard::{Key, KeyboardInput},
        mouse::MouseWheel,
    },
    prelude::*,
    tasks::{block_on, poll_once, IoTaskPool, Task},
};
use std::sync::{mpsc, Mutex};

// Локальный расчёт 286 / 26. В showloadgame.inc:76–81 число строк динамическое.
pub(crate) const ROWS: usize = 11;

#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Save,
    Load,
    Close,
    Select(usize),
    Scroll(isize),
}

enum Pending {
    Download(Mutex<mpsc::Receiver<ReplayResult>>),
    Write(Task<Result<(), String>>),
}

#[derive(Resource, Default)]
pub(crate) struct Form {
    pub(crate) load: Option<Load>,
    pub(crate) name: String,
    pending: Option<Pending>,
    listing: Option<Task<std::io::Result<Vec<storage::Entry>>>>,
    pub(crate) entries: Vec<storage::Entry>,
    pub(crate) offset: usize,
    pub(crate) error: bool,
    pub(crate) scale: f32,
}

#[derive(Default)]
pub(crate) struct Load {
    pub selected: Option<usize>,
    pub busy: bool,
    pub game: bool,
}

impl Form {
    pub(crate) fn loads_game(&self) -> bool {
        self.load.as_ref().is_some_and(|l| l.game)
    }
    fn buttons_enabled(&self) -> [bool; 2] {
        if let Some(load) = &self.load {
            return [load.selected.is_some() && !load.busy, true];
        }
        [
            self.pending.is_none(),
            !matches!(self.pending, Some(Pending::Write(_))),
        ]
    }

    fn refresh(&mut self) {
        self.listing =
            Some(IoTaskPool::get().spawn(async { storage::list(&storage::directory()) }));
    }

    fn edit(&mut self, key: &KeyboardInput) -> Option<Action> {
        if !key.state.is_pressed() {
            return None;
        }
        match &key.logical_key {
            Key::Escape if !key.repeat => return Some(Action::Close),
            Key::Enter if !key.repeat => return Some(Action::Save),
            _ if self.pending.is_some() => {}
            Key::Backspace => {
                self.name.pop();
            }
            _ => {
                if let Some(text) = &key.text {
                    self.name.extend(
                        text.chars()
                            .filter(|c| !c.is_control())
                            .take(255 - self.name.chars().count()), // showloadgame.inc:266
                    );
                }
            }
        }
        None
    }

    fn start(&mut self, net: Option<&NetRes>) -> Result<(), String> {
        let file = storage::filename(&self.name)?;
        if self
            .entries
            .iter()
            .any(|entry| format!("{}.replay", entry.stem) == file)
        {
            return Err(storage::CONFLICT.into());
        }
        let net = net
            .filter(|net| !net.state().is_terminal())
            .ok_or("Нет связи с хостом")?;
        self.pending = Some(Pending::Download(Mutex::new(net.request_replay())));
        Ok(())
    }

    fn poll(&mut self, status: &mut String, disconnected: bool) -> bool {
        if let Some(entries) = self
            .listing
            .as_mut()
            .and_then(|task| block_on(poll_once(task)))
        {
            self.listing = None;
            match entries {
                Ok(entries) => self.entries = entries,
                Err(e) => {
                    self.error = true;
                    *status = format!("Ошибка чтения списка: {e}");
                }
            }
            return true;
        }
        let result = match &mut self.pending {
            None => return false,
            Some(Pending::Download(rx)) => match rx.get_mut().unwrap().try_recv() {
                Ok(Ok(bytes)) => {
                    let name = self.name.clone();
                    self.pending = Some(Pending::Write(IoTaskPool::get().spawn(async move {
                        storage::save(&storage::directory(), &name, &bytes)
                    })));
                    *status = "Проверка и запись файла…".into();
                    return true;
                }
                Ok(Err(e)) => Err(e),
                Err(mpsc::TryRecvError::Empty) if !disconnected => return false,
                Err(_) => Err("Связь с хостом прервана".into()),
            },
            Some(Pending::Write(task)) => {
                let Some(result) = block_on(poll_once(task)) else {
                    return false;
                };
                result
            }
        };
        self.pending = None;
        self.error = result.is_err();
        *status = match result {
            Ok(()) => {
                self.offset = 0;
                self.refresh();
                "Повтор сохранён".into()
            }
            Err(e) => e,
        };
        true
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update(
    mut commands: Commands,
    mut flow: ResMut<StatsFlow>,
    mut form: ResMut<Form>,
    net: Option<Res<NetRes>>,
    mut keys: MessageReader<KeyboardInput>,
    mut wheel: MessageReader<MouseWheel>,
    mut clicks: modal::Clicks,
    buttons: Query<(Entity, &Interaction, &Action)>,
    roots: Query<(Entity, &view::Screen)>,
    mut view: view::View,
) {
    let open = flow.open && flow.save_open && !net.as_ref().is_some_and(|n| n.is_replay());
    if !open || roots.is_empty() {
        keys.clear();
        wheel.clear();
        if !open {
            for (root, _) in &roots {
                commands.entity(root).despawn();
                *form = Form::default();
            }
            return;
        }
        form.refresh();
    }
    let scale = view.scale();
    let enabled = form.buttons_enabled();
    let mut redraw = form.scale != scale || roots.is_empty();
    clicks.begin();
    let mut action = buttons
        .iter()
        .find_map(|(e, &it, &a)| clicks.released_on(e, it).then_some(a));
    let mut scroll: isize = wheel.read().map(|e| -e.y.signum() as isize).sum();
    for key in keys.read() {
        if action.is_none() && key.state.is_pressed() {
            action = form.edit(key);
            if form.pending.is_none() && action.is_none() {
                flow.save_status.clear();
                form.error = false;
                redraw = true;
            }
        }
    }
    match action {
        Some(Action::Close) if !matches!(form.pending, Some(Pending::Write(_))) => {
            for (root, _) in &roots {
                commands.entity(root).despawn();
            }
            *form = Form::default();
            flow.save_open = false;
            return;
        }
        Some(Action::Save) if form.pending.is_none() => {
            let result = form.start(net.as_deref());
            form.error = result.is_err();
            flow.save_status = result.err().unwrap_or_else(|| "Получение повтора…".into());
            redraw = true;
        }
        Some(Action::Select(index)) if form.pending.is_none() => {
            form.name = form.entries[index].stem.clone();
            form.error = false;
            flow.save_status.clear();
            redraw = true;
        }
        Some(Action::Scroll(step)) => scroll += step,
        _ => {}
    }
    if scroll != 0 {
        form.offset = form
            .offset
            .saturating_add_signed(scroll)
            .min(form.entries.len().saturating_sub(ROWS));
        redraw = true;
    }
    if form.pending.is_some() || form.listing.is_some() {
        redraw |= form.poll(
            &mut flow.save_status,
            net.is_none_or(|net| net.state().is_terminal()),
        );
    }
    if redraw {
        // Clicks сопоставляет нажатие и отпускание по Entity. При обновлении
        // списка сохраняем кнопки, пока не меняется их доступность.
        let content = match roots.single() {
            Ok((_, screen)) if form.scale == scale && enabled == form.buttons_enabled() => {
                commands.entity(screen.0).despawn_children();
                screen.0
            }
            _ => {
                for (root, _) in &roots {
                    commands.entity(root).despawn();
                }
                form.scale = scale;
                view.draw(&mut commands, &form)
            }
        };
        view.populate(&mut commands, content, &form, &flow.save_status);
    }
}
