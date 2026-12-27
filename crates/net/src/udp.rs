//! UDP поверх renet 2.0. LAN использует netcode Unsecure, интернет-комнаты
//! на отдельном порту — Secure с персональными приглашениями (ADR-0009).
//!
//! Решения реализации (разведка renet — scratchpad/m2/renet-facts.md):
//! - Канал один (id 0, reliable-ordered, resend 200 мс): протокол M2 целиком
//!   последователен. Unreliable-резерв объявим, когда появится потребитель.
//! - [`connection_config`] строится одной функцией для обеих сторон: списки
//!   каналов ОБЯЗАНЫ совпадать, иначе ReceivedInvalidChannelId и разрыв.
//! - Память канала 8 МиБ, бюджет 256 КиБ НА ТИК (дефолтные 60 КБ при 20 Гц —
//!   всего 1.2 МБ/с, мало для снапшота). Переполнение reliable-канала у renet
//!   означает РАЗРЫВ, не backpressure — запас обязателен.
//! - dt для таймеров renet меряется внутренним `Instant`: транспорт и так
//!   граница IO (сокеты), часы в нём допустимы — сессии остаются чистыми.
//! - `PeerId` = netcode `client_id` (u64) как есть; клиент генерирует СВЕЖИЙ
//!   id на каждое подключение — реджойн тем же id молча блокируется
//!   «призраком» старой сессии до таймаута netcode 15 с. Слот игрока привязан
//!   к имени в Hello, транспортный id одноразовый.
//! - В Unsecure-режиме netcode НЕ сверяет public_addresses с токеном
//!   (проверено по исходникам renetcode 2.0.0: «Skip host list check when
//!   unsecure») — для LAN достаточно bind 0.0.0.0 без выяснения своего IP.

mod internet;
pub(crate) mod returns;
mod routes;
mod secure;
use internet::Authority;
pub use internet::{public as is_public_ipv4, Invitation, INTERNET_PORT};
pub use returns::{saved_matches, MatchReturn};
pub use routes::{is_private_ipv4, local_ipv4_addresses};

use crate::transport::{PeerId, Transport, TransportEvent};
use renet::{ChannelConfig, ConnectionConfig, RenetClient, RenetServer, SendType, ServerEvent};
use renet_netcode::{
    ClientAuthentication, NetcodeClientTransport, NetcodeServerTransport, ServerAuthentication,
    ServerConfig,
};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// protocol_id netcode: магия проекта в старших битах + PROTO_VERSION в
/// младших — несовместимые сборки отсекаются ещё рукопожатием транспорта.
pub const PROTOCOL_ID: u64 = 0xC055_AC50_0000_0000 | crate::PROTO_VERSION as u64;

/// PeerId хоста глазами клиента (симметрично [`crate::mem::HOST_PEER`]).
pub const SERVER_PEER: PeerId = 0;

/// Единственный канал: reliable-ordered под весь протокол M2.
const CHANNEL: u8 = 0;

/// Максимум клиентов netcode-сервера: слоты сторон + наблюдатели с запасом.
const MAX_CLIENTS: usize = 16;

fn connection_config() -> ConnectionConfig {
    let channels = vec![ChannelConfig {
        channel_id: CHANNEL,
        max_memory_usage_bytes: 8 * 1024 * 1024,
        send_type: SendType::ReliableOrdered {
            resend_time: Duration::from_millis(200),
        },
    }];
    ConnectionConfig {
        available_bytes_per_tick: 256 * 1024,
        server_channels_config: channels.clone(),
        client_channels_config: channels,
    }
}

fn unix_now() -> Duration {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("системные часы раньше эпохи Unix")
}

/// Свежий client_id на каждое подключение (ловушка renet №5). Наносекунды
/// эпохи + pid в старших битах: два процесса на одной машине, стартовавшие
/// в один такт часов, всё равно получат разные id.
fn fresh_client_id() -> u64 {
    unix_now().as_nanos() as u64 ^ (u64::from(std::process::id()) << 47)
}

/// Канал между двумя потоками host & play. Идентификатор сверяется с адресом
/// и портом живого loopback-сокета. В Hello нет признака «я хост».
#[derive(Clone, Default)]
pub struct LocalHostLink {
    returned: Arc<Mutex<Option<MatchReturn>>>,
    suppress: Arc<std::sync::atomic::AtomicBool>,
    endpoint: Arc<Mutex<Option<(PeerId, SocketAddr)>>>,
    authority: Arc<Mutex<Option<Authority>>>,
}

