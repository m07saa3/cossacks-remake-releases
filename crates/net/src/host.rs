//! HostSession — авторитетный хост: единственный владелец порядка команд и
//! времени (ADR-0009). Чистая логика: часы приходят параметром `now_ms`,
//! байты ходят через outbox/on_msg — сокеты живут в бинарнике.
//!
//! Жизненный цикл тика: скриптованные команды сценария + команды клиентов →
//! батч → журнал → рассылка → `world.step`. Хеш-кольцо и чекпойнты — на
//! границах тиков (когда `world.tick == T`, между step'ами). Реджойн,
//! join-in-progress и лечение десинка — один механизм `send_state`.

use crate::migration::{MigrationPrefix, MIGRATION_ID};
use crate::protocol::{ClientMsg, HostMsg, Info};
use crate::transport::PeerId;
use crate::{
    CATCHUP_MAX, CHECKPOINT_PERIOD, HASH_PERIOD, MS_PER_TICK, PROTO_VERSION, SIDE_OBSERVER,
    SNAPSHOT_CHUNK,
};
use sim::replay::{Replay, REPLAY_VERSION};
use sim::snapshot::{save, state_hash};
use sim::{Command, World};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

mod handoff;
mod journal;
use journal::Journal;
pub use journal::ReplayCheckpoint;
#[cfg(test)]
mod local_tests;
#[cfg(test)]
mod migration_tests;

/// Ёмкость хеш-кольца: 64 × HASH_PERIOD = 2048 тиков истории — с запасом
/// покрывает окно догона (чекпойнт + хвост ≤ CHECKPOINT_PERIOD тиков).
const RING_CAP: usize = 64;
const SYNC_WINDOW: usize = 4 * (SNAPSHOT_CHUNK + 64);
/// ACK пакета renet освобождает память отправителя уже при приёме вне
/// очереди. Если пропущен первый фрагмент, остальные блоки ещё лежат у
/// клиента. Ограничиваем объём до подтверждённой выдачи сессии двумя МиБ.
const SNAPSHOT_FLIGHT: usize = 2 * 1024 * 1024 / SNAPSHOT_CHUNK;

/// Таймаут netcode 15 с плюс запас на обработку обрыва.
const REJOIN_WAIT_MS: u64 = 20_000;

struct Rejoin {
    side: u8,
    since: Option<u64>,
}

/// Конфиг хоста. `seed` дублирует сид мира: `World` его не раскрывает
/// (rng уже «разогнан»), а `sim::Replay` обязан его содержать.
#[derive(Clone, Debug, Default)]
pub struct HostConfig {
    pub seed: u64,
    /// Разрешить клиентам Command::Spawn за свою сторону (песочница
    /// редактора). В боевых сценариях спавн остаётся только у сценария.
    pub allow_spawn: bool,
    /// Стартовая расстановка партии сценария (`sim::Replay::start`). Хост её
    /// не применяет — мир приходит уже расставленным, — но обязан вернуть в
    /// записанный реплей: иначе переигровка матча началась бы без стартовых
    /// крестьян и разошлась бы на первом же тике.
    pub start: Option<sim::MatchStart>,
    /// Цвета сторон комнаты (`gMap.players[i].color`) в порядке сторон —
    /// хост раздаёт их каждому вошедшему в `Welcome`, как оригинал раздаёт
    /// строку слота `lanid,cid,team,color,ready` (`miscext2.script:2346`).
    /// Симуляции цвет не касается: в `World` он не едет и в state-hash не
    /// входит, это чистая раскраска клиента.
    pub colors: Vec<u8>,
}

/// Слот стороны сценария (side = owner юнитов стартового мира).
struct Slot {
    side: u8,
    /// Подключённый peer, занявший слот.
    peer: Option<PeerId>,
    /// Имя последнего владельца — ключ реджойна после обрыва.
    name: Option<String>,
}

/// Состояние подключённого peer'а.
struct Peer {
    name: String,
    /// Сторона слота или SIDE_OBSERVER.
    side: u8,
    /// Прошёл Hello и получил Welcome — участвует в рассылках.
    welcomed: bool,
    /// Один повтор по Hello на вход или лечение.
    snapshot_retried: bool,
    hello_hint: Option<u8>,
    rejoin: Option<Rejoin>,
    /// Голова на момент последнего send_state: НЕсовпавшие HashReport старше
    /// этой отметки игнорируются — это отчёты выброшенного мира в полёте.
    heal_floor: u64,
    sync: Option<SyncCursor>,
}

/// Чекпойнт: снапшот мира на границе тика `tick` (zstd level 1).
#[derive(Clone)]
struct Checkpoint {
    tick: u64,
    hash: u64,
    bytes: std::sync::Arc<[u8]>,
}

struct SyncCursor {
    waiting_for: Option<u64>,
    checkpoint: Checkpoint,
    chunk: usize,
    next_tick: u64,
    ended: bool,
}

pub struct HostSession {
    session: u64,
    upload: crate::replay_transfer::Upload,
    migration_upload: crate::replay_transfer::Upload,
    migration_retry_at: u64,
    /// Фактический сетевой темп и абсолютный лимит тиков (0 — без лимита).
    migration: Option<(u32, u64)>,
    migrated: bool,
    world: World,
    /// Неизменяемые исходные данные матча, общие для всех записей повтора.
    replay_start: Arc<Replay>,
    cfg: HostConfig,
    /// Скриптованные команды сценария (отсортированы по тику) — вливаются
    /// в батчи своих тиков наравне с клиентскими.
    scripted: Vec<(u64, Command)>,
    scripted_next: usize,
    /// Команды клиентов, назначенные на ближайший будущий тик.
    pending: Vec<Command>,
    /// Журнал батчей от тика 0: `journal[t]` — команды тика t.
    journal: Journal,
    /// Кольцо (tick, hash) хоста на тиках `% HASH_PERIOD == 0`.
    hash_ring: VecDeque<(u64, u64)>,
    checkpoint: Checkpoint,
    slots: Vec<Slot>,
    /// Сторона локального процесса закреплена до первого Hello.
    reserved_side: Option<u8>,
    /// Только последнее подтверждённое транспортом подключение процесса.
    local_peer: Option<PeerId>,
    /// Роль локального хоста из комнаты сохраняется при переподключении.
    local_observer: bool,
    /// Соединения, которые перешли из предматчевой комнаты без разрыва.
    room_sides: BTreeMap<PeerId, u8>,
    /// Только наблюдатели исходной комнаты. Имена переживают обрыв до Hello.
    room_observers: BTreeSet<String>,
    pub(crate) internet_names: Option<BTreeMap<PeerId, String>>,
    pub(crate) handoff: Option<handoff::Plan>,
    peers: BTreeMap<PeerId, Peer>,
    outbox: Vec<(PeerId, HostMsg)>,
    snapshot_serial: u64,
    /// Эпоха расписания соответствует первому тику этой сессии.
    epoch_ms: Option<u64>,
    first_tick: u64,
    schedule_shifts: u64,
}

impl HostSession {
    /// Хост стартует с мира на тике 0 (журнал и реплей — с начала матча).
    /// Сетевые слоты фиксируются на старте. Из владельцев живых юнитов
    /// или запасного списка сторон берём только игровые стороны без ИИ.
    pub fn new(world: World, scripted: Vec<(u64, Command)>, cfg: HostConfig) -> Self {
        let map = world.map.clone();
        Self::new_with_start_map(world, scripted, cfg, map)
    }

