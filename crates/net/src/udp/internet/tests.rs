use super::*;

#[test]
fn exclude_local_and_shared_addresses() {
    for ip in [
        "127.0.0.1",
        "10.0.0.1",
        "192.168.1.1",
        "100.64.0.1",
        "100.127.255.254",
        "169.254.2.3",
        "0.0.0.0",
        "224.0.0.1",
        "255.255.255.255",
    ] {
        assert!(!public(ip.parse().unwrap()), "{ip}");
    }
}

#[test]
fn personal_tickets_survive_reopening_without_reusing_a_socket_identity() {
    let dir = std::env::temp_dir().join(format!("c3-invites-{}", fresh_client_id()));
    // File round trip only, never connect to the address.
    let auth = Authority {
        key: generate_random_bytes(),
        public: ([1, 2, 3, 4], INTERNET_PORT).into(),
    };
    Book::new(&auth).unwrap().write_files(&dir).unwrap();
    let spent = dir.join("spent");
    let read = |n| Invitation::open(&dir.join(format!("guest-{n}.c3join")), spent.clone()).unwrap();
    let first = read(1);
    assert_eq!(first.address(), auth.public);
    let (a, mode) = first.next_auth().unwrap();
    assert!(matches!(mode, ClientAuthentication::Secure { .. }));
    let b = read(1).next_auth().unwrap().0;
    let c = read(2).next_auth().unwrap().0;
    assert_eq!(a + 1, b);
    assert_ne!(a >> 56, c >> 56);
    let short = dir.join("truncated");
    fs::write(&short, MAGIC).unwrap();
    assert!(Invitation::open(&short, spent).is_err());
    fs::remove_dir_all(dir).unwrap();
}
