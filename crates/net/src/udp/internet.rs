//! One ephemeral authority per Internet room. Guests only receive standard
//! netcode tickets. Every socket (including reconnects) needs a fresh ticket.
use super::*;
use renet_netcode::{generate_random_bytes, ConnectToken, NETCODE_KEY_BYTES};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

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
fn public(ip: Ipv4Addr) -> bool {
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
    public: SocketAddr,
}
impl Authority {
    pub(super) fn new(ip: Ipv4Addr) -> io::Result<Self> {
        if loopback_only() || !public(ip) {
            return Err(io::Error::other(
                "Укажите внешний IPv4 для интернет-комнаты",
            ));
        }
        Ok(Self {
            key: generate_random_bytes(),
            public: (ip, INTERNET_PORT).into(),
        })
    }
    pub(super) fn addresses(&self) -> Vec<SocketAddr> {
        vec![self.public, (Ipv4Addr::LOCALHOST, INTERNET_PORT).into()]
    }
    pub(super) fn authentication(&self) -> ServerAuthentication {
        ServerAuthentication::Secure {
            private_key: self.key,
        }
    }
    fn token(&self, addr: SocketAddr, id: u64) -> io::Result<ConnectToken> {
        ConnectToken::generate(
            unix_now(),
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
        if !addr.ip().is_loopback() || addr.port() != INTERNET_PORT {
            return Err(invalid());
        }
        let id = u64::from_le_bytes(generate_random_bytes()) | (255u64 << 56);
        Ok((
            id,
            ClientAuthentication::Secure {
                connect_token: self.token(addr, id)?,
            },
        ))
    }
    pub(super) fn write_files(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir(dir)?;
        for seat in 1..=10u64 {
            let mut file = File::create_new(dir.join(format!("guest-{seat}.c3join")))?;
            file.write_all(MAGIC)?;
            // Upper byte is the invite identity, authenticated inside the token.
            let base = (seat << 56)
                | (u64::from_le_bytes(generate_random_bytes()) & 0x00ff_ffff_ffff_ff00);
            for n in 0..TICKETS {
                self.token(self.public, base + n as u64)?.write(&mut file)?;
            }
            file.sync_all()?;
        }
        Ok(())
    }
}

/// The cache holds only spent-ticket markers. No private key or secret in logs.
#[derive(Clone)]
pub struct Invitation {
    address: SocketAddr,
    tickets: Arc<Mutex<VecDeque<ConnectToken>>>,
    spent: PathBuf,
}
impl Invitation {
    pub fn open(path: &Path, spent: PathBuf) -> io::Result<Self> {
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
            if !public(*addr.ip())
                || addr.port() != INTERNET_PORT
                || token.server_addresses[1..].iter().any(Option::is_some)
                || token.protocol_id != PROTOCOL_ID
                || token.timeout_seconds != 15
                || token.expire_timestamp <= unix_now().as_secs()
                || token.expire_timestamp.checked_sub(token.create_timestamp) != Some(LIFETIME)
                || !(1..=10).contains(&(token.client_id >> 56))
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
            tickets: Arc::new(Mutex::new(tickets)),
            spent,
        })
    }
    pub fn address(&self) -> SocketAddr {
        self.address
    }
    pub(super) fn next_auth(&self) -> io::Result<(u64, ClientAuthentication)> {
        fs::create_dir_all(&self.spent)?;
        let mut tickets = self.tickets.lock().expect("ticket queue");
        while let Some(token) = tickets.pop_front() {
            if token.expire_timestamp <= unix_now().as_secs() {
                return Err(invalid());
            }
            let id = token.client_id;
            match File::create_new(self.spent.join(format!("{id:016x}.used"))) {
                Ok(_) => {
                    return Ok((
                        id,
                        ClientAuthentication::Secure {
                            connect_token: token,
                        },
                    ))
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("Приглашение исчерпано"))
    }
}
