//! LAN-комната до первого тика. Используем то же соединение renet (ADR-0009).
//! Только хост меняет состав. Перед началом он связывает стороны с ещё живыми
//! соединениями, затем по этим же сокетам начинается обычный Hello матча.

use crate::{
    HostSession, PeerId, Transport, TransportEvent, UdpClientTransport, UdpServerTransport,
    SIDE_OBSERVER,
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
mod tests;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::SocketAddr,
    time::{Duration, Instant},
};

// 11 видимых слотов (showcustomgame.inc:269–280,560), 8 играющих (dmscript.global:98),
// cid 24 — случайная нация (map.script:118–152). Локальное представление
// SPECTATOR (тег −2 в dmscript.global:1665).
const ROWS: usize = 11;
const PLAYERS: usize = 8;
const RANDOM: u8 = 24;
/// Локальный cid для наблюдателя в комнате (в матче используется SIDE_OBSERVER).
pub const SPECTATOR: u8 = 25;
// Ограничения нашего транспорта. Сообщения подписаны префиксом вне диапазона
// тегов ClientMsg/HostMsg, поэтому формат активного матча не меняется.
const HEADER: &[u8] = b"\xffLAN1";
const PACKET: usize = 32768;
const OPTIONS: usize = 4096;
pub(crate) const NAME: usize = 128;
const LINE: usize = 384;
const CHAT: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomSlot {
    pub exists: bool,
    pub ai: bool,
    pub closed: bool,
    pub ai_difficulty: u8,
    pub cid: u8,
    pub team: u8,
    pub color: u8,
    pub name: String,
    pub ready: bool,
}

impl RoomSlot {
    pub fn empty(index: usize) -> Self {
        Self {
            exists: false,
            ai: false,
            closed: false,
            ai_difficulty: 0,
            cid: RANDOM,
            team: 0,
            color: index as u8,
            name: String::new(),
            ready: false,
        }
    }

    pub fn playing(&self) -> bool {
        self.exists && self.cid != SPECTATOR
    }

    pub fn accepts_cid(&self, cid: u8) -> bool {
        (self.cid == RANDOM || self.cid == cid) && matches!(cid, 0..=11 | 13..=21)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomState {
    pub slots: [RoomSlot; ROWS],
    /// Параметры генератора и дополнительных опций сериализует клиент хоста.
    pub options: Vec<u8>,
    pub chat: Vec<(String, String)>,
    pub ping_ms: [u16; ROWS],
    revision: u64,
}

impl Default for RoomState {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(RoomSlot::empty),
            options: Vec::new(),
            chat: Vec::new(),
            ping_ms: [0; ROWS],
            revision: 0,
        }
    }
}

impl RoomState {
    pub fn can_start(&self) -> bool {
        // eventcustomgame.inc:304–322 — второй игрок не требуется.
        // Пустой состав в MatchLobby означает автоматическую расстановку.
        self.slots[0].exists
            && self.slots.iter().any(RoomSlot::playing)
            && self.slots.iter().all(|s| !s.exists || s.ai || s.ready)
    }

    fn valid_for(&self, guest: usize) -> bool {
        (1..ROWS).contains(&guest)
            && self.options.len() <= OPTIONS
            && self.chat.len() <= CHAT
            && self.slots[0].exists
            && !self.slots[0].ai
            && self.slots[guest].exists
            && !self.slots[guest].ai
            && self.slots.iter().filter(|s| s.playing()).count() <= PLAYERS
            && self.slots.iter().enumerate().all(|(i, s)| {
                if s.exists {
                    self.valid_slot(i, s, true)
                } else {
                    *s == RoomSlot {
                        closed: s.closed,
                        ..RoomSlot::empty(i)
                    }
                }
            })
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        for (index, s) in self.slots.iter_mut().enumerate() {
            // Согласие хоста — его локальная кнопка старта. При смене условий
            // все гости подтверждают готовность заново, включая наблюдателей.
            s.ready = s.exists && (index == 0 || s.ai);
        }
    }

