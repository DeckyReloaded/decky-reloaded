//! Requests to the internet (docs/design/installer.md, "HTTPS client"), made as aiohttp makes them in Decky. The
//! routes that use them are in `requests.rs`.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{Empty, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use socket2::{SockRef, TcpKeepalive};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

use crate::plugins::lock;

const CONNECT: Duration = Duration::from_secs(30);
pub const MAX_REDIRECTS: usize = 10;

// ---- addresses ----

/// An address, normalized like aiohttp's `yarl` does it.
#[derive(Clone, Debug, PartialEq)]
pub struct Url {
    pub(crate) tls: bool,
    pub host: String,
    port: u16,
    /// Path and query.
    target: String,
    /// User and password from the address, as the header that carries them.
    login: Option<String>,
}

impl Url {
    /// `None`: not http(s), or no host.
    /// shortcut: a host that is not ASCII counts as none; needs IDNA tables, worth them once a plugin asks such a one
    pub fn parse(text: &str) -> Option<Self> {
        let (scheme, rest) = text.trim().split_once("://")?;
        let tls = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => return None,
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, target) = rest.split_at(end);
        let (login, authority) = match authority.rsplit_once('@') {
            Some((login, authority)) => (Some(login), authority),
            None => (None, authority),
        };
        let (host, port) = match authority.strip_prefix('[') {
            Some(rest) => {
                let (host, port) = rest.split_once(']')?;
                host.parse::<std::net::Ipv6Addr>().ok()?;
                match port {
                    "" => (host, ""),
                    port => (host, port.strip_prefix(':')?),
                }
            }
            None => {
                let (host, port) = authority.split_once(':').unwrap_or((authority, ""));
                let valid = |c: char| c.is_ascii_alphanumeric() || "-._".contains(c);
                if host.is_empty() || !host.chars().all(valid) {
                    return None;
                }
                (host, port)
            }
        };
        Some(Self {
            tls,
            host: host.to_ascii_lowercase(),
            port: match port {
                "" if tls => 443,
                "" => 80,
                port => port.parse().ok()?,
            },
            target: normalize(target),
            login: login.map(basic),
        })
    }

    /// Where a `Location` header leads.
    fn join(&self, location: &str) -> Option<Self> {
        // a relative one can have a whole address in its path or query
        let scheme = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
        };
        if location.split_once("://").is_some_and(|(s, _)| scheme(s)) {
            return Self::parse(location);
        }
        if let Some(rest) = location.strip_prefix("//") {
            let scheme = if self.tls { "https" } else { "http" };
            return Self::parse(&format!("{scheme}://{rest}"));
        }
        let path = self.target.split('?').next().unwrap_or("/");
        let target = match location.chars().next() {
            None | Some('#') => self.target.clone(),
            Some('/') => location.to_owned(),
            Some('?') => format!("{path}{location}"),
            Some(_) => format!("{}/{location}", path.rsplit_once('/').map_or("", |p| p.0)),
        };
        Some(Self {
            target: normalize(&target),
            ..self.clone()
        })
    }

    fn host_header(&self) -> String {
        let host = match self.host.contains(':') {
            true => format!("[{}]", self.host),
            false => self.host.clone(),
        };
        match (self.tls, self.port) {
            (true, 443) | (false, 80) => host,
            (_, port) => format!("{host}:{port}"),
        }
    }
}

/// The header for `user:password`, each percent-encoded.
fn basic(login: &str) -> String {
    let (user, password) = login.split_once(':').unwrap_or((login, ""));
    let mut plain = unquote(user);
    plain.push(b':');
    plain.extend(unquote(password));
    format!("Basic {}", data_encoding::BASE64.encode(&plain))
}

/// `%41` is `A`; a `%` without two hex digits stays.
pub(crate) fn unquote(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        let escaped = hex(bytes, i + 1).filter(|_| bytes[i] == b'%');
        out.push(escaped.unwrap_or(bytes[i]));
        i += if escaped.is_some() { 3 } else { 1 };
    }
    out
}

