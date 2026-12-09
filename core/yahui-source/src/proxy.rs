//! The machine's system proxy, for the network requests the source makes
//! itself and for the CLIs it launches that reach the network (account
//! usage: the npm registry, tokscale; protocol/account-usage.md "Proxy").
//!
//! - **Where it comes from.** macOS: the network settings as `scutil
//!   --proxy` prints them (HTTPS, HTTP and SOCKS proxies, the exceptions
//!   list, the automatic configuration script). Other systems: the
//!   process environment (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`,
//!   `NO_PROXY`, upper or lower case), which is what "system proxy" means
//!   there.
//! - **Never direct when a proxy is set.** A host outside the exceptions
//!   goes through the proxy; when the proxy cannot be reached or refuses,
//!   the request fails ([`ConnectError::Proxy`]) and nothing is tried
//!   without it. A proxy set only by an automatic configuration script (or
//!   an environment value that cannot be read) is [`SystemProxy::Unusable`]:
//!   the source cannot evaluate it, so it fails rather than going direct.
//! - **Which proxy.** For the source's own HTTPS requests: the HTTPS proxy,
//!   else the HTTP proxy (through `CONNECT`), else the SOCKS proxy (SOCKS5,
//!   the name resolved by the proxy). A launched CLI gets all of them as
//!   [`SystemProxy::child_env`].

use std::net::Ipv4Addr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// How a proxy is spoken to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyKind {
    /// An HTTP proxy: HTTPS goes through `CONNECT`.
    Http,
    /// A SOCKS5 proxy (no authentication, or user and password).
    Socks5,
}

/// One proxy server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyEndpoint {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    /// User and password from an environment URL (`http://u:p@host:port`).
    pub auth: Option<(String, String)>,
}

impl ProxyEndpoint {
    /// The proxy as a URL for a child's environment.
    pub fn url(&self) -> String {
        let scheme = match self.kind {
            ProxyKind::Http => "http",
            ProxyKind::Socks5 => "socks5h",
        };
        let auth = match &self.auth {
            Some((u, p)) => format!("{u}:{p}@"),
            None => String::new(),
        };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!("{scheme}://{auth}{host}:{}", self.port)
    }
}

/// The machine's proxy setting as the source reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemProxy {
    /// No proxy: connections go direct.
    Direct,
    /// Proxies set by hand.
    Set {
        https: Option<ProxyEndpoint>,
        http: Option<ProxyEndpoint>,
        socks: Option<ProxyEndpoint>,
        /// Hosts that go direct (`*.local`, `.example.com`, `10.0.0.0/8`, `localhost`).
        exceptions: Vec<String>,
        /// macOS "Exclude simple hostnames": names without a dot go direct.
        exclude_simple: bool,
    },
    /// A proxy is set in a way the source cannot follow (why, in plain words).
    Unusable(String),
}

/// Why a connection could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// The system proxy is set and failed, or cannot be used.
    Proxy(String),
    /// A direct connection failed (no proxy is set, or the host is an exception).
    Direct(String),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::Proxy(m) | ConnectError::Direct(m) => f.write_str(m),
        }
    }
}