    /// Для мира, полученного через Replay::world, передать исходную Replay::map
    /// до применения стартовой расстановки.
    pub fn new_with_start_map(
        world: World,
        mut scripted: Vec<(u64, Command)>,
        cfg: HostConfig,
        start_map: sim::Map,
    ) -> Self {
        debug_assert_eq!(world.tick, 0, "хост ожидает мир на тике 0");
        let mut sides: Vec<u8> = world
            .units
            .iter()
            .filter(|u| u.alive)
            .map(|u| u.owner)
            .collect();
        sides.sort_unstable();
        sides.dedup();
        // Мир без юнитов (сценарий целиком в scripted-спавнах): стороны берём
        // из скриптованных Spawn — решение, иначе слотов не было бы вовсе.
        if sides.is_empty() {
            sides = scripted
                .iter()
                .filter_map(|(_, c)| match c {
                    Command::Spawn { owner, .. } => Some(*owner),
                    _ => None,
                })
                .collect();
            sides.sort_unstable();
            sides.dedup();
        }
        // Совсем пустой мир (песочница редактора): стандартные две стороны,
        // иначе слотов не было бы и подключиться не смог бы никто.
        if sides.is_empty() {
            sides = vec![0, 1];
        }
        // Роль определена до тика 0. Отсекаем ботов ПОСЛЕ всех запасных
        // источников сторон, иначе матч одних ИИ получит слоты песочницы.
        // Пустой список допустим — подключаться смогут только наблюдатели.
        let slots = sides
            .into_iter()
            .filter(|&side| (side as usize) < sim::MAX_PLAYERS && !world.is_bot(side))
            .map(|side| Slot {
                side,
                peer: None,
                name: None,
            })
            .collect();
        scripted.sort_by_key(|(t, _)| *t); // стабильная: порядок внутри тика сохранён
        let replay_start = Arc::new(Self::replay_start(&world, &cfg, start_map));
        let mut host = HostSession {
            session: 0,
            upload: Default::default(),
            migration_upload: Default::default(),
            migration_retry_at: 0,
            migration: None,
            migrated: false,
            checkpoint: Checkpoint {
                tick: 0,
                hash: 0,
                bytes: Default::default(),
            },
            world,
            replay_start,
            cfg,
            scripted,
            scripted_next: 0,
            pending: Vec::new(),
            journal: Journal::default(),
            hash_ring: VecDeque::new(),
            slots,
            reserved_side: None,
            local_peer: None,
            local_observer: false,
            room_sides: BTreeMap::new(),
            room_observers: BTreeSet::new(),
            internet_names: None,
            handoff: None,
            peers: BTreeMap::new(),
            outbox: Vec::new(),
            snapshot_serial: 0,
            epoch_ms: None,
            first_tick: 0,
            schedule_shifts: 0,
        };
        host.mark_boundary(); // hash + чекпойнт тика 0 — send_state готов сразу
        host
    }

    /// Проверить историю одиночного матча до открытия транспорта. Новый
    /// клиент получает чекпойнт головы, журнал остаётся полным с тика 0.
    pub fn resume_solo(
        replay: Replay,
        colors: Vec<u8>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, &'static str> {
        if replay.start.as_ref().is_none_or(|s| s.sandbox) {
            return Err("некорректная история партии");
        }
        let mut host = Self::from_replay_start(&replay, Vec::new(), colors, false)?;
        if host.slots.len() != 1 || host.slots[0].side != 0 {
            return Err("ожидался одиночный матч за сторону 0");
        }
        host.play_prefix(replay, &BTreeMap::new(), cancelled)?;
        host.finish_resume();
        Ok(host)
    }

