//! Симуляция клиента ВНЕ ПОТОКА КАДРА (кирпич N-P4).
//!
//! # Зачем
//!
//! Тик мира стоял прямо в цепочке кадра (`game::pump`). Замер боя 2×10 000
//! (`perf-plan.md` §10.5): `pump: шаг мира` — 10.0 мс на тик и 29 % кадра, а
//! вместе со снимками и сетью — 11.3 мс из 26.5. Кадру эта работа не нужна:
//! рендер идёт по снимкам интерполятора, а не по миру.
//!
//! # Что где
//!
//! В потоке симуляции живут транспорт, [`ClientSession`] (а значит и
//! `sim::World`), реконнект и исполнение тиков. Кадр отдаёт туда приказы и
//! бюджет тиков, а получает три вещи:
//!
//! * снимок КАЖДОГО исполненного тика ([`TickOut`]) — им кормится
//!   интерполятор, и по нему считаются звуки;
//! * события сессии и строки лога;
//! * КОПИЮ мира для UI — не чаще раза на кадр и без производных буферов
//!   ([`sim::World::view_clone`]).
//!
//! # Что НЕ переехало и почему
//!
//! [`Pacer`](client::logic::pacing::Pacer) остался в кадре: он же считает
//! фазу интерполяции `alpha`, а она обязана идти по часам КАДРА. Кадр
//! считает бюджет тиков и складывает его в счётчик, поток симуляции счётчик
//! вычерпывает — темп исполнения ровно тот же, что был, только исполняется
//! не в кадре.
//!
//! # Детерминизм
//!
//! Не затронут. Порядок тиков и их содержимое задаёт хост, клиент исполняет
//! ровно то, что пришло; поток лишь снимает эту работу с кадра. Локальные
//! приказы и раньше не исполнялись на месте — они уезжают хосту и
//! возвращаются в батче тика.

mod handoff;
mod playback;
pub use playback::{spawn_playback, Playback};
#[cfg(test)]
mod migration_tests;

use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::buildings::balloon;
use client::logic::{self, UnitView};
use net::udp::SERVER_PEER;
use net::{
    ClientEvent, ClientSession, ClientState, HostMsg, Transport, TransportEvent, UdpClientTransport,
};
use sim::Command;

/// Пауза между попытками реконнекта (netcode-сессия одноразовая).
const RECONNECT_EVERY: Duration = Duration::from_secs(2);
/// Шаг холостого хода потока. Тик — 50 мс, поэтому миллисекунда сна даёт
/// запас точности в полсотни раз и не жжёт ядро впустую.
const IDLE_STEP: Duration = Duration::from_millis(1);
const ORDER_REJECTED: &str = "Приказ отклонён: идёт передача матча";
const ORDERS_REJECTED: &str = "Приказы отклонены: идёт передача матча";

/// Снимок одного исполненного тика — всё, что кадру нужно от этого тика.
pub struct TickOut {
    pub launches: Vec<(balloon::Launch, bevy::prelude::Vec2)>,
    pub units: Vec<UnitView>,
    pub projs: Vec<logic::projectiles::ProjectileView>,
    pub impacts: Vec<logic::projectiles::ImpactView>,
    pub craters: Vec<crate::craters::Mark>,
    pub particles: Vec<crate::particles::Emission>,
    pub tick: u64,
}

/// Что поток симуляции отдаёт кадру.
pub enum SimOut {
    /// Исполнен тик.
    Tick(Box<TickOut>),
    /// Мир «телепортировался» (снапшот, догон) — интерполятору нужен resync.
    Resync(Box<TickOut>),
    /// Событие сессии для ленты.
    Event(ClientEvent),
    /// Строка лога от самого потока (реконнект, ошибки кодирования).
    Log(String),
}

/// Зеркало состояния сессии: кадр читает его вместо `ClientSession`.
#[derive(Clone)]
pub struct Mirror {
    pub migration: MigrationStatus,
    pub tick_rate: u32,
    pub state: ClientState,
    pub closed: bool,
    pub closing: bool,
    pub side: Option<u8>,
    pub lag: u64,
    pub rtt_ms: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MigrationStatus {
    #[default]
    Unavailable,
    Available,
    Internet {
        label: String,
        confirm: bool,
    },
    Failed {
        reason: String,
        retry: bool,
    },
    Starting,
    Hosted {
        ip: Option<Ipv4Addr>,
        port: u16,
    },
}

impl MigrationStatus {
    pub fn can_confirm(&self) -> bool {
        matches!(
            self,
            Self::Available
                | Self::Internet { confirm: true, .. }
                | Self::Failed { retry: true, .. }
        )
    }

