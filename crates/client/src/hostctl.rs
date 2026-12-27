//! Хост-поток host & play: `server::run_host` в фоне этого же процесса.
//! Запуск → события Listening/Finished через канал; остановка — стоп-флаг
//! + join. При передаче матча сервер ждёт подтверждения до восьми секунд.

use bevy::prelude::*;
use bevy::window::WindowCloseRequested;
use server::{HostArgs, HostStatus};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// События хост-потока для UI.
pub enum HostEvent {
    /// Порт открыт, можно self-connect'иться.
    Listening(SocketAddr),
    /// Цикл завершился: Ok — штатно (стоп-флаг/лимит), Err — ошибка
    /// (обычно занятый UDP-порт).
    Finished(Result<(), String>),
}

/// Возможность остановить часы определяется при старте партии. Вход и
/// выход гостей её не меняет. Привязка UDP-сокета задаётся независимо.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostMode {
    Solo,
    Multiplayer,
}

impl HostMode {
    pub fn from_menu(args: &HostArgs) -> Self {
        match args.scenario {
            server::Scenario::Sandbox => Self::Solo,
            server::Scenario::Match
                if !args
                    .lobby
                    .slots
                    .iter()
                    .any(|s| s.owner != 0 && s.bot.is_none()) =>
            {
                Self::Solo
            }
            _ => Self::Multiplayer,
        }
    }
}

pub struct HostHandle {
    stop: Arc<AtomicBool>,
    guests: Arc<AtomicBool>,
    mode: HostMode,
    restart: Option<HostArgs>,
    // Живёт ровно один матч, как и сам HostHandle. Для LAN всегда false.
    manual_pause: bool,
    speed: Arc<AtomicU8>,
    /// Пауза оффлайнового итога: расписание тиков стоит, пока взведена
    /// (`SetProgressingPauseMode`, doprogress.inc:555-556).
    pause: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Mutex ради Sync: ресурсы Bevy обязаны быть Send + Sync, а
    /// `mpsc::Receiver` сам по себе только Send.
    rx: Mutex<Receiver<HostEvent>>,
    pub local_host: Option<net::udp::LocalHostLink>,
}

fn report_status(
    tx: std::sync::mpsc::Sender<HostEvent>,
    guests: Arc<AtomicBool>,
) -> impl FnMut(HostStatus) {
    move |status| match status {
        HostStatus::Listening { addr } => {
            let _ = tx.send(HostEvent::Listening(addr));
        }
        HostStatus::Guests(present) => guests.store(present, Ordering::Relaxed),
        HostStatus::Summary { .. } => {}
    }
}

