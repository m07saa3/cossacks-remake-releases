//! ClientSession — чистый детерминированный исполнитель потока хоста:
//! исполняет тик, только имея его батч в руках; сам темп задаёт хост.
//! Вход, реджойн и лечение — один путь: снапшот → CatchingUp → Live.

use crate::migration::{Archive, MIGRATION_ID};
use crate::protocol::{ClientMsg, HostMsg, Info};
use crate::{HASH_PERIOD, LIVE_MAX, PROTO_VERSION};
use sim::replay::REPLAY_VERSION;
use sim::snapshot::{load, state_hash};
use sim::{Command, World};
use std::collections::BTreeMap;

/// Бюджет одной попытки от первого poll в Loading. Повторный Begin
/// и поток батчей не продлевают ожидание.
pub const SNAPSHOT_TIMEOUT_MS: u64 = 30_000;
/// При длительном отставании догоняем без бюджета кадра. Жёсткая
/// граница защищает от пачки, пришедшей целиком между двумя poll.
const CATCHUP_THRESHOLD: usize = 128;
const MAX_QUEUED_BATCHES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotError {
    Invalid,
    Timeout,
}

/// Фазы клиента (контракт m2-net.md).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientState {
    /// Нет слота: ждём Connected/Welcome (сюда же возвращает обрыв).
    Connecting,
    /// Хост отклонил вход. Причина остаётся на экране до выхода.
    Refused(std::sync::Arc<str>),
    /// Слот есть, собираем снапшот.
    Loading,
    /// Обе попытки исчерпаны. UI сохраняет ошибку до выхода из партии.
    SnapshotFailed(SnapshotError),
    /// Мир восстановлен, догоняем голову без темпа (poll без капа).
    CatchingUp,
    /// На голове: не больше LIVE_MAX тиков за poll.
    Live,
}

impl ClientState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Refused(_) | Self::SnapshotFailed(_))
    }
}

/// События для UI (минимальный набор).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientEvent {
    Welcome {
        side: u8,
        /// Цвета сторон комнаты от хоста (`HostMsg::Welcome::colors`); пусто —
        /// партия мимо лобби, цвета остаются умолчанием.
        colors: Vec<u8>,
        roster: Vec<(u8, String)>,
    },
    Refused {
        reason: String,
    },
    Joined {
        name: String,
        side: u8,
    },
    Left {
        name: String,
        side: u8,
    },
    /// Хост зафиксировал НАШ десинк на тике tick; следом придёт лечение.
    Desync {
        tick: u64,
    },
    /// Хост начал снапшот-лечение: текущий мир будет заменён.
    Healing,
    SnapshotRetry(SnapshotError),
    SnapshotFailed(SnapshotError),
    BecameLive {
        tick: u64,
    },
}

/// Сборка снапшота из чанков.
struct SnapBuf {
    tick: u64,
    total: u64,
    chunks: u32,
    next_idx: u32,
    buf: Vec<u8>,
}

#[derive(Default)]
enum SnapshotStream {
    /// После таймаута до следующего Begin ещё может идти хвост старой попытки.
    #[default]
    AwaitBegin,
    Receiving(SnapBuf),
    /// Ошибка текущего потока: учтём её один раз на End.
    Invalid,
}

mod handoff;

pub struct ClientSession {
    handoff: handoff::State,
    input_stopped: bool,
    returned: Option<crate::udp::MatchReturn>,
    tick_rate: u32,
    session: Option<u64>,
    /// Начало ожидания досылки, в шкале poll. Повторный Begin его не сдвигает.
    pending_closing: bool,
    pending_since: Option<u64>,
    closing: Option<(u64, u64)>,
    finished: Option<Result<Vec<u8>, String>>,
    name: String,
    side_hint: Option<u8>,
    side: Option<u8>,
    state: ClientState,
    world: Option<World>,
    /// Очередь батчей строго по тикам (reliable-ordered даёт непрерывность).
    batches: BTreeMap<u64, Vec<Command>>,
    /// Resync мог пересечься с Closing в обратном направлении.
    awaiting_resync: bool,
    download: crate::replay_transfer::Download,
    migration: Archive,
    connected: bool,
    bad_snapshot: bool,
    snap: SnapshotStream,
    loading_since: Option<u64>,
    retried: bool,
    outbox: Vec<ClientMsg>,
    events: Vec<ClientEvent>,
    /// Последний отправленный HashReport (не дублировать границу).
    last_report: Option<u64>,
}

