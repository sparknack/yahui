//! tokscale, the third-party CLI that reads the agents' subscription quota
//! (protocol/account-usage.md "What the source does"): downloading and
//! installing it, its latest version, running it and reading its output.
//!
//! - **Install.** The platform package of the pinned version
//!   (`@tokscale/cli-darwin-arm64`, …): the npm registry's metadata of that
//!   version gives `dist.tarball` and `dist.integrity`; the tarball is
//!   downloaded, checked against the SHA-512 before anything is written,
//!   inflated, and the one binary (`package/bin/tokscale`) taken out. Other
//!   files of the package are not installed (the macOS package's optional
//!   `libFoundationModels.dylib` is not needed for `usage`).
//! - **Files.** `<tools>/tokscale` and `<tools>/tokscale.json`
//!   (`{version, integrity}`), each written to a fixed partial name and
//!   renamed over the old file. Nothing is deleted: a partial file left by
//!   a crash is overwritten by the next install.
//! - **Network.** Every request goes through the machine's system proxy
//!   ([`crate::proxy`]) and fails rather than going direct; HTTPS with the
//!   public web PKI. The child gets the proxy in its environment.
//! - **Output.** `tokscale usage --json --no-spinner` prints a JSON array,
//!   one object per provider account (for Antigravity one per quota group
//!   of its one account); [`parse_usage`] maps it to agents defensively
//!   (unknown providers and keys are ignored) and gives each window its
//!   period from its label.

use crate::proxy::{ConnectError, SystemProxy};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Digest;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yahui_protocol::account_usage::{is_version, ToolError, ToolErrorCode, UsageAccount, GROK};
use yahui_protocol::agent::RateLimitWindow;

/// The npm registry.
pub const REGISTRY: &str = "https://registry.npmjs.org";
/// The npm package whose `dist-tags.latest` is tokscale's latest version.
pub const MAIN_PACKAGE: &str = "@tokscale/cli";
/// The installed binary's file name in the tools directory.
pub const BIN_NAME: &str = "tokscale";
/// The record of the installed version beside it.
pub const META_NAME: &str = "tokscale.json";
/// The binary's path inside a platform package's tarball.
const BIN_IN_TARBALL: &str = "package/bin/tokscale";
/// How long one tokscale run may take.
pub const RUN_TIMEOUT: Duration = Duration::from_secs(60);

const META_LIMIT: usize = 4 << 20;
const TARBALL_LIMIT: usize = 128 << 20;
const UNPACKED_LIMIT: usize = 512 << 20;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
/// A provider's error message, at most this many characters.
const MESSAGE_CHARS: usize = 500;

fn err(code: ToolErrorCode, message: impl Into<String>) -> ToolError {
    ToolError {
        code,
        message: message.into(),
    }
}

/// The platform package for an operating system and processor (Rust's
/// `std::env::consts` names). The Linux packages are the static (musl) builds,
/// which run on any libc.
pub fn platform_package(os: &str, arch: &str) -> Option<String> {
    let suffix = match (os, arch) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "aarch64") => "linux-arm64-musl",
        ("linux", "x86_64") => "linux-x64-musl",
        _ => return None,
    };
    Some(format!("{MAIN_PACKAGE}-{suffix}"))
}

/// The installed version, as `tokscale.json` records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    pub version: String,
    pub integrity: String,
}

/// The installed tokscale in `dir`, when both files are there.
pub fn read_installed(dir: &Path) -> Option<Installed> {
    let bytes = std::fs::read(dir.join(META_NAME)).ok()?;
    let meta: Installed = serde_json::from_slice(&bytes).ok()?;
    let bin = std::fs::metadata(dir.join(BIN_NAME)).ok()?;
    (bin.is_file() && is_version(&meta.version)).then_some(meta)
}

// ---------------------------------------------------------------- HTTP

/// One `GET` over HTTPS (or plain HTTP, for a test registry), through the
/// system proxy. Follows up to three redirects within the same scheme.
/// Answers the body of a 200.
async fn get(proxy: &SystemProxy, url: &str, limit: usize) -> Result<Vec<u8>, ToolError> {
    let mut url = url.to_owned();
    for _ in 0..4 {
        match tokio::time::timeout(REQUEST_TIMEOUT, get_once(proxy, &url, limit)).await {
            Err(_) => return Err(err(ToolErrorCode::DownloadFailed, format!("{url} took too long"))),
            Ok(Err(e)) => return Err(e),
            Ok(Ok(Fetched::Body(b))) => return Ok(b),
            Ok(Ok(Fetched::Redirect(to))) => {
                let same_scheme = to.split_once("://").map(|(s, _)| s) == url.split_once("://").map(|(s, _)| s);
                if !same_scheme {
                    return Err(err(
                        ToolErrorCode::DownloadFailed,
                        format!("{url} redirects to another scheme"),
                    ));
                }
                url = to;
            }
        }
    }
    Err(err(ToolErrorCode::DownloadFailed, format!("{url}: too many redirects")))
}

#[derive(Debug)]
enum Fetched {
    Body(Vec<u8>),
    Redirect(String),
}

struct Url<'a> {
    tls: bool,
    host: &'a str,
    port: u16,
    path: &'a str,
}

fn split_url(url: &str) -> Option<Url<'_>> {
    let (tls, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.contains('@') || authority.is_empty() {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h, p.parse().ok()?),
        _ => (authority, if tls { 443 } else { 80 }),
    };
    Some(Url {
        tls,
        host,
        port,
        path,
    })
}

fn connect_error(e: ConnectError) -> ToolError {
    match e {
        ConnectError::Proxy(m) => err(ToolErrorCode::ProxyFailed, m),
        ConnectError::Direct(m) => err(ToolErrorCode::DownloadFailed, m),
    }
}

fn tls_config() -> Arc<rustls::ClientConfig> {
    static TLS: std::sync::OnceLock<Arc<rustls::ClientConfig>> = std::sync::OnceLock::new();
    TLS.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(
            rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .expect("ring supports the default versions")
            .with_root_certificates(roots)
            .with_no_client_auth(),
        )
    })
    .clone()
}

