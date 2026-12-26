use super::*;
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

const MAX_PENDING: usize = 32;
const MAX_PER_IP: usize = 12;
const STARTS_PER_SECOND: u8 = 12;
const MAX_PER_POLL: u8 = 3;

struct Pending {
    request: Vec<u8>,
    challenge: Vec<u8>,
    created: Instant,
    state: Option<ServerLogin<Suite>>,
    reply: Option<(Vec<u8>, Vec<u8>)>,
}

struct Grant {
    name: String,
    code: codes::Code,
    issued: Instant,
    confirmed: bool,
    packets: BTreeMap<u64, Vec<u8>>,
}

pub(crate) struct PasswordRoom {
    room: Id,
    setup: ServerSetup<Suite>,
    registration: ServerRegistration<Suite>,
    pending: BTreeMap<(SocketAddr, Id), Pending>,
    grants: BTreeMap<u64, Grant>,
    frozen: bool,
    window: Instant,
    starts: u8,
    budget: u8,
    ticket_budget: u8,
}

impl PasswordRoom {
    pub(in crate::udp) fn new(password: &str) -> io::Result<Self> {
        validate(password, "host")?;
        let room = generate_random_bytes();
        let setup = ServerSetup::new(&mut OsRng);
        let client = ClientRegistration::<Suite>::start(&mut OsRng, password.as_bytes())
            .map_err(|_| invalid())?;
        let server =
            ServerRegistration::start(&setup, client.message, &room).map_err(|_| invalid())?;
        let upload = client
            .state
            .finish(
                &mut OsRng,
                password.as_bytes(),
                server.message,
                ClientRegistrationFinishParameters::default(),
            )
            .map_err(|_| invalid())?;
        Ok(Self {
            room,
            setup,
            registration: ServerRegistration::finish(upload.message),
            pending: BTreeMap::new(),
            grants: BTreeMap::new(),
            frozen: false,
            window: Instant::now(),
            starts: 0,
            budget: MAX_PER_POLL,
            ticket_budget: MAX_PER_POLL,
        })
    }

    pub(in crate::udp) fn begin_poll(&mut self) {
        self.budget = MAX_PER_POLL;
        self.ticket_budget = MAX_PER_POLL;
        if self.window.elapsed() >= Duration::from_secs(1) {
            self.starts = 0;
            self.window = Instant::now();
        }
        self.pending
            .retain(|_, p| p.created.elapsed() < codes::TIMEOUT);
        self.grants
            .retain(|_, g| g.confirmed || g.issued.elapsed() < codes::TIMEOUT);
    }

    pub(in crate::udp) fn handle(
        &mut self,
        authority: &Authority,
        socket: &UdpSocket,
        addr: SocketAddr,
        packet: &[u8],
    ) -> bool {
        if packet.starts_with(START) || packet.starts_with(FINISH) {
            if let Some(response) = self.login(authority, addr, packet) {
                let _ = socket.send_to(&response, addr);
            }
            return true;
        }
        let Some(id) = codes::requested_id(packet) else {
            return false;
        };
        if let Some(grant) = self.grants.get_mut(&(id >> 56)) {
            if !grant.code.matches(id) {
                return true;
            }
            if !grant.packets.contains_key(&id) && self.ticket_budget > 0 {
                self.ticket_budget -= 1;
                if let Some(response) = grant.code.response(authority, id) {
                    grant.packets.insert(id, response);
                }
            }
            if let Some(response) = grant.packets.get(&id) {
                let _ = socket.send_to(response, addr);
            }
        }
        true
    }