impl ClientSession {
    pub fn new(name: impl Into<String>, side_hint: Option<u8>) -> Self {
        ClientSession {
            handoff: Default::default(),
            input_stopped: false,
            returned: None,
            tick_rate: sim::TICK_RATE,
            session: None,
            pending_closing: false,
            pending_since: None,
            closing: None,
            finished: None,
            name: name.into(),
            side_hint,
            side: None,
            state: ClientState::Connecting,
            world: None,
            batches: BTreeMap::new(),
            awaiting_resync: false,
            download: Default::default(),
            migration: Default::default(),
            connected: false,
            bad_snapshot: false,
            snap: SnapshotStream::AwaitBegin,
            loading_since: None,
            retried: false,
            outbox: Vec::new(),
            events: Vec::new(),
            last_report: None,
        }
    }

    /// Сохранить Match до первой проверки сокета. Он может оборваться ещё до Welcome.
    pub fn from_transport(
        name: impl Into<String>,
        side_hint: Option<u8>,
        transport: &crate::UdpClientTransport,
    ) -> Self {
        Self {
            session: transport.room_session,
            returned: transport.returned.clone(),
            side_hint: if transport.returned.is_some() {
                None
            } else {
                side_hint
            },
            ..Self::new(name, side_hint)
        }
    }

    // ---- транспортные события -------------------------------------------

    /// Транспорт соединился — представляемся (и при реджойне тоже: то же имя
    /// и side_hint приводят в тот же слот).
    pub fn on_connected(&mut self) {
        if self.state.is_terminal() || self.closing() || self.closed() {
            return;
        }
        self.on_disconnected();
        self.connected = true;
        self.hello();
    }

    /// A permanent local admission failure uses the same visible state as
    /// a refusal from the host, even before the socket is connected.
    pub fn refuse_connection(&mut self, reason: String) {
        if self.state.is_terminal() || self.closing() || self.closed() {
            return;
        }
        self.on_disconnected();
        self.state = ClientState::Refused(reason.as_str().into());
        self.events.push(ClientEvent::Refused { reason });
    }

    /// Одна запись до получения результата. Время идёт через poll даже на паузе.
    pub fn request_replay(&mut self) -> Result<(), String> {
        if self.closed() {
            if self.download.result.is_some() {
                return Err("Повтор уже запрошен".into());
            }
            self.download.result = Some(Ok(self.final_replay()?.to_vec()));
            return Ok(());
        }
        if self.side.is_none() || self.closing() {
            return Err("Нет соединения с хостом".into());
        }
        self.outbox.push(self.download.start()?);
        Ok(())
    }

    pub fn take_replay_result(&mut self) -> Option<Result<Vec<u8>, String>> {
        self.download.result.take()
    }

    fn hello(&mut self) {
        self.outbox.push(ClientMsg::Hello {
            session: self.session,
            proto: PROTO_VERSION,
            replay_version: REPLAY_VERSION,
            name: self.name.clone(),
            side_hint: self.side_hint,
        });
    }

    /// Обрыв: последний известный мир оставляем (UI может показывать стоп-кадр),
    /// всё сетевое состояние сбрасываем — реджойн начнётся с Hello и снапшота.
    pub fn on_disconnected(&mut self) {
        self.connected = false;
        self.migration.disconnect();
        if self.pending_closing {
            self.fail_pending_closing(SnapshotError::Timeout);
            return;
        }
        if self.closing.is_some() {
            self.download
                .abort("Соединение прервано при закрытии матча");
            self.finish_download();
            return;
        }
        if self.state.is_terminal() {
            return;
        }
        self.download.abort("Соединение прервано");
        self.state = ClientState::Connecting;
        self.side = None;
        self.snap = SnapshotStream::AwaitBegin;
        self.loading_since = None;
        self.retried = false;
        self.outbox.clear();
        self.batches.clear();
        self.awaiting_resync = false;
    }

    /// Терминальное закрытие с сохранением последнего сверенного мира.
    pub fn closed(&self) -> bool {
        self.finished.is_some()
    }

    pub fn closing(&self) -> bool {
        (self.pending_closing || self.closing.is_some()) && !self.closed()
    }

    fn begin_pending_closing(&mut self) {
        self.retire_return();
        self.end_handoff();
        self.pending_closing = true;
        self.input_stopped = true;
        self.outbox
            .retain(|msg| matches!(msg, ClientMsg::Resync | ClientMsg::SnapshotAck { .. }));
    }

