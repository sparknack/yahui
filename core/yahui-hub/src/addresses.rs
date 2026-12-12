//! The hub's dialable addresses (docs/02-gateway/02.07 "Addresses").
//!
//! LAN and Tailscale are the same thing here: an address a device can dial
//! directly. The device listener binds each private or Tailscale interface
//! address ([`listen_ips`]; never a globally routable one), and exactly the
//! addresses it listens on are offered, plus names that lead to them (the
//! Mac's `.local` name, the Tailscale MagicDNS name when Tailscale runs),
//! then the `--advertise` entries; with `--advertise-only`, those entries
//! alone ([`offered`]). The list goes into the pairing QR code and into
//! every device's hello, and is pushed again (`hub.addresses`) whenever it
//! changes (DHCP).

use std::net::{IpAddr, SocketAddr};
use std::process::Stdio;
use std::time::Duration;

/// The IP addresses of this computer's interfaces that are up.
pub fn interface_ips() -> Vec<IpAddr> {
    let mut out = Vec::new();
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills ifap with a list we free below.
    if unsafe { libc::getifaddrs(&mut ifap) } != 0 {
        return out;
    }
    let mut p = ifap;
    while !p.is_null() {
        // SAFETY: p is a node of the list getifaddrs returned.
        let ifa = unsafe { &*p };
        p = ifa.ifa_next;
        if ifa.ifa_addr.is_null() || (ifa.ifa_flags & libc::IFF_UP as libc::c_uint) == 0 {
            continue;
        }
        // SAFETY: ifa_addr points to a sockaddr of the family it names.
        let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
        if family == libc::AF_INET {
            // SAFETY: AF_INET means sockaddr_in.
            let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
            out.push(IpAddr::from(
                u32::from_be(sin.sin_addr.s_addr).to_be_bytes(),
            ));
        } else if family == libc::AF_INET6 {
            // SAFETY: AF_INET6 means sockaddr_in6.
            let sin6 = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in6) };
            out.push(IpAddr::from(sin6.sin6_addr.s6_addr));
        }
    }
    // SAFETY: the list from getifaddrs above.
    unsafe { libc::freeifaddrs(ifap) };
    out
}

/// Whether another computer could dial this address.
pub fn is_dialable(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() || v4.is_multicast())
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// Where an address can be reached from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Loopback,
    /// A private network: RFC 1918, IPv4 link-local, CGNAT 100.64.0.0/10
    /// (Tailscale), IPv6 ULA fc00::/7 (Tailscale's fd7a:115c:a1e0::/48 is
    /// one) and IPv6 link-local.
    Private,
    /// Globally routable: the whole internet may try it.
    Public,
    /// Not an address to listen on (unspecified, multicast, broadcast).
    None,
}

pub fn reach(ip: &IpAddr) -> Reach {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_loopback() {
                Reach::Loopback
            } else if v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast() {
                Reach::None
            } else if v4.is_private() || v4.is_link_local() || (o[0] == 100 && (o[1] & 0xc0) == 64)
            {
                Reach::Private
            } else {
                Reach::Public
            }
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return reach(&IpAddr::V4(v4));
            }
            let s0 = v6.segments()[0];
            if v6.is_loopback() {
                Reach::Loopback
            } else if v6.is_unspecified() || v6.is_multicast() {
                Reach::None
            } else if (s0 & 0xfe00) == 0xfc00 || (s0 & 0xffc0) == 0xfe80 {
                Reach::Private
            } else {
                Reach::Public
            }
        }
    }
}

/// The interface addresses the device listener binds: private and
/// Tailscale ones only, never a globally routable one (no setting changes
/// that), loopback only in tests. IPv6 link-local addresses are left out:
/// binding one needs its interface scope, and a device reaches the machine
/// by IPv4, ULA or Tailscale anyway.
pub fn listen_ips(ips: &[IpAddr], loopback: bool) -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = Vec::new();
    for ip in ips {
        let ok = match reach(ip) {
            Reach::Private => {
                !matches!(ip, IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80)
            }
            Reach::Public => false,
            Reach::Loopback => loopback,
            Reach::None => false,
        };
        if ok && !out.contains(ip) {
            out.push(*ip);
        }
    }
    // IPv4 first: the order addresses are offered in.
    out.sort_by_key(|ip| ip.is_ipv6());
    out
}

