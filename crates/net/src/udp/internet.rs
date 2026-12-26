//! One ephemeral authority per Internet room. Guests only receive standard
//! netcode tickets. Every socket (including reconnects) needs a fresh ticket.
use super::*;
use renet_netcode::{generate_random_bytes, ConnectToken, NETCODE_KEY_BYTES};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

pub(super) mod codes;
pub(super) mod password;
pub(super) use codes::{Book, Fetch};
pub(super) use password::{Login, PasswordRoom};

pub const INTERNET_PORT: u16 = 7778;
#[cfg(test)]
mod tests;

const MAGIC: &[u8] = b"C3JOIN01";
const TICKETS: usize = 64;
const LIFETIME: u64 = 24 * 60 * 60;
const LIMIT: u64 = 160 * 1024;

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Неверное или устаревшее приглашение",
    )
}
/// Подходит ли адрес для интернет-комнат независимо от локального режима запуска.
pub fn public(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && a != 0
        && a < 224
        && !(a == 100 && (64..128).contains(&b))
        && !(a == 198 && (18..=19).contains(&b))
}

#[derive(Clone)]
pub(super) struct Authority {
    key: [u8; NETCODE_KEY_BYTES],
    primary: SocketAddr,
    alternative: Option<SocketAddr>,
}
impl Authority {
    pub(super) fn routes(&self) -> (SocketAddr, Option<SocketAddr>) {
        (self.primary, self.alternative)
    }
    pub(super) fn new(ip: Ipv4Addr) -> io::Result<Self> {
        if loopback_only() || !public(ip) {
            return Err(io::Error::other(
                "Укажите внешний IPv4 для интернет-комнаты",
            ));
        }
        Ok(Self::at((ip, INTERNET_PORT).into()))
    }

    pub(super) fn protected(local: Option<Ipv4Addr>, public: Option<Ipv4Addr>) -> io::Result<Self> {
        if loopback_only() {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        let adapters = local
            .map(|_| local_ipv4_addresses())
            .transpose()?
            .unwrap_or_default();
        routes::validate_host(local, public, &adapters)?;
        let mut authority = Self::at((public.or(local).ok_or_else(invalid)?, INTERNET_PORT).into());
        authority.alternative = public.and(local).map(|ip| (ip, INTERNET_PORT).into());
        Ok(authority)
    }

    fn at(primary: SocketAddr) -> Self {
        Self {
            key: generate_random_bytes(),
            primary,
            alternative: None,
        }
    }
    pub(super) fn loopback(port: u16) -> Self {
        Self::at((Ipv4Addr::LOCALHOST, port).into())
    }
    #[cfg(test)]
    pub(super) fn with_relay(mut self, relay: SocketAddr) -> Self {
        assert!(relay.ip().is_loopback());
        self.alternative = Some(relay);
        self
    }
    pub(super) fn set_test_port(&mut self, port: u16) {
        assert!(self.primary.ip().is_loopback());
        self.primary.set_port(port);
    }

    pub(super) fn accepts_source(&self, source: IpAddr) -> bool {
        matches!(self.primary.ip(), IpAddr::V4(ip) if public(ip))
            || source.is_loopback()
            || matches!(source, IpAddr::V4(ip) if is_private_ipv4(ip))
    }

    pub(super) fn addresses(&self) -> Vec<SocketAddr> {
        let mut addresses = vec![self.primary];
        addresses.extend(self.alternative);
        let local = (Ipv4Addr::LOCALHOST, self.primary.port()).into();
        if !addresses.contains(&local) {
            addresses.push(local);
        }
        addresses
    }
    pub(super) fn authentication(&self) -> ServerAuthentication {
        ServerAuthentication::Secure {
            private_key: self.key,
        }
    }
    fn token(&self, now: Duration, addr: SocketAddr, id: u64) -> io::Result<ConnectToken> {
        ConnectToken::generate(
            now,
            PROTOCOL_ID,
            LIFETIME,
            id,
            15,
            vec![addr],
            None,
            &self.key,
        )
        .map_err(io::Error::other)
    }
    pub(super) fn local_auth(&self, addr: SocketAddr) -> io::Result<(u64, ClientAuthentication)> {
        if addr.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) || addr.port() != self.primary.port() {
            return Err(invalid());
        }
        let id = u64::from_le_bytes(generate_random_bytes()) | (255u64 << 56);
        Ok((
            id,
            ClientAuthentication::Secure {
                connect_token: self.token(unix_now(), addr, id)?,
            },
        ))
    }
}

fn valid_ticket(token: &ConnectToken, address: SocketAddr, id: u64) -> bool {
    token.server_addresses[0] == Some(address)
        && token.server_addresses[1..].iter().all(Option::is_none)
        && token.protocol_id == PROTOCOL_ID
        && token.timeout_seconds == 15
        && token.expire_timestamp > unix_now().as_secs()
        && token.expire_timestamp.checked_sub(token.create_timestamp) == Some(LIFETIME)
        && (1..=10).contains(&(id >> 56))
        && token.client_id == id
}

/// The password flow keeps its personal ticket in memory and, on Windows,
/// in a DPAPI-protected profile entry. No private key or secret in logs.
#[derive(Clone)]
pub struct Invitation {
    address: SocketAddr,
    source: Source,
    spent: PathBuf,
}