    fn fail_pending_closing(&mut self, error: SnapshotError) {
        self.pending_closing = false;
        self.state = ClientState::SnapshotFailed(error);
        self.world = None;
        self.batches.clear();
        self.snap = SnapshotStream::AwaitBegin;
        self.outbox.clear();
        self.outbox.push(ClientMsg::ClosedAck);
        self.finished = Some(Err("Не получен итоговый снимок или хвост партии".into()));
    }

    pub fn final_replay(&self) -> Result<&[u8], &str> {
        self.finished
            .as_ref()
            .ok_or("Нет итогового повтора")?
            .as_deref()
            .map_err(String::as_str)
    }

    pub fn take_final_replay(&mut self) -> Result<Vec<u8>, String> {
        let result = self.finished.as_mut().ok_or("Нет итогового повтора")?;
        if let Err(e) = result {
            return Err(e.clone());
        }
        std::mem::replace(result, Err("Повтор уже передан".into()))
    }

    fn finish_download(&mut self) {
        if self.closed() {
            return;
        }
        if let (Some((tick, hash)), Some(result)) = (self.closing, self.download.result.take()) {
            self.finished = Some(result.and_then(|bytes| {
                let replay = sim::Replay::decode(&bytes).map_err(|e| e.to_string())?;
                if replay.ticks != tick || replay.expected_hash != hash {
                    return Err("Повтор не совпал с итогом партии".into());
                }
                Ok(bytes)
            }));
            self.outbox.push(ClientMsg::ClosedAck);
        }
    }

    fn close(&mut self, tick: u64, hash: u64, replay: bool) {
        self.pending_closing = false;
        self.retire_return();
        let notice = self.handoff.notice.take();
        self.end_handoff();
        self.handoff.notice = notice;
        // Closing следует за последним Batch в том же упорядоченном канале.
        while self.step_next() {}
        self.outbox.clear();
        self.closing = Some((tick, hash));
        self.migration.disconnect();
        self.download = self.download.final_download();
        if !self
            .world
            .as_ref()
            .is_some_and(|w| w.tick == tick && state_hash(w) == hash)
        {
            self.state = ClientState::SnapshotFailed(SnapshotError::Invalid);
            self.world = None;
            self.download.abort("Не совпал итоговый тик или хеш");
        } else {
            self.state = ClientState::Live;
            if !replay {
                self.download.abort("Хост закрыл партию до её завершения");
            }
        }
        self.finish_download();
    }

