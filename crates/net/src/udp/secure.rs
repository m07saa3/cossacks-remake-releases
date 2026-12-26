//! renet_netcode owns its socket and drains all datagrams in update().
//! Only the Internet server needs to demultiplex ticket requests on that port.
use super::*;
use renetcode::{NetcodeServer, ServerResult, NETCODE_MAX_PACKET_BYTES};

pub(super) struct SecureServer {
    socket: UdpSocket,
    netcode: NetcodeServer,
    pub(super) book: Option<internet::Book>,
    pub(super) password: Option<Box<internet::PasswordRoom>>,
    authority: Authority,
}

impl SecureServer {
    pub(super) fn new(
        config: ServerConfig,
        socket: UdpSocket,
        authority: &Authority,
        password: Option<internet::PasswordRoom>,
    ) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            netcode: NetcodeServer::new(config),
            book: if password.is_none() {
                Some(internet::Book::new(authority)?)
            } else {
                None
            },
            password: password.map(Box::new),
            authority: authority.clone(),
        })
    }

    pub(super) fn client_addr(&self, peer: PeerId) -> Option<SocketAddr> {
        self.netcode.client_addr(peer)
    }

    pub(super) fn update(&mut self, dt: Duration, server: &mut RenetServer) -> io::Result<()> {
        self.netcode.update(dt);
        if let Some(room) = &mut self.password {
            room.begin_poll();
        }
        // Bound work per tick even if the socket stays readable.
        let mut packet = [0; NETCODE_MAX_PACKET_BYTES];
        for _ in 0..1024 {
            let (len, addr) = match self.socket.recv_from(&mut packet) {
                Ok(result) => result,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    break
                }
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
                Err(e) => return Err(e),
            };
            if !self.authority.accepts_source(addr.ip()) {
                continue;
            }
            if let Some(response) = self
                .book
                .as_ref()
                .and_then(|book| book.response(&packet[..len]))
            {
                let _ = self.socket.send_to(response, addr);
                continue;
            }
            if let Some(room) = &mut self.password {
                if room.handle(&self.authority, &self.socket, addr, &packet[..len]) {
                    continue;
                }
            }
            let result = self.netcode.process_packet(addr, &mut packet[..len]);
            handle(result, &self.socket, server);
        }
        for peer in self.netcode.clients_id() {
            handle(self.netcode.update_client(peer), &self.socket, server);
        }
        for peer in server.disconnections_id() {
            handle(self.netcode.disconnect(peer), &self.socket, server);
        }
        Ok(())
    }

    pub(super) fn disconnect_all(&mut self, server: &mut RenetServer) {
        for peer in self.netcode.clients_id() {
            handle(self.netcode.disconnect(peer), &self.socket, server);
        }
    }

    pub(super) fn send_packets(&mut self, server: &mut RenetServer) {
        for peer in server.clients_id() {
            let Ok(packets) = server.get_packets_to_send(peer) else {
                continue;
            };
            for packet in packets {
                let Ok((addr, payload)) = self.netcode.generate_payload_packet(peer, &packet)
                else {
                    break;
                };
                if self.socket.send_to(payload, addr).is_err() {
                    break;
                }
            }
        }
    }
}

fn handle(result: ServerResult<'_, '_>, socket: &UdpSocket, server: &mut RenetServer) {
    let (addr, payload) = match result {
        ServerResult::None => return,
        ServerResult::Payload { client_id, payload } => {
            let _ = server.process_packet_from(payload, client_id);
            return;
        }
        ServerResult::PacketToSend { addr, payload } => (addr, payload),
        ServerResult::ClientConnected {
            client_id,
            addr,
            payload,
            ..
        } => {
            server.add_connection(client_id);
            (addr, payload)
        }
        ServerResult::ClientDisconnected {
            client_id,
            addr,
            payload,
        } => {
            server.remove_connection(client_id);
            let Some(payload) = payload else {
                return;
            };
            (addr, payload)
        }
    };
    let _ = socket.send_to(payload, addr);
}
