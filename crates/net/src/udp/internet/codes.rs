//! Personal codes grant access to one batch of standard netcode tickets.
//! The server only looks up a pre-sealed datagram by client id.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use renetcode::NETCODE_MAX_PACKET_BYTES;
use std::io::Write;

const PREFIX: &str = "C3I1-";
const REQUEST: &[u8; 8] = b"C3TICK01";
const RESPONSE: &[u8; 8] = b"C3SEAL01";
const HEADER: usize = 16;
const NONCE: usize = 24;
pub(super) const RETRY: Duration = Duration::from_millis(300);
pub(super) const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub(in crate::udp) struct Code {
    address: SocketAddr,
    pub(in crate::udp) base: u64,
    pub(in crate::udp) expiry: u32,
    alternate: bool,
    key: [u8; 32],
}

impl Code {
    pub(in crate::udp) fn alternate(mut self, addr: SocketAddr) -> Self {
        self.address = addr;
        self.alternate = true;
        self
    }

    pub(in crate::udp) fn same_right(&self, other: &Self) -> bool {
        self.base == other.base && self.expiry == other.expiry && self.key == other.key
    }
    pub(super) fn new(address: SocketAddr, seat: u64, now: Duration) -> io::Result<Self> {
        let expiry = u32::try_from(now.as_secs() + LIFETIME).map_err(|_| invalid())?;
        Ok(Self {
            address,
            alternate: false,
            base: (seat << 56)
                | (u64::from_be_bytes(generate_random_bytes()) & 0x00ff_ffff_ffff_ff00),
            expiry,
            key: generate_random_bytes(),
        })
    }

    pub(super) fn matches(&self, id: u64) -> bool {
        self.base == id & !255 && !self.expired()
    }

    pub(super) fn response(&self, authority: &Authority, id: u64) -> Option<Vec<u8>> {
        if !self.matches(id) || id - self.base >= TICKETS as u64 {
            return None;
        }
        let now = Duration::from_secs(u64::from(self.expiry) - LIFETIME);
        let token = authority.token(now, self.address, id).ok()?;
        self.seal(&token).ok()
    }

    pub(in crate::udp) fn address(&self) -> SocketAddr {
        self.address
    }

    pub(in crate::udp) fn encode(&self) -> String {
        let IpAddr::V4(ip) = self.address.ip() else {
            unreachable!("IPv4 only");
        };
        let mut bytes = [0; 48];
        bytes[..4].copy_from_slice(&ip.octets());
        bytes[4..12].copy_from_slice(&self.base.to_be_bytes());
        bytes[12..16].copy_from_slice(&self.expiry.to_be_bytes());
        bytes[16..].copy_from_slice(&self.key);
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes))
    }

    pub(in crate::udp) fn parse(text: &str, port: u16) -> io::Result<Self> {
        let body = text.trim().strip_prefix(PREFIX).ok_or_else(invalid)?;
        if body.len() != 64 {
            return Err(invalid());
        }
        let mut bytes = [0; 48];
        URL_SAFE_NO_PAD
            .decode_slice(body, &mut bytes)
            .map_err(|_| invalid())?;
        let code = Self {
            alternate: false,
            address: (Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]), port).into(),
            base: u64::from_be_bytes(bytes[4..12].try_into().unwrap()),
            expiry: u32::from_be_bytes(bytes[12..16].try_into().unwrap()),
            key: bytes[16..].try_into().unwrap(),
        };
        if !(1..=10).contains(&(code.base >> 56)) || code.base & 255 != 0 || code.expired() {
            return Err(invalid());
        }
        Ok(code)
    }

    pub(in crate::udp) fn expired(&self) -> bool {
        unix_now().as_secs() >= u64::from(self.expiry)
    }

    fn seal(&self, token: &ConnectToken) -> io::Result<Vec<u8>> {
        let mut plain = Vec::new();
        token.write(&mut plain)?;
        let nonce: [u8; NONCE] = generate_random_bytes();
        let mut packet = Vec::new();
        packet.extend_from_slice(RESPONSE);
        packet.extend_from_slice(&token.client_id.to_be_bytes());
        packet.extend_from_slice(&nonce);
        let cipher = XChaCha20Poly1305::new((&self.key).into());
        let encrypted = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &plain,
                    aad: &packet[..HEADER],
                },
            )
            .map_err(|_| invalid())?;
        packet.extend_from_slice(&encrypted);
        if packet.len() > NETCODE_MAX_PACKET_BYTES {
            return Err(invalid());
        }
        Ok(packet)
    }

    fn open(&self, id: u64, packet: &[u8]) -> io::Result<Vec<u8>> {
        if packet.len() < HEADER + NONCE
            || !packet.starts_with(RESPONSE)
            || packet[8..HEADER] != id.to_be_bytes()
        {
            return Err(invalid());
        }
        let cipher = XChaCha20Poly1305::new((&self.key).into());
        cipher
            .decrypt(
                XNonce::from_slice(&packet[HEADER..HEADER + NONCE]),
                Payload {
                    msg: &packet[HEADER + NONCE..],
                    aad: &packet[..HEADER],
                },
            )
            .map_err(|_| invalid())
    }
}

