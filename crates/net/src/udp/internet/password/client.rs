use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// The worker owns the first socket. Dropping its receiver cancels retries;
/// the normal ticket fetch and netcode take over the same socket after login.
pub(in crate::udp) struct Login {
    result: Mutex<Receiver<io::Result<Fetch>>>,
    _cancel: mpsc::Sender<()>,
}

impl Login {
    pub(in crate::udp) fn start(invitation: Invitation, socket: UdpSocket) -> io::Result<Self> {
        let Source::Password(guest) = &invitation.source else {
            return Err(invalid());
        };
        let (name, password) = {
            let mut guest = guest.lock().unwrap();
            (
                guest.name.clone(),
                guest.password.take().ok_or_else(invalid)?,
            )
        };
        let (sender, result) = mpsc::channel();
        let (cancel, stop) = mpsc::channel();
        std::thread::Builder::new()
            .name("room-login".into())
            .spawn(move || {
                let result = authenticate(&invitation, &socket, &name, password, &stop)
                    .and_then(|_| invitation.fetch(socket));
                let _ = sender.send(result);
            })?;
        Ok(Self {
            result: Mutex::new(result),
            _cancel: cancel,
        })
    }

    pub(in crate::udp) fn poll(&mut self) -> io::Result<Option<Fetch>> {
        match self.result.get_mut().unwrap().try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(invalid()),
        }
    }
}

fn authenticate(
    invitation: &Invitation,
    socket: &UdpSocket,
    name: &str,
    password: Zeroizing<String>,
    stop: &Receiver<()>,
) -> io::Result<()> {
    let deadline = Instant::now() + codes::TIMEOUT;
    let address = invitation.address;
    let id = generate_random_bytes();
    let login =
        ClientLogin::<Suite>::start(&mut OsRng, password.as_bytes()).map_err(|_| invalid())?;
    let mut request = header(START, id);
    request.extend_from_slice(&login.message.serialize());
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    let challenge = exchange(
        socket,
        address,
        &request,
        &header(CHALLENGE, id),
        deadline,
        stop,
    )?;
    let room = challenge.get(..16).ok_or_else(invalid)?.try_into().unwrap();
    let response =
        CredentialResponse::<Suite>::deserialize(&challenge[16..]).map_err(|_| invalid())?;
    let authenticated = login
        .state
        .finish(
            &mut OsRng,
            password.as_bytes(),
            response,
            ClientLoginFinishParameters {
                context: Some(&context(room, id)),
                ..Default::default()
            },
        )
        .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "Неверный пароль"))?;
    drop(password);
    let mut finish = header(FINISH, id);
    finish.extend_from_slice(&authenticated.message.serialize());
    let SocketAddr::V4(route) = address else {
        return Err(invalid());
    };
    // Keep the original public login wire format. A NUL cannot start a valid
    // name, so the encrypted private route has an unambiguous discriminator.
    let mut identity = Vec::new();
    if !public(*route.ip()) {
        identity.push(0);
        identity.extend_from_slice(&route.ip().octets());
        identity.extend_from_slice(&route.port().to_be_bytes());
    }
    identity.extend_from_slice(name.as_bytes());
    let finish = seal(&authenticated.session_key[..32], finish, &identity)?;
    let prefix = header(GRANT, id);
    let reply = exchange(socket, address, &finish, &prefix, deadline, stop)?;
    let payload = open(&authenticated.session_key[32..], &prefix, &reply)?;
    let Source::Password(guest) = &invitation.source else {
        return Err(invalid());
    };
    let (code, pending, persisted) = match payload.as_slice() {
        FULL => return Err(io::Error::other("Комната заполнена или матч уже начался")),
        RESUME => {
            let code = profile::load(invitation, room, name)
                .ok_or_else(|| io::Error::other("Имя занято или нет доступа к месту"))?;
            (code, None, true)
        }
        bytes => {
            let code = codes::Code::parse(
                std::str::from_utf8(bytes).map_err(|_| invalid())?,
                address.port(),
            )?;
            if code.address() != address {
                return Err(invalid());
            }
            // Encrypt on the login worker. A grant alone does not reserve a seat.
            (code, profile::prepare(room, name, bytes).ok(), false)
        }
    };
    let mut guest = guest.lock().unwrap();
    guest.code = Some(code);
    guest.pending = pending;
    guest.persisted = persisted;
    socket.set_read_timeout(None)
}

fn exchange(
    socket: &UdpSocket,
    address: SocketAddr,
    request: &[u8],
    prefix: &[u8],
    deadline: Instant,
    stop: &Receiver<()>,
) -> io::Result<Vec<u8>> {
    let mut packet = [0; 1024];
    let mut retry_at = Instant::now();
    loop {
        if stop.try_recv() != Err(TryRecvError::Empty) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Нет ответа от хоста",
            ));
        }
        if now >= retry_at {
            socket.send_to(request, address)?;
            retry_at = now + codes::RETRY;
        }
        match socket.recv_from(&mut packet) {
            Ok((len, from)) if from == address && packet[..len].starts_with(prefix) => {
                return Ok(packet[prefix.len()..len].to_vec());
            }
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_and_deadline_stop_retries() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = socket.local_addr().unwrap();
        let (sender, stop) = mpsc::channel();
        let err = exchange(&socket, addr, START, CHALLENGE, Instant::now(), &stop).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        drop(sender);
        let err = exchange(
            &socket,
            addr,
            START,
            CHALLENGE,
            Instant::now() + codes::TIMEOUT,
            &stop,
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    }
}
