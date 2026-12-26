use super::*;

#[test]
fn encrypted_route_is_limited_to_configured_guest_endpoints() {
    let wan: SocketAddr = ([1, 2, 3, 4], INTERNET_PORT).into();
    let lan: SocketAddr = ([192, 168, 1, 1], INTERNET_PORT).into();
    let mut authority = Authority::at(wan);
    authority.alternative = Some(lan);
    let name = b"guest".as_slice();
    assert_eq!(requested_route(&authority, name), Some((wan, name)));
    let mut request = vec![0, 192, 168, 1, 1];
    request.extend_from_slice(&INTERNET_PORT.to_be_bytes());
    request.extend_from_slice(name);
    assert_eq!(requested_route(&authority, &request), Some((lan, name)));
    assert!(authority.addresses().contains(&lan));
    assert!(authority.addresses().contains(&wan));
    request[6] ^= 1;
    assert!(requested_route(&authority, &request).is_none());
    request[6] ^= 1;
    for ip in [[127, 0, 0, 1], [192, 168, 1, 2], [4, 3, 2, 1]] {
        request[1..5].copy_from_slice(&ip);
        assert!(requested_route(&authority, &request).is_none());
    }
    assert!(requested_route(&authority, &[0]).is_none());
    let local = Authority::at(lan);
    assert!(!local.accepts_source(wan.ip()));
    assert!(local.accepts_source(lan.ip()));
    let code = codes::Code::new(lan, 1, unix_now()).unwrap();
    assert!(Invitation::from_code(&code.encode(), PathBuf::new()).is_err());
    let token = authority.token(unix_now(), lan, code.base).unwrap();
    assert!(valid_ticket(&token, lan, code.base));
    assert!(!valid_ticket(&token, wan, code.base));
}

fn start(id: Id) -> Vec<u8> {
    let client = ClientLogin::<Suite>::start(&mut OsRng, b"secret").unwrap();
    let mut packet = header(START, id);
    packet.extend_from_slice(&client.message.serialize());
    packet
}

#[test]
fn bounded_login_retries_and_expiry() {
    let mut room = PasswordRoom::new("secret").unwrap();
    let authority = Authority::loopback(1);
    let addr: SocketAddr = (Ipv4Addr::LOCALHOST, 2).into();
    let packet = start([1; 16]);
    let first = room.login(&authority, addr, &packet).unwrap();
    assert_eq!(room.login(&authority, addr, &packet), Some(first));
    assert_eq!(room.starts, 1);
    for n in 2..=MAX_PER_IP as u8 {
        room.begin_poll();
        assert!(room.login(&authority, addr, &start([n; 16])).is_some());
    }
    assert_eq!(room.pending.len(), MAX_PER_IP);
    assert!(room.login(&authority, addr, &start([99; 16])).is_none());
    let other: SocketAddr = ([127, 0, 0, 2], 2).into();
    assert!(room.login(&authority, other, &start([99; 16])).is_none());
    room.window -= Duration::from_secs(1);
    room.begin_poll();
    assert!(room.login(&authority, other, &start([99; 16])).is_some());
    assert!(room.grants.is_empty());
    for p in room.pending.values_mut() {
        p.created -= codes::TIMEOUT;
    }
    room.begin_poll();
    assert!(room.pending.is_empty());
    assert!(room.login(&authority, addr, &packet).is_some());
}

#[test]
fn completed_logins_cache_retries_without_occupying_ipv4_slots() {
    let mut room = PasswordRoom::new("secret").unwrap();
    let authority = Authority::loopback(1);
    for n in 0..MAX_PENDING as u8 {
        let addr = (Ipv4Addr::LOCALHOST, u16::from(n) + 2).into();
        let id = [n; 16];
        if room.starts == STARTS_PER_SECOND {
            room.window -= Duration::from_secs(1);
        }
        room.begin_poll();
        let client = ClientLogin::<Suite>::start(&mut OsRng, b"secret").unwrap();
        let mut request = header(START, id);
        request.extend_from_slice(&client.message.serialize());
        let challenge = room.login(&authority, addr, &request).unwrap();
        let response = CredentialResponse::<Suite>::deserialize(&challenge[HEADER + 16..]).unwrap();
        let authenticated = client
            .state
            .finish(
                &mut OsRng,
                b"secret",
                response,
                ClientLoginFinishParameters {
                    context: Some(&context(room.room, id)),
                    ..Default::default()
                },
            )
            .unwrap();
        let mut proof = header(FINISH, id);
        proof.extend_from_slice(&authenticated.message.serialize());
        let proof = seal(&authenticated.session_key[..32], proof, b"guest").unwrap();
        let reply = room.login(&authority, addr, &proof).unwrap();
        // Simulate a lost reply. The retry must not consume another grant.
        let budget = room.budget;
        assert_eq!(room.login(&authority, addr, &proof), Some(reply));
        assert_eq!(room.budget, budget);
        if n == 0 {
            let peer = room.grants[&1].code.base;
            assert!(room.confirm(peer, "guest"));
        }
    }
    assert_eq!(room.grants.len(), 1);
    assert_eq!(room.pending.len(), MAX_PENDING);
    room.begin_poll();
    let addr = (Ipv4Addr::LOCALHOST, 2).into();
    assert!(room.login(&authority, addr, &start([99; 16])).is_some());
    assert_eq!(room.pending.len(), MAX_PENDING);
    assert!(!room.pending.contains_key(&(addr, [0; 16])));
}

#[test]
fn lost_grant_expires_without_a_lobby_seat() {
    let mut room = PasswordRoom::new("secret").unwrap();
    let authority = Authority::loopback(1);
    room.grant(authority.primary, "guest".into()).unwrap();
    room.grants.get_mut(&1).unwrap().issued -= codes::TIMEOUT;
    room.begin_poll();
    assert!(room.grants.is_empty());
}

#[test]
fn ticket_generation_is_bounded_and_retries_reuse_the_packet() {
    let mut room = PasswordRoom::new("secret").unwrap();
    let authority = Authority::loopback(1);
    room.grant(authority.primary, "guest".into()).unwrap();
    let code = codes::Code::parse(
        std::str::from_utf8(&room.grant(authority.primary, "another".into()).unwrap()).unwrap(),
        1,
    )
    .unwrap();
    let id = code.base;
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = socket.local_addr().unwrap();
    let mut request = [0; renetcode::NETCODE_MAX_PACKET_BYTES];
    request[..8].copy_from_slice(b"C3TICK01");
    for i in 0..=u64::from(MAX_PER_POLL) {
        request[8..16].copy_from_slice(&(id + i).to_be_bytes());
        assert!(room.handle(&authority, &socket, addr, &request));
    }
    let packets = &room.grants[&2].packets;
    assert_eq!(packets.len(), usize::from(MAX_PER_POLL));
    let original = packets[&id].clone();
    request[8..16].copy_from_slice(&id.to_be_bytes());
    assert!(room.handle(&authority, &socket, addr, &request));
    assert_eq!(room.grants[&2].packets[&id], original);
}