/// The proxy setting of this machine now. macOS: `/usr/sbin/scutil --proxy`
/// (a local read, no network); elsewhere the process environment.
pub fn system_proxy() -> SystemProxy {
    #[cfg(target_os = "macos")]
    {
        match std::process::Command::new("/usr/sbin/scutil")
            .arg("--proxy")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        {
            Ok(o) if o.status.success() => parse_scutil(&String::from_utf8_lossy(&o.stdout)),
            Ok(o) => SystemProxy::Unusable(format!(
                "the system proxy settings could not be read (scutil exited with {})",
                o.status
            )),
            Err(e) => SystemProxy::Unusable(format!(
                "the system proxy settings could not be read ({e})"
            )),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        from_env(|k| std::env::var(k).ok())
    }
}

/// Reads `scutil --proxy` output: `Key : Value` lines, the exceptions as an
/// `<array> { 0 : … }` block.
pub fn parse_scutil(text: &str) -> SystemProxy {
    let mut kv: Vec<(String, String)> = Vec::new();
    let mut exceptions = Vec::new();
    let mut in_exceptions = false;
    for line in text.lines() {
        let t = line.trim();
        if in_exceptions {
            if t == "}" {
                in_exceptions = false;
            } else if let Some((_, v)) = t.split_once(" : ") {
                let v = v.trim();
                if !v.is_empty() {
                    exceptions.push(v.to_owned());
                }
            }
            continue;
        }
        let Some((k, v)) = t.split_once(" : ") else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        if k == "ExceptionsList" && v.starts_with("<array>") {
            in_exceptions = true;
            continue;
        }
        kv.push((k.to_owned(), v.to_owned()));
    }
    let get = |k: &str| kv.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
    let on = |k: &str| get(k) == Some("1");
    let endpoint = |enable: &str, host: &str, port: &str, kind: ProxyKind| -> Option<ProxyEndpoint> {
        if !on(enable) {
            return None;
        }
        let host = get(host)?.trim();
        if host.is_empty() {
            return None;
        }
        let port = get(port).and_then(|p| p.parse::<u16>().ok()).filter(|p| *p != 0)?;
        Some(ProxyEndpoint {
            kind,
            host: host.to_owned(),
            port,
            auth: None,
        })
    };
    let https = endpoint("HTTPSEnable", "HTTPSProxy", "HTTPSPort", ProxyKind::Http);
    let http = endpoint("HTTPEnable", "HTTPProxy", "HTTPPort", ProxyKind::Http);
    let socks = endpoint("SOCKSEnable", "SOCKSProxy", "SOCKSPort", ProxyKind::Socks5);
    if https.is_none() && http.is_none() && socks.is_none() {
        if on("ProxyAutoConfigEnable") {
            return SystemProxy::Unusable(
                "the system proxy is set by an automatic configuration script, which Yahui cannot evaluate"
                    .into(),
            );
        }
        // A switch that is on without a usable server: a proxy is meant,
        // but there is none to go through. Not a reason to go direct.
        for (enable, what) in [
            ("HTTPSEnable", "HTTPS"),
            ("HTTPEnable", "HTTP"),
            ("SOCKSEnable", "SOCKS"),
        ] {
            if on(enable) {
                return SystemProxy::Unusable(format!(
                    "the system {what} proxy is turned on without a server and port"
                ));
            }
        }
        return SystemProxy::Direct;
    }
    SystemProxy::Set {
        https,
        http,
        socks,
        exceptions,
        exclude_simple: on("ExcludeSimpleHostnames"),
    }
}

/// Reads a proxy URL: `http://[user:pass@]host[:port]`, `socks5://` or
/// `socks5h://`, or a bare `host:port` (HTTP).
pub fn parse_proxy_url(v: &str) -> Result<ProxyEndpoint, String> {
    let v = v.trim();
    let (kind, rest, default_port) = match v.split_once("://") {
        Some((s, r)) => match s.to_ascii_lowercase().as_str() {
            "http" => (ProxyKind::Http, r, 80),
            "socks5" | "socks5h" => (ProxyKind::Socks5, r, 1080),
            other => return Err(format!("the proxy scheme {other:?} is not supported")),
        },
        None => (ProxyKind::Http, v, 80),
    };
    let rest = rest.split('/').next().unwrap_or_default();
    let (auth, hostport) = match rest.rsplit_once('@') {
        Some((a, h)) => {
            let (u, p) = a.split_once(':').unwrap_or((a, ""));
            (Some((u.to_owned(), p.to_owned())), h)
        }
        None => (None, rest),
    };
    let (host, port) = if let Some(r) = hostport.strip_prefix('[') {
        let (h, after) = r.split_once(']').ok_or("an IPv6 proxy address is not closed")?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse::<u16>().map_err(|_| "the proxy port is not a number")?,
            None => default_port,
        };
        (h.to_owned(), port)
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) => (
                h.to_owned(),
                p.parse::<u16>().map_err(|_| "the proxy port is not a number")?,
            ),
            None => (hostport.to_owned(), default_port),
        }
    };
    if host.is_empty() {
        return Err("the proxy has no host".into());
    }
    Ok(ProxyEndpoint {
        kind,
        host,
        port,
        auth,
    })
}