impl LocalHostLink {
    /// One-shot handover to the local UI, including when DPAPI is unavailable.
    pub fn take_match_return(&self) -> Option<MatchReturn> {
        self.returned.lock().unwrap().take()
    }

    pub fn retain_match_return(&self, entry: MatchReturn) {
        *self.returned.lock().unwrap() = Some(entry);
    }

    pub fn suppress_migration(&self) {
        self.suppress
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn migration_suppressed(&self) -> bool {
        self.suppress.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// Зарегистрировать роль при Connected до разбора Hello.
    pub fn on_connect(
        &self,
        host: &mut crate::HostSession,
        server: &UdpServerTransport,
        peer: PeerId,
    ) {
        let local = server.client_addr(peer).is_some_and(|addr| {
            addr.ip().is_loopback()
                && *self.endpoint.lock().expect("локальный сокет") == Some((peer, addr))
        });
        host.register_peer(peer, local);
    }
}

fn loopback_only() -> bool {
    std::env::var("CR_LOOPBACK_ONLY").as_deref() == Ok("1")
}

/// Несколько порций одного снимка могут прийти до следующего poll.
/// В Winsock размер приёмного буфера по умолчанию может быть меньше
/// даже одной порции (256 КиБ), вызывая повторы по таймеру reliable.
#[cfg(windows)]
fn reserve_receive_buffer(socket: &UdpSocket) {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        getsockopt, setsockopt, SOCKET, SOL_SOCKET, SO_RCVBUF,
    };

    let handle = socket.as_raw_socket() as SOCKET;
    let mut current = 0i32;
    let size = std::mem::size_of::<i32>() as i32;
    let mut len = size;
    let wanted = 2 * 1024 * 1024i32;
    // SAFETY: сокет заимствован на время обоих синхронных вызовов.
    // SO_RCVBUF читает/пишет один int, размер и указатели соответствуют.
    unsafe {
        if getsockopt(
            handle,
            SOL_SOCKET,
            SO_RCVBUF,
            (&raw mut current).cast(),
            &mut len,
        ) == 0
            && len == size
            && current < wanted
            && setsockopt(
                handle,
                SOL_SOCKET,
                SO_RCVBUF,
                (&raw const wanted).cast(),
                size,
            ) != 0
        {
            log::debug!("Winsock оставил исходный размер буфера UDP");
        }
    }
}

/// На Windows ICMP PORT_UNREACHABLE превращается в WSAECONNRESET на UDP.
/// `renet_netcode-2.0.0/src/client.rs:100–113` возвращает эту ошибку до
/// продвижения часов netcode, поэтому после гибели хоста таймаут зависает.
/// WinSock IOCTLs (`SIO_UDP_CONNRESET`, BOOL FALSE) выключает только такое
/// уведомление на данном сокете; настоящий таймаут netcode остаётся 15 с.
/// https://learn.microsoft.com/en-us/windows/win32/winsock/winsock-ioctls
#[cfg(windows)]
fn disable_udp_connreset(socket: &UdpSocket) -> io::Result<()> {
    use std::{ffi::c_void, os::windows::io::AsRawSocket, ptr};

    // ABI и константы: windows-sys-0.61.2/Win32/Networking/WinSock/mod.rs:
    // 102,116,2520,4115,4353,4377,5664; OVERLAPPED передаём только NULL.
    const SIO_UDP_CONNRESET: u32 = 0x9800_000c;
    const SOCKET_ERROR: i32 = -1;
    type Completion = Option<unsafe extern "system" fn(u32, u32, *mut c_void, u32)>;
    #[link(name = "Ws2_32")]
    unsafe extern "system" {
        fn WSAIoctl(
            socket: usize,
            code: u32,
            input: *const c_void,
            input_len: u32,
            output: *mut c_void,
            output_len: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
            completion: Completion,
        ) -> i32;
        fn WSAGetLastError() -> i32;
    }
    let disabled: i32 = 0; // Win32 BOOL FALSE, ровно четыре байта.
    let mut returned = 0u32;
    // SAFETY: сокет жив; параметры указывают на стековые BOOL/DWORD,
    // вызов синхронный (нет OVERLAPPED/колбэка) и выходного буфера не требует.
    let result = unsafe {
        WSAIoctl(
            socket.as_raw_socket() as usize,
            SIO_UDP_CONNRESET,
            (&disabled as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
            ptr::null_mut(),
            0,
            &mut returned,
            ptr::null_mut(),
            None,
        )
    };
    if result == SOCKET_ERROR {
        // SAFETY: WSAGetLastError читает код ошибки текущего потока.
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    Ok(())
}

// ---- сервер ---------------------------------------------------------------

/// Серверный конец «звезды»: RenetServer + netcode поверх UdpSocket.
/// PeerId клиентов = их netcode client_id.
pub struct UdpServerTransport {
    pub(crate) session: u64,
    authority: Option<Authority>,
    server: RenetServer,
    transport: ServerTransport,
    last: Instant,
    addr: SocketAddr,
}

enum ServerTransport {
    Lan(Box<NetcodeServerTransport>),
    Internet(Box<secure::SecureServer>),
}

impl UdpServerTransport {
    /// `lan = false` — слушать только loopback (127.0.0.1); `true` — все
    /// интерфейсы (0.0.0.0). CR_LOOPBACK_ONLY=1 оставляет только loopback.
    pub fn bind(port: u16, lan: bool) -> io::Result<Self> {
        Self::bind_inner(port, lan, None)
    }
    pub(crate) fn internet(public: Ipv4Addr) -> io::Result<Self> {
        let authority = Authority::new(public)?;
        Self::bind_inner(INTERNET_PORT, true, Some(authority))
    }
    pub(crate) fn protected(
        local: Option<Ipv4Addr>,
        public: Option<Ipv4Addr>,
        password: &str,
    ) -> io::Result<Self> {
        let authority = Authority::protected(local, public)?;
        let room = internet::PasswordRoom::new(password)?;
        Self::bind_with_password(INTERNET_PORT, true, Some(authority), Some(room))
    }
    #[cfg(test)]
    pub(crate) fn password_loopback(port: u16, password: &str) -> io::Result<Self> {
        let room = internet::PasswordRoom::new(password)?;
        Self::bind_with_password(port, false, Some(Authority::loopback(port)), Some(room))
    }
    #[cfg(test)]
    pub(crate) fn password_loopback_relay(relay: SocketAddr, password: &str) -> io::Result<Self> {
        let room = internet::PasswordRoom::new(password)?;
        Self::bind_with_password(
            0,
            false,
            Some(Authority::loopback(0).with_relay(relay)),
            Some(room),
        )
    }
    pub(crate) fn internet_loopback(port: u16) -> io::Result<Self> {
        Self::bind_inner(port, false, Some(Authority::loopback(port)))
    }
    pub(crate) fn client_addr(&self, peer: PeerId) -> Option<SocketAddr> {
        match &self.transport {
            ServerTransport::Lan(t) => t.client_addr(peer),
            ServerTransport::Internet(t) => t.client_addr(peer),
        }
    }
    pub(crate) fn internet_enabled(&self) -> bool {
        matches!(self.transport, ServerTransport::Internet(_))
    }
    pub(crate) fn password_enabled(&self) -> bool {
        matches!(&self.transport, ServerTransport::Internet(t) if t.password.is_some())
    }

    pub(crate) fn password_room(&mut self) -> Option<&mut internet::PasswordRoom> {
        match &mut self.transport {
            ServerTransport::Internet(t) => t.password.as_deref_mut(),
            ServerTransport::Lan(_) => None,
        }
    }
    pub(crate) fn invitation_code(&self, seat: u8) -> Option<String> {
        match &self.transport {
            ServerTransport::Internet(t) => t.book.as_ref()?.code(seat),
            ServerTransport::Lan(_) => None,
        }
    }
    pub(crate) fn issue_invitations(&self, dir: &std::path::Path) -> io::Result<()> {
        match &self.transport {
            ServerTransport::Internet(t) if t.book.is_some() => {
                t.book.as_ref().unwrap().write_files(dir)
            }
            _ => Err(io::Error::other("Комната без персональных приглашений")),
        }
    }
    pub fn authorize_local(&self, link: &LocalHostLink) {
        *link.authority.lock().expect("local auth") = self.authority.clone();
    }
    fn bind_inner(port: u16, lan: bool, authority: Option<Authority>) -> io::Result<Self> {
        Self::bind_with_password(port, lan, authority, None)
    }
    fn bind_with_password(
        port: u16,
        lan: bool,
        authority: Option<Authority>,
        password: Option<internet::PasswordRoom>,
    ) -> io::Result<Self> {
        let ip: IpAddr = if lan && !loopback_only() {
            Ipv4Addr::UNSPECIFIED.into()
        } else {
            Ipv4Addr::LOCALHOST.into()
        };
        let addr = SocketAddr::new(ip, port);
        let socket = UdpSocket::bind(addr)?;
        #[cfg(windows)]
        reserve_receive_buffer(&socket);
        let addr = socket.local_addr()?;
        let authority = authority.map(|mut auth| {
            if port == 0 {
                auth.set_test_port(addr.port());
            }
            auth
        });
        if authority.is_none() && addr.port() == INTERNET_PORT {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "UDP 7778 зарезервирован для интернет-комнат по приглашению",
            ));
        }
        let cfg = ServerConfig {
            current_time: unix_now(),
            max_clients: MAX_CLIENTS,
            protocol_id: PROTOCOL_ID,
            public_addresses: authority
                .as_ref()
                .map_or_else(|| vec![addr], Authority::addresses),
            authentication: authority
                .as_ref()
                .map_or(ServerAuthentication::Unsecure, Authority::authentication),
        };
        let transport = match &authority {
            Some(auth) => ServerTransport::Internet(Box::new(secure::SecureServer::new(
                cfg, socket, auth, password,
            )?)),
            None => ServerTransport::Lan(Box::new(NetcodeServerTransport::new(cfg, socket)?)),
        };
        Ok(UdpServerTransport {
            session: fresh_client_id(),
            authority,
            server: RenetServer::new(connection_config()),
            transport,
            last: Instant::now(),
            addr,
        })
    }

    /// Фактический порт, включая назначенный ОС при bind(0).
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Сглаженный RTT клиента в мс (0.0 — неизвестен). Включает такт тика
    /// обеих сторон — это «задержка команды», не пинг провода.
    pub fn rtt_ms(&self, peer: PeerId) -> f64 {
        self.server.rtt(peer) * 1000.0
    }

    /// Новый идентификатор на запуск, в том числе при том же seed и порте.
    /// Снимок занимает до 1 МиБ очереди. Остальное оставляем для
    /// служебных сообщений и обычного потока команд.
    pub(crate) fn sync_capacity(&self, peer: PeerId) -> (usize, usize) {
        let free = self.server.channel_available_memory(peer, CHANNEL);
        (
            free.saturating_sub(7 * 1024 * 1024),
            free.saturating_sub(64 * 1024),
        )
    }

    pub fn identify_match(&self, host: &mut crate::HostSession) {
        host.set_session_id(self.session);
    }

    /// Принят в матч и ещё подключён к транспорту. Занятый слот лобби,
    /// бот и локальный клиент получателями закрытия не являются.
    pub fn connected_guests<'a>(
        &'a self,
        host: &'a crate::HostSession,
    ) -> impl Iterator<Item = PeerId> + 'a {
        host.guests().filter(|&peer| self.server.is_connected(peer))
    }

    /// Сроки отсчитываются от начала закрытия, независимо от числа Resync.
    /// Блок повтора в полёте только один на гостя; исходный буфер общий.
    pub fn close_match(&mut self, host: &mut crate::HostSession) {
        use crate::{replay_transfer::Upload, ClientMsg, HostMsg};
        let guests: Vec<_> = self.connected_guests(host).collect();
        if guests.is_empty() {
            self.disconnect_all();
            return;
        }
        let mut waiting = std::collections::BTreeMap::new();
        let mut upload = Upload::default();
        let replay = host.world().match_over();
        let first = replay.then(|| upload.start(0, 0, &host.replay()).encode().unwrap());
        let closing = HostMsg::Closing {
            tick: host.world().tick,
            hash: sim::snapshot::state_hash(host.world()),
            replay,
        }
        .encode()
        .unwrap();
        let start = Instant::now();
        let normal = start + Duration::from_secs(2);
        let syncing = start + Duration::from_millis(crate::client::SNAPSHOT_TIMEOUT_MS);
        let pending = HostMsg::PendingClosing.encode().unwrap();
        let recipient = |peer, deadline| {
            (
                upload.for_peer(peer),
                Some(closing.clone()),
                first.clone(),
                deadline,
            )
        };
        for peer in guests {
            let deadline = if host.syncing(peer) {
                self.send(peer, pending.clone());
                syncing
            } else {
                normal
            };
            waiting.insert(peer, recipient(peer, deadline));
        }
        while !waiting.is_empty() {
            let now = Instant::now();
            waiting.retain(|&peer, (_, _, _, deadline)| {
                if now < *deadline {
                    return true;
                }
                self.server.disconnect(peer);
                false
            });
            for event in self.poll() {
                match event {
                    TransportEvent::Disconnected(peer) => {
                        waiting.remove(&peer);
                    }
                    TransportEvent::Message(peer, data) => match ClientMsg::decode(&data) {
                        Ok(ClientMsg::ClosedAck | ClientMsg::Bye) => {
                            waiting.remove(&peer);
                        }
                        Ok(ack @ ClientMsg::SnapshotAck { .. }) if waiting.contains_key(&peer) => {
                            host.on_msg(peer, ack);
                        }
                        Ok(ClientMsg::Resync) if waiting.contains_key(&peer) => {
                            // Клиент мог отбросить переполненный хвост уже
                            // после отправки первого Closing.
                            self.send(peer, pending.clone());
                            host.on_msg(peer, ClientMsg::Resync);
                            waiting.insert(peer, recipient(peer, syncing));
                        }
                        Ok(ClientMsg::ReplayAck { id: 0, offset }) => {
                            if let Some((tx, _, pending, _)) = waiting.get_mut(&peer) {
                                if pending.is_none() {
                                    *pending = tx.ack(peer, 0, offset).map(|m| m.encode().unwrap());
                                }
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            // Голова заморожена. Досылаем снимок и журнал теми же порциями,
            // что в матче, и ставим Closing за последним батчем каждого гостя.
            for (peer, msg) in host.drain_udp(self) {
                if waiting.contains_key(&peer) {
                    self.send(peer, msg.encode().unwrap());
                }
            }
            for (&peer, (_, notice, block, _)) in &mut waiting {
                if host.syncing(peer) {
                    continue;
                }
                for pending in [notice, block] {
                    if let Some(bytes) = pending.as_ref() {
                        if !self.server.can_send_message(peer, CHANNEL, bytes.len()) {
                            break;
                        }
                        self.send(peer, pending.take().unwrap());
                    }
                }
            }
            self.flush();
            if !waiting.is_empty() {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        self.disconnect_all();
    }

    /// Разослать disconnect-пакеты всем и закрыться вежливо: иначе клиенты
    /// узнают о смерти хоста только по таймауту netcode (15 с).
    pub fn disconnect_all(&mut self) {
        match &mut self.transport {
            ServerTransport::Lan(t) => t.disconnect_all(&mut self.server),
            ServerTransport::Internet(t) => t.disconnect_all(&mut self.server),
        }
    }
}

impl Drop for UdpServerTransport {
    fn drop(&mut self) {
        // Закрытие комнаты без старта должно сразу освободить гостей.
        self.disconnect_all();
    }
}

impl Transport for UdpServerTransport {
    fn send(&mut self, peer: PeerId, bytes: Vec<u8>) {
        // Контракт трейта: мёртвый peer молча игнорируется (сообщения,
        // навешанные сессией в гонке с обрывом, — штатное явление; сам renet
        // залогировал бы error).
        if self.server.is_connected(peer) {
            self.server.send_message(peer, CHANNEL, bytes);
        }
    }

    fn poll(&mut self) -> Vec<TransportEvent> {
        let dt = self.last.elapsed();
        self.last = Instant::now();
        self.server.update(dt); // строго ДО transport.update (порядок renet)
        let result = match &mut self.transport {
            ServerTransport::Lan(t) => t.update(dt, &mut self.server),
            ServerTransport::Internet(t) => t.update(dt, &mut self.server).map_err(Into::into),
        };
        if let Err(e) = result {
            // Например, ICMP port unreachable от исчезнувшего клиента —
            // не повод падать серверу.
            log::debug!("netcode server update: {e}");
        }
        let mut out = Vec::new();
        while let Some(ev) = self.server.get_event() {
            match ev {
                ServerEvent::ClientConnected { client_id } => {
                    out.push(TransportEvent::Connected(client_id));
                }
                ServerEvent::ClientDisconnected { client_id, reason } => {
                    log::debug!("клиент {client_id} отключён: {reason}");
                    out.push(TransportEvent::Disconnected(client_id));
                }
            }
        }
        for client_id in self.server.clients_id() {
            while let Some(msg) = self.server.receive_message(client_id, CHANNEL) {
                out.push(TransportEvent::Message(client_id, msg.to_vec()));
            }
        }
        out
    }

    fn flush(&mut self) {
        match &mut self.transport {
            ServerTransport::Lan(t) => t.send_packets(&mut self.server),
            ServerTransport::Internet(t) => t.send_packets(&mut self.server),
        }
    }
}

// ---- клиент ---------------------------------------------------------------

/// Клиентский линк на хоста. Одноразовый: после обрыва netcode-сессия не
/// реанимируется — на реконнект создаётся новый транспорт (и новый client_id).
pub struct UdpClientTransport {
    pub(crate) returned: Option<MatchReturn>,
    pub(crate) ticket_error: Option<String>,
    pub(crate) room_session: Option<u64>,
    invitation: Option<Invitation>,
    client: RenetClient,
    transport: ClientTransport,
    last: Instant,
    /// Connected/Disconnected выдаются в poll() ровно по разу.
    connected_seen: bool,
    disconnected_seen: bool,
    local: Option<(LocalHostLink, PeerId, SocketAddr)>,
}

enum ClientTransport {
    Login(internet::Login),
    Fetch(Box<internet::Fetch>),
    Active(Box<NetcodeClientTransport>),
    Closed,
}

impl ClientTransport {
    fn active(socket: UdpSocket, auth: ClientAuthentication) -> io::Result<Self> {
        let transport =
            NetcodeClientTransport::new(unix_now(), auth, socket).map_err(io::Error::other)?;
        Ok(Self::Active(Box::new(transport)))
    }

    fn poll_ticket(&mut self) -> io::Result<()> {
        if let Self::Login(login) = self {
            if let Some(fetch) = login.poll()? {
                *self = Self::Fetch(Box::new(fetch));
            }
        }
        if let Self::Fetch(fetch) = self {
            if let Some(auth) = fetch.poll()? {
                let Self::Fetch(fetch) = std::mem::replace(self, Self::Closed) else {
                    unreachable!();
                };
                *self = Self::active(fetch.socket, auth)?;
            }
        }
        Ok(())
    }
}

impl UdpClientTransport {
    /// Передать уже подключённый сокет из лобби в новую сессию матча.
    pub(crate) fn into_match(mut self) -> Self {
        self.connected_seen = false;
        self.disconnected_seen = false;
        self
    }

    /// Подключение к `server`: loopback-адрес → bind 127.0.0.1:0, иначе
    /// 0.0.0.0:0 (LAN); для IPv6 — их аналоги.
    pub fn connect(server: SocketAddr) -> io::Result<Self> {
        Self::connect_with_host(server, None)
    }

    /// При реджойне заменяем данные старого сокета до первого poll/flush.
    pub fn connect_with_host(server: SocketAddr, link: Option<&LocalHostLink>) -> io::Result<Self> {
        Self::open(server, link, None)
    }
    pub fn invitation(&self) -> Option<Invitation> {
        self.invitation.clone()
    }
    pub fn connect_invited(invitation: Invitation) -> io::Result<Self> {
        Self::open(invitation.address(), None, Some(invitation))
    }
    fn open(
        server: SocketAddr,
        link: Option<&LocalHostLink>,
        invitation: Option<Invitation>,
    ) -> io::Result<Self> {
        if link.is_some() && !server.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "встроенный хост требует loopback",
            ));
        }
        if !server.ip().is_loopback() && loopback_only() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "CR_LOOPBACK_ONLY=1 разрешает подключения только к loopback",
            ));
        }
        let bind: SocketAddr = match server {
            SocketAddr::V4(a) if a.ip().is_loopback() => (Ipv4Addr::LOCALHOST, 0).into(),
            SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
            SocketAddr::V6(a) if a.ip().is_loopback() => (Ipv6Addr::LOCALHOST, 0).into(),
            SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
        };
        let socket = UdpSocket::bind(bind)?;
        #[cfg(windows)]
        reserve_receive_buffer(&socket);
        #[cfg(windows)]
        disable_udp_connreset(&socket)?;
        let addr = socket.local_addr()?;
        let authority = link.and_then(|l| l.authority.lock().expect("local auth").clone());
        if server.port() == INTERNET_PORT && authority.is_none() && invitation.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "UDP 7778 требует защищённого подключения",
            ));
        }
        let transport = if let Some(inv) = invitation.as_ref().filter(|inv| inv.needs_login()) {
            ClientTransport::Login(internet::Login::start(inv.clone(), socket)?)
        } else if let Some(inv) = invitation.as_ref().filter(|inv| inv.needs_fetch()) {
            ClientTransport::Fetch(Box::new(inv.fetch(socket)?))
        } else if let Some(authority) = authority {
            ClientTransport::active(socket, authority.local_auth(server)?.1)?
        } else if let Some(inv) = invitation.as_ref() {
            ClientTransport::active(socket, inv.next_auth()?.1)?
        } else {
            ClientTransport::active(
                socket,
                ClientAuthentication::Unsecure {
                    protocol_id: PROTOCOL_ID,
                    client_id: fresh_client_id(),
                    server_addr: server,
                    user_data: None,
                },
            )?
        };
        let local = link.map(|link| {
            let ClientTransport::Active(active) = &transport else {
                unreachable!("локальный игрок получает билет напрямую");
            };
            let client_id = active.client_id();
            *link.endpoint.lock().expect("локальный сокет") = Some((client_id, addr));
            (link.clone(), client_id, addr)
        });
        Ok(UdpClientTransport {
            returned: None,
            ticket_error: None,
            invitation,
            client: RenetClient::new(connection_config()),
            transport,
            last: Instant::now(),
            connected_seen: false,
            room_session: None,
            disconnected_seen: false,
            local,
        })
    }

    /// Сглаженная задержка до хоста, мс (см. [`UdpServerTransport::rtt_ms`]).
    pub fn rtt_ms(&self) -> f64 {
        self.client.rtt() * 1000.0
    }

    /// Соединение мертво (реконнект — только новым транспортом).
    pub fn is_disconnected(&self) -> bool {
        self.client.is_disconnected()
    }
}