    fn from_replay_start(
        replay: &Replay,
        scripted: Vec<(u64, Command)>,
        colors: Vec<u8>,
        allow_spawn: bool,
    ) -> Result<Self, &'static str> {
        if replay.version != REPLAY_VERSION
            || replay.commands.last().is_some_and(|c| c.0 >= replay.ticks)
            || !replay.commands.is_sorted_by_key(|c| c.0)
        {
            return Err("некорректная история партии");
        }
        Ok(Self::new_with_start_map(
            replay.world(),
            scripted,
            HostConfig {
                seed: replay.seed,
                start: replay.start.clone(),
                colors,
                allow_spawn,
            },
            replay.map.clone(),
        ))
    }

    fn play_prefix(
        &mut self,
        replay: Replay,
        checks: &BTreeMap<u64, u64>,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), &'static str> {
        self.verify_boundary(checks)?;
        let mut commands = replay.commands.into_iter().peekable();
        for tick in 0..replay.ticks {
            if cancelled() {
                return Err("загрузка отменена");
            }
            let mut batch = Vec::new();
            while let Some((_, command)) = commands.next_if(|c| c.0 == tick) {
                batch.push(command);
            }
            self.world.step(&batch);
            self.journal.push(batch);
            self.verify_boundary(checks)?;
        }
        let hash = state_hash(&self.world);
        if hash != replay.expected_hash {
            return Err("история команд не воспроизводит сохранённый мир");
        }
        Ok(())
    }

    fn verify_boundary(&self, checks: &BTreeMap<u64, u64>) -> Result<(), &'static str> {
        if checks
            .get(&self.world.tick)
            .is_some_and(|hash| *hash != state_hash(&self.world))
        {
            return Err("история переноса не совпала со сверенным состоянием");
        }
        Ok(())
    }

    fn finish_resume(&mut self) {
        let hash = state_hash(&self.world);
        self.first_tick = self.world.tick;
        // Первое сообщение клиента может сверять сам тик снимка.
        self.hash_ring.clear();
        if self.first_tick.is_multiple_of(HASH_PERIOD) {
            self.hash_ring.push_back((self.first_tick, hash));
        }
        self.make_checkpoint(hash);
    }

    /// LAN §3.2: воспроизведение от начала, включая полученный хвост, затем
    /// чистые сетевые очереди и локальный резерв за стороной преемника.
    pub(crate) fn resume_lan(
        prefix: MigrationPrefix,
        tail: Vec<Vec<Command>>,
        side: u8,
        roster: &BTreeMap<u8, String>,
        colors: Vec<u8>,
        checks: &BTreeMap<u64, u64>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, &'static str> {
        let MigrationPrefix {
            replay,
            slots,
            scripted,
            tick_rate,
            ticks,
            allow_spawn,
        } = prefix;
        let mut host = Self::from_replay_start(&replay, scripted, colors, allow_spawn)?;
        if !(2..=8).contains(&slots.len())
            || slots.iter().collect::<BTreeSet<_>>().len() != slots.len()
            || !slots.contains(&side)
            || slots.iter().any(|&s| {
                s as usize >= sim::MAX_PLAYERS || host.world.is_bot(s) || !roster.contains_key(&s)
            })
        {
            return Err("неверный состав сторон перенесённой партии");
        }
        host.slots = slots
            .into_iter()
            .map(|side| Slot {
                side,
                peer: None,
                name: roster.get(&side).cloned(),
            })
            .collect();
        host.play_prefix(replay, checks, &cancelled)?;
        for batch in tail {
            if cancelled() {
                return Err("загрузка отменена");
            }
            host.world.step(&batch);
            host.journal.push(batch);
            host.verify_boundary(checks)?;
        }
        if host.world.stage() == sim::MatchStage::Over || (ticks != 0 && host.world.tick >= ticks) {
            return Err("матч завершён");
        }
        host.scripted.retain(|(tick, _)| *tick >= host.world.tick);
        host.reserved_side = Some(side);
        host.migrated = true;
        host.migration = Some((tick_rate, ticks));
        host.finish_resume();
        Ok(host)
    }

    /// Фоновый догон продолжает ранее проверенную историю. Снимок нужен
    /// только на окончательной границе, перед запуском нового сервера.
    pub(crate) fn extend_migration(
        &mut self,
        tail: Vec<Vec<Command>>,
        checks: &BTreeMap<u64, u64>,
        finalizing: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), &'static str> {
        self.verify_boundary(checks)?;
        for batch in tail {
            if cancelled() {
                return Err("загрузка отменена");
            }
            self.world.step(&batch);
            self.journal.push(batch);
            self.verify_boundary(checks)?;
        }
        if finalizing {
            if self.world.stage() == sim::MatchStage::Over
                || self
                    .migration
                    .is_some_and(|(_, ticks)| ticks != 0 && self.world.tick >= ticks)
            {
                return Err("матч завершён");
            }
            self.scripted.retain(|(tick, _)| *tick >= self.world.tick);
            self.finish_resume();
        }
        Ok(())
    }

    /// Включает выдачу служебного префикса только гостю подходящей LAN-пары.
    /// Темп и лимит приходят из запуска сервера (ADR-0009, §23.12.2026).
    pub fn enable_lan_migration(&mut self, tick_rate: u32, ticks: u64) {
        self.migration = Some((tick_rate, ticks));
    }

    fn migration_allowed(&self, peer: PeerId) -> bool {
        if let Some(plan) = &self.handoff {
            return self.migration.is_some()
                && plan.candidate(peer)
                && self.world.stage() != sim::MatchStage::Over;
        }
        self.migration.is_some()
            && self.internet_names.is_none()
            && self.slots.len() == 2
            && !self.local_observer
            && self.local_peer != Some(peer)
            && self.world.stage() != sim::MatchStage::Over
            && self
                .peers
                .get(&peer)
                .is_some_and(|p| p.welcomed && p.side != SIDE_OBSERVER)
    }

    /// Вызывать при создании встроенного LAN-хоста до начала приёма соединений.
    pub fn with_local_host(mut self) -> Self {
        self.reserved_side.get_or_insert(0);
        self
    }

    // ---- транспортные события -------------------------------------------

    pub fn on_connect(&mut self, peer: PeerId) {
        self.register_peer(peer, false);
    }

    /// В комнате состав задан явно. Эвристика по живым юнитам в тик 0
    /// теряет слоты без стартовых юнитов, в том числе после пустой строки.
    pub(crate) fn bind_room(
        &mut self,
        members: BTreeMap<PeerId, (u8, String)>,
        local_plays: bool,
    ) -> std::io::Result<()> {
        if self.reserved_side != Some(0) || !self.peers.is_empty() || self.world.tick != 0 {
            return Err(std::io::Error::other(
                "комната требует новый встроенный хост",
            ));
        }
        if let Some(start) = &self.cfg.start {
            self.slots = start
                .slots
                .iter()
                .zip(&start.bots)
                .filter(|(s, bot)| bot.is_none() && !self.world.is_bot(**s))
                .map(|(&side, _)| Slot {
                    side,
                    peer: None,
                    name: None,
                })
                .collect();
        }
        if (local_plays && !self.slots.iter().any(|s| s.side == 0))
            || members.values().any(|&(side, _)| {
                side != SIDE_OBSERVER && (side == 0 || !self.slots.iter().any(|s| s.side == side))
            })
        {
            return Err(std::io::Error::other("состав комнаты не совпал с партией"));
        }
        self.local_observer = !local_plays;
        for (p, (side, name)) in members {
            if side == SIDE_OBSERVER {
                self.room_observers.insert(name);
            } else if let Some(slot) = self.slots.iter_mut().find(|s| s.side == side) {
                slot.name = Some(name);
            }
            self.on_connect(p);
            self.room_sides.insert(p, side);
        }
        Ok(())
    }

    /// Вызывает только транспорт после проверки локальной пары сокет/peer.
    pub(crate) fn register_peer(&mut self, peer: PeerId, local: bool) {
        if self.reserved_side.is_some() && local && self.local_peer != Some(peer) {
            // Реконнект может опередить таймаут старого UDP-соединения.
            if let Some(old) = self.local_peer.take() {
                self.drop_peer(old);
            }
            self.local_peer = Some(peer);
        }
        // Слот не выдаём до Hello: имя и версии неизвестны.
        self.peers.entry(peer).or_insert(Peer {
            name: String::new(),
            side: SIDE_OBSERVER,
            welcomed: false,
            snapshot_retried: false,
            hello_hint: None,
            rejoin: None,
            heal_floor: 0,
            sync: None,
        });
    }

    pub fn on_disconnect(&mut self, peer: PeerId) {
        let reserved = self.room_sides.remove(&peer);
        self.drop_peer(peer);
        // Bye мог прийти раньше и очистить peer, оставив резерв комнаты.
        if let Some(side) = reserved {
            self.resume_guest(side);
        }
    }

    /// Идентификатор выдаёт сервер один раз до первого подключения.
    pub fn set_session_id(&mut self, session: u64) {
        self.session = session;
    }

    pub fn guests(&self) -> impl Iterator<Item = PeerId> + '_ {
        self.peers
            .iter()
            .filter_map(|(&id, p)| (p.welcomed && Some(id) != self.local_peer).then_some(id))
    }

    pub(crate) fn syncing(&self, peer: PeerId) -> bool {
        self.peers.get(&peer).is_some_and(|p| p.sync.is_some())
    }

    pub fn on_msg(&mut self, peer: PeerId, msg: ClientMsg) {
        match msg {
            ClientMsg::Handoff(request) => self.handoff_request(peer, request),
            ClientMsg::Hello { session: None, .. }
                if self.migrated
                    && self.internet_names.is_some()
                    && self.local_peer != Some(peer) =>
            {
                self.outbox.push((
                    peer,
                    HostMsg::Refuse {
                        reason: "Нужен идентификатор матча".into(),
                    },
                ));
            }
            ClientMsg::ClosedAck => {}
            ClientMsg::SnapshotAck { serial } => {
                if let Some(sync) = self.peers.get_mut(&peer).and_then(|p| p.sync.as_mut()) {
                    if sync.waiting_for == Some(serial) {
                        sync.waiting_for = None;
                    }
                }
            }
            ClientMsg::Hello {
                session: Some(id), ..
            } if id != self.session => {
                self.outbox.push((
                    peer,
                    HostMsg::Refuse {
                        reason: "Матч уже закрыт".into(),
                    },
                ));
            }
            ClientMsg::Hello {
                session: _,
                proto,
                replay_version,
                name,
                side_hint,
            } => self.hello(peer, proto, replay_version, name, side_hint),
            ClientMsg::Commands { cmds } => self.commands(peer, cmds),
            ClientMsg::Resync => {
                if self.peers.get(&peer).is_some_and(|p| p.welcomed) {
                    self.send_state(peer);
                }
            }
            ClientMsg::HashReport { tick, hash } => self.hash_report(peer, tick, hash),
            ClientMsg::ReplayRequest { id: 0 } => {}
            ClientMsg::ReplayRequest { id } if id & MIGRATION_ID != 0 => {
                if self.migration_allowed(peer) {
                    let msg = if self.migration_upload.busy()
                        || self.migration_upload.now() < self.migration_retry_at
                    {
                        HostMsg::ReplayError {
                            id,
                            reason: "История переноса уже передаётся".into(),
                        }
                    } else {
                        let (tick_rate, ticks) = self.migration.unwrap();
                        let prefix = MigrationPrefix {
                            replay: self.replay(),
                            slots: self.slots.iter().map(|s| s.side).collect(),
                            scripted: self.scripted[self.scripted_next..].to_vec(),
                            tick_rate,
                            ticks,
                            allow_spawn: self.cfg.allow_spawn,
                        };
                        let msg = self.migration_upload.start_value(peer, id, &prefix);
                        if matches!(msg, HostMsg::ReplayError { .. }) {
                            self.migration_retry_at =
                                self.migration_upload.now().saturating_add(60_000);
                            self.migration_too_large();
                        }
                        msg
                    };
                    self.outbox.push((peer, msg));
                }
            }
            ClientMsg::ReplayRequest { id } => {
                if self.peers.get(&peer).is_some_and(|p| p.welcomed) {
                    let msg = if self.upload.busy() {
                        HostMsg::ReplayError {
                            id,
                            reason: "Хост уже записывает повтор. Повторите позже".into(),
                        }
                    } else {
                        let replay = self.replay();
                        self.upload.start(peer, id, &replay)
                    };
                    self.outbox.push((peer, msg));
                }
            }
            ClientMsg::ReplayAck { id, offset } => {
                let upload = if id & MIGRATION_ID != 0 {
                    &mut self.migration_upload
                } else {
                    &mut self.upload
                };
                if let Some(msg) = upload.ack(peer, id, offset) {
                    self.outbox.push((peer, msg));
                }
            }
            ClientMsg::Bye => self.drop_peer(peer),
        }
    }

    // ---- рукопожатие и слоты --------------------------------------------

    fn hello(
        &mut self,
        peer: PeerId,
        proto: u32,
        replay_version: u32,
        name: String,
        side_hint: Option<u8>,
    ) {
        if !self.peers.contains_key(&peer) {
            // Hello без Connected (бинарник обязан звать on_connect) — считаем
            // подключением: терпимость к порядку событий транспорта.
            self.on_connect(peer);
        }
        // Повтор не продлевает ожидание и не меняет его цель.
        if self.peers[&peer].rejoin.is_some() {
            return;
        }
        // Повторное приветствие не меняет сторону и не занимает второй слот.
        if self.peers[&peer].welcomed {
            let p = self.peers.get_mut(&peer).unwrap();
            if !p.snapshot_retried
                && side_hint == p.hello_hint
                && proto == PROTO_VERSION
                && replay_version == REPLAY_VERSION
                && name == p.name
            {
                p.snapshot_retried = true;
                self.send_state(peer);
            }
            return;
        }
        if proto != PROTO_VERSION {
            self.outbox.push((
                peer,
                HostMsg::Refuse {
                    reason: format!("протокол {proto}, хост ждёт {PROTO_VERSION}"),
                },
            ));
            return;
        }
        if replay_version != REPLAY_VERSION {
            self.outbox.push((
                peer,
                HostMsg::Refuse {
                    reason: format!("версия реплея {replay_version}, хост ждёт {REPLAY_VERSION}"),
                },
            ));
            return;
        }

        // Internet tickets identify the participant independently of their
        // per-connection peer ID. Never accept a different name or side hint.
        if let Some(names) = &self.internet_names {
            if self.local_peer == Some(peer)
                && self
                    .handoff
                    .as_ref()
                    .is_some_and(|p| p.local_name() != name)
                || self.local_peer != Some(peer)
                    && (names.get(&(peer >> 8)) != Some(&name) || side_hint.is_some())
            {
                self.outbox.push((
                    peer,
                    HostMsg::Refuse {
                        reason: "Нужно приглашение и имя участника комнаты".into(),
                    },
                ));
                return;
            }
        }
        if let Some(plan) = &self.handoff {
            if let Some(side) = plan.remote_side(peer) {
                if side != SIDE_OBSERVER && !self.room_sides.contains_key(&peer) {
                    let occupied = self
                        .slots
                        .iter()
                        .any(|slot| slot.side == side && slot.peer.is_some())
                        || self.room_sides.values().any(|s| *s == side);
                    if !occupied {
                        self.room_sides.insert(peer, side);
                    }
                } else if side == SIDE_OBSERVER {
                    self.room_sides.insert(peer, side);
                }
            }
        }
        // Встроенный LAN. Участники комнаты уже договорились о ролях,
        // а локальный игрок может носить то же имя, что и гость.
        if self.reserved_side.is_some()
            && self.local_peer != Some(peer)
            && !self.room_sides.contains_key(&peer)
            && side_hint.is_none()
        {
            let mut matching = self
                .slots
                .iter()
                .filter(|s| Some(s.side) != self.reserved_side && s.name.as_deref() == Some(&name));
            if let Some(slot) = matching.next() {
                if matching.next().is_some() || self.room_observers.contains(&name) {
                    self.outbox.push((
                        peer,
                        HostMsg::Refuse {
                            reason: "несколько участников с этим именем, укажите сторону".into(),
                        },
                    ));
                    return;
                }
                if slot.peer.is_some() || self.room_sides.values().any(|&s| s == slot.side) {
                    if self
                        .peers
                        .values()
                        .any(|p| p.rejoin.as_ref().is_some_and(|r| r.side == slot.side))
                    {
                        self.outbox.push((
                            peer,
                            HostMsg::Refuse {
                                reason: "игрок с этим именем уже переподключается".into(),
                            },
                        ));
                    } else {
                        let p = self.peers.get_mut(&peer).unwrap();
                        p.name = name;
                        p.rejoin = Some(Rejoin {
                            side: slot.side,
                            since: None,
                        });
                    }
                    return;
                }
            } else if self.room_observers.contains(&name) {
                self.welcome(peer, name, None, SIDE_OBSERVER);
                return;
            }
        }
        let side = match self.assign_slot(peer, &name, side_hint) {
            Ok(side) => side,
            Err(reason) => {
                self.outbox.push((peer, HostMsg::Refuse { reason }));
                return;
            }
        };

        self.welcome(peer, name, side_hint, side);
    }

    fn welcome(&mut self, peer: PeerId, name: String, side_hint: Option<u8>, side: u8) {
        let head = self.world.tick;
        if let Some(p) = self.peers.get_mut(&peer) {
            p.name = name.clone();
            p.side = side;
            p.welcomed = true;
            p.hello_hint = side_hint;
            p.heal_floor = head;
        }
        self.outbox.push((
            peer,
            HostMsg::Welcome {
                session: self.session,
                side,
                tick_rate: self.migration.map_or(sim::TICK_RATE, |(rate, _)| rate),
                colors: self.cfg.colors.clone(),
                roster: self
                    .slots
                    .iter()
                    .filter_map(|slot| Some((slot.side, slot.name.clone()?)))
                    .collect(),
            },
        ));
        if self.migration_allowed(peer) && self.handoff.is_none() {
            self.outbox.push((peer, HostMsg::MigrationAvailable));
        }
        self.handoff_welcome(peer);
        // Вход, реджойн и наблюдатель — один механизм: снапшот + хвост.
        self.send_state(peer);
        let joined = Info::Joined { name, side };
        self.broadcast_info(joined, Some(peer));
    }

    /// Выдача стороны по контракту m2-net.md. Решения сверх контракта:
    /// - hint на несуществующую сторону → Refuse (опечатка конфига виднее сразу);
    /// - hint на брошенный слот с ЧУЖИМ именем → слот отдаём (явное желание);
    /// - без hint брошенные слоты других имён не раздаются (ждут владельца),
    ///   своё имя находит свой слот (реджойн без hint тоже работает).
    fn assign_slot(
        &mut self,
        peer: PeerId,
        name: &str,
        side_hint: Option<u8>,
    ) -> Result<u8, String> {
        let side_hint = if self.local_peer == Some(peer) {
            if self.local_observer {
                return Ok(SIDE_OBSERVER);
            }
            self.reserved_side
        } else if let Some(&side) = self.room_sides.get(&peer) {
            // Нельзя подменить согласованную сторону посредством Hello.
            if side == SIDE_OBSERVER {
                self.room_observers.insert(name.to_owned());
                return Ok(SIDE_OBSERVER);
            }
            Some(side)
        } else {
            if self.reserved_side.is_some() && side_hint == self.reserved_side {
                return Err(format!(
                    "сторона {} зарезервирована хостом",
                    side_hint.unwrap()
                ));
            }
            side_hint
        };
        let reserved = |side| {
            self.room_sides
                .iter()
                .any(|(&p, &s)| s == side && p != peer)
        };
        let available =
            |s: &Slot| s.peer.is_none() && Some(s.side) != self.reserved_side && !reserved(s.side);
        match side_hint {
            Some(h) => {
                let Some(slot) = self.slots.iter_mut().find(|s| s.side == h) else {
                    return Err(format!("стороны {h} нет в сценарии"));
                };
                if slot.peer.is_some() || reserved(h) {
                    return Err(format!("сторона {h} занята живым игроком"));
                }
                if self.migrated && slot.name.as_deref() != Some(name) {
                    return Err(format!("сторона {h} закреплена за прежним игроком"));
                }
                slot.peer = Some(peer);
                slot.name = Some(name.to_string());
                Ok(h)
            }
            None => {
                // 1) реджойн по имени; 2) первая свободная безымянная;
                // 3) наблюдатель.
                if let Some(slot) = self
                    .slots
                    .iter_mut()
                    .find(|s| available(s) && s.name.as_deref() == Some(name))
                {
                    slot.peer = Some(peer);
                    return Ok(slot.side);
                }
                if let Some(slot) = self
                    .slots
                    .iter_mut()
                    .find(|s| available(s) && s.name.is_none())
                {
                    slot.peer = Some(peer);
                    slot.name = Some(name.to_string());
                    return Ok(slot.side);
                }
                Ok(SIDE_OBSERVER)
            }
        }
    }

    /// Обрыв/Bye: слот остаётся за именем (реджойн), остальным — Left.
    fn drop_peer(&mut self, peer: PeerId) {
        self.upload.disconnect(peer);
        self.migration_upload.disconnect(peer);
        if self.local_peer == Some(peer) {
            self.local_peer = None;
        }
        let Some(p) = self.peers.remove(&peer) else {
            return; // Bye + Disconnected приходят парой — второй вызов пуст
        };
        if !p.welcomed {
            return;
        }
        if let Some(slot) = self.slots.iter_mut().find(|s| s.peer == Some(peer)) {
            slot.peer = None;
        }
        self.broadcast_info(
            Info::Left {
                name: p.name,
                side: p.side,
            },
            None,
        );
        self.resume_guest(p.side);
    }

    fn resume_guest(&mut self, side: u8) {
        if self.room_sides.values().any(|&s| s == side) {
            return;
        }
        let Some((&peer, p)) = self
            .peers
            .iter_mut()
            .find(|(_, p)| p.rejoin.as_ref().is_some_and(|r| r.side == side))
        else {
            return;
        };
        // Пока ждали, участник мог прислать первое Hello с другим именем.
        p.rejoin = None;
        let mut matching = self
            .slots
            .iter_mut()
            .filter(|s| Some(s.side) != self.reserved_side && s.name.as_ref() == Some(&p.name));
        let Some(slot) = matching.next().filter(|s| {
            s.side == side
                && s.peer.is_none()
                && matching.next().is_none()
                && !self.room_observers.contains(&p.name)
        }) else {
            self.outbox.push((
                peer,
                HostMsg::Refuse {
                    reason: "имя не определяет сторону, укажите её явно".into(),
                },
            ));
            return;
        };
        slot.peer = Some(peer);
        let name = std::mem::take(&mut p.name);
        self.welcome(peer, name, None, side);
    }

    // ---- команды и hash-сверка ------------------------------------------

    /// Команды клиента: валидация «только своими юнитами» на текущей голове;
    /// невалидная команда дропается целиком, остальные из пачки — живут.
    fn commands(&mut self, peer: PeerId, cmds: Vec<Command>) {
        let Some(p) = self.peers.get(&peer) else {
            return;
        };
        if !p.welcomed || p.side == SIDE_OBSERVER {
            return; // наблюдатель и непредставившиеся не командуют
        }
        let side = p.side;
        for mut cmd in cmds {
            if self.command_valid(&cmd, side) {
                // WriteUpgrade выходит из обоих циклов при первом совпадении
                // с конца (writeupgrade.inc:29-69). Приводим порядок поиска
                // к локальной команде до записи батча, чтобы учитывать также
                // предыдущие команды этого тика.
                if let Command::CancelUnitUpgrade { units, .. } = &mut cmd {
                    units.reverse();
                }
                self.pending.push(cmd);
            }
        }
    }

    /// Все юниты команды существуют и принадлежат стороне отправителя.
    /// Spawn от клиентов запрещён: мир строит сценарий хоста.
    fn command_valid(&self, cmd: &Command, side: u8) -> bool {
        let owned = |ids: &[sim::UnitId]| {
            ids.iter()
                .all(|id| self.world.unit(*id).is_some_and(|u| u.owner == side))
        };
        match cmd {
            // Постановка зданий — тот же режим доверия, что и Spawn:
            // разрешена только в песочнице редактора и только за себя.
            Command::Spawn { owner, .. } | Command::PlaceBuilding { owner, .. } => {
                self.cfg.allow_spawn && *owner == side
            }
            // Заказ постройки крестьянами — обычный игровой приказ (в отличие
            // от редакторского PlaceBuilding): за себя и своими юнитами.
            Command::Construct {
                owner, builders, ..
            } => *owner == side && owned(builders),
            Command::Move { units, .. }
            | Command::Gather { units, .. }
            | Command::Stop { units }
            | Command::ClearOrders { units }
            | Command::StandGround { units, .. }
            | Command::SearchEnemy { units, .. }
            // Смена стойки (guard/runaway) — обычный приказ поведения, как
            // StandGround/SearchEnemy: только своими юнитами.
            | Command::SetStance { units, .. }
            | Command::Rotate { units, .. }
            // Смена строя готового отряда: своими юнитами. Что юнит состоит в
            // отряде и что отряд того же владельца, проверяет ядро.
            | Command::SetSquadFormation { units, .. }
            // Пополнение и роспуск отряда: своими юнитами. Какой именно отряд
            // возьмётся (первый по индексу) и что его владелец тот же самый,
            // решает ядро.
            | Command::FillSquad { units }
            | Command::DisbandSquad { units } => owned(units),
            // Shift-приказ (в хвост очереди): юниты свои, а цель, если она
            // есть, обязана существовать — те же правила, что у обычных
            // Move/Attack/Gather, просто в одном варианте.
            Command::Enqueue { units, order } => {
                owned(units)
                    && match order {
                        sim::OrderRequest::Attack { target } => self.world.target_alive(*target),
                        sim::OrderRequest::Move { .. }
                        | sim::OrderRequest::Gather { .. }
                        // Обстрел точки цели не несёт вовсе (`ftarget := 0`,
                        // player.script:2471): проверять нечего.
                        | sim::OrderRequest::AttackPoint { .. } => true,
                        // Охрана: цель обязана существовать — как у Attack
                        // (`ftarget := trgHnd`, player.script:2443).
                        sim::OrderRequest::Guard { target } => self.world.target_alive(*target),
                        // Shift по зданию — те же правила, что у одноимённых
                        // команд без Shift: стройка и ремонт требуют лишь
                        // существования цели (владельца сверяет ядро), вход в
                        // шахту — своего здания, закладка — своего слота.
                        sim::OrderRequest::Build { target }
                        | sim::OrderRequest::Repair { target } => {
                            self.world.building(*target).is_some()
                        }
                        sim::OrderRequest::GoInside { target } => self
                            .world
                            .building(*target)
                            .is_some_and(|b| b.owner == side),
                        sim::OrderRequest::Construct { owner, .. } => *owner == side,
                        // Высадка цели не несёт; посадка — на СВОЙ паром
                        // (владельца сверяет и ядро, `transport::can_board`).
                        sim::OrderRequest::Landing { .. } => true,
                        sim::OrderRequest::Board { target } => self
                            .world
                            .unit(*target)
                            .is_some_and(|u| u.owner == side),
                    }
            }
            // Снос по `Del`: сторона своя, юниты свои. Здания ядро проверяет
            // само (`sim::demolish::run` отбрасывает чужое), а хосту хватает
            // отсечь подделку `owner` — как у `Construct`.
            Command::Demolish { owner, units, .. } => *owner == side && owned(units),
            // Десант (N-K81b): юниты свои; паром посадки — тоже свой.
            Command::Landing { units, .. } | Command::UnloadAll { units } => owned(units),
            Command::UpgradeUnit { units, .. } | Command::CancelUnitUpgrade { units, .. } => {
                owned(units)
            }
            Command::Board { units, target } => {
                owned(units) && self.world.unit(*target).is_some_and(|u| u.owner == side)
            }
            // Приказ атаки: юниты свои, цель существует. Что цель вражеская и
            // что оружие берёт её материал, решает ядро (`_unit_CanKill`).
            Command::Attack { units, target } => {
                owned(units) && self.world.target_alive(*target)
            }
            // Обстрел точки: юниты свои, точка не валидируется — её у
            // оригинала тоже никто не проверяет (`fposx/fposz` едут как есть,
            // player.script:2474-2475), а гейт `bartprepare` решает ядро.
            Command::AttackPoint { units, .. } => owned(units),
            // Охрана: юниты свои, цель существует. Что цель не вражеская, что
            // юнит не `bcapture` и что охранников не больше двух — решает ядро
            // (`crate::guard::recipients`).
            Command::Guard { units, target } => owned(units) && self.world.target_alive(*target),
            // Обстрел точки ЗДАНИЕМ (кирпич N-K84): постройки свои, точка не
            // валидируется — как и у юнитского варианта; гейт `bartprepare`
            // (player.script:2456) решает ядро.
            Command::AttackPointBuildings { buildings, .. } => buildings
                .iter()
                .all(|id| self.world.building(*id).is_some_and(|b| b.owner == side)),
            // «Атаковать»/«Не атаковать» ЗДАНИЯМ (кирпич N-K112): постройки
            // свои; что флаг читает одна башня, решает ядро.
            Command::SearchEnemyBuildings { buildings, .. } => buildings
                .iter()
                .all(|id| self.world.building(*id).is_some_and(|b| b.owner == side)),
            // «Стоп» ЗДАНИЯМ (кирпич N-K117): постройки свои. Что приказ
            // слушает одна лишь башня (`readstop.inc:19-20`), решает ядро.
            Command::StopBuildings { buildings } => buildings
                .iter()
                .all(|id| self.world.building(*id).is_some_and(|b| b.owner == side)),
            // Створки ворот двигает только владелец.
            Command::Gate { buildings, .. } => buildings
                .iter()
                .all(|id| self.world.building(*id).is_some_and(|b| b.owner == side)),
            // Достроить существующий недострой: юниты — свои, здание должно
            // существовать (владельца сверяет ядро: строить чужое нельзя).
            Command::Build { units, target } => {
                owned(units) && self.world.building(*target).is_some()
            }
            Command::FormSquad {
                officer,
                drummer,
                soldiers,
                ..
            } => owned(&[*officer, *drummer]) && owned(soldiers),
            // Сборка отряда радиусом (кирпич N-K88): проверять нечего, кроме
            // «офицер — твой». Состав ядро набирает само и только среди юнитов
            // ЭТОГО игрока (`TObj.pl = plInd`, unit.script:6221), тип рядового
            // и маску сверяет запись строя (`World::assemble_squad`).
            Command::AssembleSquad { officer, .. } => owned(&[*officer]),
            // Найм и точка сбора: здания должны существовать и принадлежать
            // отправителю (ядро дополнительно проверяет достроенность и
            // таблицу найма класса).
            Command::Produce { buildings, .. }
            | Command::CancelProduce { buildings, .. }
            | Command::SetRally { buildings, .. }
            // Шахта и апгрейды — те же правила: постройки свои, юниты свои.
            | Command::ExitUnits { buildings, .. }
            | Command::Upgrade { buildings, .. }
            | Command::CancelUpgrade { buildings }
            | Command::SeedField { buildings } => buildings
                .iter()
                .all(|id| self.world.building(*id).is_some_and(|b| b.owner == side)),
            Command::GoInside { units, target } => {
                owned(units)
                    && self
                        .world
                        .building(*target)
                        .is_some_and(|b| b.owner == side)
            }
            // Обмен на рынке: адресат сделки — владелец рынка, поэтому
            // достаточно проверить, что рынок существует и он твой. Что это
            // именно рынок, что он достроен и что объём положителен, решает
            // ядро (`sim::market::check`) — второй копии правил здесь быть
            // не должно.
            Command::Trade { market, .. } => self
                .world
                .building(*market)
                .is_some_and(|b| b.owner == side),
            // Сдаться можно только за себя: команда несёт слот, а не берётся
            // из соединения, поэтому подмену обязан отсечь хост.
            Command::Surrender { owner } => *owner == side,
            // Постройка стены — обычный игровой приказ, как Construct: за себя
            // и своими крестьянами. Что класс — стена, что нация подменит
            // вариант и что каждая клетка проходит проверку места, решает ядро.
            Command::BuildWall {
                owner, builders, ..
            } => *owner == side && owned(builders),
            // Передача ресурсов союзнику: отправитель — сам игрок (слот несёт
            // команда, а не берётся из соединения, значит подмену отсекает
            // хост). Что получатель — союзник и что сумма клипуется, решает
            // клиентская панель и ядро.
            Command::TransferResources { from, .. } => *from == side,
            // Ремонт своего здания крестьянами: юниты свои, здание существует
            // (владельца и «достроено и повреждено» сверяет ядро).
            Command::Repair { units, target } => {
                owned(units) && self.world.building(*target).is_some()
            }
        }
    }

    /// Сверка hash-репорта с кольцом. Расхождение → Desync + лечение тем же
    /// send_state. Тик старше кольца — игнор (клиент безнадёжно отстал бы от
    /// окна догона задолго до этого).
    fn hash_report(&mut self, peer: PeerId, tick: u64, hash: u64) {
        let Some(p) = self.peers.get(&peer) else {
            return;
        };
        if !p.welcomed {
            return;
        }
        let Some((_, expect)) = self.hash_ring.iter().find(|(t, _)| *t == tick) else {
            return;
        };
        if *expect == hash {
            return;
        }
        if tick < p.heal_floor {
            return; // отчёт мира, который мы уже заменили снапшотом
        }
        self.outbox
            .push((peer, HostMsg::Info(Info::Desync { tick })));
        self.outbox.push((peer, HostMsg::Info(Info::Healing)));
        self.peers.get_mut(&peer).unwrap().snapshot_retried = false;
        self.send_state(peer);
    }

    // ---- время и тики ----------------------------------------------------

    /// Тики по расписанию 20 Гц от момента первого advance. За вызов — не
    /// больше CATCHUP_MAX тиков; больший дрейф сдвигает расписание (счётчик
    /// `schedule_shifts` — бинарнику для лога).
    pub fn advance(&mut self, now_ms: u64) {
        self.advance_with_network_time(now_ms, now_ms);
    }

    /// Сетевые таймауты продолжают идти даже на паузе матча.
    pub fn advance_with_network_time(&mut self, now_ms: u64, network_ms: u64) {
        self.upload.poll(network_ms);
        self.migration_upload.poll(network_ms);
        for (&peer, p) in &mut self.peers {
            if let Some(r) = &mut p.rejoin {
                let since = *r.since.get_or_insert(network_ms);
                if network_ms.saturating_sub(since) >= REJOIN_WAIT_MS {
                    self.outbox.push((
                        peer,
                        HostMsg::Refuse {
                            reason: format!("сторона {} занята, выберите другое имя", r.side),
                        },
                    ));
                    p.rejoin = None;
                }
            }
        }
        let epoch = *self.epoch_ms.get_or_insert(now_ms);
        // Новая партия сразу исполняет тик 0. Восстановленная уже на
        // границе тика: на паузе оставляем её ровно в моменте сохранения.
        let initial = u64::from(self.first_tick == 0);
        let target = now_ms.saturating_sub(epoch) / MS_PER_TICK + initial;
        let elapsed_ticks = self.world.tick - self.first_tick;
        let mut due = target.saturating_sub(elapsed_ticks);
        if due > CATCHUP_MAX {
            // Сдвиг эпохи: после CATCHUP_MAX тиков окажемся точно в расписании.
            self.epoch_ms = Some(now_ms - (elapsed_ticks + CATCHUP_MAX - initial) * MS_PER_TICK);
            self.schedule_shifts += 1;
            due = CATCHUP_MAX;
        }
        if let Some((_, limit)) = self.migration {
            if limit != 0 {
                due = due.min(limit.saturating_sub(self.world.tick));
            }
        }
        for _ in 0..due {
            self.step_once();
        }
    }

    /// Один тик: батч (скриптованные + клиентские) → журнал → рассылка → step.
    fn step_once(&mut self) {
        let t = self.world.tick;
        let mut cmds: Vec<Command> = Vec::new();
        while self
            .scripted
            .get(self.scripted_next)
            .is_some_and(|(st, _)| *st <= t)
        {
            let (st, c) = &self.scripted[self.scripted_next];
            if *st == t {
                cmds.push(c.clone());
            }
            self.scripted_next += 1;
        }
        // Порядок в батче: сценарий, затем клиенты в порядке прихода (решение).
        cmds.append(&mut self.pending);

        debug_assert_eq!(self.journal.len() as u64, t, "журнал без дыр от тика 0");
        let batch = HostMsg::Batch {
            tick: t,
            cmds: cmds.clone(),
        };
        let listeners: Vec<PeerId> = self
            .peers
            .iter()
            .filter(|(_, p)| p.welcomed && p.sync.is_none())
            .map(|(id, _)| *id)
            .collect();
        for peer in listeners {
            self.outbox.push((peer, batch.clone()));
        }

        self.world.step(&cmds);
        self.journal.push(cmds);
        self.mark_boundary();
    }

    /// На границе тика (`world.tick == T`, между step'ами): hash в кольцо,
    /// каждые CHECKPOINT_PERIOD — чекпойнт (снапшот + zstd level 1).
    fn mark_boundary(&mut self) {
        let t = self.world.tick;
        if !t.is_multiple_of(HASH_PERIOD) {
            return;
        }
        let hash = state_hash(&self.world);
        self.hash_ring.push_back((t, hash));
        if self.hash_ring.len() > RING_CAP {
            self.hash_ring.pop_front();
        }
        if t.is_multiple_of(CHECKPOINT_PERIOD) {
            self.make_checkpoint(hash);
        }
    }

    fn make_checkpoint(&mut self, hash: u64) {
        let raw = save(&self.world).expect("сериализация мира не должна падать");
        let bytes = zstd::stream::encode_all(&raw[..], 1).expect("zstd encode не должен падать");
        self.checkpoint = Checkpoint {
            tick: self.world.tick,
            hash,
            bytes: bytes.into(),
        };
    }

    // ---- send_state: вход = реджойн = лечение ----------------------------

    /// Снапшот последнего чекпойнта чанками + хвост батчей до головы.
    /// Дальше peer живёт на общем потоке батчей — шов бесшовный, т.к.
    /// транспорт reliable-ordered.
    fn send_state(&mut self, peer: PeerId) {
        let total = self.checkpoint.bytes.len();
        self.outbox.push((
            peer,
            HostMsg::SnapshotBegin {
                tick: self.checkpoint.tick,
                total_bytes: total as u64,
                chunks: total.div_ceil(SNAPSHOT_CHUNK) as u32,
            },
        ));
        if let Some(p) = self.peers.get_mut(&peer) {
            p.heal_floor = self.world.tick;
            p.sync = Some(SyncCursor {
                waiting_for: None,
                checkpoint: self.checkpoint.clone(),
                chunk: 0,
                next_tick: self.checkpoint.tick,
                ended: false,
            });
        }
    }

    fn broadcast_info(&mut self, info: Info, except: Option<PeerId>) {
        let listeners: Vec<PeerId> = self
            .peers
            .iter()
            .filter(|(id, p)| p.welcomed && Some(**id) != except)
            .map(|(id, _)| *id)
            .collect();
        for peer in listeners {
            self.outbox.push((peer, HostMsg::Info(info.clone())));
        }
    }

    // ---- наружу ----------------------------------------------------------

    pub fn drain_outbox(&mut self) -> Vec<(PeerId, HostMsg)> {
        self.drain_with_capacity(false, |_| (usize::MAX, usize::MAX))
    }

    pub fn drain_udp(&mut self, transport: &crate::UdpServerTransport) -> Vec<(PeerId, HostMsg)> {
        self.drain_with_capacity(true, |peer| transport.sync_capacity(peer))
    }

    fn drain_with_capacity(
        &mut self,
        ordered_ack: bool,
        available: impl Fn(PeerId) -> (usize, usize),
    ) -> Vec<(PeerId, HostMsg)> {
        let mut out = std::mem::take(&mut self.outbox);
        for (&peer, p) in &mut self.peers {
            let Some(sync) = p.sync.as_mut() else {
                continue;
            };
            if sync.waiting_for.is_some() {
                continue;
            }
            let (snapshot_capacity, channel_capacity) = available(peer);
            let mut budget = snapshot_capacity.min(SYNC_WINDOW);
            let cp = &sync.checkpoint;
            while budget >= SNAPSHOT_CHUNK + 64 && sync.chunk * SNAPSHOT_CHUNK < cp.bytes.len() {
                let start = sync.chunk * SNAPSHOT_CHUNK;
                let end = (start + SNAPSHOT_CHUNK).min(cp.bytes.len());
                out.push((
                    peer,
                    HostMsg::SnapshotChunk {
                        idx: sync.chunk as u32,
                        bytes: cp.bytes[start..end].to_vec(),
                    },
                ));
                sync.chunk += 1;
                budget -= SNAPSHOT_CHUNK + 64;
                if ordered_ack && sync.chunk.is_multiple_of(SNAPSHOT_FLIGHT) && end < cp.bytes.len()
                {
                    self.snapshot_serial = self.snapshot_serial.wrapping_add(1);
                    let serial = self.snapshot_serial;
                    sync.waiting_for = Some(serial);
                    out.push((peer, HostMsg::SnapshotFence { serial }));
                    break;
                }
            }
            if sync.chunk * SNAPSHOT_CHUNK < cp.bytes.len() {
                continue;
            }
            if !sync.ended {
                out.push((
                    peer,
                    HostMsg::SnapshotEnd {
                        state_hash: cp.hash,
                    },
                ));
                sync.ended = true;
            }
            let limit = sync.next_tick.saturating_add(CHECKPOINT_PERIOD);
            while sync.next_tick < self.world.tick && sync.next_tick < limit && budget > 0 {
                let tick = sync.next_tick;
                let msg = HostMsg::Batch {
                    tick,
                    cmds: self.journal.batch(tick as usize).clone(),
                };
                let size = msg.encode().map_or(usize::MAX, |bytes| bytes.len());
                // A single journal batch is indivisible. Send a large one only
                // in an empty window and leave room for control messages.
                if size > budget
                    && (size <= SYNC_WINDOW || budget != SYNC_WINDOW || size > channel_capacity)
                {
                    break;
                }
                out.push((peer, msg));
                sync.next_tick += 1;
                budget = budget.saturating_sub(size);
            }
            if sync.next_tick == self.world.tick {
                p.sync = None;
            }
        }
        out
    }

    /// Текущий мир хоста (голова симуляции).
    pub fn world(&self) -> &World {
        &self.world
    }

    /// Сколько раз расписание сдвигалось из-за дрейфа (бинарнику для лога).
    pub fn schedule_shifts(&self) -> u64 {
        self.schedule_shifts
    }

    /// Полный журнал матча как реплей ядра; expected_hash — текущая голова.
    pub fn replay(&self) -> Replay {
        self.journal
            .replay(&self.replay_start, self.world.tick, state_hash(&self.world))
    }

    /// Последний готовый сетевой снимок, даже если advance успел пройти
    /// ещё несколько тиков. Журнал и хеш относятся к одной границе.
    pub fn replay_checkpoint(&self) -> ReplayCheckpoint {
        ReplayCheckpoint {
            start: self.replay_start.clone(),
            journal: self.journal.clone(),
            tick: self.checkpoint.tick,
            hash: self.checkpoint.hash,
        }
    }

    fn replay_start(world: &World, cfg: &HostConfig, start_map: sim::Map) -> Replay {
        Replay {
            version: REPLAY_VERSION,
            seed: cfg.seed,
            map: start_map,
            classes: world.classes.clone(),
            building_classes: world.building_classes.clone(),
            // Объекты ресурсов пишем стартовыми: команд, создающих их, нет —
            // они приходят только из сценария, и прогон реплея обязан
            // начинаться с той же рощи.
            nodes: world.nodes.clone(),
            decor: world.decor.clone(),
            // Справочник апгрейдов и нации игроков — статика матча, ядро их
            // не мутирует (как классы и лимит населения).
            upgrades: world.upgrade_defs.clone(),
            upgrade_effects: world.upgrade_effects.clone(),
            nations: (0..sim::MAX_PLAYERS as u8)
                .map(|owner| world.player(owner).nation)
                .collect(),
            // Стороны — тоже статика матча (союзы в партии не меняются,
            // docs/spec/match-frame.md §4.2). Пишем УЖЕ перенумерованные
            // команды: раскладка от них даёт ту же самую маску, потому что
            // `setup_teams` — неподвижная точка на своём выходе (тест
            // `teams.rs::setup_teams_is_a_fixed_point_of_its_own_output`).
            teams: (0..sim::MAX_PLAYERS as u8)
                .map(|owner| world.player(owner).team())
                .collect(),
            start_resources: (0..sim::MAX_PLAYERS as u8)
                .map(|owner| world.resources(owner))
                .collect(),
            // Стартовая расстановка — настройка матча, а не журнал: её юниты
            // родились ДО первого тика и командами не воспроизводятся.
            // Хост несёт её в конфиге ровно ради этой строки: без неё
            // записанный реплей поднялся бы с пустой картой.
            start: cfg.start.clone(),
            // Настройка матча, а не состояние: ядро её не мутирует, поэтому
            // берётся из текущего мира (`sim::population`).
            population_limit: world.population_limit(),
            // Опция «монгольфьеры» — того же рода (`sim::upgrade::balloon`).
            balloon: world.balloon_option(),
            // Опции содержания и рамки партии — того же рода настройки МАТЧА
            // (мир их не мутирует, `peacetime` хранится кодом).
            difficulty: world.difficulty(),
            famine: world.famine_option(),
            peacetime: world.peacetime_option(),
            cannons: world.cannons_option(),
            marketdip: world.marketdip_option(),
            capture: world.capture_option(),
            // Опции генератора — тоже настройка матча: они уже разыграны и
            // лежат в мире, ядро их не мутирует (`sim::start::MapOptions`).
            map_options: world.map_options(),
            ticks: 0,
            commands: Vec::new(),
            expected_hash: 0,
        }
    }
}
