mod common;

use net::{ClientSession, HostMsg, HostSession, PeerId};

fn hello(host: &mut HostSession, peer: PeerId, name: &str, hint: Option<u8>) {
    let mut client = ClientSession::new(name, hint);
    client.on_connected();
    for msg in client.drain_outbox() {
        host.on_msg(peer, msg);
    }
}

#[test]
fn rapid_rejoin_waits_for_original_guest() {
    let mut host = common::start(None).with_local_host();
    hello(&mut host, 1, "guest", None);
    host.drain_outbox();
    hello(&mut host, 2, "guest", None);
    assert!(!host.drain_outbox().iter().any(|(p, _)| *p == 2));
    host.on_disconnect(1);
    host.advance(0);
    assert!(host
        .drain_outbox()
        .iter()
        .any(|(p, msg)| *p == 2 && matches!(msg, HostMsg::Welcome { side: 1, .. })));
}

#[test]
#[ignore = "реальный таймаут UDP 15 с"]
fn loopback_guest_rejoins_before_timeout() {
    use net::{
        udp::SERVER_PEER, ClientMsg, ClientState, Transport, TransportEvent, UdpClientTransport,
        UdpServerTransport,
    };
    use sim::Command;
    use std::time::{Duration, Instant};

    let mut host = common::start(None).with_local_host();
    let mut server = UdpServerTransport::bind(0, false).unwrap();
    let connect = || ClientSession::new("guest", None);
    let mut session = connect();
    let mut socket = UdpClientTransport::connect(server.local_addr()).unwrap();
    let mut silent = None;
    let start = Instant::now();
    let mut sent = false;
    let mut hellos = 0;
    loop {
        let now = start.elapsed().as_millis() as u64;
        assert!(now < 25_000, "гость не вернулся");
        for event in server.poll() {
            match event {
                TransportEvent::Connected(p) => host.on_connect(p),
                TransportEvent::Disconnected(p) => host.on_disconnect(p),
                TransportEvent::Message(p, bytes) => {
                    let msg = ClientMsg::decode(&bytes).unwrap();
                    if matches!(msg, ClientMsg::Hello { .. }) {
                        hellos += 1;
                        assert!(now < 5_000);
                    }
                    host.on_msg(p, msg);
                }
            }
        }
        host.advance(now);
        for (p, msg) in host.drain_outbox() {
            server.send(p, msg.encode().unwrap());
        }
        server.flush();
        for event in socket.poll() {
            match event {
                TransportEvent::Connected(_) => session.on_connected(),
                TransportEvent::Disconnected(_) => panic!("обрыв нового сокета"),
                TransportEvent::Message(_, bytes) => {
                    session.on_msg(HostMsg::decode(&bytes).unwrap())
                }
            }
        }
        session.poll(now);
        if session.state() == ClientState::Live {
            assert_eq!(session.side(), Some(1));
            if silent.is_none() {
                // Drop отправил бы disconnect. Оставляем прежний сокет без poll/flush.
                silent = Some(socket);
                socket = UdpClientTransport::connect(server.local_addr()).unwrap();
                session = connect();
            } else if !sent {
                assert_eq!(hellos, 2);
                assert!(now >= 14_000);
                session.send_commands(vec![Command::Surrender { owner: 1 }]);
                sent = true;
            } else if host
                .replay()
                .commands
                .iter()
                .any(|(_, c)| matches!(c, Command::Surrender { owner: 1 }))
            {
                break;
            }
        }
        for msg in session.drain_outbox() {
            socket.send(SERVER_PEER, msg.encode().unwrap());
        }
        socket.flush();
        std::thread::sleep(Duration::from_millis(3));
    }
}
