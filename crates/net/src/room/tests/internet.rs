use super::*;
use crate::udp::{Invitation, LocalHostLink};
use crate::{ClientSession, ClientState};
use sim::snapshot::state_hash;
use std::path::PathBuf;

mod handoff;
mod password;

struct Profile(PathBuf);

impl Profile {
    fn new() -> Self {
        let id = u64::from_be_bytes(renetcode::generate_random_bytes());
        Self(std::env::temp_dir().join(format!("c3-codes-{id}")))
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn room(port: u16) -> RoomHost {
    RoomHost::new(
        UdpServerTransport::internet_loopback(port).unwrap(),
        "host".into(),
        vec![7],
    )
    .unwrap()
}

fn exchange(
    server: &mut UdpServerTransport,
    host: &mut HostSession,
    socket: &mut UdpClientTransport,
    client: &mut ClientSession,
    link: &LocalHostLink,
) {
    for event in socket.poll() {
        match event {
            TransportEvent::Connected(_) => client.on_connected(),
            TransportEvent::Message(_, bytes) => client.on_msg(HostMsg::decode(&bytes).unwrap()),
            TransportEvent::Disconnected(_) => panic!("обрыв"),
        }
    }
    client.poll(0);
    for msg in client.drain_outbox() {
        socket.send(0, msg.encode().unwrap());
    }
    socket.flush();
    for event in server.poll() {
        match event {
            TransportEvent::Connected(peer) => link.on_connect(host, server, peer),
            TransportEvent::Message(peer, bytes) => {
                host.on_msg(peer, ClientMsg::decode(&bytes).unwrap())
            }
            TransportEvent::Disconnected(peer) => host.on_disconnect(peer),
        }
    }
    for (peer, msg) in host.drain_outbox() {
        server.send(peer, msg.encode().unwrap());
    }
    server.flush();
}

#[test]
fn two_guests_match_local_host_and_rejoin_after_reopening_code() {
    let profile = Profile::new();
    let mut room = room(0);
    let addr = room.local_addr();
    let code = room.invitation_code(8).unwrap();
    let second = room.invitation_code(2).unwrap();
    let invite =
        |text: &str| Invitation::loopback_code(text, profile.0.clone(), addr.port()).unwrap();
    let mut a = RoomGuest::invited(invite(&code), "guest".into()).unwrap();
    let mut b = RoomGuest::invited(invite(&second), "watcher".into()).unwrap();
    until(|| {
        room.poll();
        a.poll() == GuestStatus::Lobby
            && b.poll() == GuestStatus::Lobby
            && a.state() == room.state()
            && b.state() == room.state()
    });
    assert_ne!(a.index(), b.index());
    let mut duplicate = RoomGuest::invited(invite(&code), "other".into()).unwrap();
    until(|| {
        room.poll();
        matches!(duplicate.poll(), GuestStatus::Refused(_))
    });
    drop(duplicate);
    let mut observer = b.state().slots[b.index()].clone();
    observer.cid = SPECTATOR;
    assert!(b.edit(observer));
    until(|| {
        room.poll();
        a.poll();
        b.poll();
        !room.state().slots[b.index()].playing()
            && a.state() == room.state()
            && b.state() == room.state()
    });
    assert!(a.ready() && b.ready());
    until(|| {
        room.poll();
        a.poll();
        b.poll();
        room.state().can_start()
    });
    let mut host = game();
    let mut server = room.start().ok().unwrap().attach(&mut host).unwrap();
    until(|| {
        server.poll();
        server.flush();
        a.poll() == GuestStatus::Match && b.poll() == GuestStatus::Match
    });
    let mut socket = a.into_transport();
    let mut client = ClientSession::from_transport("guest", None, &socket);
    let link = LocalHostLink::default();
    server.authorize_local(&link);
    until(|| {
        exchange(&mut server, &mut host, &mut socket, &mut client, &link);
        client.state() == ClientState::Live
    });
    assert_eq!(client.side(), Some(1));
    let mut spectator = b.into_transport();
    let mut watcher = ClientSession::from_transport("watcher", None, &spectator);
    until(|| {
        exchange(&mut server, &mut host, &mut spectator, &mut watcher, &link);
        watcher.side().is_some()
    });
    assert_eq!(watcher.side(), Some(SIDE_OBSERVER));
    let mut local = UdpClientTransport::connect_with_host(addr, Some(&link)).unwrap();
    let mut player = ClientSession::new("host", Some(0));
    until(|| {
        exchange(&mut server, &mut host, &mut local, &mut player, &link);
        player.side().is_some()
    });
    assert_eq!(player.side(), Some(0));
    host.advance(0);
    assert_eq!(host.world().tick, 1);
    drop(socket);
    drop(client);
    let mut wrong = UdpClientTransport::connect_invited(invite(&second)).unwrap();
    let mut impostor = ClientSession::new("guest", None);
    until(|| {
        exchange(&mut server, &mut host, &mut wrong, &mut impostor, &link);
        impostor.state().is_terminal()
    });
    assert!(matches!(impostor.state(), crate::ClientState::Refused(_)));
    let mut socket = UdpClientTransport::connect_invited(invite(&code)).unwrap();
    let mut client = ClientSession::new("guest", None);
    until(|| {
        exchange(&mut server, &mut host, &mut socket, &mut client, &link);
        client.state() == ClientState::Live && client.world().unwrap().tick == host.world().tick
    });
    assert_eq!(client.side(), Some(1));
    assert_eq!(
        state_hash(client.world().unwrap()),
        state_hash(host.world())
    );
    host.advance(crate::MS_PER_TICK);
    assert_eq!(host.world().tick, 2);
    until(|| {
        exchange(&mut server, &mut host, &mut socket, &mut client, &link);
        client.world().unwrap().tick == host.world().tick
    });
    assert_eq!(
        state_hash(client.world().unwrap()),
        state_hash(host.world())
    );
    assert_eq!(std::fs::read_dir(&profile.0).unwrap().count(), 5);
}

#[test]
fn exported_file_joins_the_same_secure_room() {
    let profile = Profile::new();
    let mut room = room(0);
    let addr = room.local_addr();
    assert!(!profile.0.exists());
    room.export_invitations(&profile.0).unwrap();
    let file = profile.0.join("guest-1.c3join");
    let invitation = Invitation::read_file(&file, profile.0.join("spent"), |a| {
        a.ip().is_loopback() && a.port() == addr.port()
    })
    .unwrap();
    let mut guest = RoomGuest::invited(invitation, "guest".into()).unwrap();
    until(|| {
        room.poll();
        guest.poll() == GuestStatus::Lobby
    });
    assert_eq!(guest.index(), 1);
}

#[test]
fn cancelled_fetch_does_not_spend_and_new_room_refuses_old_code() {
    let profile = Profile::new();
    let mut first = room(0);
    let address = first.local_addr();
    let code = first.invitation_code(1).unwrap();
    let invite = || Invitation::loopback_code(&code, profile.0.clone(), address.port()).unwrap();
    let mut pending = RoomGuest::invited(invite(), "guest".into()).unwrap();
    assert_eq!(pending.poll(), GuestStatus::Connecting);
    first.poll();
    drop(pending);
    assert_eq!(std::fs::read_dir(&profile.0).unwrap().count(), 0);
    drop(first);
    let mut second = room(address.port());
    assert!(second.invitation_code(1).unwrap() != code);
    let mut stale = RoomGuest::invited(invite(), "guest".into()).unwrap();
    let mut plain = RoomGuest::connect(address, "plain".into()).unwrap();
    let mut legit = RoomGuest::invited(
        Invitation::loopback_code(
            &second.invitation_code(1).unwrap(),
            profile.0.clone(),
            address.port(),
        )
        .unwrap(),
        "guest".into(),
    )
    .unwrap();
    until(|| {
        second.poll();
        assert_eq!(stale.poll(), GuestStatus::Connecting);
        assert_eq!(plain.poll(), GuestStatus::Connecting);
        legit.poll() == GuestStatus::Lobby
    });
    assert_eq!(second.members.len(), 1);
    assert_eq!(std::fs::read_dir(&profile.0).unwrap().count(), 1);
}