impl Transport for UdpClientTransport {
    fn send(&mut self, _peer: PeerId, bytes: Vec<u8>) {
        if !self.client.is_disconnected() {
            self.client.send_message(CHANNEL, bytes);
        }
    }

    fn poll(&mut self) -> Vec<TransportEvent> {
        let dt = self.last.elapsed();
        self.last = Instant::now();
        self.client.update(dt);
        if let Err(e) = self.transport.poll_ticket() {
            self.ticket_error = Some(e.to_string());
            log::debug!("Ошибка получения билета: {e}");
            self.transport = ClientTransport::Closed;
            self.client.disconnect_due_to_transport();
        }
        if let ClientTransport::Active(active) = &mut self.transport {
            if let Err(e) = active.update(dt, &mut self.client) {
                // Сетевую ошибку логируем; решение об обрыве принимает netcode.
                log::debug!("netcode client update: {e}");
            }
        }
        let mut out = Vec::new();
        if self.client.is_disconnected() {
            if !self.disconnected_seen {
                self.disconnected_seen = true;
                log::debug!("клиент отключён: {:?}", self.client.disconnect_reason());
                out.push(TransportEvent::Disconnected(SERVER_PEER));
            }
            return out;
        }
        if self.client.is_connected() {
            if !self.connected_seen {
                self.connected_seen = true;
                out.push(TransportEvent::Connected(SERVER_PEER));
            }
            while let Some(msg) = self.client.receive_message(CHANNEL) {
                out.push(TransportEvent::Message(SERVER_PEER, msg.to_vec()));
            }
        }
        out
    }

    fn flush(&mut self) {
        if let ClientTransport::Active(active) = &mut self.transport {
            if let Err(e) = active.send_packets(&mut self.client) {
                log::debug!("netcode client send_packets: {e}");
            }
        }
    }
}

impl Drop for UdpClientTransport {
    /// Мгновенные disconnect-пакеты (ловушка №9): без них хост держит слот
    /// «призрака» до таймаута netcode 15 с, и реджойн ждёт зря.
    fn drop(&mut self) {
        if let Some((link, peer, addr)) = &self.local {
            let mut endpoint = link.endpoint.lock().expect("локальный сокет");
            if *endpoint == Some((*peer, *addr)) {
                *endpoint = None;
            }
        }
        if let ClientTransport::Active(active) = &mut self.transport {
            active.disconnect();
        }
    }
}