async fn get_once(proxy: &SystemProxy, url: &str, limit: usize) -> Result<Fetched, ToolError> {
    let u = split_url(url)
        .ok_or_else(|| err(ToolErrorCode::DownloadFailed, format!("not a download address: {url}")))?;
    let tcp = crate::proxy::connect(proxy, u.host, u.port, CONNECT_TIMEOUT)
        .await
        .map_err(connect_error)?;
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: yahui-source\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        u.path, u.host
    );
    let failed = |e: std::io::Error| err(ToolErrorCode::DownloadFailed, format!("{}: {e}", u.host));
    let raw = if u.tls {
        let name = rustls::pki_types::ServerName::try_from(u.host.to_owned())
            .map_err(|_| err(ToolErrorCode::DownloadFailed, format!("not a host name: {}", u.host)))?;
        let mut s = tokio_rustls::TlsConnector::from(tls_config())
            .connect(name, tcp)
            .await
            .map_err(failed)?;
        s.write_all(request.as_bytes()).await.map_err(failed)?;
        read_limited(&mut s, limit).await?
    } else {
        let mut s = tcp;
        s.write_all(request.as_bytes()).await.map_err(failed)?;
        read_limited(&mut s, limit).await?
    };
    parse_response(&raw, url)
}

async fn read_limited<R: tokio::io::AsyncRead + Unpin>(r: &mut R, limit: usize) -> Result<Vec<u8>, ToolError> {
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match r.read(&mut buf).await {
            Ok(n) => n,
            // A TLS peer that closes without close_notify after a complete
            // answer: what was read is judged by its framing below.
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => 0,
            Err(e) => return Err(err(ToolErrorCode::DownloadFailed, e.to_string())),
        };
        if n == 0 {
            return Ok(out);
        }
        if out.len() + n > limit + 64 * 1024 {
            return Err(err(ToolErrorCode::DownloadFailed, "the download is larger than expected"));
        }
        out.extend_from_slice(&buf[..n]);
    }
}

/// A complete `Connection: close` answer: the status, the body by
/// `Content-Length`, chunks, or the rest.
fn parse_response(raw: &[u8], url: &str) -> Result<Fetched, ToolError> {
    let bad = |m: &str| err(ToolErrorCode::DownloadFailed, format!("{url}: {m}"));
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut resp = httparse::Response::new(&mut headers);
    let head_len = match resp.parse(raw) {
        Ok(httparse::Status::Complete(n)) => n,
        Ok(httparse::Status::Partial) => return Err(bad("the answer ended early")),
        Err(_) => return Err(bad("the answer is not HTTP")),
    };
    let code = resp.code.unwrap_or(0);
    let header = |name: &str| {
        resp.headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .map(|h| String::from_utf8_lossy(h.value).trim().to_owned())
    };
    if matches!(code, 301 | 302 | 303 | 307 | 308) {
        let to = header("location").ok_or_else(|| bad("a redirect without a location"))?;
        let to = if to.starts_with('/') {
            let base = split_url(url).ok_or_else(|| bad("not an address"))?;
            let scheme = if base.tls { "https" } else { "http" };
            let default = if base.tls { 443 } else { 80 };
            if base.port == default {
                format!("{scheme}://{}{to}", base.host)
            } else {
                format!("{scheme}://{}:{}{to}", base.host, base.port)
            }
        } else {
            to
        };
        return Ok(Fetched::Redirect(to));
    }
    if code == 404 {
        return Err(bad("not found in the registry"));
    }
    if code != 200 {
        return Err(bad(&format!("the registry answered HTTP {code}")));
    }
    let body = &raw[head_len..];
    let chunked = header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    if chunked {
        return dechunk(body).map(Fetched::Body).ok_or_else(|| bad("a chunked answer ended early"));
    }
    match header("content-length") {
        Some(n) => {
            let n: usize = n.parse().map_err(|_| bad("a bad Content-Length"))?;
            if body.len() < n {
                return Err(bad("the answer ended early"));
            }
            Ok(Fetched::Body(body[..n].to_vec()))
        }
        None => Ok(Fetched::Body(body.to_vec())),
    }
}

fn dechunk(mut b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = b.windows(2).position(|w| w == b"\r\n")?;
        let line = std::str::from_utf8(&b[..eol]).ok()?;
        let size = usize::from_str_radix(line.split(';').next()?.trim(), 16).ok()?;
        b = &b[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        if b.len() < size + 2 {
            return None;
        }
        out.extend_from_slice(&b[..size]);
        b = &b[size + 2..];
    }
}

// ---------------------------------------------------------------- registry

/// The npm registry as the source reaches it.
#[derive(Debug, Clone)]
pub struct Registry {
    /// `https://registry.npmjs.org`; a test points it at a local server.
    pub base: String,
    /// The proxy to use; `None`: the system's, read at each request.
    pub proxy: Option<SystemProxy>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry {
            base: REGISTRY.into(),
            proxy: None,
        }
    }
}

/// A package version's download: where, and its SHA-512.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dist {
    pub tarball: String,
    pub integrity: String,
}

impl Registry {
    fn proxy(&self) -> SystemProxy {
        self.proxy.clone().unwrap_or_else(crate::proxy::system_proxy)
    }

    async fn get_json(&self, proxy: &SystemProxy, path: &str) -> Result<Value, ToolError> {
        let body = get(proxy, &format!("{}{path}", self.base), META_LIMIT).await?;
        serde_json::from_slice(&body).map_err(|_| {
            err(ToolErrorCode::DownloadFailed, format!("the registry's answer for {path} is not JSON"))
        })
    }

    /// `dist-tags.latest` of [`MAIN_PACKAGE`].
    pub async fn latest(&self) -> Result<String, ToolError> {
        let proxy = self.proxy();
        let v = self
            .get_json(&proxy, &format!("/-/package/{MAIN_PACKAGE}/dist-tags"))
            .await?;
        match v.get("latest").and_then(Value::as_str) {
            Some(l) if is_version(l) => Ok(l.to_owned()),
            _ => Err(err(ToolErrorCode::DownloadFailed, "the registry names no latest version")),
        }
    }

