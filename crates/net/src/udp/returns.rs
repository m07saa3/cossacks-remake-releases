//! Personal rights for one handoff. Only the DPAPI envelope is persistent.
use super::*;
use crate::handoff::{Attempt, Grant, Member};
use internet::codes::Code;
use std::path::PathBuf;

#[derive(Clone)]
pub struct MatchReturn {
    grant: Grant,
    code: Code,
    memory: Option<Arc<Mutex<u64>>>,
}

fn directory() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(|root| PathBuf::from(root).join("cossacks-remake"))
        .unwrap_or_default()
        .join("used-invitations")
}

impl MatchReturn {
    /// Compare a transfer and participant without exposing the invitation.
    pub fn same_match(&self, other: &Self) -> bool {
        self.grant.attempt == other.grant.attempt
            && self.grant.target == other.grant.target
            && self.grant.member == other.grant.member
    }

    pub fn name(&self) -> &str {
        &self.grant.member.name
    }
    pub fn side(&self) -> u8 {
        self.grant.member.side
    }
    pub fn address(&self) -> SocketAddr {
        self.code.address()
    }
    pub fn expires_at(&self) -> u64 {
        self.code.expiry.into()
    }

    pub fn connect(&self) -> io::Result<UdpClientTransport> {
        if self.address().ip().is_loopback() && !loopback_only() {
            return Err(io::Error::other(
                "Преемник доступен только на своём компьютере",
            ));
        }
        if self.code.expired() {
            return Err(io::Error::other("Срок доступа к матчу истёк"));
        }
        let invitation = if let Some(used) = &self.memory {
            Invitation::in_memory(self.code.clone(), used.clone())
        } else {
            Invitation::with_code(self.code.clone(), directory())
        };
        let mut socket = UdpClientTransport::connect_invited(invitation)?;
        socket.room_session = Some(self.grant.target);
        socket.returned = Some(self.clone());
        Ok(socket)
    }

    fn path(&self) -> PathBuf {
        let a = self.grant.attempt;
        directory().join(format!(
            "match-{:016x}-{:016x}-{:016x}-{:02x}.bin",
            a.source, a.number, self.grant.target, self.grant.member.row
        ))
    }

    pub(crate) fn remove(&self) {
        let _ = std::fs::remove_file(self.path());
    }

    #[cfg(windows)]
    pub(crate) fn save(&self) -> io::Result<()> {
        if self.memory.is_some() {
            return Err(io::Error::other("Нет каталога билетов"));
        }
        if self.address().ip().is_loopback() && !loopback_only() {
            return Err(io::Error::other("Нет внешнего адреса преемника"));
        }
        use std::io::Write;
        let bytes = zeroize::Zeroizing::new(
            bincode::serde::encode_to_vec(
                (&self.grant, self.address()),
                bincode::config::standard(),
            )
            .map_err(io::Error::other)?,
        );
        #[cfg(test)]
        if std::env::var_os("CR_TEST_MATCH_DPAPI_FAILURE").is_some() {
            return Err(io::Error::other("Тестовый отказ DPAPI"));
        }
        let sealed = internet::password::profile::dpapi(&bytes, true)?;
        std::fs::create_dir_all(directory())?;
        let target = self.path();
        let temp = target.with_extension(format!("{:016x}.tmp", fresh_client_id()));
        let mut file = std::fs::File::create_new(&temp)?;
        let written = file.write_all(&sealed).and_then(|_| file.sync_all());
        drop(file);
        let result = written.and_then(|_| std::fs::rename(&temp, target));
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }

    #[cfg(not(windows))]
    pub(crate) fn save(&self) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    pub(crate) fn right(&self) -> u64 {
        self.code.base >> 8
    }
}

