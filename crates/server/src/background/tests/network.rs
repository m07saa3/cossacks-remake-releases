use super::*;
use crate::{room, run_host_with_local, run_room_host, run_solo_host, Scenario};
use net::{
    udp::LocalHostLink, ClientSession, ClientState, HostMsg, Transport, TransportEvent,
    UdpClientTransport,
};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

struct Client {
    socket: UdpClientTransport,
    session: ClientSession,
    closing: bool,
    replay: bool,
}

impl Client {
    fn connect(
        addr: std::net::SocketAddr,
        local: Option<&LocalHostLink>,
        side: Option<u8>,
    ) -> Self {
        assert!(addr.ip().is_loopback());
        Self {
            socket: UdpClientTransport::connect_with_host(addr, local).unwrap(),
            session: ClientSession::new(if local.is_some() { "host" } else { "guest" }, side),
            closing: false,
            replay: false,
        }
    }

    fn poll(&mut self, start: Instant) {
        assert!(start.elapsed() < WAIT);
        for event in self.socket.poll() {
            match event {
                TransportEvent::Connected(_) => self.session.on_connected(),
                TransportEvent::Disconnected(_) => self.session.on_disconnected(),
                TransportEvent::Message(_, bytes) => {
                    let msg = HostMsg::decode(&bytes).unwrap();
                    self.closing |=
                        matches!(msg, HostMsg::Closing { .. } | HostMsg::PendingClosing);
                    self.replay |= matches!(msg, HostMsg::ReplayChunk { id: 0, .. });
                    self.session.on_msg(msg);
                }
            }
        }
        self.session.poll(start.elapsed().as_millis() as u64);
        for msg in self.session.drain_outbox() {
            self.socket.send(0, msg.encode().unwrap());
        }
        self.socket.flush();
        thread::yield_now();
    }
}

fn bot_room(args: &mut HostArgs) -> room::RoomStart {
    args.lan = true;
    args.lobby.colors = vec![0, 1];
    let mut room = room::RoomHost::bind_loopback(0, "host".into(), vec![]).unwrap();
    for (index, player) in args.lobby.slots.iter().enumerate() {
        let mut row = room::RoomSlot::empty(index);
        row.exists = true;
        row.team = player.team;
        row.cid = player.cid;
        row.ai = player.bot.is_some();
        row.ai_difficulty = player.bot.unwrap_or_default();
        assert!(room.edit(index, row));
    }
    room.start().ok().unwrap()
}

fn check(tag: &str, scenario: Scenario, in_room: bool, guest: bool) {
    let mut args = args(tag, 0);
    if scenario == Scenario::Match {
        let mut battle = HostArgs::test_battle(args.seed);
        battle.record = args.record;
        args = battle;
        if tag == "solo" {
            args.set = 0;
        } else if tag == "player" {
            args.lobby.slots[1].bot = None;
        }
    }
    let room = in_room.then(|| bot_room(&mut args));
    let path = record_path(&args);
    let writer = ReplayWriter::for_test(TEST).unwrap();
    let link = LocalHostLink::default();
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn({
        let stop = stop.clone();
        let writer = writer.clone();
        let link = link.clone();
        move || {
            writer.run(|| {
                let notify = |status| tx.send(status).unwrap();
                let pause = Arc::default();
                if let Some(room) = room {
                    run_room_host(args, stop, pause, link, room, notify)
                } else if crate::resume::is_solo(&args) {
                    let speed = Arc::new(AtomicU8::new(args.game_speed));
                    run_solo_host(args, None, stop, pause, speed, Some(link), notify)
                } else {
                    run_host_with_local(args, stop, pause, Some(link), notify)
                }
            })
        }
    });
    let HostStatus::Listening { addr } = rx.recv_timeout(WAIT).unwrap() else {
        panic!()
    };
    assert!(matches!(
        rx.recv_timeout(WAIT).unwrap(),
        HostStatus::Guests(false)
    ));
    let start = Instant::now();
    let side = u8::from(scenario == Scenario::Battle);
    let mut local = Client::connect(addr, Some(&link), Some(side));
    while local.session.state() != ClientState::Live {
        local.poll(start);
    }
    assert_eq!(local.session.side(), Some(side));
    let mut remote = guest.then(|| Client::connect(addr, None, None));
    if let Some(remote) = &mut remote {
        while remote.session.state() != ClientState::Live {
            local.poll(start);
            remote.poll(start);
        }
        assert!(matches!(
            rx.recv_timeout(WAIT).unwrap(),
            HostStatus::Guests(true)
        ));
        if tag == "player" {
            assert_eq!(remote.session.side(), Some(1));
        }
        if tag != "departed" {
            local
                .session
                .send_commands(vec![sim::Command::Surrender { owner: side }]);
            while !local.session.world().unwrap().match_over() {
                local.poll(start);
                remote.poll(start);
            }
        }
    }
    if tag == "departed" {
        drop(remote.take());
        assert!(matches!(
            rx.recv_timeout(WAIT).unwrap(),
            HostStatus::Guests(false)
        ));
    }
    let closing = Instant::now();
    stop.store(true, Ordering::Relaxed);
    while !local.socket.is_disconnected()
        || remote
            .as_ref()
            .is_some_and(|client| !client.socket.is_disconnected())
    {
        local.poll(start);
        if let Some(remote) = &mut remote {
            remote.poll(start);
        }
    }
    handle.join().unwrap().unwrap();
    let elapsed = closing.elapsed();
    assert!(!local.closing && !local.replay);
    if let Some(remote) = &remote {
        assert!(remote.closing && remote.replay);
    } else {
        assert!(
            elapsed < Duration::from_secs(1),
            "ожидание гостей: {elapsed:?}"
        );
        assert!(!rx.try_iter().any(|s| matches!(s, HostStatus::Guests(true))));
    }
    println!(
        "{tag}: closing={elapsed:?}, local=false, guest={}",
        remote.is_some()
    );
    writer.shutdown().unwrap();
    if let Some(remote) = &remote {
        assert_eq!(
            remote.session.final_replay().unwrap(),
            fs::read(&path).unwrap()
        );
    }
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn local_side_hint_is_preserved() {
    check("local", Scenario::Battle, false, false);
    check("departed", Scenario::Battle, false, true);
}

#[test]
#[ignore = "uses extracted match data, run from workspace root"]
fn udp_solo_test_battle_bot_room_and_guest() {
    check("solo", Scenario::Match, false, false);
    check("test", Scenario::Match, false, false);
    check("room", Scenario::Match, true, false);
    check("guest", Scenario::Match, false, true);
    check("player", Scenario::Match, false, true);
}