impl HostHandle {
    pub fn mode(&self) -> HostMode {
        self.mode
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// showendgamestatistics.inc:615-617. Только одиночная партия, без редактора.
    pub fn restart_args(&self) -> Option<&HostArgs> {
        self.restart.as_ref()
    }

    /// Поток с циклом хоста; события забирать [`Self::try_event`].
    pub fn spawn(args: HostArgs, mode: HostMode) -> Self {
        Self::spawn_with_room(args, mode, None)
    }

    pub fn spawn_with_room(
        args: HostArgs,
        mode: HostMode,
        room: Option<(server::room::RoomStart, crate::GameDirRes)>,
    ) -> Self {
        Self::start(args, mode, room, None)
    }

    pub fn resume(resume: server::SoloResume) -> Self {
        Self::start(resume.args().clone(), HostMode::Solo, None, Some(resume))
    }

    pub fn spawn_migrated(port: u16, recovery: net::MigrationRecovery) -> Result<Self, String> {
        Self::spawn_migrated_thread(move |stop, pause, link, tx, guests| {
            server::run_migrated_host(
                HostArgs {
                    port,
                    lan: true,
                    ..HostArgs::default()
                },
                recovery,
                stop,
                pause,
                link,
                report_status(tx, guests),
            )
        })
    }

    pub(crate) fn spawn_migrated_thread(
        run: impl FnOnce(
                Arc<AtomicBool>,
                Arc<AtomicBool>,
                net::udp::LocalHostLink,
                std::sync::mpsc::Sender<HostEvent>,
                Arc<AtomicBool>,
            ) -> anyhow::Result<()>
            + Send
            + 'static,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let local_host = net::udp::LocalHostLink::default();
        let server_link = local_host.clone();
        let stop_thread = stop.clone();
        let pause_thread = pause.clone();
        let guests = Arc::new(AtomicBool::new(false));
        let remote = guests.clone();
        let thread = std::thread::Builder::new()
            .name("migrated-host".into())
            .spawn(move || {
                let result = crate::replay_writer::run_host(|| {
                    run(stop_thread, pause_thread, server_link, tx.clone(), remote)
                });
                let _ = tx.send(HostEvent::Finished(result.map_err(|e| format!("{e:#}"))));
            })
            .map_err(|e| format!("Не удалось запустить поток хоста: {e}"))?;
        Ok(Self {
            stop,
            guests,
            mode: HostMode::Multiplayer,
            restart: None,
            manual_pause: false,
            speed: Arc::new(AtomicU8::new(0)),
            pause,
            thread: Some(thread),
            rx: Mutex::new(rx),
            local_host: Some(local_host),
        })
    }

    fn start(
        args: HostArgs,
        mode: HostMode,
        room: Option<(server::room::RoomStart, crate::GameDirRes)>,
        resume: Option<server::SoloResume>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let restart = (mode == HostMode::Solo && args.scenario == server::Scenario::Match)
            .then(|| args.clone());
        let speed = Arc::new(AtomicU8::new(args.game_speed.min(2)));
        let speed_thread = speed.clone();
        let adjustable = restart.is_some();
        let local_host =
            (args.lan || crate::replay_writer::active()).then(net::udp::LocalHostLink::default);
        let server_link = local_host.clone();
        let stop_thread = stop.clone();
        let pause_thread = pause.clone();
        let guests = Arc::new(AtomicBool::new(false));
        let remote = guests.clone();
        let thread = std::thread::Builder::new()
            .name("net-host".into())
            .spawn(move || {
                let notify = report_status(tx.clone(), remote);
                let res = crate::replay_writer::run_host(|| {
                    if adjustable {
                        server::run_solo_host(
                            args,
                            resume,
                            stop_thread,
                            pause_thread,
                            speed_thread,
                            server_link,
                            notify,
                        )
                    } else if let Some((room, game_dir)) = room {
                        crate::lobby::prepare_match(&game_dir);
                        server::run_room_host(
                            args,
                            stop_thread,
                            pause_thread,
                            server_link.expect("LAN room"),
                            room,
                            notify,
                        )
                    } else {
                        server::run_host_with_local(
                            args,
                            stop_thread,
                            pause_thread,
                            server_link,
                            notify,
                        )
                    }
                });
                let _ = tx.send(HostEvent::Finished(res.map_err(|e| format!("{e:#}"))));
            })
            .expect("поток хоста не запустился");
        HostHandle {
            stop,
            guests,
            mode,
            restart,
            manual_pause: false,
            speed,
            pause,
            thread: Some(thread),
            rx: Mutex::new(rx),
            local_host,
        }
    }

    pub fn solo_tick_rate(&self) -> Option<u32> {
        self.restart.as_ref()?;
        Some(
            sim::TICK_RATE
                * server::GAME_SPEED_FACTORS[usize::from(self.speed.load(Ordering::Relaxed))]
                / 10,
        )
    }

    pub fn change_speed(&mut self, increase: bool) {
        if self.restart.is_none() {
            return;
        }
        let speed = self.speed.load(Ordering::Relaxed);
        if speed == 0 && (!increase || self.manual_pause) {
            self.manual_pause = !increase;
        } else {
            let next = if increase {
                (speed + 1).min(2)
            } else {
                speed.saturating_sub(1)
            };
            self.speed.store(next, Ordering::Relaxed);
        }
    }

    pub fn manual_paused(&self) -> bool {
        self.manual_pause
    }

    pub fn toggle_manual_pause(&mut self) {
        if self.mode == HostMode::Solo {
            self.manual_pause = !self.manual_pause;
        }
    }

    /// Тот же флаг паузы, который читает расписание хоста.
    pub fn is_paused(&self) -> bool {
        self.pause.load(Ordering::Relaxed)
    }

    /// Часы расписания стоят, сеть и приём команд
    /// живут. Снятие возвращает прежний темп без догона.
    pub fn set_paused(&self, on: bool) {
        self.pause
            .store(self.mode == HostMode::Solo && on, Ordering::Relaxed);
    }

    /// Очередное событие потока, если есть.
    pub fn try_event(&self) -> Option<HostEvent> {
        use std::sync::mpsc::TryRecvError;
        match self.rx.lock().ok()?.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(HostEvent::Finished(Err(
                "Поток хоста прерван до открытия порта".into(),
            ))),
        }
    }

    /// Взвести стоп-флаг и дождаться конца цикла (вежливый disconnect
    /// клиентам или передачу преемнику и постановку повтора в очередь делает сам цикл).
    pub fn stop(&mut self) -> Result<(), String> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.join()
                .map_err(|_| "Поток хоста аварийно завершился".to_string())?;
        }
        // Finished подтверждает, что хост передал последнюю запись.
        // Публикация и её ошибки живут дольше матча.
        self.rx
            .get_mut()
            .map_err(|_| "Недоступен ответ хоста".to_string())?
            .try_iter()
            .find_map(|event| match event {
                HostEvent::Finished(result) => Some(result),
                HostEvent::Listening(_) => None,
            })
            .unwrap_or_else(|| Err("Хост не подтвердил запись повтора".into()))
    }

    /// Дождаться Listening (CLI `--host` блокируется до готовности порта).
    /// Первое же событие терминально: либо порт открыт, либо цикл умер.
    pub fn wait_listening(&self, timeout: Duration) -> anyhow::Result<SocketAddr> {
        let deadline = Instant::now() + timeout;
        let rx = self.rx.lock().expect("rx хост-потока отравлен");
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(HostEvent::Listening(addr)) => Ok(addr),
            Ok(HostEvent::Finished(Err(e))) => anyhow::bail!("хост не запустился: {e}"),
            Ok(HostEvent::Finished(Ok(()))) => {
                anyhow::bail!("хост завершился, не открыв порт")
            }
            Err(RecvTimeoutError::Timeout) => {
                anyhow::bail!("хост не открыл порт за {timeout:?}")
            }
            Err(RecvTimeoutError::Disconnected) => {
                anyhow::bail!("поток хоста умер, не открыв порт")
            }
        }
    }
}