impl Drop for Code {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.key.zeroize();
    }
}

struct Batch {
    code: Code,
    packets: Vec<Vec<u8>>,
    alternate: Vec<Vec<u8>>,
}

pub(in crate::udp) struct Book(Vec<Batch>);

impl Book {
    pub(in crate::udp) fn new(authority: &Authority) -> io::Result<Self> {
        let now = unix_now();
        let mut batches = Vec::new();
        for seat in 1..=10u64 {
            let code = Code::new(authority.primary, seat, now)?;
            let mut packets = Vec::with_capacity(TICKETS);
            for index in 0..TICKETS {
                let token = authority.token(now, authority.primary, code.base + index as u64)?;
                packets.push(code.seal(&token)?);
            }
            let mut alternate = Vec::new();
            if let Some(addr) = authority.alternative {
                for index in 0..TICKETS {
                    let token = authority.token(now, addr, code.base + index as u64)?;
                    alternate.push(code.seal(&token)?);
                }
            }
            batches.push(Batch {
                code,
                packets,
                alternate,
            });
        }
        Ok(Self(batches))
    }

    fn batch(&self, seat: u8) -> Option<&Batch> {
        self.0.get(usize::from(seat.checked_sub(1)?))
    }

    pub(in crate::udp) fn code(&self, seat: u8) -> Option<String> {
        let batch = self.batch(seat)?;
        (!batch.code.expired()).then(|| batch.code.encode())
    }

    pub(in crate::udp) fn write_files(&self, dir: &Path) -> io::Result<()> {
        if self.0[0].code.expired() {
            return Err(invalid());
        }
        fs::create_dir(dir)?;
        for (seat, batch) in self.0.iter().enumerate() {
            let mut file = File::create_new(dir.join(format!("guest-{}.c3join", seat + 1)))?;
            file.write_all(MAGIC)?;
            for (index, packet) in batch.packets.iter().enumerate() {
                let plain = batch.code.open(batch.code.base + index as u64, packet)?;
                file.write_all(&plain)?;
            }
            file.sync_all()?;
        }
        Ok(())
    }

    pub(in crate::udp) fn response(&self, request: &[u8]) -> Option<&[u8]> {
        let id = requested_id(request)?;
        let batch = self.batch((id >> 56) as u8)?;
        if !batch.code.matches(id) {
            return None;
        }
        let packets = match request[HEADER] {
            0 => &batch.packets,
            1 => &batch.alternate,
            _ => return None,
        };
        packets.get((id & 255) as usize).map(Vec::as_slice)
    }
}

pub(super) fn requested_id(request: &[u8]) -> Option<u64> {
    if request.len() != NETCODE_MAX_PACKET_BYTES || !request.starts_with(REQUEST) {
        return None;
    }
    Some(u64::from_be_bytes(request[8..HEADER].try_into().unwrap()))
}

pub(in crate::udp) struct Fetch {
    invitation: Invitation,
    code: Code,
    pub(in crate::udp) socket: UdpSocket,
    id: u64,
    deadline: Instant,
    retry_at: Instant,
}