    pub fn on_msg(&mut self, msg: HostMsg) {
        if self.closed()
            || (self.closing.is_some()
                && !matches!(
                    msg,
                    HostMsg::ReplayChunk { id: 0, .. } | HostMsg::ReplayError { id: 0, .. }
                ))
        {
            return;
        }
        if self.state.is_terminal() {
            return;
        }
        if self.pending_closing
            && !matches!(
                msg,
                HostMsg::Welcome { .. }
                    | HostMsg::SnapshotBegin { .. }
                    | HostMsg::SnapshotChunk { .. }
                    | HostMsg::SnapshotEnd { .. }
                    | HostMsg::Batch { .. }
                    | HostMsg::Closing { .. }
                    | HostMsg::SnapshotFence { .. }
                    | HostMsg::PendingClosing
            )
        {
            return;
        }
        match msg {
            HostMsg::Handoff(response) => self.handoff_response(response),
            // При переполнении прежний хвост уже отброшен. Дождёмся
            // SnapshotBegin и нового Closing за восстановленным хвостом.
            HostMsg::PendingClosing => self.begin_pending_closing(),
            // Даже при ошибке декодирования читаем до SnapshotEnd, чтобы
            // запросить следующую попытку и не заблокировать отправителя.
            HostMsg::SnapshotFence { serial } => {
                self.outbox.push(ClientMsg::SnapshotAck { serial });
            }
            HostMsg::Closing { .. } if self.awaiting_resync => self.begin_pending_closing(),
            HostMsg::Closing { tick, hash, replay } => self.close(tick, hash, replay),
            HostMsg::ReplayChunk { id: 0, .. } | HostMsg::ReplayError { id: 0, .. }
                if self.closing.is_none() => {}
            HostMsg::ReplayChunk {
                id,
                offset,
                total,
                hash,
                bytes,
            } => {
                let download = if id & MIGRATION_ID != 0 {
                    &mut self.migration.download
                } else {
                    &mut self.download
                };
                if let Some(ack) = download.chunk(id, offset, total, hash, bytes) {
                    self.outbox.push(ack);
                }
                if self.closing.is_some() {
                    self.finish_download();
                }
            }
            HostMsg::ReplayError { id, reason } => {
                let download = if id & MIGRATION_ID != 0 {
                    &mut self.migration.download
                } else {
                    &mut self.download
                };
                download.failed(id, reason);
                if self.closing.is_some() {
                    self.finish_download();
                }
            }
            HostMsg::Welcome {
                session,
                side,
                tick_rate,
                colors,
                roster,
            } => {
                if self.returned.as_ref().is_some_and(|entry| {
                    self.session != Some(session)
                        || entry.side() != side
                        || entry.name() != self.name
                        || (side != crate::SIDE_OBSERVER
                            && !roster.contains(&(side, self.name.clone())))
                }) {
                    self.refuse_connection("Не совпало место в перенесённом матче".into());
                    return;
                }
                if self.session != Some(session) {
                    self.end_handoff();
                    self.migration = Archive::default();
                }
                self.input_stopped = self.pending_closing;
                self.old_host_welcomed();
                if self.migration.side != Some(side) {
                    self.migration.offered = false;
                }
                self.migration.side = Some(side);
                self.migration.colors = colors.clone();
                self.migration.roster = roster.iter().cloned().collect();
                self.tick_rate = tick_rate;
                self.session = Some(session);
                self.side = Some(side);
                self.state = ClientState::Loading;
                self.events.push(ClientEvent::Welcome {
                    side,
                    colors,
                    roster,
                });
            }
            HostMsg::MigrationAvailable => self.migration.offered = true,
            HostMsg::Refuse { reason } => self.refuse_connection(reason),
            HostMsg::SnapshotBegin {
                tick,
                total_bytes,
                chunks,
            } => {
                // Старый мир и очередь выбрасываются: и при входе, и при
                // лечении из Live снапшот — единственная правда.
                self.awaiting_resync = false;
                self.world = None;
                self.batches.clear();
                self.last_report = None;
                self.state = ClientState::Loading;
                self.snap = SnapshotStream::Receiving(SnapBuf {
                    tick,
                    total: total_bytes,
                    chunks,
                    next_idx: 0,
                    buf: Vec::new(),
                });
            }
            HostMsg::SnapshotChunk { idx, bytes } => {
                if let SnapshotStream::Receiving(snap) = &mut self.snap {
                    if idx != snap.next_idx
                        || idx >= snap.chunks
                        || snap.buf.len().saturating_add(bytes.len()) as u64 > snap.total
                    {
                        // Дочитываем поток до End, чтобы хвост одной ошибки
                        // не исчерпал сразу обе попытки.
                        self.snap = SnapshotStream::Invalid;
                        return;
                    }
                    snap.buf.extend_from_slice(&bytes);
                    snap.next_idx += 1;
                }
            }
            HostMsg::SnapshotEnd { state_hash: want } => self.finish_snapshot(want),
            HostMsg::Batch { tick, cmds } => {
                self.migration.batch(tick, &cmds);
                // Устаревший батч (тик уже исполнен) — молча мимо.
                if self.state == ClientState::Loading
                    || self.world.as_ref().is_some_and(|w| w.tick > tick)
                {
                    return;
                }
                if self.batches.len() >= MAX_QUEUED_BATCHES && !self.batches.contains_key(&tick) {
                    self.batches.clear();
                    self.state = ClientState::Loading;
                    self.awaiting_resync = true;
                    self.outbox.push(ClientMsg::Resync);
                    self.events.push(ClientEvent::Healing);
                    return;
                }
                self.batches.entry(tick).or_insert(cmds);
                if self.batches.len() >= CATCHUP_THRESHOLD {
                    self.state = ClientState::CatchingUp;
                }
            }
            HostMsg::Info(info) => self.events.push(match info {
                Info::Joined { name, side } => {
                    if side != crate::SIDE_OBSERVER {
                        self.migration.roster.insert(side, name.clone());
                    }
                    ClientEvent::Joined { name, side }
                }
                Info::Left { name, side } => ClientEvent::Left { name, side },
                Info::Desync { tick } => ClientEvent::Desync { tick },
                Info::Healing => ClientEvent::Healing,
            }),
        }
    }