    fn say(&mut self, index: usize, text: String) -> bool {
        if !valid_text(&text, LINE) {
            return false;
        }
        if self.chat.len() >= CHAT {
            self.chat.remove(0);
        }
        self.chat.push((self.slots[index].name.clone(), text));
        true
    }

    fn valid_slot(&self, index: usize, slot: &RoomSlot, exp1: bool) -> bool {
        // misc.script:5829–5830 — индивидуальная команда; 12 — цвет
        // наёмника, cid 12 — нация только редактора (game-lobby.md §5).
        let valid_cid = matches!(slot.cid, 0..=11 | 13..=20 | RANDOM)
            || (slot.cid == 21 && exp1)
            // showcustomgame.inc:663–674 — любой человек, в том числе хост.
            || (slot.cid == SPECTATOR && !slot.ai);
        valid_cid
            && !slot.closed
            && slot.ai_difficulty <= 4
            && (slot.team <= 4 || usize::from(slot.team) == 13 + index)
            && slot.color < 12
            && slot.name.len() <= NAME
            && !self
                .slots
                .iter()
                .enumerate()
                .any(|(i, s)| i != index && s.exists && s.color == slot.color)
    }

    fn update(&mut self, index: usize, slot: RoomSlot, exp1: bool) -> bool {
        if slot.exists
            && (!self.valid_slot(index, &slot, exp1)
                || (slot.playing()
                    && !self.slots[index].playing()
                    && self.slots.iter().filter(|s| s.playing()).count() >= PLAYERS))
        {
            return false;
        }
        if self.slots[index] != slot {
            self.slots[index] = slot;
            self.changed();
        }
        true
    }
}

pub(crate) fn valid_text(s: &str, limit: usize) -> bool {
    s.len() <= limit && !s.trim().is_empty() && !s.chars().any(char::is_control)
}

// Гость не передаёт индекс, имя после входа или настройки комнаты.
// Разрешённые поля своего слота — eventcustomgame.inc:181–187,231–237.
#[derive(Serialize, Deserialize)]
enum Request {
    Join(u32, String),
    Edit { cid: u8, team: u8, color: u8 },
    Ready(u64),
    Say(String),
}

#[derive(Serialize)]
enum Reply<'a> {
    Lobby(usize, &'a RoomState),
    Match(u64),
    Refused(&'a str),
}

#[derive(Deserialize)]
enum Response {
    Lobby(usize, Box<RoomState>),
    Match(u64),
    Refused(String),
}

fn send(t: &mut impl Transport, peer: PeerId, msg: impl Serialize) {
    let mut data = HEADER.to_vec();
    bincode::serde::encode_into_std_write(msg, &mut data, bincode::config::standard())
        .expect("кодирование LAN");
    debug_assert!(data.len() <= PACKET);
    t.send(peer, data);
}

fn read<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    if bytes.len() > PACKET {
        return None;
    }
    let payload = bytes.strip_prefix(HEADER)?;
    let (msg, len) = bincode::serde::decode_from_slice(
        payload,
        bincode::config::standard().with_limit::<PACKET>(),
    )
    .ok()?;
    (len == payload.len()).then_some(msg)
}

/// Сервер активной партии отвечает на запрос комнаты. Затем гость пришлёт
/// обычный Hello для входа в идущий матч или реджойна.
pub fn answer_probe(transport: &mut UdpServerTransport, peer: PeerId, bytes: &[u8]) -> bool {
    if !bytes.starts_with(HEADER) {
        return false;
    }
    if let Some(Request::Join(..)) = read(bytes) {
        send(transport, peer, Reply::Match(transport.session));
    }
    true
}

pub struct RoomHost {
    transport: UdpServerTransport,
    state: RoomState,
    members: BTreeMap<PeerId, usize>,
    expelled: BTreeSet<PeerId>,
    exp1: bool,
    dirty: bool,
    last_ping: Instant,
}