impl Fetch {
    pub(super) fn new(invitation: Invitation, socket: UdpSocket) -> io::Result<Self> {
        let code = invitation.code()?;
        socket.set_nonblocking(true)?;
        let now = Instant::now();
        Ok(Self {
            id: Self::next_id(&invitation)?,
            code,
            invitation,
            socket,
            deadline: now + TIMEOUT,
            retry_at: now,
        })
    }

    fn next_id(invitation: &Invitation) -> io::Result<u64> {
        let code = invitation.code()?;
        if code.expired() {
            return Err(invalid());
        }
        for index in 0..TICKETS {
            let id = code.base + index as u64;
            if !invitation.used(id)? {
                return Ok(id);
            }
        }
        Err(exhausted())
    }

    pub(in crate::udp) fn poll(&mut self) -> io::Result<Option<ClientAuthentication>> {
        let code = &self.code;
        let now = Instant::now();
        if code.expired() || now >= self.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Нет ответа от хоста",
            ));
        }
        let mut packet = [0; NETCODE_MAX_PACKET_BYTES];
        if now >= self.retry_at {
            packet[..8].copy_from_slice(REQUEST);
            packet[8..HEADER].copy_from_slice(&self.id.to_be_bytes());
            packet[HEADER] = u8::from(code.alternate);
            match self.socket.send_to(&packet, code.address) {
                Ok(_) => self.retry_at = now + RETRY,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }
        for _ in 0..16 {
            let (len, from) = match self.socket.recv_from(&mut packet) {
                Ok(result) => result,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            };
            if from != code.address {
                continue;
            }
            let Ok(plain) = code.open(self.id, &packet[..len]) else {
                continue;
            };
            let mut data = plain.as_slice();
            let token = ConnectToken::read(&mut data).map_err(|_| invalid())?;
            if !data.is_empty()
                || !valid_ticket(&token, code.address, self.id)
                || token.expire_timestamp != u64::from(code.expiry)
            {
                return Err(invalid());
            }
            if self.invitation.claim(self.id)? {
                return Ok(Some(ClientAuthentication::Secure {
                    connect_token: token,
                }));
            }
            // Два одновременных входа с одним профилем. Сменить билет после гонки.
            self.id = Self::next_id(&self.invitation)?;
            self.retry_at = now;
            break;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public_book() -> Book {
        let authority = Authority::at(([1, 2, 3, 4], INTERNET_PORT).into());
        Book::new(&authority).unwrap()
    }

    #[test]
    fn public_code_validation_and_expiry() {
        let mut book = public_book();
        let code = book.code(1).unwrap();
        assert_eq!(code.len(), 69);
        assert!(book.code(0).is_none() && book.code(11).is_none());
        let invite = Invitation::from_code(&format!(" {code}\n"), PathBuf::new()).unwrap();
        assert_eq!(invite.address(), ([1, 2, 3, 4], INTERNET_PORT).into());
        for bad in ["", &code[..68], &code[1..], "C3I1-#"] {
            assert!(Invitation::from_code(bad, PathBuf::new()).is_err());
        }
        let first = &mut book.0[0].code;
        first.address = (Ipv4Addr::LOCALHOST, INTERNET_PORT).into();
        assert!(Invitation::from_code(&first.encode(), PathBuf::new()).is_err());
        first.address = invite.address();
        first.expiry = unix_now().as_secs() as u32;
        assert!(Invitation::from_code(&first.encode(), PathBuf::new()).is_err());
        assert!(book.code(1).is_none());
    }

    #[test]
    fn dual_routes_share_one_ticket_series_but_each_token_has_its_own_address() {
        let wan = ([1, 2, 3, 4], INTERNET_PORT).into();
        let lan = ([192, 168, 1, 20], INTERNET_PORT).into();
        let mut authority = Authority::at(wan);
        authority.alternative = Some(lan);
        let book = Book::new(&authority).unwrap();
        let code = &book.0[0].code;
        let mut request = [0; NETCODE_MAX_PACKET_BYTES];
        request[..8].copy_from_slice(REQUEST);
        request[8..HEADER].copy_from_slice(&code.base.to_be_bytes());
        for (route, expected) in [(0, wan), (1, lan)] {
            request[HEADER] = route;
            let reply = book.response(&request).unwrap();
            let bytes = code.open(code.base, reply).unwrap();
            let token = ConnectToken::read(&mut bytes.as_slice()).unwrap();
            assert!(valid_ticket(&token, expected, code.base));
        }
        request[HEADER] = 2;
        assert!(book.response(&request).is_none());
        let dir = std::env::temp_dir().join(format!("c3-routes-{}", fresh_client_id()));
        fs::create_dir_all(&dir).unwrap();
        let public = Invitation::with_code(code.clone(), dir.clone());
        let private = Invitation::with_code(code.clone().alternate(lan), dir.clone());
        assert!(public.claim(code.base).unwrap());
        assert_eq!(Fetch::next_id(&private).unwrap(), code.base + 1);
        assert!(!private.claim(code.base).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sealed_datagrams_share_ticket_ids_with_file_and_never_amplify() {
        let book = public_book();
        let first = &book.0[0];
        let id = first.code.base;
        let mut packet = [0; NETCODE_MAX_PACKET_BYTES];
        packet[..8].copy_from_slice(REQUEST);
        packet[8..HEADER].copy_from_slice(&id.to_be_bytes());
        assert!(book.response(&packet[..HEADER]).is_none());
        let reply = book.response(&packet).unwrap();
        assert!(reply.len() <= packet.len());
        assert_eq!(book.response(&packet), Some(reply));
        assert!(book.0[1].code.open(id, reply).is_err());
        let mut damaged = reply.to_vec();
        damaged[HEADER + NONCE] ^= 1;
        assert!(first.code.open(id, &damaged).is_err());
        packet[8..HEADER].copy_from_slice(&(id + TICKETS as u64).to_be_bytes());
        assert!(book.response(&packet).is_none());
        let dir = std::env::temp_dir().join(format!("c3-book-{}", fresh_client_id()));
        book.write_files(&dir).unwrap();
        let spent = dir.join("spent");
        let file = Invitation::open(&dir.join("guest-1.c3join"), spent.clone()).unwrap();
        let code = Invitation::from_code(&first.code.encode(), spent).unwrap();
        let bytes = first.code.open(id, reply).unwrap();
        let exported = fs::read(dir.join("guest-1.c3join")).unwrap();
        assert!(exported[MAGIC.len()..].starts_with(&bytes));
        assert_eq!(file.next_auth().unwrap().0, id);
        assert_eq!(Fetch::next_id(&code).unwrap(), id + 1);
        assert!(code.claim(id + 1).unwrap());
        assert_eq!(file.next_auth().unwrap().0, id + 2);
        for _ in 3..TICKETS {
            file.next_auth().unwrap();
        }
        assert!(Fetch::next_id(&code).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fetch_retries_same_ticket_and_ignores_invalid_response_until_timeout() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let addr = server.local_addr().unwrap();
        let book = Book::new(&Authority::loopback(addr.port())).unwrap();
        let dir = std::env::temp_dir().join(format!("c3-fetch-{}", fresh_client_id()));
        let invite =
            Invitation::loopback_code(&book.code(1).unwrap(), dir.clone(), addr.port()).unwrap();
        let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut fetch = invite.fetch(client).unwrap();
        let mut packet = [0; NETCODE_MAX_PACKET_BYTES];
        assert!(fetch.poll().unwrap().is_none());
        let (len, from) = server.recv_from(&mut packet).unwrap();
        let reply = book.response(&packet[..len]).unwrap();
        let mut damaged = reply.to_vec();
        damaged[HEADER + NONCE] ^= 1;
        server.send_to(&damaged, from).unwrap();
        fetch.retry_at = Instant::now();
        assert!(fetch.poll().unwrap().is_none());
        let mut retry = [0; NETCODE_MAX_PACKET_BYTES];
        let (retry_len, _) = server.recv_from(&mut retry).unwrap();
        assert_eq!(&packet[..len], &retry[..retry_len]);
        fetch.deadline = Instant::now();
        assert!(fetch.poll().is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }
}