fn normalize(target: &str) -> String {
    let target = target.split('#').next().unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = quote(path, false);
    let mut parts: Vec<&str> = vec![];
    let mut segments = path.split('/').skip(1).peekable();
    while let Some(part) = segments.next() {
        if part != "." && part != ".." {
            parts.push(part);
            continue;
        }
        if part == ".." {
            parts.pop();
        }
        if segments.peek().is_none() {
            parts.push("");
        }
    }
    let path = format!("/{}", parts.join("/"));
    if query.is_empty() {
        return path;
    }
    format!("{path}?{}", quote(query, true))
}

/// Percent-encodes what is not allowed; what is already encoded stays so, unless it did not need it.
fn quote(text: &str, query: bool) -> String {
    let bytes = text.as_bytes();
    let (safe, protected): (&[u8], &[u8]) = if query {
        (b"-._~!$'()*,?/:@", b"=+&;")
    } else {
        (b"-._~!$'()*,@:=&;", b"/+")
    };
    let is_safe = |b: u8| b.is_ascii_alphanumeric() || safe.contains(&b);
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%'
            && let Some(decoded) = hex(bytes, i + 1)
        {
            if is_safe(decoded) {
                out.push(decoded as char);
            } else {
                out.push_str(&format!("%{decoded:02X}"));
            }
            i += 3;
            continue;
        }
        if is_safe(b) || protected.contains(&b) {
            out.push(b as char);
        } else if b == b' ' && query {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        i += 1;
    }
    out
}

/// The byte written as two hex digits at `at`.
fn hex(bytes: &[u8], at: usize) -> Option<u8> {
    let digit = |i| char::from(*bytes.get(i)?).to_digit(16);
    u8::try_from(digit(at)? * 16 + digit(at + 1)?).ok()
}

// ---- the client ----

/// Why a request failed, named like aiohttp's exceptions.
#[derive(Debug)]
pub struct Failure {
    pub name: &'static str,
    pub message: String,
}

impl Failure {
    pub fn new(name: &'static str, message: impl ToString) -> Self {
        Self {
            name,
            message: message.to_string(),
        }
    }
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    /// The first value of each header, named as the server wrote it (hyper makes names lower case).
    pub named: Vec<(String, String)>,
    pub body: Incoming,
}

#[derive(Clone)]
pub struct Client {
    tls: TlsConnector,
}