    /// The metadata of one version of a package: its tarball and integrity.
    pub async fn dist(&self, proxy: &SystemProxy, package: &str, version: &str) -> Result<Dist, ToolError> {
        let path = format!("/{}/{version}", package.replacen('/', "%2f", 1));
        let v = self.get_json(proxy, &path).await?;
        let d = v.get("dist").ok_or_else(|| {
            err(ToolErrorCode::DownloadFailed, format!("{package} {version} has no download"))
        })?;
        let tarball = d.get("tarball").and_then(Value::as_str).unwrap_or_default();
        let integrity = d.get("integrity").and_then(Value::as_str).unwrap_or_default();
        if tarball.is_empty() || integrity.is_empty() {
            return Err(err(
                ToolErrorCode::DownloadFailed,
                format!("{package} {version} has no tarball or no integrity"),
            ));
        }
        // The tarball comes from the registry itself, over the same scheme.
        let (reg, tar) = (split_url(&self.base), split_url(tarball));
        let same = matches!((&reg, &tar), (Some(r), Some(t)) if r.tls == t.tls && r.host == t.host && r.port == t.port);
        if !same {
            return Err(err(
                ToolErrorCode::DownloadFailed,
                format!("{package} {version} is served from another host"),
            ));
        }
        Ok(Dist {
            tarball: tarball.to_owned(),
            integrity: integrity.to_owned(),
        })
    }

    /// Downloads, checks and installs `version` into `dir`. Answers what is
    /// installed after it.
    pub async fn install(&self, dir: &Path, package: &str, version: &str) -> Result<Installed, ToolError> {
        if !is_version(version) {
            return Err(err(ToolErrorCode::DownloadFailed, format!("not a version: {version}")));
        }
        let proxy = self.proxy();
        let dist = self.dist(&proxy, package, version).await?;
        let tgz = get(&proxy, &dist.tarball, TARBALL_LIMIT).await?;
        verify_integrity(&tgz, &dist.integrity)?;
        let dir = dir.to_owned();
        let version = version.to_owned();
        tokio::task::spawn_blocking(move || {
            let tar = gunzip(&tgz)?;
            let bin = tar_file(&tar, BIN_IN_TARBALL)?;
            let meta = Installed {
                version,
                integrity: dist.integrity,
            };
            write_install(&dir, &bin, &meta)?;
            Ok(meta)
        })
        .await
        .map_err(|e| err(ToolErrorCode::InstallFailed, e.to_string()))?
    }
}

/// Checks `data` against a subresource-integrity value: one of its
/// `sha512-<base64>` entries must match. Other algorithms are not accepted.
pub fn verify_integrity(data: &[u8], integrity: &str) -> Result<(), ToolError> {
    use base64::Engine as _;
    let wanted: Vec<Vec<u8>> = integrity
        .split_whitespace()
        .filter_map(|e| e.strip_prefix("sha512-"))
        .filter_map(|b| {
            let b = b.split('?').next().unwrap_or_default();
            base64::engine::general_purpose::STANDARD.decode(b).ok()
        })
        .collect();
    if wanted.is_empty() {
        return Err(err(
            ToolErrorCode::IntegrityMismatch,
            "the registry gives no SHA-512 for the download",
        ));
    }
    let got = sha2::Sha512::digest(data);
    if wanted.iter().any(|w| w.as_slice() == got.as_slice()) {
        Ok(())
    } else {
        Err(err(
            ToolErrorCode::IntegrityMismatch,
            "the download does not match the registry's SHA-512",
        ))
    }
}

/// Inflates a gzip member (the tarball). The trailer's length is checked.
pub fn gunzip(data: &[u8]) -> Result<Vec<u8>, ToolError> {
    let bad = |m: &str| err(ToolErrorCode::InstallFailed, format!("the package is not a gzip file: {m}"));
    if data.len() < 18 || data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
        return Err(bad("no gzip header"));
    }
    let flags = data[3];
    let mut i = 10;
    if flags & 0x04 != 0 {
        let n = u16::from_le_bytes([*data.get(i).ok_or_else(|| bad("short"))?, *data.get(i + 1).ok_or_else(|| bad("short"))?]) as usize;
        i += 2 + n;
    }
    for flag in [0x08, 0x10] {
        if flags & flag != 0 {
            let end = data.get(i..).and_then(|r| r.iter().position(|b| *b == 0)).ok_or_else(|| bad("short"))?;
            i += end + 1;
        }
    }
    if flags & 0x02 != 0 {
        i += 2;
    }
    if i + 8 > data.len() {
        return Err(bad("short"));
    }
    let out = miniz_oxide::inflate::decompress_to_vec_with_limit(&data[i..data.len() - 8], UNPACKED_LIMIT)
        .map_err(|_| bad("the compressed data is damaged or too large"))?;
    let isize = u32::from_le_bytes(data[data.len() - 4..].try_into().unwrap());
    if isize != out.len() as u32 {
        return Err(bad("the length does not match"));
    }
    Ok(out)
}

fn octal(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        // base-256
        let mut v: u64 = (field[0] & 0x7f) as u64;
        for b in &field[1..] {
            v = v.checked_mul(256)?.checked_add(*b as u64)?;
        }
        return Some(v);
    }
    let s = std::str::from_utf8(field).ok()?;
    let s = s.trim_matches(|c: char| c == '\0' || c == ' ');
    if s.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(s, 8).ok()
}