    pub fn host_label(&self) -> Option<String> {
        match self {
            Self::Hosted { ip: Some(ip), port } => Some(format!("Новый хост: {ip}:{port}")),
            Self::Hosted { ip: None, port } => Some(format!(
                "Новый хост: порт {port}. Сообщите игроку LAN IPv4 этого ПК"
            )),
            _ => None,
        }
    }
}

/// UDP connect выбирает исходный адрес по таблице маршрутов ОС, без отправки пакетов.
fn route_ipv4(old_host: SocketAddr) -> Option<Ipv4Addr> {
    if !old_host.is_ipv4() || old_host.ip().is_unspecified() {
        return None;
    }
    let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    probe.connect(old_host).ok()?;
    match probe.local_addr().ok()? {
        SocketAddr::V4(addr) if !addr.ip().is_unspecified() => Some(*addr.ip()),
        _ => None,
    }
}

fn hosted_status(bound: SocketAddr, route: Option<Ipv4Addr>) -> MigrationStatus {
    let ip = match bound {
        SocketAddr::V4(addr) if addr.ip().is_unspecified() => {
            route.filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
        }
        SocketAddr::V4(addr) => Some(*addr.ip()),
        SocketAddr::V6(_) => None,
    };
    MigrationStatus::Hosted {
        ip,
        port: bound.port(),
    }
}

impl Default for Mirror {
    fn default() -> Self {
        Mirror {
            migration: MigrationStatus::Unavailable,
            tick_rate: sim::TICK_RATE,
            state: ClientState::Connecting,
            closed: false,
            closing: false,
            side: None,
            lag: 0,
            rtt_ms: 0.0,
        }
    }
}

impl Mirror {
    fn from_session(session: &ClientSession, rtt_ms: f64) -> Self {
        Self {
            migration: if let Some(reason) = session.migration_error() {
                MigrationStatus::Failed {
                    reason: reason.into(),
                    retry: false,
                }
            } else if let Some(label) = session.migration_notice() {
                MigrationStatus::Internet {
                    label: label.to_owned(),
                    confirm: session.migration_available(),
                }
            } else if session.migration_available() {
                MigrationStatus::Available
            } else {
                MigrationStatus::Unavailable
            },
            tick_rate: session.tick_rate(),
            state: session.state(),
            closed: session.closed(),
            closing: session.closing(),
            side: session.side(),
            lag: session.lag_ticks(),
            rtt_ms,
        }
    }
}

pub type ReplayResult = Result<Arc<Vec<u8>>, String>;

#[derive(Default)]
struct ReplaySlot {
    request: Option<mpsc::Sender<ReplayResult>>,
    // После ухода хоста поток остановлен. Форма может запросить повтор
    // несколько раз, в том числе после ошибки записи файла.
    finished: Option<ReplayResult>,
}

#[derive(Default)]
struct Frame {
    mirror: Mirror,
    world: Option<Arc<sim::World>>,
}

/// Общая тумбочка кадра и потока симуляции.
///
/// Мьютексы, а не каналы: `Receiver` не `Sync`, а ресурс Bevy обязан быть и
/// `Send`, и `Sync`. Замки берутся считаные разы за кадр и держатся на время
/// `drain`/`push`, поэтому спорить за них некому.
pub struct Shared {
    pub(crate) balloon_sites: std::sync::OnceLock<balloon::Sites>,
    /// Приказы кадра, ждущие отправки хосту.
    outbox: Mutex<Vec<Command>>,
    input_stopped: AtomicBool,
    replay: Mutex<ReplaySlot>,
    migration_request: AtomicBool,
    return_outcome: Mutex<ReturnOutcome>,
    migrated_host: Mutex<Option<crate::hostctl::HostHandle>>,
    #[cfg(test)]
    migration_launcher: Mutex<Option<MigrationLauncher>>,
    playback: Option<playback::Controller>,
    /// Наработанное потоком; кадр вычерпывает раз в кадр.
    inbox: Mutex<VecDeque<SimOut>>,
    /// Свежая копия мира для UI: поток кладёт, кадр забирает. Пока лежит
    /// непрочитанная — новую не делаем, чтобы не платить за копию впустую.
    frame: Mutex<Frame>,
    /// Отработанная копия, которую кадр вернул. Поток переиспользует её как
    /// буфер под следующую (`World::view_clone_into`) — иначе кадр платил бы
    /// за освобождение трёх мегабайт, а поток за их выделение.
    spare: Mutex<Option<Arc<sim::World>>>,
    /// Бюджет тиков, накопленный кадром (`Pacer::budget`).
    budget: AtomicU32,
    /// Кадр велел остановиться.
    stop: AtomicBool,
}

/// Итог для меню после остановки потока. Готовность итогового повтора
/// и действительность права возврата меняются в разные моменты.
#[derive(Default)]
pub(crate) enum ReturnOutcome {
    #[default]
    Keep,
    Retired,
    Redirected(Box<net::udp::MatchReturn>),
}

#[cfg(test)]
type MigrationLauncher = Box<
    dyn Fn(u16, net::MigrationRecovery) -> Result<crate::hostctl::HostHandle, String> + Send + Sync,
>;

impl Shared {
    #[cfg(test)]
    pub(crate) fn test_launcher(&self, launch: MigrationLauncher) {
        *lock(&self.migration_launcher) = Some(launch);
    }