impl RoomHost {
    /// Локальный стенд без открытия сетевых интерфейсов.
    pub fn bind_loopback(port: u16, name: String, options: Vec<u8>) -> io::Result<Self> {
        Self::new(UdpServerTransport::bind(port, false)?, name, options)
    }

    pub fn bind(port: u16, name: String, options: Vec<u8>) -> io::Result<Self> {
        Self::new(UdpServerTransport::bind(port, true)?, name, options)
    }

    pub fn internet(
        ip: std::net::Ipv4Addr,
        name: String,
        options: Vec<u8>,
        folder: &std::path::Path,
    ) -> io::Result<Self> {
        let host = Self::internet_codes(ip, name, options)?;
        host.export_invitations(folder)?;
        Ok(host)
    }
    /// Создать комнату с персональными кодами без записи файлов.
    pub fn internet_codes(
        ip: std::net::Ipv4Addr,
        name: String,
        options: Vec<u8>,
    ) -> io::Result<Self> {
        Self::new(UdpServerTransport::internet(ip)?, name, options)
    }

    pub fn internet_password(
        ip: std::net::Ipv4Addr,
        name: String,
        options: Vec<u8>,
        password: &str,
    ) -> io::Result<Self> {
        Self::protected(None, Some(ip), name, options, password)
    }

    /// Одна защищённая комната UDP 7778 на выбранных адресах LAN/VPN и интернета.
    pub fn protected(
        local: Option<std::net::Ipv4Addr>,
        public: Option<std::net::Ipv4Addr>,
        name: String,
        options: Vec<u8>,
        password: &str,
    ) -> io::Result<Self> {
        Self::new(
            UdpServerTransport::protected(local, public, password)?,
            name,
            options,
        )
    }

    pub fn password_enabled(&self) -> bool {
        self.transport.password_enabled()
    }

    /// Секретный код для одного гостя. Нумерация приглашений начинается с 1.
    pub fn invitation_code(&self, seat: u8) -> Option<String> {
        self.transport.invitation_code(seat)
    }

    /// Выгрузить те же билеты в новую папку в формате .c3join.
    pub fn export_invitations(&self, folder: &std::path::Path) -> io::Result<()> {
        self.transport.issue_invitations(folder)
    }