/// The proxy from an environment (`get` reads one variable): the lower-case
/// name first, as curl reads them.
pub fn from_env(get: impl Fn(&str) -> Option<String>) -> SystemProxy {
    let var = |name: &str| {
        get(&name.to_ascii_lowercase())
            .or_else(|| get(name))
            .filter(|v| !v.trim().is_empty())
    };
    let parsed = |name: &str| -> Result<Option<ProxyEndpoint>, String> {
        match var(name) {
            None => Ok(None),
            Some(v) => parse_proxy_url(&v)
                .map(Some)
                .map_err(|e| format!("{name} cannot be used: {e}")),
        }
    };
    let (https, http, all) = match (parsed("HTTPS_PROXY"), parsed("HTTP_PROXY"), parsed("ALL_PROXY")) {
        (Ok(a), Ok(b), Ok(c)) => (a, b, c),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => return SystemProxy::Unusable(e),
    };
    if https.is_none() && http.is_none() && all.is_none() {
        return SystemProxy::Direct;
    }
    // ALL_PROXY covers every scheme: as the SOCKS proxy when it is one,
    // else as the HTTPS proxy when none is named.
    let (https, socks) = match all {
        Some(a) if a.kind == ProxyKind::Socks5 => (https, Some(a)),
        Some(a) => (https.or(Some(a)), None),
        None => (https, None),
    };
    let exceptions = var("NO_PROXY")
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    SystemProxy::Set {
        https,
        http,
        socks,
        exceptions,
        exclude_simple: false,
    }
}

/// Whether `host` is one of the exceptions (goes direct).
fn excepted(host: &str, exceptions: &[String], exclude_simple: bool) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if exclude_simple && !host.contains('.') && !host.contains(':') {
        return true;
    }
    let ip: Option<Ipv4Addr> = host.parse().ok();
    exceptions.iter().any(|e| {
        let e = e.trim().to_ascii_lowercase();
        if e == "*" {
            return true;
        }
        if e == "<local>" {
            return !host.contains('.') && !host.contains(':');
        }
        if let Some((net, bits)) = e.split_once('/') {
            return match (ip, net.parse::<Ipv4Addr>(), bits.parse::<u32>()) {
                (Some(ip), Ok(net), Ok(bits)) if bits <= 32 => {
                    let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
                    u32::from(ip) & mask == u32::from(net) & mask
                }
                _ => false,
            };
        }
        let suffix = e.strip_prefix("*.").or_else(|| e.strip_prefix('.'));
        match suffix {
            Some(s) => host == s || host.ends_with(&format!(".{s}")),
            None => host == e || host.ends_with(&format!(".{e}")),
        }
    })
}

impl SystemProxy {
    /// The proxy an HTTPS connection to `host` goes through: `Ok(None)` is
    /// direct (no proxy, or an exception), `Err` a proxy that cannot be used.
    pub fn for_https(&self, host: &str) -> Result<Option<&ProxyEndpoint>, String> {
        match self {
            SystemProxy::Direct => Ok(None),
            SystemProxy::Unusable(why) => Err(why.clone()),
            SystemProxy::Set {
                https,
                http,
                socks,
                exceptions,
                exclude_simple,
            } => {
                if excepted(host, exceptions, *exclude_simple) {
                    return Ok(None);
                }
                Ok(https.as_ref().or(http.as_ref()).or(socks.as_ref()))
            }
        }
    }

    /// The environment a launched CLI gets: `HTTPS_PROXY`, `HTTP_PROXY`,
    /// `ALL_PROXY` and `NO_PROXY`, each also in lower case (tools read one
    /// or the other). Empty when no proxy is set; the child then keeps the
    /// environment the source has.
    pub fn child_env(&self) -> Vec<(String, String)> {
        let SystemProxy::Set {
            https,
            http,
            socks,
            exceptions,
            ..
        } = self
        else {
            return Vec::new();
        };
        let https_url = https.as_ref().or(http.as_ref()).map(ProxyEndpoint::url);
        let http_url = http.as_ref().or(https.as_ref()).map(ProxyEndpoint::url);
        let all_url = socks
            .as_ref()
            .map(ProxyEndpoint::url)
            .or_else(|| https_url.clone());
        let no_proxy: Vec<String> = exceptions
            .iter()
            .filter(|e| e.as_str() != "<local>")
            .map(|e| match e.strip_prefix("*.") {
                Some(s) => format!(".{s}"),
                None => e.clone(),
            })
            .collect();
        let mut out = Vec::new();
        let mut put = |k: &str, v: &Option<String>| {
            if let Some(v) = v {
                out.push((k.to_owned(), v.clone()));
                out.push((k.to_ascii_lowercase(), v.clone()));
            }
        };
        put("HTTPS_PROXY", &https_url);
        put("HTTP_PROXY", &http_url);
        put("ALL_PROXY", &all_url);
        put(
            "NO_PROXY",
            &(!no_proxy.is_empty()).then(|| no_proxy.join(",")),
        );
        out
    }
}