impl Client {
    /// Only on a CPU the crypto library supports (`cpu_supported`).
    pub(crate) fn new() -> Self {
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let provider = Arc::new(rustls_graviola::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("the provider has TLS 1.2 and 1.3")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Self {
            tls: TlsConnector::from(Arc::new(config)),
        }
    }

    /// Follows redirects like aiohttp; with `None` the redirect is the reply. Every request has its own connection.
    pub async fn send(
        &self,
        mut method: Method,
        mut url: Url,
        mut headers: HeaderMap,
        mut body: Bytes,
        max_redirects: Option<usize>,
    ) -> Result<Reply, Failure> {
        // shortcut: cookies set on the way go back only to the same host, not to other hosts of the domain; a full
        // cookie jar once a plugin's login needs it
        let mut cookies: Vec<(String, String)> = vec![];
        let own = headers.remove(header::COOKIE);
        let mut own = own.as_ref().and_then(|c| c.to_str().ok());
        for _ in 0..=max_redirects.unwrap_or(0) {
            if let Some(login) = &url.login
                && !headers.contains_key(header::AUTHORIZATION)
                && let Ok(login) = HeaderValue::from_str(login)
            {
                headers.insert(header::AUTHORIZATION, login);
            }
            let mut now = headers.clone();
            let same_host = cookies.iter().filter(|(host, _)| *host == url.host);
            let sent: Vec<&str> = own
                .into_iter()
                .chain(same_host.map(|(_, cookie)| cookie.as_str()))
                .collect();
            if !sent.is_empty()
                && let Ok(cookie) = HeaderValue::from_str(&sent.join("; "))
            {
                now.insert(header::COOKIE, cookie);
            }
            let reply = self
                .send_once(method.clone(), &url, now, body.clone())
                .await?;
            let status = reply.status.as_u16();
            let Some(location) = reply.headers.get(header::LOCATION).filter(|_| {
                max_redirects.is_some() && matches!(status, 301 | 302 | 303 | 307 | 308)
            }) else {
                return Ok(reply);
            };
            let is_address = url.host.parse::<std::net::IpAddr>().is_ok();
            for cookie in reply.headers.get_all(header::SET_COOKIE) {
                if is_address {
                    break; // aiohttp keeps cookies only for names
                }
                let cookie = String::from_utf8_lossy(cookie.as_bytes());
                let pair = cookie.split(';').next().unwrap_or_default().trim();
                let name = pair.split('=').next();
                cookies.retain(|(host, c)| *host != url.host || c.split('=').next() != name);
                cookies.push((url.host.clone(), pair.to_owned()));
            }
            let location = String::from_utf8_lossy(location.as_bytes());
            let next = url
                .join(&location)
                .ok_or_else(|| Failure::new("InvalidUrlRedirectClientError", &location))?;
            if (status == 303 && method != Method::HEAD)
                || (matches!(status, 301 | 302) && method == Method::POST)
            {
                method = Method::GET;
                body = Bytes::new();
            }
            if (next.tls, &next.host, next.port) != (url.tls, &url.host, url.port) {
                headers.remove(header::AUTHORIZATION);
                own = None;
            }
            url = next;
        }
        Err(Failure::new("TooManyRedirects", "Too many redirects"))
    }

    async fn send_once(
        &self,
        method: Method,
        url: &Url,
        mut headers: HeaderMap,
        body: Bytes,
    ) -> Result<Reply, Failure> {
        let cannot = |e: &dyn std::fmt::Display| {
            let message = format!("Cannot connect to host {}:{} [{e}]", url.host, url.port);
            Failure::new("ClientConnectorError", message)
        };
        let connecting = async {
            let tcp = connect(&url.host, url.port).await?;
            let _ = tcp.set_nodelay(true);
            if !url.tls {
                return Ok(Box::new(tcp) as Box<dyn Stream>);
            }
            let name = url.host.clone().try_into().map_err(io::Error::other)?;
            Ok(Box::new(self.tls.connect(name, tcp).await?) as Box<dyn Stream>)
        };
        let stream = tokio::time::timeout(CONNECT, connecting)
            .await
            .map_err(|_| Failure::new("ConnectionTimeoutError", "Connection timeout"))?
            .map_err(|e: io::Error| cannot(&e))?;
        let head = Arc::new(Mutex::new(Vec::new()));
        let stream = TokioIo::new(HeadRecorder {
            stream,
            head: head.clone(),
        });
        let (mut sender, connection) = hyper::client::conn::http1::Builder::new()
            .title_case_headers(true)
            .handshake(stream)
            .await
            .map_err(|e| cannot(&e))?;
        tokio::spawn(connection); // ends when the reply's body is read or dropped

        let host = HeaderValue::from_str(&url.host_header()).map_err(|e| cannot(&e))?;
        headers.insert(header::HOST, host);
        let mut request = Request::new(Full::new(body));
        *request.method_mut() = method;
        *request.uri_mut() = url.target.parse().map_err(|e| cannot(&e))?;
        *request.headers_mut() = headers;
        let reply = sender
            .send_request(request)
            .await
            .map_err(|e| Failure::new("ServerDisconnectedError", e))?;
        let (parts, body) = reply.into_parts();
        let named = named_headers(&lock(&head), &parts.headers);
        Ok(Reply {
            status: parts.status,
            headers: parts.headers,
            named,
            body,
        })
    }
}

/// What `graviola` needs; it stops the program on any other CPU.
pub fn cpu_supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use std::is_x86_feature_detected as has;
        has!("aes")
            && has!("ssse3")
            && has!("avx")
            && has!("avx2")
            && has!("adx")
            && has!("bmi1")
            && has!("bmi2")
            && has!("pclmulqdq")
    }
    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::is_aarch64_feature_detected as has;
        has!("aes") && has!("sha2") && has!("pmull") && has!("neon")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    false
}