    pub fn is_internet(&self) -> bool {
        self.transport.internet_enabled()
    }
    fn new(transport: UdpServerTransport, name: String, options: Vec<u8>) -> io::Result<Self> {
        if !valid_text(&name, NAME) || options.len() > OPTIONS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Недопустимые параметры комнаты",
            ));
        }
        let mut state = RoomState {
            options,
            ..Default::default()
        };
        state.slots[0] = RoomSlot {
            name,
            exists: true,
            ready: true,
            ..RoomSlot::empty(0)
        };
        Ok(Self {
            transport,
            state,
            members: BTreeMap::new(),
            expelled: BTreeSet::new(),
            exp1: true,
            dirty: false,
            last_ping: Instant::now(),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.transport.local_addr()
    }
    pub fn state(&self) -> &RoomState {
        &self.state
    }

    pub fn set_exp1(&mut self, enabled: bool) {
        if self.exp1 != enabled {
            self.exp1 = enabled;
            if !enabled {
                for s in &mut self.state.slots {
                    if s.cid == 21 {
                        s.cid = RANDOM;
                    }
                }
            }
            self.state.changed();
            self.dirty = true;
        }
    }

    pub fn options(&mut self, options: Vec<u8>) -> bool {
        if options.len() > OPTIONS {
            return false;
        }
        if self.state.options != options {
            self.state.options = options;
            self.state.changed();
            self.dirty = true;
        }
        true
    }

    pub fn edit(&mut self, index: usize, mut slot: RoomSlot) -> bool {
        if index >= ROWS {
            return false;
        }
        if index == 0 {
            if !slot.exists || slot.ai {
                return false;
            }
            slot.name.clone_from(&self.state.slots[0].name);
        } else {
            let old = &self.state.slots[index];
            if (old.exists && !old.ai) || (slot.exists && !slot.ai) {
                return false;
            }
            if !slot.exists {
                slot = RoomSlot {
                    closed: slot.closed,
                    ..RoomSlot::empty(index)
                };
            }
        }
        slot.ready = slot.exists;
        let accepted = self.state.update(index, slot, self.exp1);
        self.dirty |= accepted;
        accepted
    }

    pub fn kick(&mut self, index: usize) -> bool {
        let Some((&peer, _)) = self.members.iter().find(|(_, i)| **i == index) else {
            return false;
        };
        self.expelled.insert(peer);
        self.leave(peer);
        send(
            &mut self.transport,
            peer,
            Reply::Refused("Исключён из комнаты"),
        );
        true
    }

    pub fn chat(&mut self, text: String) -> bool {
        let accepted = self.state.say(0, text);
        self.dirty |= accepted;
        accepted
    }

    fn leave(&mut self, peer: PeerId) {
        if let Some(i) = self.members.remove(&peer) {
            if let Some(room) = self.transport.password_room() {
                room.leave(peer, self.expelled.contains(&peer));
            }
            self.state.slots[i] = RoomSlot::empty(i);
            self.state.ping_ms[i] = 0;
            self.state.changed();
            self.dirty = true;
        }
    }

    fn join(&mut self, peer: PeerId, version: u32, name: String) -> Result<(), &'static str> {
        if version != sim::replay::REPLAY_VERSION {
            return Err("Несовместимая версия игры");
        }
        if !valid_text(&name, NAME) || self.expelled.contains(&peer) {
            return Err("Вход отклонён");
        }
        if self.members.contains_key(&peer) {
            return Ok(());
        }
        if self.is_internet()
            && (self
                .members
                .keys()
                .chain(&self.expelled)
                .any(|p| p >> 56 == peer >> 56)
                || self.state.slots.iter().any(|s| s.exists && s.name == name))
        {
            return Err("Имя или приглашение уже занято");
        }
        let slots = &self.state.slots;
        let i = slots
            .iter()
            .position(|s| !s.exists && !s.closed)
            .ok_or("Мест нет")?;
        // map.script:123, eventcustomgame.inc:199–223.
        let color = (0..12)
            .map(|offset| (i as u8 + offset) % 12)
            .find(|c| !slots.iter().any(|s| s.exists && s.color == *c))
            .ok_or("Нет свободных цветов")?;
        let mut slot = RoomSlot {
            exists: true,
            name,
            color,
            ..RoomSlot::empty(i)
        };
        if slots.iter().filter(|s| s.playing()).count() >= PLAYERS {
            slot.cid = SPECTATOR;
        }
        if let Some(room) = self.transport.password_room() {
            if !room.confirm(peer, &slot.name) {
                return Err("Место не подтверждено");
            }
        }
        self.state.slots[i] = slot;
        self.members.insert(peer, i);
        self.state.changed();
        Ok(())
    }

    fn request(&mut self, peer: PeerId, req: Request) {
        if let Request::Join(version, name) = req {
            match self.join(peer, version, name) {
                Ok(()) => self.dirty = true,
                Err(reason) => send(&mut self.transport, peer, Reply::Refused(reason)),
            }
            return;
        }
        let Some(&i) = self.members.get(&peer) else {
            return;
        };
        match req {
            Request::Edit { cid, team, color } => {
                let mut slot = self.state.slots[i].clone();
                slot.cid = cid;
                slot.team = team;
                slot.color = color;
                self.state.update(i, slot, self.exp1);
            }
            Request::Ready(rev) if rev == self.state.revision => self.state.slots[i].ready = true,
            Request::Say(text) => {
                self.state.say(i, text);
            }
            _ => {}
        }
        self.dirty = true;
    }

    pub fn poll(&mut self) {
        for event in self.transport.poll() {
            match event {
                TransportEvent::Disconnected(p) => {
                    // An expelled Internet invitation stays revoked for this room,
                    // even if the next socket uses another ticket from its file.
                    if !self.is_internet() {
                        self.expelled.remove(&p);
                    }
                    self.leave(p);
                }
                TransportEvent::Message(p, bytes) => {
                    if let Some(req) = read(&bytes) {
                        self.request(p, req);
                    }
                }
                _ => {}
            }
        }
        if self.last_ping.elapsed() >= Duration::from_secs(2) {
            self.last_ping = Instant::now();
            for (&peer, &i) in &self.members {
                self.state.ping_ms[i] = self.transport.rtt_ms(peer) as u16;
            }
            self.dirty = true;
        }
        if self.dirty {
            self.dirty = false;
            for (&peer, &i) in &self.members {
                send(&mut self.transport, peer, Reply::Lobby(i, &self.state));
            }
        }
        self.transport.flush();
    }

    pub fn start(mut self) -> Result<RoomStart, Box<Self>> {
        let revision = self.state.revision;
        self.poll();
        if revision != self.state.revision || !self.state.can_start() {
            return Err(Box::new(self));
        }
        let state = self.state.clone();
        if let Some(room) = self.transport.password_room() {
            room.freeze();
        }
        let (stop, wait) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                wait.recv_timeout(Duration::from_millis(20))
            {
                self.poll_frozen()?;
            }
            self.poll_frozen()?;
            Ok(self)
        });
        Ok(RoomStart {
            state,
            stop,
            worker,
        })
    }

    // Импорт и генерация могут идти дольше таймаута UDP. Обслуживаем
    // транспорт, но согласованные места и параметры уже нельзя менять.
    fn poll_frozen(&mut self) -> io::Result<()> {
        for event in self.transport.poll() {
            match event {
                TransportEvent::Disconnected(p) if self.members.contains_key(&p) => {
                    return Err(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        "Участник отключился при подготовке матча",
                    ));
                }
                TransportEvent::Message(p, bytes)
                    if !self.members.contains_key(&p)
                        && matches!(read(&bytes), Some(Request::Join(..))) =>
                {
                    send(&mut self.transport, p, Reply::Refused("Матч запускается"));
                }
                _ => {}
            }
        }
        self.transport.flush();
        Ok(())
    }
}

