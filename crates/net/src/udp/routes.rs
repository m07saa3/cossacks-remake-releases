use super::*;

/// RFC 1918 и диапазон 100.64/10 для доверенных VPN. Только явный ввод IP.
pub fn is_private_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_private() || matches!(ip.octets(), [100, 64..=127, _, _])
}

/// Адреса активных адаптеров без запросов к внешним узлам.
#[cfg(windows)]
pub fn local_ipv4_addresses() -> io::Result<Vec<Ipv4Addr>> {
    use std::mem::{size_of, MaybeUninit};
    use windows_sys::Win32::{
        Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, NO_ERROR},
        NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
        Networking::WinSock::{IpDadStatePreferred, AF_INET, SOCKADDR_IN},
    };

    let mut size = 15 * 1024u32;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    // The adapter list can grow between calls, e.g. while a VPN comes up.
    for _ in 0..3 {
        let count = (size as usize).div_ceil(size_of::<IP_ADAPTER_ADDRESSES_LH>());
        let mut buf = vec![MaybeUninit::<IP_ADAPTER_ADDRESSES_LH>::uninit(); count];
        let mut adapter = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let mut ips = Vec::new();
        // SAFETY: the aligned buffer has at least size bytes. On success Windows
        // supplies linked lists inside that buffer, kept alive throughout traversal.
        unsafe {
            match GetAdaptersAddresses(AF_INET.into(), flags, std::ptr::null(), adapter, &mut size)
            {
                ERROR_BUFFER_OVERFLOW => continue,
                ERROR_NO_DATA => return Ok(Vec::new()),
                NO_ERROR => {}
                error => return Err(io::Error::from_raw_os_error(error as i32)),
            }
            while let Some(item) = adapter.as_ref() {
                adapter = item.Next;
                if item.OperStatus != IfOperStatusUp {
                    continue;
                }
                let mut unicast = item.FirstUnicastAddress;
                while let Some(entry) = unicast.as_ref() {
                    unicast = entry.Next;
                    let ptr = entry.Address.lpSockaddr;
                    if entry.DadState != IpDadStatePreferred
                        || ptr.is_null()
                        || entry.Address.iSockaddrLength < size_of::<SOCKADDR_IN>() as i32
                        || (*ptr).sa_family != AF_INET
                    {
                        continue;
                    }
                    let raw = (*ptr.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr;
                    let ip = Ipv4Addr::from(raw.to_ne_bytes());
                    if is_private_ipv4(ip) && !ips.contains(&ip) {
                        ips.push(ip);
                    }
                }
            }
        }
        return Ok(ips);
    }
    Err(io::Error::from_raw_os_error(ERROR_BUFFER_OVERFLOW as i32))
}

#[cfg(not(windows))]
pub fn local_ipv4_addresses() -> io::Result<Vec<Ipv4Addr>> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

pub(super) fn validate_host(
    local: Option<Ipv4Addr>,
    public: Option<Ipv4Addr>,
    adapters: &[Ipv4Addr],
) -> io::Result<()> {
    if local.is_none() && public.is_none()
        || local.is_some_and(|ip| !is_private_ipv4(ip) || !adapters.contains(&ip))
        || public.is_some_and(|ip| !is_public_ipv4(ip))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Выберите IPv4 активного адаптера или укажите внешний IPv4",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_addresses_require_explicit_active_local_and_optional_public() {
        let lan = Ipv4Addr::new(192, 168, 1, 10);
        let vpn = Ipv4Addr::new(100, 64, 0, 1);
        let public = Ipv4Addr::new(1, 2, 3, 4);
        let adapters = [lan, vpn];
        assert!(validate_host(None, None, &adapters).is_err());
        assert!(validate_host(None, Some(public), &[]).is_ok());
        assert!(validate_host(Some(lan), None, &adapters).is_ok());
        assert!(validate_host(Some(vpn), Some(public), &adapters).is_ok());
        assert!(validate_host(Some(lan), None, &[vpn]).is_err());
        assert!(validate_host(Some(public), Some(lan), &[public]).is_err());
        for ip in [
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::BROADCAST,
            Ipv4Addr::new(169, 254, 0, 10),
            Ipv4Addr::new(224, 0, 0, 1),
            Ipv4Addr::new(192, 0, 2, 1),
        ] {
            assert!(!is_private_ipv4(ip) && !is_public_ipv4(ip));
        }
    }

    #[cfg(windows)]
    #[test]
    fn enumerate_only_private_adapters() {
        let addresses = local_ipv4_addresses().unwrap();
        assert!(addresses.iter().copied().all(is_private_ipv4));
        for (i, ip) in addresses.iter().enumerate() {
            assert!(!addresses[..i].contains(ip));
        }
    }

    #[test]
    fn reserved_port_never_allows_unsecure() {
        assert!(UdpServerTransport::bind(INTERNET_PORT, false).is_err());
        assert!(UdpClientTransport::connect((Ipv4Addr::LOCALHOST, INTERNET_PORT).into()).is_err());
    }
}