    fn snapshot_error(&mut self, error: SnapshotError) {
        if self.pending_closing {
            self.fail_pending_closing(error);
            return;
        }
        self.bad_snapshot = true;
        self.snap = SnapshotStream::AwaitBegin;
        self.loading_since = None;
        self.batches.clear();
        if self.retried {
            self.download.abort("Ошибка синхронизации");
            self.state = ClientState::SnapshotFailed(error);
            self.side = None;
            self.outbox.clear();
            self.events.push(ClientEvent::SnapshotFailed(error));
        } else {
            self.retried = true;
            self.events.push(ClientEvent::SnapshotRetry(error));
            self.hello();
        }
    }

    /// Распаковка и проверка снапшота.
    fn finish_snapshot(&mut self, want_hash: u64) {
        if self.state != ClientState::Loading {
            return;
        }
        let snap = match std::mem::take(&mut self.snap) {
            SnapshotStream::AwaitBegin => return,
            SnapshotStream::Receiving(s)
                if s.buf.len() as u64 == s.total && s.next_idx == s.chunks =>
            {
                s
            }
            SnapshotStream::Invalid | SnapshotStream::Receiving(_) => {
                self.snapshot_error(SnapshotError::Invalid);
                return;
            }
        };
        let world = zstd::stream::decode_all(&snap.buf[..])
            .ok()
            .and_then(|raw| load(&raw).ok())
            .filter(|w| state_hash(w) == want_hash && w.tick == snap.tick);
        match world {
            Some(w) => {
                self.bad_snapshot = false;
                if self.migration.offered {
                    self.migration.snapshot(w.tick, want_hash);
                }
                self.world = Some(w);
                self.loading_since = None;
                self.retried = false;
                self.state = ClientState::CatchingUp;
                self.maybe_report();
            }
            None => self.snapshot_error(SnapshotError::Invalid),
        }
    }

    // ---- исполнение тиков ------------------------------------------------

    /// Исполнить доступные тики. Монотонные миллисекунды нужны лишь
    /// для таймаута снапшота, темп задаёт поток батчей хоста.
    pub fn poll(&mut self, now_ms: u64) -> Vec<ClientEvent> {
        self.poll_paced(now_ms, LIVE_MAX as u32).0
    }

    /// M3 «Плавность» (docs/design/m3-client.md): как [`Self::poll`], но в
    /// Live исполняет не больше `max_ticks` тиков — темп задаёт клиентский
    /// аккумулятор кадра (50 мс/тик), а не константа LIVE_MAX. `max_ticks ==
    /// 0` — только отдать накопленные события. В CatchingUp, как и в `poll`,
    /// догон идёт без капа (контракт M2: догон без темпа); в Connecting и
    /// Loading тиков нет. Возвращает (события, исполнено тиков); 0 исполнено
    /// в Live значит «батч головы ещё не пришёл» (или max_ticks == 0).
    /// Аддитивный API M3: `poll` и его контракт не тронуты.
    pub fn poll_paced(&mut self, now_ms: u64, max_ticks: u32) -> (Vec<ClientEvent>, u32) {
        if self.pending_closing {
            let since = *self.pending_since.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= SNAPSHOT_TIMEOUT_MS {
                self.fail_pending_closing(SnapshotError::Timeout);
            }
        }
        self.download.poll(now_ms);
        if !self.closing() && !self.closed() {
            let download =
                self.connected && matches!(self.state, ClientState::Live | ClientState::CatchingUp);
            if let Some(request) = self.migration.poll(now_ms, self.tick_rate, download) {
                self.outbox.push(request);
            }
        }
        if self.closing.is_some() {
            self.finish_download();
        }
        let mut executed: u32 = 0;
        match self.state {
            ClientState::Connecting | ClientState::Refused(_) | ClientState::SnapshotFailed(_) => {}
            // После предупреждения единственный срок задаёт pending_since.
            ClientState::Loading if self.pending_closing => {}
            ClientState::Loading => {
                let since = *self.loading_since.get_or_insert(now_ms);
                if now_ms.saturating_sub(since) >= SNAPSHOT_TIMEOUT_MS {
                    self.snapshot_error(SnapshotError::Timeout);
                    if self.state == ClientState::Loading {
                        self.loading_since = Some(now_ms);
                    }
                }
            }
            ClientState::CatchingUp => {
                while self.step_next() {
                    executed += 1;
                }
                if self.batches.is_empty() {
                    self.state = ClientState::Live;
                    let tick = self.world.as_ref().map(|w| w.tick).unwrap_or(0);
                    self.events.push(ClientEvent::BecameLive { tick });
                }
            }
            ClientState::Live => {
                while executed < max_ticks && self.step_next() {
                    executed += 1;
                }
            }
        }
        (std::mem::take(&mut self.events), executed)
    }