#[cfg(windows)]
fn load(path: &std::path::Path) -> io::Result<MatchReturn> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(4097)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Запись входа превышает лимит",
        ));
    }
    let plain = internet::password::profile::dpapi(&bytes, false)?;
    let ((grant, address), used): ((Grant, SocketAddr), _) =
        bincode::serde::decode_from_slice(&plain, bincode::config::standard().with_limit::<4096>())
            .map_err(io::Error::other)?;
    let entry = entries(grant, false)?
        .into_iter()
        .find(|e| e.address() == address && e.path() == path);
    entry
        .filter(|_| used == plain.len())
        .ok_or_else(|| io::Error::other("Неверный доступ к матчу"))
}

pub fn saved_matches() -> io::Result<Vec<MatchReturn>> {
    #[cfg(not(windows))]
    return Ok(Vec::new());
    #[cfg(windows)]
    {
        let files = match std::fs::read_dir(directory()) {
            Ok(files) => files,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut entries = Vec::new();
        for file in files {
            let file = file?;
            let path = file.path();
            if !file.file_type()?.is_file()
                || !file.file_name().to_string_lossy().starts_with("match-")
                || path.extension().is_none_or(|s| s != "bin")
            {
                continue;
            }
            if let Ok(entry) = load(&path) {
                entries.push(entry);
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.expires_at()));
        Ok(entries)
    }
}

pub(crate) fn entries(grant: Grant, private_first: bool) -> io::Result<Vec<MatchReturn>> {
    let invalid = || io::Error::other("Неверное право возврата");
    let m = &grant.member;
    let a = grant.attempt;
    if !crate::room::valid_text(&m.name, crate::room::NAME)
        || a.source == 0
        || a.number == 0
        || a.candidate as usize >= sim::MAX_PLAYERS
        || m.row >= 11
        || m.row == a.candidate
        || grant.target == a.source
        || grant.target == 0
        || (m.side != crate::SIDE_OBSERVER
            && (m.side != m.row || m.side as usize >= sim::MAX_PLAYERS))
    {
        return Err(invalid());
    }
    let primary = Code::parse(&grant.primary, grant.port)?;
    let IpAddr::V4(ip) = primary.address().ip() else {
        return Err(invalid());
    };
    if !(ip.is_loopback() && grant.port != 0
        || grant.port == INTERNET_PORT && (is_public_ipv4(ip) || is_private_ipv4(ip)))
    {
        return Err(invalid());
    }
    let mut result = vec![MatchReturn {
        grant: grant.clone(),
        code: primary.clone(),
        memory: None,
    }];
    if let Some(text) = &grant.alternate {
        let other = Code::parse(text, grant.port)?;
        if !is_public_ipv4(ip)
            || !crate::handoff::private(other.address())
            || !primary.same_right(&other)
        {
            return Err(invalid());
        }
        result.push(MatchReturn {
            grant,
            code: other.clone().alternate(other.address()),
            memory: None,
        });
        if private_first {
            result.reverse();
        }
    }
    Ok(result)
}

pub(crate) fn reserve(observed: Ipv4Addr) -> io::Result<UdpServerTransport> {
    if loopback_only() && observed.is_loopback() {
        return UdpServerTransport::internet_loopback(0);
    }
    if !is_private_ipv4(observed) && !is_public_ipv4(observed) {
        return Err(io::Error::other("Нет внешнего адреса преемника"));
    }
    let public = is_public_ipv4(observed).then_some(observed);
    let local = if is_private_ipv4(observed) {
        Some(observed)
    } else {
        local_ipv4_addresses()
            .ok()
            .and_then(|ips| (ips.len() == 1).then(|| ips[0]))
    };
    let authority = Authority::protected(local, public)?;
    UdpServerTransport::bind_inner(INTERNET_PORT, true, Some(authority))
}

pub(crate) fn grants(
    server: &UdpServerTransport,
    attempt: Attempt,
    members: &[Member],
) -> io::Result<Vec<Grant>> {
    let invalid = || io::Error::other("Нет персонального доступа");
    let (_, alternate) = server.authority.as_ref().ok_or_else(invalid)?.routes();
    let port = server.local_addr().port();
    members
        .iter()
        .filter_map(|member| {
            let seat = crate::handoff::seat(members, attempt, member.row)?;
            Some((member, seat))
        })
        .map(|(member, seat)| {
            let primary = server.invitation_code(seat).ok_or_else(invalid)?;
            let code = Code::parse(&primary, port)?;
            Ok(Grant {
                attempt,
                member: member.clone(),
                target: server.session,
                port,
                primary,
                alternate: alternate.map(|addr| code.alternate(addr).encode()),
            })
        })
        .collect()
}

/// A probe has its own socket and consumes a ticket. It never sends Hello.
pub(crate) struct Probe {
    activation: bool,
    retry_at: Instant,
    current: Option<(MatchReturn, UdpClientTransport)>,
    remaining: std::vec::IntoIter<MatchReturn>,
    fallback: MatchReturn,
    start: Instant,
}

impl Probe {
    pub fn new(mut entries: Vec<MatchReturn>) -> Self {
        if std::fs::create_dir_all(directory()).is_err() {
            let used = Arc::new(Mutex::new(0));
            for entry in &mut entries {
                entry.memory = Some(used.clone());
            }
        }
        Self {
            activation: false,
            retry_at: Instant::now(),
            current: None,
            fallback: entries[0].clone(),
            remaining: entries.into_iter(),
            start: Instant::now(),
        }
    }

    pub fn activation(entry: MatchReturn) -> Self {
        Self {
            activation: true,
            ..Self::new(vec![entry])
        }
    }

    pub fn poll(&mut self) -> Option<(MatchReturn, bool)> {
        if self.current.is_none() {
            let Some(entry) = self.remaining.next() else {
                if self.activation && !self.fallback.code.expired() {
                    if self.retry_at <= Instant::now() {
                        self.remaining = vec![self.fallback.clone()].into_iter();
                        self.retry_at = Instant::now() + Duration::from_secs(2);
                    }
                    return None;
                }
                return Some((self.fallback.clone(), false));
            };
            self.start = Instant::now();
            if entry.address().ip().is_loopback() && !loopback_only() {
                return Some((entry, false));
            }
            if let Ok(socket) = entry.connect() {
                self.current = Some((entry, socket));
            }
        }
        if let Some((entry, socket)) = &mut self.current {
            for event in socket.poll() {
                match event {
                    TransportEvent::Connected(_) => {
                        let msg = crate::ClientMsg::Handoff(crate::handoff::Request::Probe(
                            entry.grant.target,
                        ));
                        socket.send(0, msg.encode().unwrap());
                    }
                    TransportEvent::Message(_, bytes) => {
                        use crate::handoff::Response;
                        match crate::HostMsg::decode(&bytes) {
                            Ok(crate::HostMsg::Handoff(Response::Live(target)))
                                if target == entry.grant.target =>
                            {
                                return Some((entry.clone(), true));
                            }
                            Ok(crate::HostMsg::Handoff(Response::ProbeOk(target)))
                                if target == entry.grant.target =>
                            {
                                if !self.activation {
                                    return Some((entry.clone(), true));
                                }
                                self.start = Instant::now();
                                self.retry_at = self.start + Duration::from_secs(1);
                            }
                            _ => {}
                        }
                    }
                    TransportEvent::Disconnected(_) => {
                        self.current = None;
                        return None;
                    }
                }
            }
            if self.activation && self.retry_at <= Instant::now() {
                let msg =
                    crate::ClientMsg::Handoff(crate::handoff::Request::Probe(entry.grant.target));
                socket.send(0, msg.encode().unwrap());
                self.retry_at = Instant::now() + Duration::from_secs(1);
            }
            socket.flush();
        }
        if self.start.elapsed() >= Duration::from_secs(16) {
            self.current = None;
        }
        None
    }
}