/// A TCP connection to `host:port` for TLS on top: direct, or a tunnel
/// through the system proxy (`CONNECT` or SOCKS5). Never direct when the
/// proxy fails.
pub async fn connect(
    proxy: &SystemProxy,
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<TcpStream, ConnectError> {
    let via = proxy.for_https(host).map_err(ConnectError::Proxy)?;
    let work = async {
        match via {
            None => TcpStream::connect((host, port))
                .await
                .map_err(|e| ConnectError::Direct(format!("{host}:{port}: {e}"))),
            Some(p) => {
                let at = format!("the system proxy {}:{}", p.host, p.port);
                let mut s = TcpStream::connect((p.host.as_str(), p.port))
                    .await
                    .map_err(|e| ConnectError::Proxy(format!("{at} cannot be reached: {e}")))?;
                let r = match p.kind {
                    ProxyKind::Http => http_connect(&mut s, p, host, port).await,
                    ProxyKind::Socks5 => socks5_connect(&mut s, p, host, port).await,
                };
                r.map_err(|e| ConnectError::Proxy(format!("{at} {e}")))?;
                Ok(s)
            }
        }
    };
    match tokio::time::timeout(timeout, work).await {
        Ok(r) => r,
        Err(_) => Err(match via {
            Some(p) => ConnectError::Proxy(format!(
                "the system proxy {}:{} did not answer in time",
                p.host, p.port
            )),
            None => ConnectError::Direct(format!("{host}:{port} did not answer in time")),
        }),
    }
}

async fn http_connect(
    s: &mut TcpStream,
    p: &ProxyEndpoint,
    host: &str,
    port: u16,
) -> Result<(), String> {
    use base64::Engine as _;
    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some((u, pw)) = &p.auth {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{u}:{pw}"));
        req.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes())
        .await
        .map_err(|e| format!("failed: {e}"))?;
    // Read the answer's head byte by byte: nothing of the tunnel's own
    // bytes may be consumed.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err("answered with an over-long header".into());
        }
        let mut b = [0u8; 1];
        match s.read(&mut b).await {
            Ok(0) => return Err("closed the connection".into()),
            Ok(_) => head.push(b[0]),
            Err(e) => return Err(format!("failed: {e}")),
        }
    }
    let line = String::from_utf8_lossy(&head);
    let status = line
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok());
    match status {
        Some(c) if (200..300).contains(&c) => Ok(()),
        Some(c) => Err(format!("refused the connection (HTTP {c})")),
        None => Err("did not answer as an HTTP proxy".into()),
    }
}