    fn login(&mut self, authority: &Authority, addr: SocketAddr, packet: &[u8]) -> Option<Vec<u8>> {
        let id = packet.get(8..HEADER)?.try_into().ok()?;
        let key = (addr, id);
        let body = &packet[HEADER..];
        if packet.starts_with(START) {
            if let Some(old) = self.pending.get(&key) {
                return (old.request == body).then(|| old.challenge.clone());
            }
            if self.starts >= STARTS_PER_SECOND
                || self.budget == 0
                || self
                    .pending
                    .iter()
                    .filter(|((peer, _), p)| peer.ip() == addr.ip() && p.state.is_some())
                    .count()
                    >= MAX_PER_IP
            {
                return None;
            }
            if body.len() > 256 {
                return None;
            }
            self.starts += 1;
            self.budget -= 1;
            let request = CredentialRequest::<Suite>::deserialize(body).ok()?;
            if request.serialize().as_slice() != body {
                return None;
            }
            // Completed logins only cache replies for retransmission. Keep the
            // total bound by evicting the oldest cache entry before a new login.
            if self.pending.len() >= MAX_PENDING {
                let oldest = self
                    .pending
                    .iter()
                    .filter(|(_, p)| p.state.is_none())
                    .min_by_key(|(_, p)| p.created)
                    .map(|(&key, _)| key)?;
                self.pending.remove(&oldest);
            }
            let login = ServerLogin::start(
                &mut OsRng,
                &self.setup,
                Some(self.registration.clone()),
                request,
                &self.room,
                ServerLoginParameters {
                    context: Some(&context(self.room, id)),
                    ..Default::default()
                },
            )
            .ok()?;
            let mut challenge = header(CHALLENGE, id);
            challenge.extend_from_slice(&self.room);
            challenge.extend_from_slice(&login.message.serialize());
            self.pending.insert(
                key,
                Pending {
                    request: body.to_vec(),
                    challenge: challenge.clone(),
                    created: Instant::now(),
                    state: Some(login.state),
                    reply: None,
                },
            );
            return Some(challenge);
        }

        let pending = self.pending.get_mut(&key)?;
        if let Some((proof, response)) = &pending.reply {
            return (proof == body).then(|| response.clone());
        }
        if self.budget == 0 || body.len() > 256 {
            return None;
        }
        let proof = CredentialFinalization::<Suite>::deserialize(body).ok()?;
        let offset = HEADER + proof.serialize().len();
        self.budget -= 1;
        let login = pending
            .state
            .take()?
            .finish(
                proof,
                ServerLoginParameters {
                    context: Some(&context(self.room, id)),
                    ..Default::default()
                },
            )
            .ok()?;
        let (prefix, sealed) = packet.split_at_checked(offset)?;
        let identity = open(&login.session_key[..32], prefix, sealed).ok()?;
        let (route, name) = requested_route(authority, &identity)?;
        let name = std::str::from_utf8(name).ok()?;
        if !crate::room::valid_text(name, crate::room::NAME) {
            return None;
        }
        let payload = self.grant(route, name.into())?;
        let response = seal(&login.session_key[32..], header(GRANT, id), &payload).ok()?;
        self.pending.get_mut(&key)?.reply = Some((body.to_vec(), response.clone()));
        Some(response)
    }

    fn grant(&mut self, route: SocketAddr, name: String) -> Option<Zeroizing<Vec<u8>>> {
        if self.grants.values().any(|g| g.confirmed && g.name == name) {
            return Some(Zeroizing::new(RESUME.to_vec()));
        }
        let seat = (1..=10).find(|s| !self.grants.contains_key(s)).or_else(|| {
            self.grants
                .iter()
                .filter(|(_, g)| !g.confirmed)
                .min_by_key(|(_, g)| g.issued)
                .map(|(&s, _)| s)
        });
        let Some(seat) = seat.filter(|_| !self.frozen) else {
            return Some(Zeroizing::new(FULL.to_vec()));
        };
        let code = codes::Code::new(route, seat, unix_now()).ok()?;
        let payload = Zeroizing::new(code.encode().into_bytes());
        self.grants.insert(
            seat,
            Grant {
                name,
                code,
                issued: Instant::now(),
                confirmed: false,
                packets: BTreeMap::new(),
            },
        );
        Some(payload)
    }

    pub(crate) fn confirm(&mut self, peer: PeerId, name: &str) -> bool {
        let Some(grant) = self.grants.get_mut(&(peer >> 56)) else {
            return false;
        };
        if !grant.code.matches(peer) || grant.name != name || grant.confirmed {
            return false;
        }
        grant.confirmed = true;
        true
    }

    pub(crate) fn leave(&mut self, peer: PeerId, kicked: bool) {
        if !kicked {
            self.grants.remove(&(peer >> 56));
        }
    }

    pub(crate) fn freeze(&mut self) {
        self.frozen = true;
        self.grants.retain(|_, g| g.confirmed);
    }
}

fn requested_route<'a>(
    authority: &Authority,
    identity: &'a [u8],
) -> Option<(SocketAddr, &'a [u8])> {
    // Never grant the built-in player's loopback address as a guest route.
    let Some(data) = identity.strip_prefix(&[0]) else {
        return Some((authority.primary, identity));
    };
    let (route, name) = data.split_at_checked(6)?;
    let ip: [u8; 4] = route[..4].try_into().ok()?;
    let port = u16::from_be_bytes(route[4..].try_into().ok()?);
    let addr = SocketAddr::from((ip, port));
    (authority.primary == addr || authority.alternative == Some(addr)).then_some((addr, name))
}