impl Drop for HostHandle {
    /// Гарантия остановки: закрытие окна/выход из процесса не оставляет
    /// осиротевший цикл. При закрытии окна действует тот же протокол выхода.
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.stop();
        }
    }
}

/// Хост-поток текущего host & play матча (есть только у хостящего игрока).
#[derive(Resource)]
pub struct HostGuard(pub HostHandle);

/// Пока сервер передаёт повтор и закрывает соединения, HostGuard остаётся
/// владельцем потока и порта. Переход выполняется только после Finished.
#[derive(Resource)]
pub struct PendingStop {
    quit: bool,
    error: Option<String>,
}

#[derive(Component)]
pub(crate) struct StopNotice;

pub fn request_stop(commands: &mut Commands, host: &HostGuard, quit: bool) {
    host.0.stop.store(true, Ordering::Relaxed);
    commands.insert_resource(PendingStop { quit, error: None });
}

pub fn close_window(
    mut commands: Commands,
    mut requests: MessageReader<WindowCloseRequested>,
    host: Option<Res<HostGuard>>,
    mut pending: Option<ResMut<PendingStop>>,
) {
    for event in requests.read() {
        if let Some(stop) = pending.as_mut() {
            if stop.error.is_none() {
                stop.quit = true;
            }
        } else if let Some(host) = &host {
            request_stop(&mut commands, host, true);
        } else {
            commands.entity(event.window).despawn();
        }
    }
}

#[allow(clippy::too_many_arguments)] // Независимые параметры системы Bevy.
pub fn poll_stop(
    mut commands: Commands,
    mut pending: ResMut<PendingStop>,
    mut host: Option<ResMut<HostGuard>>,
    mut notice: Query<(Entity, &mut Text), With<StopNotice>>,
    font: Res<crate::ui::UiFont>,
    keys: Res<ButtonInput<KeyCode>>,
    mut next: ResMut<NextState<crate::AppState>>,
    mut exit: MessageWriter<AppExit>,
) {
    if pending.error.is_none()
        && host
            .as_ref()
            .is_none_or(|h| h.0.thread.as_ref().is_none_or(|t| t.is_finished()))
    {
        let result = if pending.quit {
            let result = host.as_mut().map_or(Ok(()), |h| h.0.stop());
            commands.remove_resource::<HostGuard>();
            result
        } else {
            crate::pause::finish_host(&mut commands, host.as_deref_mut())
        };
        pending.error = result.err();
        if pending.error.is_none() {
            finish_stop(&mut commands, pending.quit, &mut next, &mut exit, &notice);
            return;
        }
    }
    let message = if let Some(err) = &pending.error {
        if keys.just_pressed(KeyCode::Enter) && !notice.is_empty() {
            finish_stop(&mut commands, pending.quit, &mut next, &mut exit, &notice);
            return;
        }
        let action = if pending.quit {
            "выход"
        } else {
            "в меню"
        };
        format!("Ошибка завершения матча. {err}\nEnter — {action}")
    } else if host
        .as_ref()
        .is_some_and(|h| h.0.guests.load(Ordering::Relaxed))
    {
        "Завершение матча. Сохранение повтора и передача гостям…".to_owned()
    } else {
        "Завершение матча. Сохранение повтора…".to_owned()
    };
    if let Ok((_, mut text)) = notice.single_mut() {
        if text.0 != message {
            text.0 = message;
        }
    } else {
        commands.spawn((
            StopNotice,
            Text::new(message),
            TextLayout::justify(Justify::Center),
            crate::ui::font(&font, 24.0),
            TextColor(crate::ui::TEXT_MAIN),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.85)),
            GlobalZIndex(i32::MAX),
            bevy::ui::FocusPolicy::Block,
        ));
    }
}

fn finish_stop(
    commands: &mut Commands,
    quit: bool,
    next: &mut NextState<crate::AppState>,
    exit: &mut MessageWriter<AppExit>,
    notice: &Query<(Entity, &mut Text), With<StopNotice>>,
) {
    if let Ok((entity, _)) = notice.single() {
        commands.entity(entity).despawn();
    }
    commands.remove_resource::<PendingStop>();
    if quit {
        exit.write(AppExit::Success);
    } else {
        next.set(crate::AppState::Menu);
    }
}

#[cfg(test)]
pub(crate) mod tests;
