use net::{UdpClientTransport, UdpServerTransport};
use std::{env, io, net::Ipv4Addr, process::Command};

#[test]
fn loopback_only_overrides_lan() {
    if env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "loopback_only_overrides_lan"])
            .env("CR_LOOPBACK_ONLY", "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }

    let server = UdpServerTransport::bind(0, true).unwrap();
    let addr = server.local_addr();
    assert_eq!(addr.ip(), Ipv4Addr::LOCALHOST);
    let _client = UdpClientTransport::connect(addr).unwrap();
    for external in ["192.0.2.1:9000", "[2001:db8::1]:9000"] {
        let result = UdpClientTransport::connect(external.parse().unwrap());
        assert_eq!(
            result.err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}

#[test]
fn large_snapshot_backpressure_keeps_other_player_live() {
    use net::{
        ClientMsg, ClientSession, ClientState, HostConfig, HostMsg, HostSession, Transport,
        TransportEvent,
    };
    use sim::{snapshot::state_hash, Fx, Map, World};
    use std::time::{Duration, Instant};
    if env::var("CR_LOOPBACK_ONLY").as_deref() != Ok("1") {
        return;
    }
    let mut map = Map::open(1280, 1280);
    let mut bits = 401u64;
    for z in 0..=1280 {
        for x in 0..=1280 {
            bits ^= bits << 13;
            bits ^= bits >> 7;
            bits ^= bits << 17;
            map.set_height(x, z, Fx::from_bits(bits as i64));
        }
    }
    let mut host = HostSession::new(World::new(401, map, vec![]), vec![], HostConfig::default());
    let mut server = UdpServerTransport::bind(0, false).unwrap();
    let mut sockets = [
        Some(UdpClientTransport::connect(server.local_addr()).unwrap()),
        None,
    ];
    let mut clients = [
        ClientSession::new("one", Some(0)),
        ClientSession::new("two", Some(1)),
    ];
    let mut slow = None;
    let mut held = None;
    let mut chunks = 0;
    let mut total = 0;
    let mut peak = 0;
    let mut fast_start = None;
    let start = Instant::now();
    loop {
        let now = start.elapsed().as_millis() as u64;
        assert!(
            now < 25_000,
            "snapshot timeout, chunks={chunks}, bytes={total}"
        );
        for (index, (socket, client)) in sockets.iter_mut().zip(&mut clients).enumerate() {
            let Some(socket) = socket else { continue };
            if index == 1 && held.is_some_and(|since| now - since < 450) {
                continue;
            }
            for event in socket.poll() {
                match event {
                    TransportEvent::Connected(_) => client.on_connected(),
                    TransportEvent::Disconnected(_) => panic!("client {index} disconnected"),
                    TransportEvent::Message(_, bytes) => {
                        client.on_msg(HostMsg::decode(&bytes).unwrap())
                    }
                }
            }
            client.poll(now);
            for msg in client.drain_outbox() {
                socket.send(0, msg.encode().unwrap());
            }
            socket.flush();
        }
        if sockets[1].is_none() && clients[0].state() == ClientState::Live {
            fast_start = Some(clients[0].world().unwrap().tick);
            sockets[1] = Some(UdpClientTransport::connect(server.local_addr()).unwrap());
        }
        for event in server.poll() {
            match event {
                TransportEvent::Connected(peer) => host.on_connect(peer),
                TransportEvent::Disconnected(_) => panic!("server disconnected"),
                TransportEvent::Message(peer, bytes) => {
                    let msg = ClientMsg::decode(&bytes).unwrap();
                    if matches!(
                        msg,
                        ClientMsg::Hello {
                            side_hint: Some(1),
                            ..
                        }
                    ) {
                        slow = Some(peer);
                        held = Some(now);
                    }
                    host.on_msg(peer, msg);
                }
            }
        }
        host.advance(now);
        let mut sent = 0;
        for (peer, msg) in host.drain_udp(&server) {
            if Some(peer) == slow {
                if let HostMsg::SnapshotChunk { bytes, .. } = &msg {
                    chunks += 1;
                    total += bytes.len();
                    sent += bytes.len();
                }
            }
            server.send(peer, msg.encode().unwrap());
        }
        peak = peak.max(sent);
        server.flush();
        if clients
            .iter()
            .all(|c| c.state() == ClientState::Live && c.world().unwrap().tick == host.world().tick)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(total >= 12 * 1024 * 1024 && peak <= 4 * net::SNAPSHOT_CHUNK);
    assert!(host.world().tick > fast_start.unwrap());
    for client in &clients {
        assert_eq!(
            state_hash(client.world().unwrap()),
            state_hash(host.world())
        );
    }
    println!(
        "snapshot={total} chunks={chunks} peak={peak} elapsed={:?} head={}",
        start.elapsed(),
        host.world().tick
    );
}