/// A static program only asks the DNS server. Names the system finds in other ways, `.local` ones over mDNS for one, it
/// asks the system's own program for.
async fn lookup(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let mut asked = Err(io::ErrorKind::NotFound.into());
    if !host.ends_with(".local") {
        asked = tokio::net::lookup_host((host, port)).await;
    }
    let error = match asked {
        Ok(addresses) => return Ok(addresses.collect()),
        Err(e) => e,
    };
    let found = crate::system::run("getent", &["ahosts", "--", host]).await;
    let mut addresses = vec![];
    for line in found.unwrap_or_default().lines() {
        let address = line.split_whitespace().next().and_then(|a| a.parse().ok());
        if let Some(address) = address.map(|ip| SocketAddr::new(ip, port))
            && !addresses.contains(&address)
        {
            addresses.push(address);
        }
    }
    match addresses.is_empty() {
        true => Err(error),
        false => Ok(addresses),
    }
}

/// The first address that answers; the next one starts when one fails or after 250 ms, so a broken IPv6 route does
/// not cost the whole timeout.
async fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let addresses = lookup(host, port).await?;
    let mut attempts = tokio::task::JoinSet::new();
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no address found");
    // a server gone without a word (the device slept, the network changed) ends the read after about 2.5 minutes, and a
    // stream that is only quiet stays open
    let alive = TcpKeepalive::new()
        .with_time(Duration::from_secs(60))
        .with_interval(Duration::from_secs(10));
    for address in addresses {
        let alive = alive.clone();
        attempts.spawn(async move {
            let stream = TcpStream::connect(address).await?;
            let _ = SockRef::from(&stream).set_tcp_keepalive(&alive);
            Ok(stream)
        });
        match tokio::time::timeout(Duration::from_millis(250), attempts.join_next()).await {
            Ok(Some(Ok(Ok(stream)))) => return Ok(stream),
            Ok(Some(Ok(Err(e)))) => last = e,
            _ => {}
        }
    }
    while let Some(attempt) = attempts.join_next().await {
        match attempt {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last = e,
            Err(_) => {}
        }
    }
    Err(last)
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// Keeps the reply's head as it came, for the headers' names.
struct HeadRecorder {
    stream: Box<dyn Stream>,
    head: Arc<Mutex<Vec<u8>>>,
}

impl AsyncRead for HeadRecorder {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.stream).poll_read(cx, buf);
        let mut head = lock(&self.head);
        if !head.windows(4).any(|w| w == b"\r\n\r\n") {
            head.extend_from_slice(&buf.filled()[before..]);
        }
        result
    }
}

