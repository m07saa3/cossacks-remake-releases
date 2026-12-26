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