    #[cfg(test)]
    pub(crate) fn test_migration_requested(&self) -> bool {
        self.migration_request.swap(false, Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn take_test_commands(&self) -> Vec<Command> {
        std::mem::take(&mut *lock(&self.outbox))
    }

    #[cfg(test)]
    pub(crate) fn test_ready(&self, session: &mut ClientSession, count: u32) {
        self.budget.store(count, Ordering::Relaxed);
        self.test_publish(session, false);
    }

    #[cfg(test)]
    pub(crate) fn test_publish(&self, session: &mut ClientSession, resync: bool) {
        let mut out = lock(&self.inbox);
        let mut dirty = resync;
        if resync {
            out.push_back(SimOut::Resync(Box::new(snapshot(session.world().unwrap()))));
        }
        let mut ticks = Vec::new();
        dirty |= self
            .publish_ticks(
                session,
                self.budget.swap(0, Ordering::Relaxed),
                0,
                &mut ticks,
            )
            .is_some();
        out.extend(ticks);
        if dirty {
            self.test_frame(session);
        } else {
            lock(&self.frame).mirror = Mirror::from_session(session, 0.0);
        }
    }

    #[cfg(test)]
    pub(crate) fn test_frame(&self, session: &mut ClientSession) {
        if session.closed() {
            self.finish_replay(None, session.take_final_replay().map(Arc::new));
        }
        *lock(&self.frame) = Frame {
            mirror: Mirror::from_session(session, 0.0),
            world: session.world_mut().map(|w| Arc::new(w.view_clone())),
        };
    }

    pub(crate) fn new() -> Arc<Shared> {
        Arc::new(Shared {
            balloon_sites: std::sync::OnceLock::new(),
            outbox: Mutex::new(Vec::new()),
            input_stopped: AtomicBool::new(false),
            replay: Mutex::default(),
            migration_request: AtomicBool::new(false),
            return_outcome: Mutex::default(),
            migrated_host: Mutex::default(),
            #[cfg(test)]
            migration_launcher: Mutex::default(),
            playback: None,
            inbox: Mutex::new(VecDeque::new()),
            frame: Mutex::default(),
            spare: Mutex::new(None),
            budget: AtomicU32::new(0),
            stop: AtomicBool::new(false),
        })
    }

    /// Приказы кадра — в очередь на отправку.
    pub fn send_commands(&self, cmds: Vec<Command>) {
        if self.playback.is_some() || cmds.is_empty() {
            return;
        }
        let mut queue = lock(&self.outbox);
        if self.input_stopped.load(Ordering::Relaxed) {
            drop(queue);
            lock(&self.inbox).push_back(SimOut::Log(ORDER_REJECTED.into()));
            return;
        }
        queue.extend(cmds);
    }

    fn stop_input(&self) {
        let mut queue = lock(&self.outbox);
        self.input_stopped.store(true, Ordering::Relaxed);
        if !queue.is_empty() {
            queue.clear();
            lock(&self.inbox).push_back(SimOut::Log(ORDERS_REJECTED.into()));
        }
    }

    pub fn confirm_migration(&self) {
        self.migration_request.store(true, Ordering::Relaxed);
    }

    fn launch_migrated(
        &self,
        port: u16,
        recovery: net::MigrationRecovery,
    ) -> Result<crate::hostctl::HostHandle, String> {
        #[cfg(test)]
        if let Some(launch) = lock(&self.migration_launcher).as_ref() {
            return launch(port, recovery);
        }
        crate::hostctl::HostHandle::spawn_migrated(port, recovery)
    }

    pub(crate) fn take_return_outcome(&self) -> ReturnOutcome {
        std::mem::take(&mut *lock(&self.return_outcome))
    }

    pub fn take_migrated_host(&self) -> Option<crate::hostctl::HostHandle> {
        lock(&self.migrated_host).take()
    }

    pub fn request_replay(&self) -> mpsc::Receiver<ReplayResult> {
        let (tx, rx) = mpsc::channel();
        let mut slot = lock(&self.replay);
        if let Some(result) = &slot.finished {
            let _ = tx.send(result.clone());
        } else {
            slot.request = Some(tx);
        }
        rx
    }

    fn finish_replay(&self, download: Option<mpsc::Sender<ReplayResult>>, result: ReplayResult) {
        let mut slot = lock(&self.replay);
        for tx in download.into_iter().chain(slot.request.take()) {
            let _ = tx.send(result.clone());
        }
        slot.finished = Some(result);
    }

    /// Кадр разрешил исполнить ещё `n` тиков.
    pub fn add_budget(&self, n: u32) {
        if n == 0 {
            return;
        }
        if let Some(control) = &self.playback {
            control.add_budget(n);
        } else {
            self.budget.fetch_add(n, Ordering::Relaxed);
        }
    }

    /// В живой сессии и повторе заказ ещё виден перед шагом, а результат
    /// и свободное место определяются по миру сразу после него.
    fn completed_tick(&self, world: &sim::World, pending: Vec<balloon::Launch>) -> SimOut {
        let mut tick = snapshot(world);
        if let Some(sites) = self.balloon_sites.get() {
            tick.launches = sites.completed(world, pending);
        }
        SimOut::Tick(Box::new(tick))
    }

    /// Несколько тиков за один оборот всё равно дают отдельные снимки.
    fn publish_ticks(
        &self,
        session: &mut ClientSession,
        budget: u32,
        now_ms: u64,
        out: &mut Vec<SimOut>,
    ) -> Option<u64> {
        if session.state() != ClientState::Live || session.closed() || session.closing() {
            return None;
        }
        let mut last = None;
        for _ in 0..budget {
            let launches = session.world().map(balloon::pending).unwrap_or_default();
            let (events, executed) = session.poll_paced(now_ms, 1);
            out.extend(events.into_iter().map(SimOut::Event));
            if executed == 0 {
                break;
            }
            let w = session.world()?;
            out.push(self.completed_tick(w, launches));
            last = Some(w.tick);
        }
        last
    }

    /// Closing сам исполняет хвост команд без бюджета. Забираем те же
    /// тики до проверки итогового хеша, чтобы не потерять события показа.
    fn finish_live_ticks(
        &self,
        session: &mut ClientSession,
        now_ms: u64,
        out: &mut Vec<SimOut>,
    ) -> Option<u64> {
        self.publish_ticks(session, session.lag_ticks() as u32, now_ms, out)
    }

    #[cfg(test)]
    pub(crate) fn test_close(&self, session: &mut ClientSession, msg: HostMsg) {
        let mut out = Vec::new();
        self.finish_live_ticks(session, 0, &mut out);
        session.on_msg(msg);
        lock(&self.inbox).extend(out);
        self.test_frame(session);
    }

    /// Забрать всё наработанное потоком.
    pub fn drain(&self) -> Vec<SimOut> {
        lock(&self.inbox).drain(..).collect()
    }

    /// Кадр должен увидеть закрытие и последнюю копию мира одновременно.
    pub fn take_frame(&self) -> (Mirror, Option<Arc<sim::World>>) {
        if let Some(control) = &self.playback {
            return control.take_frame(self);
        }
        let mut frame = lock(&self.frame);
        (frame.mirror.clone(), frame.world.take())
    }

    /// Вернуть отработанную копию потоку — он переиспользует её буфер.
    pub fn recycle(&self, w: Arc<sim::World>) {
        *lock(&self.spare) = Some(w);
    }

    /// Остановить поток (зовёт `Drop` ресурса кадра).
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(control) = &self.playback {
            control.stop();
        }
    }
}

/// Замок без паники на отравлении: поток симуляции упасть не должен, но если
/// упал — кадру важнее продолжить работу, чем упасть следом.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Поднять поток симуляции. Возвращает тумбочку и ручку потока.
pub fn spawn(
    addr: SocketAddr,
    addr_label: String,
    name: String,
    side: Option<u8>,
    local_host: Option<net::udp::LocalHostLink>,
    transport: Option<UdpClientTransport>,
) -> (Arc<Shared>, std::thread::JoinHandle<()>) {
    let shared = Shared::new();
    let s = shared.clone();
    let join = std::thread::Builder::new()
        .name("cr-sim".into())
        .spawn(move || run(s, addr, addr_label, name, side, local_host, transport))
        .expect("поток симуляции не поднялся");
    (shared, join)
}

/// Тело потока: транспорт → сессия → темп → снимки.
fn run(
    shared: Arc<Shared>,
    addr: SocketAddr,
    addr_label: String,
    name: String,
    side: Option<u8>,
    local_host: Option<net::udp::LocalHostLink>,
    transport: Option<UdpClientTransport>,
) {
    let mut handoff = handoff::Handoff::init(addr);
    let mut connection =
        handoff::Connection::new(addr, addr_label, name, side, local_host, transport);
    let log_hashes = std::env::var("CR_LOG_STATE_HASH").as_deref() == Ok("1");
    let started = Instant::now();
    let mut retry_at = Instant::now();
    // «Мир телепортировался»: следующий снимок уйдёт кадру как `Resync`.
    let mut resync = true;
    let mut last_view_tick = None;
    // Мир изменился с прошлой публикации: копия делается только после тика,
    // а не на каждый оборот потока (кадров втрое больше, чем тиков).
    let mut world_dirty = true;
    let mut download: Option<mpsc::Sender<ReplayResult>> = None;

    while !shared.stop.load(Ordering::Relaxed) {
        let mut out: Vec<SimOut> = Vec::new();

        // Реконнект свежим транспортом не чаще RECONNECT_EVERY; сессия живёт —
        // Hello тем же именем вернёт слот (реджойн).
        let dead = connection
            .transport
            .as_ref()
            .is_none_or(|t| t.is_disconnected());
        if !handoff.pending() && dead && Instant::now() >= retry_at {
            retry_at = Instant::now() + RECONNECT_EVERY;
            connection.transport = None; // Drop старого дошлёт disconnect-пакеты
            let attempt = match &connection.invitation {
                Some(inv) => UdpClientTransport::connect_invited(inv.clone()),
                None => UdpClientTransport::connect_with_host(
                    connection.addr,
                    connection.local_host.as_ref(),
                ),
            };
            match attempt {
                Ok(t) => {
                    connection.transport = Some(t);
                    out.push(SimOut::Log(format!(
                        "connecting to {}...",
                        connection.addr_label
                    )));
                }
                Err(e)
                    if connection.invitation.is_some()
                        && !matches!(
                            e.kind(),
                            std::io::ErrorKind::Interrupted
                                | std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::NetworkUnreachable
                                | std::io::ErrorKind::NetworkDown
                                | std::io::ErrorKind::HostUnreachable
                        ) =>
                {
                    connection
                        .session
                        .refuse_connection(format!("Подключение по приглашению: {e}"));
                }
                Err(e) => out.push(SimOut::Log(format!("connect failed: {e}"))),
            }
        }

        let session = &mut connection.session;
        if let Some(tr) = connection.transport.as_mut() {
            for ev in tr.poll() {
                match ev {
                    TransportEvent::Connected(_) => session.on_connected(),
                    TransportEvent::Disconnected(_) => {
                        session.on_disconnected();
                        if !session.closed() {
                            out.push(SimOut::Log("connection lost".into()));
                        }
                    }
                    TransportEvent::Message(_, bytes) => match HostMsg::decode(&bytes) {
                        Ok(msg) => {
                            if matches!(msg, HostMsg::Closing { .. }) && !resync {
                                last_view_tick = shared
                                    .finish_live_ticks(
                                        session,
                                        started.elapsed().as_millis() as u64,
                                        &mut out,
                                    )
                                    .or(last_view_tick);
                            }
                            session.on_msg(msg);
                        }
                        Err(e) => out.push(SimOut::Log(format!("bad host msg: {e}"))),
                    },
                }
            }
        }

        // Решение принимается после чтения всех сетевых событий этого оборота.
        if connection.session.input_stopped() {
            shared.stop_input();
        }
        if handoff.step(&mut connection, &shared, &mut out, &mut download) {
            resync = true;
            world_dirty = true;
            last_view_tick = None;
            retry_at = Instant::now() + RECONNECT_EVERY;
        }
        if handoff.pending() {
            let mut mirror = Mirror::from_session(&connection.session, 0.0);
            mirror.state = ClientState::Connecting;
            handoff.update_status(&mut mirror);
            lock(&shared.frame).mirror = mirror;
            std::thread::sleep(IDLE_STEP);
            continue;
        }
        let session = &mut connection.session;
        // Приказы кадра — в сессию.
        if session.state() == ClientState::Live && !session.input_stopped() {
            shared.input_stopped.store(false, Ordering::Relaxed);
        }
        let cmds: Vec<Command> = std::mem::take(&mut *lock(&shared.outbox));
        if !cmds.is_empty() {
            session.send_commands(cmds);
        }

        let now_ms = started.elapsed().as_millis() as u64;
        let live = session.state() == ClientState::Live;
        if live {
            if resync {
                // Снимаем флаг ТОЛЬКО когда снимок правда ушёл: мира может
                // ещё не быть, и молчаливая потеря resync оставила бы
                // интерполятор на чужом кадре.
                if let Some(w) = session.world() {
                    out.push(SimOut::Resync(Box::new(snapshot(w))));
                    last_view_tick = Some(w.tick);
                    resync = false;
                }
            }
            // Темп задаёт кадр (`Pacer`), поток его только исполняет.
            let budget = shared.budget.swap(0, Ordering::Relaxed);
            let (evs, _) = session.poll_paced(now_ms, 0);
            out.extend(evs.into_iter().map(SimOut::Event));
            if let Some(tick) = shared.publish_ticks(session, budget, now_ms, &mut out) {
                last_view_tick = Some(tick);
                world_dirty = true;
            }
        } else {
            // Догон (`CatchingUp`) исполняется пачкой и БЕЗ темпа — раньше он
            // жёг кадр целиком, теперь не касается его вовсе.
            let (evs, _) = session.poll_paced(now_ms, 0);
            out.extend(evs.into_iter().map(SimOut::Event));
            // Бюджет кадра за это время копиться не должен: мир уехал вперёд.
            shared.budget.store(0, Ordering::Relaxed);
            resync = true;
            world_dirty = true;
        }

        // Не зависит от бюджета тиков. Даже после отмены забираем ответ
        // у сессии, чтобы следующий запрос не получил чужую запись.
        let closed = session.closed();
        if closed {
            shared.finish_replay(download.take(), session.take_final_replay().map(Arc::new));
        } else if !session.closing() {
            if let Some(result) = session.take_replay_result() {
                if let Some(tx) = download.take() {
                    let _ = tx.send(result.map(Arc::new));
                }
            }
            if let Some(tx) = lock(&shared.replay).request.take() {
                match session.request_replay() {
                    Ok(()) => download = Some(tx),
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            }
        }

        connection.flush(log_hashes, &mut out);

        // Зеркало состояния — кадру.
        let mut mirror = Mirror::from_session(
            &connection.session,
            connection.transport.as_ref().map_or(0.0, |t| t.rtt_ms()),
        );
        handoff.update_status(&mut mirror);
        let session = &mut connection.session;
        // При штатном закрытии очередь уже содержит последний снимок.
        // Resync нужен только если Closing сам довёл мир до новой границы.
        if closed {
            let world = session.world_mut().map(|w| {
                if resync || last_view_tick != Some(w.tick) {
                    out.push(SimOut::Resync(Box::new(snapshot(w))));
                }
                Arc::new(w.view_clone())
            });
            lock(&shared.inbox).extend(out);
            *lock(&shared.frame) = Frame { mirror, world };
            break;
        }
        lock(&shared.frame).mirror = mirror;
        if !out.is_empty() {
            lock(&shared.inbox).extend(out);
        }
        // Ошибка уже в зеркале. Drop сокета освободит слот, а новый
        // автоматический реконнект обнулил бы лимит попыток.
        if session.state().is_terminal() {
            break;
        }

        // Копия мира для UI — только если прежнюю кадр уже забрал. Копия без
        // производных буферов: `scratch` восстанавливается сам, а его карта
        // регионов одна весит мегабайты.
        // Копия делается, только если мир с прошлого раза менялся И прежнюю
        // кадр уже забрал: не чаще тика и не чаще кадра.
        if world_dirty && lock(&shared.frame).world.is_none() {
            if let Some(w) = session.world_mut() {
                // Буфер прошлой копии, если кадр её вернул: `clone_from`
                // переиспользует ёмкость и не ходит в аллокатор.
                let copy = frame_copy(&shared, w);
                lock(&shared.frame).world = Some(copy);
                world_dirty = false;
            }
        }

        std::thread::sleep(IDLE_STEP);
    }
    *lock(&shared.return_outcome) = handoff.return_outcome(&connection.session);
}

fn frame_copy(shared: &Shared, w: &mut sim::World) -> Arc<sim::World> {
    let reused = lock(&shared.spare)
        .take()
        .and_then(|a| Arc::try_unwrap(a).ok());
    if let Some(mut buf) = reused {
        w.view_clone_into(&mut buf);
        Arc::new(buf)
    } else {
        Arc::new(w.view_clone())
    }
}

/// Снимок тика для кадра.
pub(crate) fn snapshot(w: &sim::World) -> TickOut {
    TickOut {
        launches: Vec::new(),
        units: logic::view_units(w),
        projs: logic::projectiles::view(w),
        impacts: logic::projectiles::impacts(w),
        craters: crate::craters::snapshot(w),
        particles: crate::particles::snapshot(w),
        tick: w.tick,
    }
}

#[cfg(test)]
mod tests {
    use super::snapshot;
    use client::logic::projectiles::ProjInterp;
    use sim::building::{BuildingClass, Footprint};
    use sim::{Fx, Map, Projectile, World, V2};

    #[test]
    fn host_close_answers_pending_and_later_replay_requests() {
        let shared = super::Shared::new();
        let (download, first) = std::sync::mpsc::channel();
        let queued = shared.request_replay();
        let bytes = std::sync::Arc::new(vec![1, 2, 3]);
        shared.finish_replay(Some(download), Ok(bytes.clone()));
        for request in [
            first,
            queued,
            shared.request_replay(),
            shared.request_replay(),
        ] {
            let received = request.try_recv().unwrap().unwrap();
            assert!(std::sync::Arc::ptr_eq(&received, &bytes));
        }
    }

    #[test]
    fn burst_follows_tick_impact_with_and_without_wall() {
        for wall in [false, true] {
            let mut w = World::new(2, Map::open(64, 64), sim::scenario::m1_classes());
            // Сценарий N-K142 из sim/src/projectile.rs, здесь через World и TickOut.
            if wall {
                let mut section = BuildingClass::simple("eurswa", 1000, Footprint::rect(2, 2));
                section.bwall = true;
                section.aabb_y = [-Fx::ONE / 2, Fx::from_num(105) / 100];
                w.building_classes = vec![section];
                w.place_building(1, 0, V2::from_int(12, 20)).unwrap();
            }
            let weapon = sim::weapon::W_NUCL2P;
            let fuse = w.weapons[weapon as usize].flight_ticks(Fx::from_num(25));
            w.projectiles.push(Projectile {
                generation: 7,
                alive: true,
                weapon,
                owner: None,
                owner_player: 0,
                owner_damage: 0,
                kind: sim::class::KIND_CANNONBALL,
                target: None,
                start: V2::from_int(5, 20),
                dest: V2::from_int(30, 20),
                start_y: sim::Fx::ZERO,
                dest_y: sim::Fx::ZERO,
                fuse,
            });
            let mut interp = ProjInterp::new();
            let initial = snapshot(&w);
            let predicted = initial.projs[0].burst;
            interp.resync(initial.projs);
            for _ in 0..=fuse {
                w.step(&[]);
                let tick = snapshot(&w);
                interp.push(tick.projs, &tick.impacts);
                if !interp.bursts.is_empty() {
                    break;
                }
            }
            let hit = w
                .projectile_impacts
                .iter()
                .find(|e| e.source == Some((0, 7)))
                .unwrap();
            let actual = [hit.at.x.to_num::<f32>(), hit.at.y.to_num::<f32>()];
            assert_eq!(actual != predicted, wall);
            assert_eq!(interp.bursts.len(), 1);
            let flash = interp.bursts[0];
            assert_eq!([flash.x, flash.y], actual, "wall={wall}");
        }
    }
}