async fn socks5_connect(
    s: &mut TcpStream,
    p: &ProxyEndpoint,
    host: &str,
    port: u16,
) -> Result<(), String> {
    let io = |e: std::io::Error| format!("failed: {e}");
    let methods: &[u8] = if p.auth.is_some() { &[0x00, 0x02] } else { &[0x00] };
    let mut hello = vec![0x05, methods.len() as u8];
    hello.extend_from_slice(methods);
    s.write_all(&hello).await.map_err(io)?;
    let mut r = [0u8; 2];
    s.read_exact(&mut r).await.map_err(io)?;
    if r[0] != 0x05 {
        return Err("did not answer as a SOCKS5 proxy".into());
    }
    match (r[1], &p.auth) {
        (0x00, _) => {}
        (0x02, Some((u, pw))) if u.len() < 256 && pw.len() < 256 => {
            let mut a = vec![0x01, u.len() as u8];
            a.extend_from_slice(u.as_bytes());
            a.push(pw.len() as u8);
            a.extend_from_slice(pw.as_bytes());
            s.write_all(&a).await.map_err(io)?;
            let mut ar = [0u8; 2];
            s.read_exact(&mut ar).await.map_err(io)?;
            if ar[1] != 0 {
                return Err("refused the user name and password".into());
            }
        }
        _ => return Err("asks for an authentication Yahui does not have".into()),
    }
    if host.len() > 255 {
        return Err("cannot take a host name this long".into());
    }
    let mut req = vec![0x05, 0x01, 0x00, 0x03, host.len() as u8];
    req.extend_from_slice(host.as_bytes());
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req).await.map_err(io)?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).await.map_err(io)?;
    if head[1] != 0x00 {
        return Err(format!("refused the connection (SOCKS reply {})", head[1]));
    }
    let rest = match head[3] {
        0x01 => 4 + 2,
        0x04 => 16 + 2,
        0x03 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l).await.map_err(io)?;
            l[0] as usize + 2
        }
        _ => return Err("answered with an unknown address type".into()),
    };
    let mut skip = vec![0u8; rest];
    s.read_exact(&mut skip).await.map_err(io)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    // Shaped like `scutil --proxy` output; addresses from the documentation ranges.
    const ALL_SET: &str = "<dictionary> {
  ExceptionsList : <array> {
    0 : 192.0.2.0/24
    1 : localhost
    2 : *.local
    3 : <local>
  }
  ExcludeSimpleHostnames : 1
  FTPPassive : 1
  HTTPEnable : 1
  HTTPPort : 8080
  HTTPProxy : 198.51.100.7
  HTTPSEnable : 1
  HTTPSPort : 8443
  HTTPSProxy : 198.51.100.8
  ProxyAutoConfigEnable : 0
  SOCKSEnable : 1
  SOCKSPort : 1080
  SOCKSProxy : 198.51.100.9
}
";

    fn ep(kind: ProxyKind, host: &str, port: u16) -> ProxyEndpoint {
        ProxyEndpoint {
            kind,
            host: host.into(),
            port,
            auth: None,
        }
    }

    #[test]
    fn scutil_with_every_proxy_set() {
        let p = parse_scutil(ALL_SET);
        assert_eq!(
            p,
            SystemProxy::Set {
                https: Some(ep(ProxyKind::Http, "198.51.100.8", 8443)),
                http: Some(ep(ProxyKind::Http, "198.51.100.7", 8080)),
                socks: Some(ep(ProxyKind::Socks5, "198.51.100.9", 1080)),
                exceptions: vec![
                    "192.0.2.0/24".into(),
                    "localhost".into(),
                    "*.local".into(),
                    "<local>".into()
                ],
                exclude_simple: true,
            }
        );
        // HTTPS requests use the HTTPS proxy; exceptions go direct.
        assert_eq!(
            p.for_https("registry.example.com").unwrap().unwrap().port,
            8443
        );
        for direct in ["localhost", "printer.local", "192.0.2.44", "intranet"] {
            assert_eq!(p.for_https(direct), Ok(None), "{direct}");
        }
        assert!(p.for_https("192.0.3.1").unwrap().is_some());
    }

    #[test]
    fn scutil_falls_back_from_https_to_http_to_socks() {
        let only_http = "<dictionary> {\n  HTTPEnable : 1\n  HTTPPort : 3128\n  HTTPProxy : proxy.example.com\n  HTTPSEnable : 0\n}\n";
        let p = parse_scutil(only_http);
        assert_eq!(
            p.for_https("registry.example.com").unwrap(),
            Some(&ep(ProxyKind::Http, "proxy.example.com", 3128))
        );
        let only_socks = "<dictionary> {\n  SOCKSEnable : 1\n  SOCKSPort : 1080\n  SOCKSProxy : 127.0.0.1\n}\n";
        let p = parse_scutil(only_socks);
        assert_eq!(p.for_https("a.example.com").unwrap().unwrap().kind, ProxyKind::Socks5);
    }

    #[test]
    fn scutil_without_a_proxy_is_direct_and_a_script_alone_is_unusable() {
        let none = "<dictionary> {\n  FTPPassive : 1\n  HTTPEnable : 0\n  HTTPSEnable : 0\n  ProxyAutoConfigEnable : 0\n  SOCKSEnable : 0\n}\n";
        assert_eq!(parse_scutil(none), SystemProxy::Direct);
        assert!(parse_scutil(none).child_env().is_empty());
        let pac = "<dictionary> {\n  ProxyAutoConfigEnable : 1\n  ProxyAutoConfigURLString : http://wpad.example.com/proxy.pac\n}\n";
        let p = parse_scutil(pac);
        assert!(matches!(p, SystemProxy::Unusable(_)), "{p:?}");
        assert!(p.for_https("registry.example.com").is_err());
        // A script next to a proxy set by hand: the proxy is used.
        let both = format!("{}\n  ProxyAutoConfigEnable : 1\n", ALL_SET.trim_end_matches("}\n"));
        assert!(matches!(parse_scutil(&both), SystemProxy::Set { .. }));
        // A switch on without a server is not a reason to go direct.
        let broken = "<dictionary> {\n  HTTPSEnable : 1\n  HTTPSPort : 0\n}\n";
        assert!(matches!(parse_scutil(broken), SystemProxy::Unusable(_)));
    }

    #[test]
    fn child_env_carries_every_proxy_and_the_exceptions() {
        let env = parse_scutil(ALL_SET).child_env();
        let get = |k: &str| env.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
        assert_eq!(get("HTTPS_PROXY"), Some("http://198.51.100.8:8443"));
        assert_eq!(get("https_proxy"), Some("http://198.51.100.8:8443"));
        assert_eq!(get("HTTP_PROXY"), Some("http://198.51.100.7:8080"));
        assert_eq!(get("ALL_PROXY"), Some("socks5h://198.51.100.9:1080"));
        assert_eq!(get("NO_PROXY"), Some("192.0.2.0/24,localhost,.local"));
        assert_eq!(get("no_proxy"), Some("192.0.2.0/24,localhost,.local"));
        // Without SOCKS, ALL_PROXY is the HTTPS proxy.
        let p = from_env(|k| (k == "HTTPS_PROXY").then(|| "http://proxy.example.com:3128".into()));
        let env = p.child_env();
        assert!(env.contains(&("ALL_PROXY".into(), "http://proxy.example.com:3128".into())));
        assert!(env.contains(&("HTTP_PROXY".into(), "http://proxy.example.com:3128".into())));
        assert!(!env.iter().any(|(k, _)| k == "NO_PROXY"));
    }

    #[test]
    fn environment_proxies() {
        let vars = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string())
        };
        assert_eq!(from_env(vars(&[])), SystemProxy::Direct);
        assert_eq!(from_env(vars(&[("HTTPS_PROXY", "  ")])), SystemProxy::Direct);
        // Lower case wins, as for curl.
        let p = from_env(vars(&[
            ("HTTPS_PROXY", "http://upper.example.com:1"),
            ("https_proxy", "http://u:p@lower.example.com:3128/"),
            ("NO_PROXY", "localhost, .corp.example.com"),
        ]));
        let e = p.for_https("registry.example.com").unwrap().unwrap();
        assert_eq!(e.host, "lower.example.com");
        assert_eq!(e.auth, Some(("u".into(), "p".into())));
        assert_eq!(e.url(), "http://u:p@lower.example.com:3128");
        assert_eq!(p.for_https("git.corp.example.com"), Ok(None));
        // ALL_PROXY as SOCKS.
        let p = from_env(vars(&[("ALL_PROXY", "socks5://127.0.0.1:7891")]));
        assert_eq!(p.for_https("x.example.com").unwrap().unwrap().kind, ProxyKind::Socks5);
        // Bare host:port and IPv6.
        assert_eq!(parse_proxy_url("proxy.example.com:3128").unwrap().port, 3128);
        let v6 = parse_proxy_url("http://[2001:db8::1]:8080").unwrap();
        assert_eq!((v6.host.as_str(), v6.port), ("2001:db8::1", 8080));
        assert_eq!(v6.url(), "http://[2001:db8::1]:8080");
        // A value that cannot be read fails; it never means "direct".
        let p = from_env(vars(&[("HTTPS_PROXY", "ftp://proxy.example.com")]));
        assert!(matches!(p, SystemProxy::Unusable(_)), "{p:?}");
        let p = from_env(vars(&[("HTTPS_PROXY", "http://proxy.example.com:port")]));
        assert!(matches!(p, SystemProxy::Unusable(_)), "{p:?}");
    }

    /// A proxy that answers `CONNECT` and then relays to `target`.
    async fn fake_connect_proxy(answer: &'static str) -> (u16, tokio::task::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut b = [0u8; 1];
                s.read_exact(&mut b).await.unwrap();
                head.push(b[0]);
            }
            s.write_all(answer.as_bytes()).await.unwrap();
            if answer.starts_with("HTTP/1.1 200") {
                s.write_all(b"tunnel bytes").await.unwrap();
            }
            String::from_utf8(head).unwrap()
        });
        (port, h)
    }

    fn via(port: u16, kind: ProxyKind) -> SystemProxy {
        SystemProxy::Set {
            https: (kind == ProxyKind::Http).then(|| ep(kind, "127.0.0.1", port)),
            http: None,
            socks: (kind == ProxyKind::Socks5).then(|| ep(kind, "127.0.0.1", port)),
            exceptions: vec![],
            exclude_simple: false,
        }
    }

    #[tokio::test]
    async fn https_goes_through_connect_and_keeps_the_tunnel_bytes() {
        let (port, h) = fake_connect_proxy("HTTP/1.1 200 Connection established\r\n\r\n").await;
        let mut s = connect(&via(port, ProxyKind::Http), "registry.example.com", 443, Duration::from_secs(5))
            .await
            .unwrap();
        let mut b = [0u8; 12];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(&b, b"tunnel bytes");
        let head = h.await.unwrap();
        assert!(head.starts_with("CONNECT registry.example.com:443 HTTP/1.1\r\n"), "{head}");
    }

    #[tokio::test]
    async fn a_failing_proxy_fails_and_nothing_goes_direct() {
        // Refuses the tunnel.
        let (port, _h) = fake_connect_proxy("HTTP/1.1 403 Forbidden\r\n\r\n").await;
        let e = connect(&via(port, ProxyKind::Http), "registry.example.com", 443, Duration::from_secs(5))
            .await
            .unwrap_err();
        assert!(matches!(&e, ConnectError::Proxy(m) if m.contains("403")), "{e:?}");
        // Not listening: a target that would answer directly is never tried.
        let direct = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = direct.local_addr().unwrap().port();
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead = closed.local_addr().unwrap().port();
        drop(closed);
        let e = connect(&via(dead, ProxyKind::Http), "127.0.0.1", target, Duration::from_secs(5))
            .await
            .unwrap_err();
        assert!(matches!(e, ConnectError::Proxy(_)), "{e:?}");
        assert!(
            tokio::time::timeout(Duration::from_millis(100), direct.accept()).await.is_err(),
            "no direct connection"
        );
        // A script-only setting fails too.
        let e = connect(&SystemProxy::Unusable("pac".into()), "127.0.0.1", target, Duration::from_secs(5))
            .await
            .unwrap_err();
        assert_eq!(e, ConnectError::Proxy("pac".into()));
    }

    #[tokio::test]
    async fn socks5_names_the_host_for_the_proxy_to_resolve() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut hello = [0u8; 3];
            s.read_exact(&mut hello).await.unwrap();
            assert_eq!(hello, [5, 1, 0]);
            s.write_all(&[5, 0]).await.unwrap();
            let mut head = [0u8; 5];
            s.read_exact(&mut head).await.unwrap();
            assert_eq!(&head[..4], &[5, 1, 0, 3]);
            let mut name = vec![0u8; head[4] as usize + 2];
            s.read_exact(&mut name).await.unwrap();
            s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80]).await.unwrap();
            s.write_all(b"ok").await.unwrap();
            name
        });
        let mut s = connect(&via(port, ProxyKind::Socks5), "registry.example.com", 443, Duration::from_secs(5))
            .await
            .unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(&b, b"ok");
        let name = h.await.unwrap();
        assert_eq!(&name[..name.len() - 2], b"registry.example.com");
        assert_eq!(&name[name.len() - 2..], &443u16.to_be_bytes());
    }
}