#[derive(Clone)]
enum Source {
    File(Arc<Mutex<VecDeque<ConnectToken>>>),
    Code(codes::Code),
    Password(Arc<Mutex<password::Guest>>),
    Memory(codes::Code, Arc<Mutex<u64>>),
}

impl Invitation {
    pub fn open(path: &Path, spent: PathBuf) -> io::Result<Self> {
        Self::read_file(path, spent, |addr| {
            public(*addr.ip()) && addr.port() == INTERNET_PORT
        })
    }

    pub(crate) fn read_file(
        path: &Path,
        spent: PathBuf,
        allowed: impl Fn(std::net::SocketAddrV4) -> bool,
    ) -> io::Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(invalid());
        }
        let mut data = bytes.strip_prefix(MAGIC).ok_or_else(invalid)?;
        let mut tickets = VecDeque::new();
        let mut first = None;
        for n in 0..TICKETS {
            let token = ConnectToken::read(&mut data).map_err(|_| invalid())?;
            let Some(SocketAddr::V4(addr)) = token.server_addresses[0] else {
                return Err(invalid());
            };
            if !allowed(addr)
                || !valid_ticket(&token, addr.into(), token.client_id)
                || token.client_id & 255 != n as u64
            {
                return Err(invalid());
            }
            let identity = (SocketAddr::V4(addr), token.client_id >> 8);
            if first.get_or_insert(identity) != &identity {
                return Err(invalid());
            }
            tickets.push_back(token);
        }
        if !data.is_empty() {
            return Err(invalid());
        }
        Ok(Self {
            address: first.ok_or_else(invalid)?.0,
            source: Source::File(Arc::new(Mutex::new(tickets))),
            spent,
        })
    }

    /// Разбор персонального кода. Запрос билета отправится при опросе транспорта.
    pub fn from_code(code: &str, spent: PathBuf) -> io::Result<Self> {
        let code = codes::Code::parse(code, INTERNET_PORT)?;
        if !matches!(code.address().ip(), IpAddr::V4(ip) if public(ip)) {
            return Err(invalid());
        }
        Ok(Self::with_code(code, spent))
    }

    pub(super) fn with_code(code: codes::Code, spent: PathBuf) -> Self {
        Self {
            address: code.address(),
            source: Source::Code(code),
            spent,
        }
    }

    pub(super) fn in_memory(code: codes::Code, used: Arc<Mutex<u64>>) -> Self {
        Self {
            address: code.address(),
            source: Source::Memory(code, used),
            spent: PathBuf::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn loopback_code(code: &str, spent: PathBuf, port: u16) -> io::Result<Self> {
        let code = codes::Code::parse(code, port)?;
        if !code.address().ip().is_loopback() {
            return Err(invalid());
        }
        Ok(Self::with_code(code, spent))
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    fn code(&self) -> io::Result<codes::Code> {
        match &self.source {
            Source::Code(code) | Source::Memory(code, _) => Ok(code.clone()),
            Source::Password(guest) => guest.lock().unwrap().code.clone().ok_or_else(invalid),
            Source::File(_) => Err(invalid()),
        }
    }

    fn used(&self, id: u64) -> io::Result<bool> {
        if let Source::Memory(_, used) = &self.source {
            return Ok(*used.lock().unwrap() & (1 << (id & 255)) != 0);
        }
        if let Source::Password(guest) = &self.source {
            let guest = guest.lock().unwrap();
            if !guest.persisted {
                return Ok(guest.used & (1 << (id & 255)) != 0);
            }
        }
        self.marker(id).try_exists()
    }

    fn marker(&self, id: u64) -> PathBuf {
        self.spent.join(format!("{id:016x}.used"))
    }

    fn claim(&self, id: u64) -> io::Result<bool> {
        if let Source::Memory(_, used) = &self.source {
            let mut used = used.lock().unwrap();
            let bit = 1 << (id & 255);
            let fresh = *used & bit == 0;
            *used |= bit;
            return Ok(fresh);
        }
        if let Source::Password(guest) = &self.source {
            let mut guest = guest.lock().unwrap();
            if !guest.persisted {
                let bit = 1 << (id & 255);
                let fresh = guest.used & bit == 0;
                guest.used |= bit;
                return Ok(fresh);
            }
        }
        self.create_marker(id)
    }

    fn create_marker(&self, id: u64) -> io::Result<bool> {
        match File::create_new(self.marker(id)) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub(super) fn fetch(&self, socket: UdpSocket) -> io::Result<Fetch> {
        if matches!(self.source, Source::Code(_)) {
            fs::create_dir_all(&self.spent)?;
        }
        Fetch::new(self.clone(), socket)
    }

    pub(super) fn needs_fetch(&self) -> bool {
        !matches!(self.source, Source::File(_))
    }

    pub(super) fn next_auth(&self) -> io::Result<(u64, ClientAuthentication)> {
        let Source::File(tickets) = &self.source else {
            return Err(invalid());
        };
        fs::create_dir_all(&self.spent)?;
        let mut tickets = tickets.lock().expect("ticket queue");
        while let Some(token) = tickets.pop_front() {
            if token.expire_timestamp <= unix_now().as_secs() {
                return Err(invalid());
            }
            let id = token.client_id;
            if self.claim(id)? {
                return Ok((
                    id,
                    ClientAuthentication::Secure {
                        connect_token: token,
                    },
                ));
            }
        }
        Err(exhausted())
    }
}

fn exhausted() -> io::Error {
    io::Error::other("Приглашение исчерпано")
}