pub struct RoomStart {
    state: RoomState,
    stop: std::sync::mpsc::Sender<()>,
    worker: std::thread::JoinHandle<io::Result<RoomHost>>,
}

impl RoomStart {
    pub fn state(&self) -> &RoomState {
        &self.state
    }

    /// Проверять после создания мира, до объявления Listening.
    pub fn attach(self, host: &mut HostSession) -> io::Result<UdpServerTransport> {
        drop(self.stop);
        let mut room = self
            .worker
            .join()
            .map_err(|_| io::Error::other("Сбой потока комнаты"))??;
        let sides = room
            .members
            .iter()
            .map(|(&peer, &i)| {
                let side = if room.state.slots[i].playing() {
                    i as u8
                } else {
                    SIDE_OBSERVER
                };
                (peer, (side, room.state.slots[i].name.clone()))
            })
            .collect();
        if room.is_internet() {
            let mut members = vec![crate::handoff::Member {
                row: 0,
                side: if room.state.slots[0].playing() {
                    0
                } else {
                    SIDE_OBSERVER
                },
                name: room.state.slots[0].name.clone(),
            }];
            let mut rights = BTreeMap::new();
            for (&peer, &row) in &room.members {
                let slot = &room.state.slots[row];
                members.push(crate::handoff::Member {
                    row: row as u8,
                    side: if slot.playing() {
                        row as u8
                    } else {
                        SIDE_OBSERVER
                    },
                    name: slot.name.clone(),
                });
                rights.insert(peer >> 8, row as u8);
            }
            members.sort_by_key(|m| m.row);
            host.set_internet_roster(members, rights, 0);
            host.internet_names = Some(
                room.members
                    .iter()
                    .map(|(&peer, &i)| (peer >> 8, room.state.slots[i].name.clone()))
                    .collect(),
            );
        }
        room.transport.identify_match(host);
        let session = room.transport.session;
        host.bind_room(sides, room.state.slots[0].playing())?;
        for peer in room.members.keys() {
            send(&mut room.transport, *peer, Reply::Match(session));
        }
        room.transport.flush();
        Ok(room.transport)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuestStatus {
    Connecting,
    Lobby,
    Match,
    Refused(String),
    Disconnected,
}

pub struct RoomGuest {
    transport: UdpClientTransport,
    name: String,
    index: usize,
    state: RoomState,
    status: GuestStatus,
    joined: Option<Instant>,
}

impl RoomGuest {
    pub fn connect(addr: SocketAddr, name: String) -> io::Result<Self> {
        Self::with_transport(name, || UdpClientTransport::connect(addr))
    }
    pub fn invited(invitation: crate::udp::Invitation, name: String) -> io::Result<Self> {
        invitation.check_name(&name)?;
        Self::with_transport(name, || UdpClientTransport::connect_invited(invitation))
    }
    fn with_transport(
        name: String,
        connect: impl FnOnce() -> io::Result<UdpClientTransport>,
    ) -> io::Result<Self> {
        if !valid_text(&name, NAME) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Недопустимое имя",
            ));
        }
        Ok(Self {
            transport: connect()?,
            name,
            index: 0,
            state: RoomState::default(),
            status: GuestStatus::Connecting,
            joined: None,
        })
    }

    pub fn state(&self) -> &RoomState {
        &self.state
    }
    pub fn index(&self) -> usize {
        self.index
    }

    pub fn poll(&mut self) -> GuestStatus {
        for event in self.transport.poll() {
            match event {
                TransportEvent::Connected(_) => {
                    self.joined = Some(Instant::now());
                    send(
                        &mut self.transport,
                        0,
                        Request::Join(sim::replay::REPLAY_VERSION, self.name.clone()),
                    );
                }
                TransportEvent::Disconnected(_) => {
                    self.status = self
                        .transport
                        .ticket_error
                        .take()
                        .map_or(GuestStatus::Disconnected, GuestStatus::Refused);
                }
                TransportEvent::Message(_, bytes) => {
                    self.status = match read(&bytes) {
                        Some(Response::Lobby(i, state)) if state.valid_for(i) => {
                            if let Some(invitation) = self
                                .transport
                                .invitation()
                                .filter(|_| state.slots[i].name == self.name)
                            {
                                invitation.confirm_password();
                            }
                            self.index = i;
                            self.state = *state;
                            GuestStatus::Lobby
                        }
                        Some(Response::Match(session)) => {
                            self.transport.room_session = Some(session);
                            GuestStatus::Match
                        }
                        Some(Response::Refused(reason)) => GuestStatus::Refused(reason),
                        _ => GuestStatus::Refused("Некорректная комната".into()),
                    };
                }
            }
        }
        // Старый сервер матча игнорирует префикс комнаты. Повторно использовать
        // соединение, чтобы сохранить прямой вход по адресу и реджойн.
        if self.status == GuestStatus::Connecting
            && self
                .joined
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(2))
        {
            self.status = GuestStatus::Match;
        }
        self.transport.flush();
        self.status.clone()
    }

    pub fn edit(&mut self, slot: RoomSlot) -> bool {
        self.submit(Request::Edit {
            cid: slot.cid,
            team: slot.team,
            color: slot.color,
        })
    }
    pub fn ready(&mut self) -> bool {
        self.submit(Request::Ready(self.state.revision))
    }
    pub fn chat(&mut self, text: String) -> bool {
        valid_text(&text, LINE) && self.submit(Request::Say(text))
    }
    fn submit(&mut self, req: Request) -> bool {
        if self.status != GuestStatus::Lobby {
            return false;
        }
        send(&mut self.transport, 0, req);
        true
    }

    pub fn is_internet(&self) -> bool {
        self.transport.invitation().is_some()
    }

    pub fn password_persisted(&self) -> Option<bool> {
        self.transport.invitation()?.password_persisted()
    }
    pub fn into_transport(self) -> UdpClientTransport {
        self.transport.into_match()
    }
}