impl AsyncWrite for HeadRecorder {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

fn named_headers(head: &[u8], headers: &HeaderMap) -> Vec<(String, String)> {
    let head = String::from_utf8_lossy(head);
    let head = head.split("\r\n\r\n").next().unwrap_or_default();
    let written: HashMap<String, &str> = head
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .map(|(name, _)| (name.to_ascii_lowercase(), name))
        .collect();
    headers
        .keys()
        .map(|name| {
            let value = String::from_utf8_lossy(headers[name].as_bytes()).into_owned();
            let name = written.get(name.as_str()).copied().unwrap_or(name.as_str());
            (name.to_owned(), value)
        })
        .collect()
}

/// A plain request to a program on this device; with `upgrade` for a WebSocket.
pub(crate) async fn get_local(
    address: &str,
    path: &str,
    upgrade: bool,
) -> Result<Response<Incoming>, String> {
    let stream = TcpStream::connect(address).await;
    let stream = stream.map_err(|e| e.to_string())?;
    let _ = stream.set_nodelay(true);
    let handshake = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await;
    let (mut sender, connection) = handshake.map_err(|e| e.to_string())?;
    tokio::spawn(connection.with_upgrades());
    let mut request = Request::get(path).header(header::HOST, address);
    if upgrade {
        request = request
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header(header::SEC_WEBSOCKET_VERSION, "13")
            .header(header::SEC_WEBSOCKET_KEY, "dGhlIHNhbXBsZSBub25jZQ==");
    }
    let request = request.body(Empty::<Bytes>::new());
    let request = request.map_err(|e| e.to_string())?;
    let response = sender.send_request(request).await;
    response.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> String {
        let url = Url::parse(text).unwrap();
        let scheme = if url.tls { "https" } else { "http" };
        format!("{scheme}://{}{}", url.host_header(), url.target)
    }

    /// The right side is what `yarl.URL(left)` gives, without the part after `#`.
    #[test]
    fn addresses_are_normalized_like_in_decky() {
        for (given, expected) in [
            ("https://Example.com", "https://example.com/"),
            ("http://a.b:8080/x", "http://a.b:8080/x"),
            ("https://a.b:443/x#part", "https://a.b/x"),
            (
                "https://a.b/a b/ż?q=a b&c=ż",
                "https://a.b/a%20b/%C5%BC?q=a+b&c=%C5%BC",
            ),
            (
                "https://a.b/%7euser/%2f%2B?x=%26%3d%20%41",
                "https://a.b/~user/%2F%2B?x=%26%3D%20A",
            ),
            ("https://a.b/100%/x?y=5%", "https://a.b/100%25/x?y=5%25"),
            ("https://a.b/a/./b/../c/..", "https://a.b/a/"),
            ("https://a.b?x=1", "https://a.b/?x=1"),
            ("https://a.b/a%252Fb?c=%252F", "https://a.b/a%252Fb?c=%252F"),
            (
                "https://a.b/%3A%40%3D%26%3B?%3F%2F%3A%40%3B%24=1",
                "https://a.b/:@=&;??/:@%3B$=1",
            ),
            ("https://a.b//x//y?", "https://a.b//x//y"),
            (
                "https://a.b/x?[a]={b}|\"",
                "https://a.b/x?%5Ba%5D=%7Bb%7D%7C%22",
            ),
        ] {
            assert_eq!(url(given), expected, "{given}");
        }
        for other in [
            "ftp://a.b/",
            "a.b/x",
            "https://ż.pl/",
            "https://[a.b]/",
            "https://[::1]x/",
            "https://u:p@/",
            "https://a.b:c/",
            "https://",
        ] {
            assert_eq!(Url::parse(other), None, "{other}");
        }
    }

    #[test]
    fn addresses_with_a_password_and_of_ipv6() {
        let url = Url::parse("http://me:p%40ss:%C5%BC@[FE80::1]:8123/x").unwrap();
        assert_eq!((url.host.as_str(), url.port), ("fe80::1", 8123));
        assert_eq!(url.host_header(), "[fe80::1]:8123");
        let login = "bWU6cEBzczrFvA=="; // me:p@ss:ż
        assert_eq!(url.login, Some(format!("Basic {login}")));
        let url = Url::parse("https://token@[::1]").unwrap();
        assert_eq!((url.host_header(), url.port), ("[::1]".into(), 443));
        assert_eq!(url.login.unwrap(), "Basic dG9rZW46"); // token:
    }

    #[tokio::test]
    async fn a_connection_notices_that_the_server_is_gone() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        let stream = connect("127.0.0.1", port).await.unwrap();
        assert!(SockRef::from(&stream).keepalive().unwrap());
    }

    #[test]
    fn redirects_are_relative_to_the_page() {
        let from = Url::parse("https://a.b/x/y?q=1").unwrap();
        for (location, expected) in [
            ("http://c.d/z", "http://c.d/z"),
            ("//c.d/z", "https://c.d/z"),
            ("/z", "https://a.b/z"),
            ("z?r=2", "https://a.b/x/z?r=2"),
            ("../z", "https://a.b/z"),
            ("?r=2", "https://a.b/x/y?r=2"),
            (
                "/login?to=https://c.d/",
                "https://a.b/login?to=https://c.d/",
            ),
            ("?u=http://c.d/", "https://a.b/x/y?u=http://c.d/"),
            ("/web/2020/http://c.d/", "https://a.b/web/2020/http://c.d/"),
        ] {
            assert_eq!(from.join(location), Url::parse(expected), "{location}");
        }
    }
}