fn with_port(ip: IpAddr, port: u16) -> String {
    SocketAddr::new(ip, port).to_string()
}

/// The addresses offered for a listener bound to `bound`: every dialable
/// interface address when it is bound to the unspecified address, else
/// just that one; then each name. Sorted IPv4 first, without duplicates.
pub fn dialable(bound: &[SocketAddr], ips: &[IpAddr], names: &[String]) -> Vec<String> {
    dialable_with(bound, ips, names, false)
}

/// [`dialable`], optionally keeping loopback addresses (tests on one computer).
pub fn dialable_with(
    bound: &[SocketAddr],
    ips: &[IpAddr],
    names: &[String],
    loopback: bool,
) -> Vec<String> {
    let mut v4 = Vec::new();
    let mut v6 = Vec::new();
    for b in bound {
        if b.ip().is_unspecified() {
            for ip in ips
                .iter()
                .filter(|ip| is_dialable(ip) || (loopback && ip.is_loopback()))
            {
                if ip.is_ipv4() == b.is_ipv4() {
                    if ip.is_ipv4() {
                        v4.push(with_port(*ip, b.port()));
                    } else {
                        v6.push(with_port(*ip, b.port()));
                    }
                }
            }
        } else if b.is_ipv4() {
            v4.push(b.to_string());
        } else {
            v6.push(b.to_string());
        }
    }
    let port = bound.first().map(|b| b.port());
    let mut out: Vec<String> = Vec::new();
    for a in v4.into_iter().chain(v6) {
        if !out.contains(&a) {
            out.push(a);
        }
    }
    if let Some(port) = port {
        for n in names {
            let a = format!("{n}:{port}");
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    out
}

/// The list a hub offers devices (pairing code, claim result, hello,
/// `hub.addresses`): nothing while no device listener is bound; else the
/// [`dialable_with`] addresses, then each `advertise` entry not already
/// there. With `advertise_only`, just the `advertise` entries in their order.
pub fn offered(
    bound: &[SocketAddr],
    ips: &[IpAddr],
    names: &[String],
    loopback: bool,
    advertise: &[String],
    advertise_only: bool,
) -> Vec<String> {
    if bound.is_empty() {
        return Vec::new();
    }
    let mut out = if advertise_only {
        Vec::new()
    } else {
        dialable_with(bound, ips, names, loopback)
    };
    for a in advertise {
        if !out.contains(a) {
            out.push(a.clone());
        }
    }
    out
}

/// Runs a command for at most `limit`, returning its stdout when it succeeded.
fn run_for(cmd: &str, args: &[&str], limit: Duration) -> Option<String> {
    let mut child = std::process::Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => {
                use std::io::Read;
                let mut s = String::new();
                child.stdout.take()?.read_to_string(&mut s).ok()?;
                return Some(s);
            }
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// The Tailscale MagicDNS name of this computer (`host.tailnet.ts.net`),
/// when Tailscale runs and has one: `tailscale status --json`, `Self.DNSName`.
pub fn tailscale_name(cli: &[String]) -> Option<String> {
    for c in cli {
        if let Some(out) = run_for(c, &["status", "--json"], Duration::from_secs(2)) {
            let v: serde_json::Value = serde_json::from_str(&out).ok()?;
            if v["BackendState"] != "Running" {
                return None;
            }
            let n = v["Self"]["DNSName"].as_str()?.trim_end_matches('.');
            return (!n.is_empty()).then(|| n.to_owned());
        }
    }
    None
}

/// Where the Tailscale command line is looked for.
pub fn default_tailscale_cli() -> Vec<String> {
    vec![
        "tailscale".into(),
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale".into(),
    ]
}

/// This Mac's Bonjour name (`name.local`); `None` elsewhere.
pub fn local_host_name() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let n = run_for(
        "/usr/sbin/scutil",
        &["--get", "LocalHostName"],
        Duration::from_secs(2),
    )?;
    let n = n.trim();
    (!n.is_empty()).then(|| format!("{n}.local"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_dialable_addresses_are_offered() {
        let ips: Vec<IpAddr> = [
            "127.0.0.1",
            "192.168.1.20",
            "169.254.3.3",
            "100.101.102.103",
            "::1",
            "fe80::1",
            "fd7a:115c:a1e0::1",
        ]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect();
        let any4: SocketAddr = "0.0.0.0:7443".parse().unwrap();
        let any6: SocketAddr = "[::]:7443".parse().unwrap();
        let names = vec!["mac.local".to_owned()];
        assert_eq!(
            dialable(&[any4, any6], &ips, &names),
            [
                "192.168.1.20:7443",
                "100.101.102.103:7443",
                "[fd7a:115c:a1e0::1]:7443",
                "mac.local:7443"
            ]
        );
        let one: SocketAddr = "127.0.0.1:9".parse().unwrap();
        assert_eq!(dialable(&[one], &ips, &[]), ["127.0.0.1:9"]);
        assert!(dialable(&[], &ips, &names).is_empty());
    }

    #[test]
    fn advertise_only_offers_exactly_the_advertised_addresses() {
        let ips: Vec<IpAddr> = ["192.168.1.20", "100.101.102.103"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        let bound: SocketAddr = "0.0.0.0:7443".parse().unwrap();
        let names = vec!["machine-a.local".to_owned()];
        let advertise = vec![
            "192.0.2.10:8443".to_owned(),
            "machine-a.example.ts.net:7443".to_owned(),
            "192.168.1.20:7443".to_owned(),
        ];
        assert_eq!(
            offered(&[bound], &ips, &names, false, &advertise, false),
            [
                "192.168.1.20:7443",
                "100.101.102.103:7443",
                "machine-a.local:7443",
                "192.0.2.10:8443",
                "machine-a.example.ts.net:7443"
            ]
        );
        assert_eq!(
            offered(&[bound], &ips, &names, false, &advertise, true),
            advertise
        );
        // Nothing bound yet: nothing offered, with or without the option.
        assert!(offered(&[], &ips, &names, false, &advertise, false).is_empty());
        assert!(offered(&[], &ips, &names, false, &advertise, true).is_empty());
    }

    #[test]
    fn only_private_and_tailscale_addresses_are_ever_listened_on() {
        let ips: Vec<IpAddr> = [
            "127.0.0.1",
            "192.168.1.20",
            "10.1.2.3",
            "172.20.0.4",
            "169.254.3.3",
            "100.101.102.103",
            "100.128.0.1",
            "203.0.113.9",
            "::1",
            "fe80::1",
            "fd7a:115c:a1e0::1",
            "2001:db8::5",
            "224.0.0.1",
        ]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect();
        let s = |v: Vec<IpAddr>| v.iter().map(|i| i.to_string()).collect::<Vec<_>>();
        assert_eq!(
            s(listen_ips(&ips, false)),
            [
                "192.168.1.20",
                "10.1.2.3",
                "172.20.0.4",
                "169.254.3.3",
                "100.101.102.103",
                "fd7a:115c:a1e0::1"
            ]
        );
        // 100.128.0.1 is outside CGNAT: public, like the documentation ranges: never.
        assert_eq!(reach(&"100.128.0.1".parse().unwrap()), Reach::Public);
        assert_eq!(reach(&"2001:db8::5".parse().unwrap()), Reach::Public);
        assert!(s(listen_ips(&ips, true)).contains(&"127.0.0.1".to_owned()));
        assert_eq!(reach(&"::ffff:10.0.0.1".parse().unwrap()), Reach::Private);
    }

    #[test]
    fn this_computer_has_interfaces() {
        // At least loopback is up everywhere tests run.
        assert!(interface_ips().iter().any(|ip| ip.is_loopback()));
    }
}