fn cstr(field: &[u8]) -> String {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// The content of the regular file `name` in a tar archive (ustar, with
/// pax `path` and GNU long names).
pub fn tar_file(tar: &[u8], name: &str) -> Result<Vec<u8>, ToolError> {
    let bad = |m: &str| err(ToolErrorCode::InstallFailed, format!("the package cannot be read: {m}"));
    let mut off = 0;
    let mut long_name: Option<String> = None;
    while off + 512 <= tar.len() {
        let h = &tar[off..off + 512];
        if h.iter().all(|b| *b == 0) {
            break;
        }
        let size = octal(&h[124..136]).ok_or_else(|| bad("a bad size"))? as usize;
        let data_start = off + 512;
        let data_end = data_start.checked_add(size).ok_or_else(|| bad("a bad size"))?;
        if data_end > tar.len() {
            return Err(bad("an entry runs past the end"));
        }
        let data = &tar[data_start..data_end];
        let typeflag = h[156];
        let mut entry_name = cstr(&h[0..100]);
        if &h[257..262] == b"ustar" {
            let prefix = cstr(&h[345..500]);
            if !prefix.is_empty() {
                entry_name = format!("{prefix}/{entry_name}");
            }
        }
        match typeflag {
            b'x' => {
                // pax: "<len> path=<name>\n" records.
                let text = String::from_utf8_lossy(data);
                for rec in text.split('\n') {
                    if let Some((_, kv)) = rec.split_once(' ') {
                        if let Some(p) = kv.strip_prefix("path=") {
                            long_name = Some(p.to_owned());
                        }
                    }
                }
            }
            b'L' => long_name = Some(cstr(data)),
            _ => {
                let n = long_name.take().unwrap_or(entry_name);
                if (typeflag == b'0' || typeflag == 0) && n.trim_start_matches("./") == name {
                    return Ok(data.to_vec());
                }
            }
        }
        off = data_start + size.div_ceil(512) * 512;
    }
    Err(bad(&format!("it holds no {name}")))
}

/// Writes `path` through a fixed partial name in the same directory and
/// renames it over the old file. Nothing is deleted.
fn replace_file(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut partial = path.file_name().unwrap_or_default().to_owned();
    partial.push(".partial");
    let partial = dir.join(partial);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&partial)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    // `mode` applies to a new file only; a partial file left earlier keeps
    // its own bits.
    std::fs::set_permissions(&partial, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    std::fs::rename(&partial, path)?;
    std::fs::File::open(dir)?.sync_all()
}

/// Installs the binary, then the record of its version.
pub fn write_install(dir: &Path, bin: &[u8], meta: &Installed) -> Result<(), ToolError> {
    let failed = |e: std::io::Error| err(ToolErrorCode::InstallFailed, format!("{}: {e}", dir.display()));
    crate::store::ensure_private_dir(dir)
        .map_err(|e| err(ToolErrorCode::InstallFailed, e.to_string()))?;
    replace_file(&dir.join(BIN_NAME), bin, 0o700).map_err(failed)?;
    let json = serde_json::to_vec(meta).expect("install record serializes");
    replace_file(&dir.join(META_NAME), &json, 0o600).map_err(failed)?;
    Ok(())
}

// ---------------------------------------------------------------- run

/// Runs `<bin> usage --json --no-spinner` with the proxy in its environment,
/// for at most [`RUN_TIMEOUT`]; answers its standard output.
pub async fn run(bin: &Path, env: &[(String, String)]) -> Result<Vec<u8>, ToolError> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(["usage", "--json", "--no-spinner"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd
        .spawn()
        .map_err(|e| err(ToolErrorCode::RunFailed, format!("tokscale did not start: {e}")))?;
    let out = match tokio::time::timeout(RUN_TIMEOUT, child.wait_with_output()).await {
        Err(_) => {
            return Err(err(
                ToolErrorCode::RunFailed,
                format!("tokscale ran longer than {} seconds", RUN_TIMEOUT.as_secs()),
            ))
        }
        Ok(Err(e)) => return Err(err(ToolErrorCode::RunFailed, e.to_string())),
        Ok(Ok(o)) => o,
    };
    let is_array = out.stdout.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[');
    if out.status.success() || is_array {
        return Ok(out.stdout);
    }
    let tail: String = String::from_utf8_lossy(&out.stderr)
        .trim()
        .chars()
        .rev()
        .take(300)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Err(err(
        ToolErrorCode::RunFailed,
        if tail.is_empty() {
            format!("tokscale ended with {}", out.status)
        } else {
            format!("tokscale ended with {}: {tail}", out.status)
        },
    ))
}

// ---------------------------------------------------------------- output

/// The agent kind a tokscale provider is read for.
pub fn agent_of(provider: &str) -> Option<&'static str> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "antigravity" => Some("agy"),
        "grok" => Some(GROK),
        _ => None,
    }
}

/// One provider object of the output: the agent, and its account or the
/// error tokscale reported.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderReading {
    pub agent: &'static str,
    pub account: Result<UsageAccount, String>,
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn window_name(label: &str) -> String {
    match label.trim().to_ascii_lowercase().as_str() {
        "session" | "5h" | "five_hour" => "five_hour".into(),
        "weekly" | "seven_day" => "seven_day".into(),
        _ => label.trim().to_owned(),
    }
}

const HOUR_S: u64 = 3_600;
const WEEK_S: u64 = 7 * 24 * HOUR_S;

/// A window's period in seconds, from its label as tokscale writes it for
/// the agent's provider (tokscale gives no length). `None` when the label
/// names none: a month, credits, a Codex additional limit (`"<name> 5h"`).
fn period_of(agent: &str, label: &str) -> Option<u64> {
    let l = label.trim().to_ascii_lowercase();
    match agent {
        // `Session`, `Weekly`, and a weekly window per model.
        "claude" => Some(if l == "session" { 5 * HOUR_S } else { WEEK_S }),
        // `5h`, `Weekly`, or the window's length: `<n>d`, `<n>h`, `<n>m`, `<n>s`.
        "codex" if l == "weekly" => Some(WEEK_S),
        "codex" => length(&l),
        // The quota bucket's `window`.
        "agy" => match l.as_str() {
            "5h" => Some(5 * HOUR_S),
            "weekly" => Some(WEEK_S),
            _ => None,
        },
        GROK if l == "weekly" => Some(WEEK_S),
        _ => None,
    }
}

/// `<n>d`, `<n>h`, `<n>m` or `<n>s` with n above 0, in seconds.
fn length(l: &str) -> Option<u64> {
    let unit = match l.as_bytes().last()? {
        b'd' => 24 * HOUR_S,
        b'h' => HOUR_S,
        b'm' => 60,
        b's' => 1,
        _ => return None,
    };
    // The last byte is an ASCII letter: the rest ends on a char boundary.
    let n = &l[..l.len() - 1];
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse::<u64>().ok().filter(|n| *n > 0)?.checked_mul(unit)
}

fn metric(agent: &str, m: &Value, observed_at: &str) -> Option<RateLimitWindow> {
    let label = text(m.get("label"))?;
    let num = |k: &str| m.get(k).and_then(Value::as_f64).filter(|f| f.is_finite());
    let used = num("used_percent").or_else(|| num("remaining_percent").map(|r| 100.0 - r))?;
    Some(RateLimitWindow {
        window: window_name(&label),
        used_percent: Some(used.clamp(0.0, 100.0)),
        resets_at: text(m.get("resets_at")),
        period_s: period_of(agent, &label),
        observed_at: Some(observed_at.to_owned()),
        ..Default::default()
    })
}

/// Whether the provider's account slot names a quota group of the agent's
/// one account rather than an account: tokscale writes one `Antigravity`
/// object per group (its name in `account.label`, a slug of it in
/// `account.id`) and never reads a second agy account.
fn account_slot_is_a_group(agent: &str) -> bool {
    agent == "agy"
}

fn error_message(e: &Value) -> Option<String> {
    let m = match e {
        Value::Null | Value::Bool(false) => return None,
        Value::String(s) => s.trim().to_owned(),
        Value::Object(o) => text(o.get("message")).unwrap_or_else(|| e.to_string()),
        other => other.to_string(),
    };
    let m = if m.is_empty() { "tokscale reported an error".to_owned() } else { m };
    Some(m.chars().take(MESSAGE_CHARS).collect())
}

/// Reads `tokscale usage --json`: a JSON array of provider objects. An
/// object of a provider Yahui has no agent for, or without a `provider`,
/// is skipped; unknown keys are ignored. Output that is not a JSON array is
/// `output_unreadable`. `observed_at` stamps every window.
///
/// Each object is one account, except agy's: those are the quota groups of
/// its one account ([`account_slot_is_a_group`]), read as one account at the
/// first one's place, each window carrying its group (`group` the slot's
/// `id`, else its `label`; `group_name` its `label`), in output order.
pub fn parse_usage(out: &[u8], observed_at: &str) -> Result<Vec<ProviderReading>, ToolError> {
    let v: Value = serde_json::from_slice(out).map_err(|_| {
        err(ToolErrorCode::OutputUnreadable, "tokscale's output is not JSON")
    })?;
    let Value::Array(items) = v else {
        return Err(err(ToolErrorCode::OutputUnreadable, "tokscale's output is not a list"));
    };
    let mut readings: Vec<ProviderReading> = Vec::new();
    for item in &items {
        let Some(agent) = item.get("provider").and_then(Value::as_str).and_then(agent_of) else {
            continue;
        };
        if let Some(e) = item.get("error").and_then(error_message) {
            readings.push(ProviderReading { agent, account: Err(e) });
            continue;
        }
        let account = item.get("account");
        let email = text(item.get("email")).or_else(|| account.and_then(|a| text(a.get("email"))));
        let plan = text(item.get("plan"));
        let mut windows: Vec<RateLimitWindow> = item
            .get("metrics")
            .and_then(Value::as_array)
            .map(|ms| ms.iter().filter_map(|m| metric(agent, m, observed_at)).collect())
            .unwrap_or_default();
        if account_slot_is_a_group(agent) {
            let group_name = account.and_then(|a| text(a.get("label")));
            let group = account.and_then(|a| text(a.get("id"))).or_else(|| group_name.clone());
            for w in &mut windows {
                w.group = group.clone();
                w.group_name = group_name.clone();
            }
            let first = readings.iter_mut().find_map(|r| match &mut r.account {
                Ok(a) if r.agent == agent => Some(a),
                _ => None,
            });
            if let Some(a) = first {
                a.label = a.label.take().or(email);
                a.plan = a.plan.take().or(plan);
                a.windows.extend(windows);
            } else {
                readings.push(ProviderReading {
                    agent,
                    account: Ok(UsageAccount { label: email, plan, windows }),
                });
            }
            continue;
        }
        let label = email
            .or_else(|| account.and_then(|a| text(a.get("label"))))
            .or_else(|| account.and_then(|a| text(a.get("name"))))
            .or_else(|| account.and_then(|a| text(Some(a))));
        readings.push(ProviderReading {
            agent,
            account: Ok(UsageAccount { label, plan, windows }),
        });
    }
    Ok(readings)
}

/// The real tokscale of one machine: the registry and the tools directory.
#[derive(Debug, Clone)]
pub struct Tokscale {
    pub dir: PathBuf,
    pub registry: Registry,
}

impl Tokscale {
    pub fn new(dir: PathBuf) -> Tokscale {
        Tokscale {
            dir,
            registry: Registry::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn fixture(name: &str) -> Vec<u8> {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tokscale").join(name);
        std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    const AT: &str = "2026-12-09T08:10:00.000Z";

    #[test]
    fn platform_packages() {
        assert_eq!(platform_package("macos", "aarch64").unwrap(), "@tokscale/cli-darwin-arm64");
        assert_eq!(platform_package("macos", "x86_64").unwrap(), "@tokscale/cli-darwin-x64");
        assert_eq!(platform_package("linux", "aarch64").unwrap(), "@tokscale/cli-linux-arm64-musl");
        assert_eq!(platform_package("linux", "x86_64").unwrap(), "@tokscale/cli-linux-x64-musl");
        assert!(platform_package("windows", "x86_64").is_none());
        assert!(platform_package("freebsd", "x86_64").is_none());
    }

    #[test]
    fn every_provider_maps_to_its_agent_and_the_rest_is_skipped() {
        let r = parse_usage(&fixture("usage-all.json"), AT).unwrap();
        let agents: Vec<&str> = r.iter().map(|p| p.agent).collect();
        assert_eq!(agents, ["claude", "codex", "agy", "grok"], "Amp and unknown providers skipped; agy's objects are one");
        let claude = r[0].account.as_ref().unwrap();
        assert_eq!(claude.label.as_deref(), Some("user@example.com"));
        assert_eq!(claude.plan.as_deref(), Some("Max 5x"));
        let w: Vec<(&str, Option<f64>)> = claude.windows.iter().map(|w| (w.window.as_str(), w.used_percent)).collect();
        assert_eq!(w, [("five_hour", Some(12.0)), ("seven_day", Some(41.5)), ("Opus", Some(3.0))]);
        assert_eq!(claude.windows[0].resets_at.as_deref(), Some("2026-12-09T10:00:00Z"));
        assert_eq!(claude.windows[0].observed_at.as_deref(), Some(AT));
        // One pool: no group.
        assert!(claude.windows.iter().all(|w| w.group.is_none() && w.group_name.is_none()));
        // Codex: a null plan, extra keys ignored, used from remaining.
        let codex = r[1].account.as_ref().unwrap();
        assert!(codex.plan.is_none());
        assert_eq!(codex.windows[0].window, "seven_day");
        assert_eq!(codex.windows[0].used_percent, Some(25.0));
        // A metric without a number is dropped; values are clamped.
        let grok = r[3].account.as_ref().unwrap();
        assert_eq!(grok.windows.iter().map(|w| w.window.as_str()).collect::<Vec<_>>(), ["seven_day", "Monthly"]);
        assert_eq!(grok.windows[0].used_percent, Some(100.0));
    }

    /// tokscale writes one `Antigravity` object per quota group, the group
    /// in the account slot: they are the groups of agy's one account, its
    /// windows in output order.
    #[test]
    fn agys_quota_groups_are_one_account() {
        let r = parse_usage(&fixture("usage-all.json"), AT).unwrap();
        let agy: Vec<&UsageAccount> = r.iter().filter(|p| p.agent == "agy").map(|p| p.account.as_ref().unwrap()).collect();
        assert_eq!(agy.len(), 1);
        let a = agy[0];
        assert!(a.label.is_none(), "the group's name is not the account's");
        assert!(a.plan.is_none());
        let w: Vec<(&str, Option<&str>, Option<&str>, Option<u64>, Option<f64>)> = a
            .windows
            .iter()
            .map(|w| (w.window.as_str(), w.group.as_deref(), w.group_name.as_deref(), w.period_s, w.used_percent))
            .collect();
        assert_eq!(
            w,
            [
                ("seven_day", Some("gemini-models"), Some("Gemini Models"), Some(604_800), Some(58.5)),
                ("five_hour", Some("gemini-models"), Some("Gemini Models"), Some(18_000), Some(0.0)),
                ("seven_day", Some("claude-and-gpt-models"), Some("Claude and GPT models"), Some(604_800), Some(10.1)),
                ("five_hour", Some("claude-and-gpt-models"), Some("Claude and GPT models"), Some(18_000), Some(32.0)),
            ]
        );
        // The unused 5-hour window has no reset time (agy sends none).
        let resets: Vec<Option<&str>> = a.windows.iter().map(|w| w.resets_at.as_deref()).collect();
        assert_eq!(resets, [Some("2026-12-12T03:58:44Z"), None, Some("2026-12-14T00:00:00Z"), Some("2026-12-09T10:20:00Z")]);
        assert!(a.windows.iter().all(|w| w.observed_at.as_deref() == Some(AT)));
    }

    /// The group key is the account slot's `id`, else its `label`; an e-mail
    /// or plan of any object is the account's; an object with `error` stays
    /// that error.
    #[test]
    fn agys_group_key_label_plan_and_error() {
        let out = br#"[
            {"provider": "Antigravity", "account": {"label": "Group A"}, "plan": null, "email": null,
             "metrics": [{"label": "weekly", "used_percent": 1.0}]},
            {"provider": "Claude", "email": "user@example.com", "metrics": []},
            {"provider": "Antigravity", "account": {"id": "group-b", "label": "Group B"}, "plan": "Pro", "email": "user@example.com",
             "metrics": [{"label": "5h", "used_percent": 2.0}]},
            {"provider": "Antigravity", "error": "quota request failed"},
            {"provider": "Antigravity", "metrics": [{"label": "Credits", "used_percent": 3.0}]}
        ]"#;
        let r = parse_usage(out, AT).unwrap();
        assert_eq!(r.iter().map(|p| p.agent).collect::<Vec<_>>(), ["agy", "claude", "agy"]);
        let a = r[0].account.as_ref().unwrap();
        assert_eq!(a.label.as_deref(), Some("user@example.com"));
        assert_eq!(a.plan.as_deref(), Some("Pro"));
        let w: Vec<(Option<&str>, Option<&str>, Option<u64>)> =
            a.windows.iter().map(|w| (w.group.as_deref(), w.group_name.as_deref(), w.period_s)).collect();
        assert_eq!(
            w,
            [(Some("Group A"), Some("Group A"), Some(604_800)), (Some("group-b"), Some("Group B"), Some(18_000)), (None, None, None)]
        );
        assert_eq!(r[2].account, Err("quota request failed".into()));
    }

    /// tokscale gives no window's length: `period_s` comes from the label as
    /// each provider writes it; a label that says none gets none.
    #[test]
    fn periods_come_from_each_providers_labels() {
        let r = parse_usage(&fixture("usage-all.json"), AT).unwrap();
        let periods = |i: usize| -> Vec<(String, Option<u64>)> {
            r[i].account.as_ref().unwrap().windows.iter().map(|w| (w.window.clone(), w.period_s)).collect()
        };
        let p = |w: &str, s: Option<u64>| (w.to_owned(), s);
        assert_eq!(periods(0), [p("five_hour", Some(18_000)), p("seven_day", Some(604_800)), p("Opus", Some(604_800))]);
        assert_eq!(periods(1), [p("seven_day", Some(604_800)), p("3d", Some(259_200)), p("Spark 5h", None)]);
        assert_eq!(periods(3), [p("seven_day", Some(604_800)), p("Monthly", None)]);
        for (agent, label, want) in [
            ("codex", "5h", Some(18_000)),
            ("codex", "90m", Some(5_400)),
            ("codex", "45s", Some(45)),
            ("codex", "2h", Some(7_200)),
            ("codex", "0d", None),
            ("codex", "d", None),
            ("codex", "Spark week", None),
            ("codex", "99999999999999999999d", None),
            ("codex", "18446744073709551615d", None),
            ("claude", "Session", Some(18_000)),
            ("claude", "Sonnet", Some(604_800)),
            ("agy", "Weekly Limit Remaining", None),
            ("grok", "Credits", None),
        ] {
            assert_eq!(period_of(agent, label), want, "{agent} {label}");
        }
    }

    #[test]
    fn a_provider_error_is_its_message() {
        let r = parse_usage(&fixture("usage-errors.json"), AT).unwrap();
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].agent, "claude");
        assert_eq!(r[0].account, Err("usage endpoint answered 503".into()));
        assert_eq!(r[1].agent, "codex");
        assert_eq!(r[1].account, Err("token expired".into()), "an error object's message");
        // An error of `null` is no error.
        assert!(r[2].account.is_ok());
    }

    #[test]
    fn output_that_is_not_a_list_is_unreadable() {
        for out in [&b"not json"[..], b"{\"provider\":\"Claude\"}", b"", b"\"[]\""] {
            let e = parse_usage(out, AT).unwrap_err();
            assert_eq!(e.code, ToolErrorCode::OutputUnreadable, "{:?}", String::from_utf8_lossy(out));
        }
        assert!(parse_usage(b" [ ] \n", AT).unwrap().is_empty());
        // Items that are not objects are skipped.
        assert!(parse_usage(b"[1, \"x\", null, {\"metrics\": []}]", AT).unwrap().is_empty());
    }

    // ------------------------------------------------ a hand-made package

    fn tar_entry(name: &str, data: &[u8], typeflag: u8) -> Vec<u8> {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(b"0000755");
        h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        h[156] = typeflag;
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        // Checksum: the sum of the header with the field as spaces.
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|b| *b as u32).sum();
        h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        let mut out = h.to_vec();
        out.extend_from_slice(data);
        out.resize(out.len() + (512 - data.len() % 512) % 512, 0);
        out
    }

    fn package(bin: &[u8]) -> Vec<u8> {
        let mut tar = tar_entry("package/package.json", b"{\"name\":\"x\"}", b'0');
        tar.extend(tar_entry("package/bin/libExtra.dylib", b"extra", b'0'));
        tar.extend(tar_entry("package/bin/tokscale", bin, b'0'));
        tar.extend([0u8; 1024]);
        tar
    }

    /// gzip with one stored deflate block per 65535 bytes.
    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 8, 0x08, 0, 0, 0, 0, 0, 3];
        out.extend_from_slice(b"package.tar\0");
        let chunks: Vec<&[u8]> = data.chunks(65535).collect();
        for (i, c) in chunks.iter().enumerate() {
            out.push(u8::from(i + 1 == chunks.len()));
            out.extend_from_slice(&(c.len() as u16).to_le_bytes());
            out.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
            out.extend_from_slice(c);
        }
        out.extend_from_slice(&[0, 0, 0, 0]); // CRC (not checked: the SHA-512 is)
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out
    }

    fn sri(data: &[u8]) -> String {
        use base64::Engine as _;
        format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(data)))
    }

    #[test]
    fn integrity_is_sha512_only() {
        let data = b"package bytes";
        verify_integrity(data, &sri(data)).unwrap();
        verify_integrity(data, &format!("sha1-AAAA {}", sri(data))).unwrap();
        for bad in [sri(b"other bytes"), "sha1-q83vEjRWeJo=".into(), String::new(), "sha512-!!!".into()] {
            assert_eq!(verify_integrity(data, &bad).unwrap_err().code, ToolErrorCode::IntegrityMismatch, "{bad}");
        }
    }

    #[test]
    fn the_binary_is_taken_out_of_the_tarball() {
        let bin: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let tgz = gzip(&package(&bin));
        let tar = gunzip(&tgz).unwrap();
        assert_eq!(tar_file(&tar, "package/bin/tokscale").unwrap(), bin);
        assert_eq!(tar_file(&tar, BIN_IN_TARBALL).unwrap(), bin);
        assert_eq!(tar_file(&tar, "package/bin/nothing").unwrap_err().code, ToolErrorCode::InstallFailed);
        // A damaged or cut tarball.
        assert_eq!(gunzip(b"not gzip at all, really").unwrap_err().code, ToolErrorCode::InstallFailed);
        assert!(gunzip(&tgz[..tgz.len() - 3]).is_err());
        let mut long = package(&bin);
        long.truncate(1500);
        assert!(tar_file(&long, BIN_IN_TARBALL).is_err());
        // A pax path names the next entry.
        let mut pax = tar_entry("PaxHeader", b"30 path=package/bin/tokscale\n", b'x');
        pax.extend(tar_entry("pkg/short", b"bin!", b'0'));
        pax.extend([0u8; 1024]);
        assert_eq!(tar_file(&pax, BIN_IN_TARBALL).unwrap(), b"bin!");
    }

    #[test]
    fn install_writes_the_binary_and_its_record_and_replaces_an_older_one() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("tools");
        assert!(read_installed(&dir).is_none());
        let old = Installed { version: "4.24.0".into(), integrity: sri(b"old") };
        write_install(&dir, b"old binary", &old).unwrap();
        assert_eq!(read_installed(&dir), Some(old));
        let new = Installed { version: "4.25.0".into(), integrity: sri(b"new") };
        write_install(&dir, b"new binary", &new).unwrap();
        assert_eq!(read_installed(&dir), Some(new));
        assert_eq!(std::fs::read(dir.join(BIN_NAME)).unwrap(), b"new binary");
        let mode = |p: &str| std::fs::metadata(dir.join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(BIN_NAME), 0o700);
        assert_eq!(mode(META_NAME), 0o600);
        assert_eq!(mode(""), 0o700, "the tools directory is private");
        let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, [BIN_NAME, META_NAME], "no partial files left");
        // A record without its binary is not an install.
        let other = tmp.path().join("other");
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join(META_NAME), serde_json::to_vec(&Installed { version: "4.25.0".into(), integrity: String::new() }).unwrap()).unwrap();
        assert!(read_installed(&other).is_none());
    }

    #[test]
    fn responses_by_length_by_chunks_and_redirects() {
        let ok = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello extra";
        assert!(matches!(parse_response(ok, "http://r/x").unwrap(), Fetched::Body(b) if b == b"hello"));
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6;x=y\r\n world\r\n0\r\n\r\n";
        assert!(matches!(parse_response(chunked, "http://r/x").unwrap(), Fetched::Body(b) if b == b"hello world"));
        let cut = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel";
        assert!(parse_response(cut, "http://r/x").is_err());
        let moved = b"HTTP/1.1 302 Found\r\nLocation: /y\r\n\r\n";
        assert!(matches!(parse_response(moved, "https://r.example.com/x").unwrap(), Fetched::Redirect(u) if u == "https://r.example.com/y"));
        let e = parse_response(b"HTTP/1.1 404 Not Found\r\n\r\n", "http://r/x").unwrap_err();
        assert_eq!(e.code, ToolErrorCode::DownloadFailed);
        assert!(parse_response(b"HTTP/1.1 503 Busy\r\n\r\n", "http://r/x").unwrap_err().message.contains("503"));
    }

    /// A registry on 127.0.0.1 (plain HTTP): the metadata of one version
    /// and its tarball. Answers each connection once, counts the requests.
    async fn fake_registry(
        tgz: Vec<u8>,
        integrity: String,
    ) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (b, s) = (base.clone(), seen.clone());
        tokio::spawn(async move {
            loop {
                let Ok((mut c, _)) = l.accept().await else { return };
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    let mut x = [0u8; 1];
                    if c.read_exact(&mut x).await.is_err() {
                        break;
                    }
                    head.push(x[0]);
                }
                let line = String::from_utf8_lossy(&head).lines().next().unwrap_or_default().to_owned();
                let path = line.split_whitespace().nth(1).unwrap_or_default().to_owned();
                s.lock().unwrap().push(path.clone());
                let (status, body) = match path.as_str() {
                    "/@tokscale%2fcli-darwin-arm64/4.25.0" => ("200 OK", serde_json::to_vec(&serde_json::json!({
                        "name": "@tokscale/cli-darwin-arm64", "version": "4.25.0",
                        "dist": {"tarball": format!("{b}/@tokscale/cli-darwin-arm64/-/cli-darwin-arm64-4.25.0.tgz"), "integrity": integrity}
                    })).unwrap()),
                    "/-/package/@tokscale/cli/dist-tags" => ("200 OK", br#"{"latest":"4.26.1","next":"5.0.0-beta.1"}"#.to_vec()),
                    "/@tokscale/cli-darwin-arm64/-/cli-darwin-arm64-4.25.0.tgz" => ("200 OK", tgz.clone()),
                    _ => ("404 Not Found", b"{}".to_vec()),
                };
                let mut resp = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
                resp.extend(body);
                let _ = c.write_all(&resp).await;
            }
        });
        (base, seen)
    }

    #[tokio::test]
    async fn install_from_a_registry_checks_the_download_before_writing() {
        let bin = b"#!/bin/sh\necho tokscale\n".to_vec();
        let tgz = gzip(&package(&bin));
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("tools");
        let pkg = "@tokscale/cli-darwin-arm64";

        // The registry's SHA-512 does not match: nothing is written.
        let (base, _) = fake_registry(tgz.clone(), sri(b"something else")).await;
        let reg = Registry { base, proxy: Some(SystemProxy::Direct) };
        let e = reg.install(&dir, pkg, "4.25.0").await.unwrap_err();
        assert_eq!(e.code, ToolErrorCode::IntegrityMismatch);
        assert!(!dir.exists(), "nothing written");

        // It matches: installed.
        let (base, seen) = fake_registry(tgz.clone(), sri(&tgz)).await;
        let reg = Registry { base, proxy: Some(SystemProxy::Direct) };
        let got = reg.install(&dir, pkg, "4.25.0").await.unwrap();
        assert_eq!(got.version, "4.25.0");
        assert_eq!(read_installed(&dir), Some(got));
        assert_eq!(std::fs::read(dir.join(BIN_NAME)).unwrap(), bin);
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            ["/@tokscale%2fcli-darwin-arm64/4.25.0", "/@tokscale/cli-darwin-arm64/-/cli-darwin-arm64-4.25.0.tgz"]
        );
        assert_eq!(reg.latest().await.unwrap(), "4.26.1");

        // A version the registry does not have.
        let e = reg.install(&dir, pkg, "9.9.9").await.unwrap_err();
        assert_eq!(e.code, ToolErrorCode::DownloadFailed);
        assert_eq!(read_installed(&dir).unwrap().version, "4.25.0", "the installed one stays");
    }

    #[tokio::test]
    async fn a_failing_proxy_is_proxy_failed_and_the_registry_is_never_reached() {
        let tgz = gzip(&package(b"bin"));
        let (base, seen) = fake_registry(tgz.clone(), sri(&tgz)).await;
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead = closed.local_addr().unwrap().port();
        drop(closed);
        let proxy = SystemProxy::Set {
            https: Some(crate::proxy::ProxyEndpoint { kind: crate::proxy::ProxyKind::Http, host: "127.0.0.1".into(), port: dead, auth: None }),
            http: None,
            socks: None,
            exceptions: vec![],
            exclude_simple: false,
        };
        let reg = Registry { base, proxy: Some(proxy) };
        assert_eq!(reg.latest().await.unwrap_err().code, ToolErrorCode::ProxyFailed);
        let tmp = tempfile::tempdir().unwrap();
        let e = reg.install(&tmp.path().join("tools"), "@tokscale/cli-darwin-arm64", "4.25.0").await.unwrap_err();
        assert_eq!(e.code, ToolErrorCode::ProxyFailed);
        assert!(seen.lock().unwrap().is_empty(), "no direct request");
        let reg = Registry { base: reg.base, proxy: Some(SystemProxy::Unusable("a script".into())) };
        assert_eq!(reg.latest().await.unwrap_err().code, ToolErrorCode::ProxyFailed);
    }

    #[tokio::test]
    async fn a_tarball_from_another_host_is_refused() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        tokio::spawn(async move {
            let (mut c, _) = l.accept().await.unwrap();
            let mut b = [0u8; 1024];
            let _ = c.read(&mut b).await;
            let body = br#"{"dist":{"tarball":"http://downloads.example.com/x.tgz","integrity":"sha512-AAAA"}}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            c.write_all(resp.as_bytes()).await.unwrap();
            c.write_all(body).await.unwrap();
        });
        let reg = Registry { base, proxy: Some(SystemProxy::Direct) };
        let e = reg.dist(&SystemProxy::Direct, "@tokscale/cli-darwin-arm64", "4.25.0").await.unwrap_err();
        assert!(e.message.contains("another host"), "{e:?}");
    }
}