    /// Один тик, если батч головы уже в очереди.
    fn step_next(&mut self) -> bool {
        let Some(w) = &mut self.world else {
            return false;
        };
        let Some(cmds) = self.batches.remove(&w.tick) else {
            return false;
        };
        w.step(&cmds);
        self.maybe_report();
        true
    }

    /// HashReport на границе `world.tick % HASH_PERIOD == 0` (между step'ами;
    /// после загрузки снапшота граница чекпойнта репортится тоже — хост
    /// увидит совпадение и успокоится).
    fn maybe_report(&mut self) {
        let Some(w) = &self.world else {
            return;
        };
        if !w.tick.is_multiple_of(HASH_PERIOD) || self.last_report == Some(w.tick) {
            return;
        }
        self.last_report = Some(w.tick);
        self.outbox.push(ClientMsg::HashReport {
            tick: w.tick,
            hash: state_hash(w),
        });
    }

    // ---- наружу ----------------------------------------------------------

    /// Отправить команды хосту (тик назначит он). До Welcome — молча дроп:
    /// командовать некому и нечем.
    pub fn send_commands(&mut self, cmds: Vec<Command>) {
        if self.input_stopped() {
            self.handoff.notice = Some("Приказ отклонён: идёт передача матча".into());
            return;
        }
        if self.side.is_none() || self.closing() || self.closed() {
            return;
        }
        self.outbox.push(ClientMsg::Commands { cmds });
    }

    /// Готовность служебной истории. Проверка хешей при подтверждении.
    pub fn migration_available(&self) -> bool {
        self.migration_eligible() && self.migration_error().is_none()
    }

    fn migration_eligible(&self) -> bool {
        (self.migration_committed() || (!self.connected && self.state == ClientState::Connecting))
            && !self.closing()
            && !self.closed()
            && self.migration.offered
            && self.handoff.can_promote()
    }

    /// Причина отказа при аварийном обрыве подходящей LAN-партии.
    pub fn migration_error(&self) -> Option<&str> {
        if !self.migration_eligible() {
            return None;
        }
        if self.bad_snapshot {
            return Some("Получен повреждённый снимок мира");
        }
        if self
            .world
            .as_ref()
            .is_some_and(|w| self.handoff.host_surrendered(w))
        {
            return Some("Ведущий выбыл из матча");
        }
        if self
            .world
            .as_ref()
            .is_some_and(|w| w.stage() == sim::MatchStage::Over)
        {
            return Some("Матч завершён");
        }
        self.migration.ready().err()
    }

    /// Вызывается только после явного подтверждения в потоке сессии.
    /// Старый архив остаётся доступным на случай ошибки bind/восстановления.
    pub fn prepare_migration(&self) -> Result<crate::MigrationRecovery, String> {
        if !self.migration_eligible() {
            return Err("Перенос недоступен: связь с хостом не потеряна или партия закрыта".into());
        }
        if let Some(reason) = self.migration_error() {
            return Err(reason.into());
        }
        let mut recovery = if self.migration_committed() {
            self.handoff.take_prepared()?
        } else {
            self.migration.prepare(self.world.as_ref())?
        };
        self.handoff.install(&mut recovery)?;
        Ok(recovery)
    }

    pub fn drain_outbox(&mut self) -> Vec<ClientMsg> {
        std::mem::take(&mut self.outbox)
    }

    pub fn state(&self) -> ClientState {
        self.state.clone()
    }

    /// Частота батчей в реальную секунду, объявленная хостом при входе.
    pub fn tick_rate(&self) -> u32 {
        self.tick_rate
    }

    /// Наша сторона (None до Welcome; SIDE_OBSERVER у наблюдателя).
    pub fn side(&self) -> Option<u8> {
        self.side
    }

    pub fn world(&self) -> Option<&World> {
        self.world.as_ref()
    }

    /// Мутабельный доступ к миру — для тестов десинка и дебаг-читов.
    /// Игровой код мир клиента не трогает: он собственность потока хоста.
    pub fn world_mut(&mut self) -> Option<&mut World> {
        self.world.as_mut()
    }

    /// Отставание от известной головы: сколько тиков лежит в очереди.
    pub fn lag_ticks(&self) -> u64 {
        self.batches.len() as u64
    }
}
