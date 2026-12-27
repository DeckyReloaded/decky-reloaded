//! `/fetch` and `utilities/http_request`: requests the panel and plugins make through the loader, because Steam's
//! page may not make them itself. What the core cannot do as aiohttp does is refused.

use std::io::{BufRead, Read};
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use bytes::Bytes;
use graviola::hashing::{Hash, HashContext, Sha256};
use http_body_util::BodyExt;
use hyper::body::{Frame, Incoming, SizeHint};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Method, Response, StatusCode};
use serde_json::{Map, Value, json};

use crate::legacy::truthy;
use crate::net::{self, Client, Failure, MAX_REDIRECTS, Url};
use crate::routes::RouteError;
use crate::{Body, plain, strip_hop_by_hop};

const TOTAL: Duration = Duration::from_secs(5 * 60);
/// How long a server may stay silent within its answer to `/fetch`. The answer as a whole has no limit: a radio plays on.
const SILENCE: Duration = Duration::from_secs(5 * 60);

/// What the host tells in its `hello`.
#[derive(Clone)]
pub struct Identity {
    pub token: String,
    pub user_agent: String,
    pub version: String,
    /// The version of Decky Loader this build stands in for, as plugins see it.
    pub decky: String,
    /// Where this build comes from, for updates.
    pub repo: String,
    pub branch: String,
    /// Empty: not built from a pull request.
    pub pr: String,
    /// The folder with the panel's files (`static`, `locales`).
    pub files: std::path::PathBuf,
}

// ---- /fetch ----

/// `/fetch` (CONTRACT.md §3.5). `None`: a request to refuse.
pub async fn fetch(
    client: &Client,
    identity: &Identity,
    request: &Parts,
    body: Incoming,
) -> Option<Response<Body>> {
    let query = request.uri.query().unwrap_or_default();
    let url = query_value(query, "auth")
        .filter(|token| *token == identity.token)
        .and_then(|_| query_value(query, "fetch_url"))
        .and_then(|url| Url::parse(&unquote(&url)))?; // decoded twice, as in Decky
    let method = request.method.clone();
    if !["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD"].contains(&method.as_str()) {
        return None;
    }
    let origin = request.headers.get(header::ORIGIN).cloned();
    let headers = fetch_headers(&request.headers, &identity.user_agent);
    let host = url.host.clone();
    let body = match body.collect().await {
        Ok(body) => body.to_bytes(),
        Err(_) => return Some(plain(StatusCode::BAD_REQUEST, "Bad Request")),
    };
    let sending = client.send(method, url, headers, body, Some(MAX_REDIRECTS));
    let reply = match tokio::time::timeout(TOTAL, sending).await {
        Ok(Ok(reply)) => reply,
        failed => {
            let e = match failed {
                Ok(Err(e)) => e.message,
                _ => "timeout".into(),
            };
            eprintln!("core: request to {host} failed: {e}"); // not the address: it can hold a key
            let text = "500 Internal Server Error\n\nServer got itself in trouble";
            let mut response = plain(StatusCode::INTERNAL_SERVER_ERROR, text);
            allow_steam(response.headers_mut(), origin);
            return Some(response);
        }
    };
    let body = Watched {
        body: reply.body,
        limit: SILENCE,
        silent: None,
    };
    let mut response = Response::new(body.boxed());
    *response.status_mut() = reply.status;
    *response.headers_mut() = reply.headers;
    strip_hop_by_hop(response.headers_mut());
    allow_steam(response.headers_mut(), origin);
    Some(response)
}

/// A server's answer, which fails once the server is silent for `limit`. Time the reader takes does not count.
struct Watched<B> {
    body: B,
    limit: Duration,
    silent: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<B> hyper::body::Body for Watched<B>
where
    B: hyper::body::Body<Data = Bytes, Error: std::error::Error + Send + Sync + 'static> + Unpin,
{
    type Data = Bytes;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        if let Poll::Ready(frame) = Pin::new(&mut self.body).poll_frame(cx) {
            self.silent = None;
            return Poll::Ready(frame.map(|frame| frame.map_err(Into::into)));
        }
        let limit = self.limit;
        let silent = self
            .silent
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(limit)));
        ready!(silent.as_mut().poll(cx));
        Poll::Ready(Some(Err("the server stopped answering".into())))
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

fn unquote(text: &str) -> String {
    String::from_utf8_lossy(&net::unquote(text)).into_owned()
}

fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let plain = |text: &str| unquote(&text.replace('+', " "));
        (plain(key) == name).then(|| plain(value))
    })
}

fn fetch_headers(from: &HeaderMap, user_agent: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for name in from.keys() {
        headers.insert(name.clone(), from[name].clone()); // the first of several
    }
    if let Ok(agent) = HeaderValue::from_str(user_agent) {
        headers.insert(header::USER_AGENT, agent);
    }
    for name in [
        "host",
        "origin",
        "sec-fetch-site",
        "sec-fetch-mode",
        "sec-fetch-dest",
    ] {
        headers.remove(name);
    }
    if let Some(names) = from.get("x-decky-fetch-excluded-headers") {
        for name in String::from_utf8_lossy(names.as_bytes()).split(", ") {
            headers.remove(name);
        }
    }
    for (name, value) in from {
        if let Some(name) = name.as_str().strip_prefix("x-decky-header-")
            && let Ok(name) = name.parse::<HeaderName>()
        {
            headers.insert(name, value.clone());
        }
    }
    let own = headers
        .keys()
        .filter(|n| n.as_str().starts_with("x-decky-"));
    for name in own.cloned().collect::<Vec<_>>() {
        headers.remove(name);
    }
    // aiohttp says this also about the empty body of a GET
    let kind = HeaderValue::from_static("application/octet-stream");
    headers.entry(header::CONTENT_TYPE).or_insert(kind);
    with_defaults(headers)
}

/// What aiohttp sends when the caller does not say; what belongs to the connection is hyper's.
fn with_defaults(mut headers: HeaderMap) -> HeaderMap {
    strip_hop_by_hop(&mut headers);
    headers.remove(header::CONTENT_LENGTH);
    for (name, value) in [
        (header::ACCEPT, "*/*"),
        (header::ACCEPT_ENCODING, "gzip, deflate"),
    ] {
        let value = HeaderValue::from_static(value);
        headers.entry(name).or_insert(value);
    }
    headers
}

/// CORS as `aiohttp_cors` adds it to Decky's replies, instead of what the server sent.
pub(crate) fn allow_steam(headers: &mut HeaderMap, origin: Option<HeaderValue>) {
    const SIMPLE: [&str; 6] = [
        "cache-control",
        "content-language",
        "content-type",
        "expires",
        "last-modified",
        "pragma",
    ];
    headers.remove(header::ACCESS_CONTROL_ALLOW_ORIGIN);
    headers.remove(header::ACCESS_CONTROL_ALLOW_CREDENTIALS);
    headers.remove(header::ACCESS_CONTROL_EXPOSE_HEADERS);
    // the only origin Decky lets read replies (`main.py`)
    let Some(origin) = origin.filter(|o| o == crate::steam::known().origin.as_str()) else {
        return;
    };
    let names = headers.keys().map(HeaderName::as_str);
    let exposed: Vec<&str> = names.filter(|name| !SIMPLE.contains(name)).collect();
    if let Ok(exposed) = HeaderValue::from_str(&exposed.join(",")) {
        headers.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, exposed);
    }
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    let yes = HeaderValue::from_static("true");
    headers.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, yes);
}

// ---- utilities/http_request ----

/// The options of aiohttp's `request` the core knows.
const KNOWN: [&str; 7] = [
    "headers",
    "data",
    "json",
    "params",
    "cookies",
    "allow_redirects",
    "max_redirects",
];
/// A timeout of 0 is none.
const NO_LIMIT: Duration = Duration::from_secs(u32::MAX as u64);

/// A call the core can make the way aiohttp does; any other option or address is refused.
pub struct Call {
    method: Method,
    url: Url,
    headers: HeaderMap,
    body: Bytes,
    total: Duration,
    /// `None`: a redirect is the answer.
    max_redirects: Option<usize>,
}

impl Call {
    /// A call of the core itself.
    pub fn new(method: Method, url: &str, user_agent: &str) -> Option<Self> {
        Self::parse(&[method.as_str().into(), url.into()], user_agent)
    }

    /// The whole body, unpacked.
    pub async fn bytes(self, client: &Client) -> Result<(StatusCode, Vec<u8>), Failure> {
        let total = self.total;
        let reply = async {
            let reply = client
                .send(
                    self.method,
                    self.url,
                    self.headers,
                    self.body,
                    self.max_redirects,
                )
                .await?;
            let body = reply.body.collect().await;
            let body = body.map_err(|e| Failure::new("ClientPayloadError", e))?;
            Ok((reply.status, unpacked(&reply.headers, body.to_bytes())?))
        };
        tokio::time::timeout(total, reply)
            .await
            .unwrap_or_else(|_| Err(Failure::new("TimeoutError", "it took too long")))
    }

    /// The body (unpacked) into the file `to`, with its SHA-256 in hex counted on the way, so that a large file is never
    /// in memory whole. It may take any time, but not `stalled` without anything new, and have `most` bytes, packed and
    /// unpacked. Another status than 200 leaves `to` alone.
    pub async fn save(
        self,
        client: &Client,
        to: &std::path::Path,
        stalled: Duration,
        most: u64,
    ) -> Result<(StatusCode, String), Failure> {
        use std::io::Write;
        use tokio::time::timeout;
        let late = |_| Failure::new("TimeoutError", "the server stopped answering");
        let sending = client.send(
            self.method,
            self.url,
            self.headers,
            self.body,
            self.max_redirects,
        );
        let mut reply = timeout(stalled, sending).await.map_err(late)??;
        if reply.status != StatusCode::OK {
            return Ok((reply.status, String::new()));
        }
        let disk = |e: std::io::Error| Failure::new("OSError", e);
        let mut out = Saved::create(to, most).map_err(disk)?;
        while let Some(frame) = timeout(stalled, reply.body.frame()).await.map_err(late)? {
            let frame = frame.map_err(|e| Failure::new("ClientPayloadError", e))?;
            if let Ok(data) = frame.into_data() {
                out.write_all(&data).map_err(disk)?;
            }
        }
        let packed = std::io::BufReader::new(std::fs::File::open(to).map_err(disk)?);
        let wrong = |e: std::io::Error| Failure::new("ContentEncodingError", e);
        if let Some(mut data) = unpacker(&packing(&reply.headers), packed).map_err(wrong)? {
            std::fs::remove_file(to).map_err(disk)?; // still open, so it can be read into a new one
            out = Saved::create(to, most).map_err(disk)?;
            std::io::copy(&mut data, &mut out).map_err(wrong)?;
        }
        let sum = out.sum.finish();
        let sum = sum.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        Ok((reply.status, sum))
    }

    /// `[method, url, extra_opts?, timeout?]`
    pub fn parse(args: &[Value], user_agent: &str) -> Option<Self> {
        let (method, url, options, timeout) = match args {
            [Value::String(method), Value::String(url)] => (method, url, None, None),
            [Value::String(m), Value::String(url), options] => (m, url, Some(options), None),
            [Value::String(m), Value::String(url), o, timeout] => (m, url, Some(o), Some(timeout)),
            _ => return None,
        };
        let none = Map::new();
        let options = options.map_or(Some(&none), Value::as_object)?;
        if options.keys().any(|k| !KNOWN.contains(&k.as_str())) {
            return None;
        }
        let given = |key: &str| options.get(key).filter(|v| !v.is_null());
        let total = match timeout {
            None | Some(Value::Null) => TOTAL,
            Some(seconds) => match seconds.as_f64().filter(|s| *s >= 0.0)? {
                0.0 => NO_LIMIT,
                seconds => {
                    Duration::try_from_secs_f64(seconds).map_or(NO_LIMIT, |t| t.min(NO_LIMIT))
                }
            },
        };
        let max_redirects = match given("max_redirects") {
            None => MAX_REDIRECTS,
            Some(max) => max.as_u64()?.min(100) as usize,
        };
        let mut headers = HeaderMap::new();
        if let Some(given) = given("headers") {
            for (name, value) in given.as_object()? {
                let name: HeaderName = name.parse().ok()?;
                headers.insert(name, HeaderValue::from_str(value.as_str()?).ok()?);
            }
        }
        if let Some(encodings) = headers.get_mut(header::ACCEPT_ENCODING) {
            // often copied from a browser; what the core cannot unpack it does not ask for
            let wanted = encodings.to_str().ok()?.split(',').map(str::trim);
            let readable = wanted.filter(|e| {
                let name = e.split(';').next().unwrap_or_default().trim_end();
                ["gzip", "deflate", "identity"].contains(&name)
            });
            let readable = readable.collect::<Vec<_>>().join(", ");
            *encodings = match readable.is_empty() {
                true => HeaderValue::from_static("identity"),
                false => HeaderValue::from_str(&readable).ok()?,
            };
        }
        if let Some(cookies) = given("cookies") {
            let pairs = cookies.as_object()?.iter().map(|(name, value)| {
                let value = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                format!("{name}={value}")
            });
            let own = headers
                .get(header::COOKIE)
                .and_then(|c| c.to_str().ok())
                .map(str::to_owned);
            let all = own.into_iter().chain(pairs).collect::<Vec<_>>().join("; ");
            headers.insert(header::COOKIE, HeaderValue::from_str(&all).ok()?);
        }
        let (body, kind): (Bytes, _) = match (given("data"), given("json")) {
            (None, None) => (Bytes::new(), None),
            (Some(Value::String(text)), None) if text.is_empty() => (Bytes::new(), None),
            (Some(Value::String(text)), None) => {
                (text.clone().into(), Some("text/plain; charset=utf-8"))
            }
            (Some(Value::Object(form)), None) => (
                form_text(form)?.into(),
                Some("application/x-www-form-urlencoded"),
            ),
            (None, Some(json)) => (json.to_string().into(), Some("application/json")),
            _ => return None,
        };
        if let Some(kind) = kind {
            let kind = HeaderValue::from_static(kind);
            headers.entry(header::CONTENT_TYPE).or_insert(kind);
        }
        let url = match given("params") {
            None => url.clone(),
            Some(params) => {
                let url = url.split('#').next().unwrap_or_default();
                let sign = if url.contains('?') { '&' } else { '?' };
                let params = match params {
                    Value::String(params) => params.clone(),
                    params => form_text(params.as_object()?)?,
                };
                format!("{url}{sign}{params}")
            }
        };
        let agent = HeaderValue::from_str(user_agent).ok()?;
        headers.entry(header::USER_AGENT).or_insert(agent);
        Some(Self {
            method: method.to_ascii_uppercase().parse().ok()?,
            url: Url::parse(&url)?,
            headers: with_defaults(headers),
            body,
            total,
            max_redirects: options
                .get("allow_redirects")
                .is_none_or(truthy)
                .then_some(max_redirects),
        })
    }

    pub async fn run(self, client: &Client) -> Result<Value, RouteError> {
        let total = self.total;
        tokio::time::timeout(total, self.reply(client))
            .await
            .unwrap_or_else(|_| Err(Failure::new("TimeoutError", "")))
            .map_err(|e| RouteError {
                name: e.name,
                message: e.message,
            })
    }

    async fn reply(self, client: &Client) -> Result<Value, Failure> {
        let reply = client
            .send(
                self.method,
                self.url,
                self.headers,
                self.body,
                self.max_redirects,
            )
            .await?;
        let body = reply.body.collect().await;
        let body = body.map_err(|e| Failure::new("ClientPayloadError", e))?;
        let text = text(&reply.headers, body.to_bytes())?;
        let named = reply.named.into_iter().map(|(name, v)| (name, v.into()));
        let headers: Map<String, Value> = named.collect();
        Ok(json!({"status": reply.status.as_u16(), "headers": headers, "body": text}))
    }
}

/// A file being written, with its SHA-256.
struct Saved {
    file: std::fs::File,
    sum: <Sha256 as Hash>::Context,
    /// How many more bytes it may have.
    left: u64,
}

impl Saved {
    fn create(path: &std::path::Path, most: u64) -> std::io::Result<Self> {
        Ok(Self {
            file: std::fs::File::create(path)?,
            sum: Sha256::new(),
            left: most,
        })
    }
}

impl std::io::Write for Saved {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let left = self.left.checked_sub(data.len() as u64);
        self.left = left.ok_or_else(|| std::io::Error::other("the file is too large"))?;
        self.file.write_all(data)?;
        self.sum.update(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// Names and values as in a form or behind the `?` of an address. `None`: a value that is not a text or whole number.
fn form_text(fields: &Map<String, Value>) -> Option<String> {
    let escaped = |text: &str| {
        let mut out = String::new();
        for b in text.bytes() {
            match b {
                b if b.is_ascii_alphanumeric() || b"-._~".contains(&b) => out.push(b as char),
                b' ' => out.push('+'),
                b => out.push_str(&format!("%{b:02X}")),
            }
        }
        out
    };
    let pairs = fields.iter().map(|(name, value)| {
        let value = match value {
            Value::String(text) => text.clone(),
            Value::Number(n) if !n.is_f64() => n.to_string(),
            _ => return None,
        };
        Some(format!("{}={}", escaped(name), escaped(&value)))
    });
    Some(pairs.collect::<Option<Vec<_>>>()?.join("&"))
}

fn text_header(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

fn packing(headers: &HeaderMap) -> String {
    let packing = text_header(headers, header::CONTENT_ENCODING);
    packing.unwrap_or_default().to_ascii_lowercase()
}

fn unpacked(headers: &HeaderMap, body: Bytes) -> Result<Vec<u8>, Failure> {
    unpack(&packing(headers), body).map_err(|e| Failure::new("ContentEncodingError", e))
}

/// The body as aiohttp's `text()` reads it: unpacked, in the charset of `Content-Type`, else UTF-8.
fn text(headers: &HeaderMap, body: Bytes) -> Result<String, Failure> {
    let body = unpacked(headers, body)?;
    let charset = text_header(headers, header::CONTENT_TYPE)
        .unwrap_or_default()
        .split(';')
        .filter_map(|p| p.split_once('='))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("charset"))
        .and_then(|(_, v)| encoding_rs::Encoding::for_label(v.trim().trim_matches('"').as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    match charset.decode_without_bom_handling_and_without_replacement(&body) {
        Some(text) => Ok(text.into_owned()),
        None => {
            let message = format!("the reply is not valid {}", charset.name());
            Err(Failure::new("UnicodeDecodeError", message))
        }
    }
}

fn unpack(packing: &str, packed: Bytes) -> std::io::Result<Vec<u8>> {
    if let Some(mut data) = unpacker(packing, &packed[..])? {
        let mut out = Vec::new();
        data.read_to_end(&mut out)?;
        return Ok(out);
    }
    Ok(packed.into()) // not copied: it can be large
}

/// What is in `packed`, unpacked while it is read; `None`: it is not packed, or empty.
fn unpacker<'a>(
    packing: &str,
    mut packed: impl BufRead + 'a,
) -> std::io::Result<Option<Box<dyn Read + 'a>>> {
    use flate2::bufread::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};
    let Some(first) = packed.fill_buf()?.first().copied() else {
        return Ok(None);
    };
    Ok(Some(match packing {
        "gzip" | "x-gzip" => Box::new(MultiGzDecoder::new(packed)),
        // some servers leave out the zlib header
        "deflate" if first & 0x0f == 8 => Box::new(ZlibDecoder::new(packed)),
        "deflate" => Box::new(DeflateDecoder::new(packed)),
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends one part, then nothing more once `stops`.
    struct Server {
        parts: u32,
        stops: bool,
    }

    impl hyper::body::Body for Server {
        type Data = Bytes;
        type Error = std::io::Error;

        fn poll_frame(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
            if self.stops && self.parts > 0 {
                return Poll::Pending;
            }
            self.parts += 1;
            Poll::Ready(Some(Ok(Frame::data(Bytes::from_static(b"part")))))
        }
    }

    #[tokio::test]
    async fn a_server_that_stops_in_the_middle_of_its_answer() {
        let limit = Duration::from_millis(100);
        let answer = |stops| Watched {
            body: Server { parts: 0, stops },
            limit,
            silent: None,
        };
        let mut stopped = answer(true);
        assert!(stopped.frame().await.unwrap().is_ok());
        let ended = tokio::time::timeout(limit * 50, stopped.frame()).await;
        // an error, so the reader does not take the part for all of it
        assert!(ended.unwrap().unwrap().is_err());

        let mut slowly_read = answer(false);
        for _ in 0..2 {
            assert!(slowly_read.frame().await.unwrap().is_ok());
            tokio::time::sleep(limit * 2).await;
        }
    }

    #[test]
    fn query_values() {
        let query = "auth=t&fetch_url=https%3A%2F%2Fa.b%2F%3Fx%3D1%252B2+3&flag";
        assert_eq!(query_value(query, "auth").as_deref(), Some("t"));
        let url = query_value(query, "fetch_url").unwrap();
        assert_eq!(url, "https://a.b/?x=1%2B2 3");
        assert_eq!(unquote(&url), "https://a.b/?x=1+2 3");
        assert_eq!(query_value(query, "flag").as_deref(), Some(""));
        assert_eq!(query_value(query, "other"), None);
        assert_eq!(unquote("50%"), "50%");
    }

    #[test]
    fn calls_with_other_options_are_refused() {
        let parse = |args: Value| Call::parse(args.as_array().unwrap(), "test");
        let options = json!({"headers": {"X-A": "1"}, "data": "ż"});
        let ok = parse(json!(["post", "https://a.b/", options, 5])).unwrap();
        assert_eq!((ok.method, ok.total.as_secs()), (Method::POST, 5));
        assert_eq!(ok.headers["content-type"], "text/plain; charset=utf-8");
        assert_eq!(ok.headers["x-a"], "1");
        assert_eq!(ok.headers["user-agent"], "test");
        let options = json!({"json": {"a": 1}, "data": null});
        let ok = parse(json!(["GET", "https://a.b/", options])).unwrap();
        assert_eq!(ok.headers["content-type"], "application/json");
        let options = json!({"params": {"a b": 1, "c": "ż&%"}, "data": {"d": "1 2", "e": "="}});
        let ok = parse(json!(["POST", "https://a.b/x?y=1#z", options])).unwrap();
        let url = Url::parse("https://a.b/x?y=1&a+b=1&c=%C5%BC%26%25");
        assert_eq!(Some(ok.url), url);
        assert_eq!(ok.body, "d=1+2&e=%3D");
        assert_eq!(
            ok.headers["content-type"],
            "application/x-www-form-urlencoded"
        );
        for options in [
            json!({"params": {"a": true}}),
            json!({"credentials": "include"}),
            json!({"headers": {"X-A": 1}}),
            json!({"data": ["1"]}),
            json!({"data": "1", "json": 1}),
        ] {
            assert!(
                parse(json!(["GET", "https://a.b/", options])).is_none(),
                "{options}"
            );
        }
        assert!(parse(json!(["GET"])).is_none());
        assert!(parse(json!(["GET", "http://printer.local/"])).is_some());
        let options = json!({
            "cookies": {"a": "1", "b": 2}, "allow_redirects": false,
            "headers": {"Accept-Encoding": "gzip;q=1, br, zstd", "Cookie": "c=3"},
        });
        let ok = parse(json!(["GET", "https://a.b/", options, 0.5])).unwrap();
        assert_eq!(ok.headers["cookie"], "c=3; a=1; b=2");
        assert_eq!(ok.headers["accept-encoding"], "gzip;q=1");
        assert_eq!((ok.max_redirects, ok.total.as_millis()), (None, 500));
        let options = json!({"headers": {"Accept-Encoding": "br"}, "max_redirects": 2});
        let ok = parse(json!(["GET", "https://a.b/", options, 0])).unwrap();
        assert_eq!(ok.headers["accept-encoding"], "identity");
        assert_eq!((ok.max_redirects, ok.total), (Some(2), NO_LIMIT));
    }

    /// Sends the body a byte at a time, one every 50 ms; with `silent` it stops after the first.
    async fn slow_server(silent: bool, packing: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut to, _) = listener.accept().await.unwrap();
            let _ = to.read(&mut [0; 4096]).await;
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: 20\r\n{packing}\r\n");
            to.write_all(head.as_bytes()).await.unwrap();
            for _ in 0..20 {
                to.write_all(b"x").await.unwrap();
                let wait = if silent { 60_000 } else { 50 };
                tokio::time::sleep(Duration::from_millis(wait)).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn a_download_may_be_slow_but_not_silent() {
        let to = std::env::temp_dir().join(format!("drl-slow-{}", std::process::id()));
        let client = Client::new();
        let save = async |silent, packing| {
            let url = slow_server(silent, packing).await;
            let mut call = Call::new(Method::GET, &url, "x").unwrap();
            call.total = Duration::from_millis(500); // a whole download takes a second
            call.save(&client, &to, Duration::from_millis(400), 20)
                .await
        };
        let (status, sum) = save(false, "").await.unwrap();
        assert_eq!((status, sum.len()), (StatusCode::OK, 64));
        assert_eq!(std::fs::read(&to).unwrap(), [b'x'; 20]);
        std::fs::remove_file(&to).unwrap();
        for packing in ["", "Content-Encoding: gzip\r\n"] {
            assert_eq!(save(true, packing).await.unwrap_err().name, "TimeoutError");
        }
        // read to the end, and only then found not to be a gzip file
        let failed = save(false, "Content-Encoding: gzip\r\n").await.unwrap_err();
        assert_eq!(failed.name, "ContentEncodingError");
        std::fs::remove_file(&to).unwrap();
    }

    #[tokio::test]
    async fn a_download_is_unpacked_and_has_a_limit() {
        use flate2::{Compression, read};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let to = std::env::temp_dir().join(format!("drl-limit-{}", std::process::id()));
        let client = Client::new();
        let save = async |packing: &str, body: Vec<u8>, most: u64| {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Encoding: {packing}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            tokio::spawn(async move {
                let (mut to, _) = listener.accept().await.unwrap();
                let _ = to.read(&mut [0; 4096]).await;
                to.write_all(head.as_bytes()).await.unwrap();
                let _ = to.write_all(&body).await; // it may stop listening
            });
            let call = Call::new(Method::GET, &url, "x").unwrap();
            call.save(&client, &to, Duration::from_secs(10), most).await
        };
        let packed = |packing: &str, data: &[u8]| {
            let (mut out, best) = (vec![], Compression::best());
            match packing {
                "GZip" => read::GzEncoder::new(data, best).read_to_end(&mut out),
                "deflate" => read::ZlibEncoder::new(data, best).read_to_end(&mut out),
                "Deflate" => read::DeflateEncoder::new(data, best).read_to_end(&mut out),
                _ => Read::read_to_end(&mut &*data, &mut out),
            }
            .unwrap();
            out
        };
        let data = [7; 300_000];
        let expected: String = (Sha256::hash(&data).as_ref().iter())
            .map(|b| format!("{b:02x}"))
            .collect();
        for packing in ["identity", "GZip", "deflate", "Deflate", "unknown"] {
            let (status, sum) = save(packing, packed(packing, &data), 300_000)
                .await
                .unwrap();
            assert_eq!(status, StatusCode::OK);
            assert_eq!(sum, expected, "{packing}");
            assert_eq!(std::fs::read(&to).unwrap(), data, "{packing}");
            let failed = save(packing, packed(packing, &data), 299_999).await;
            let message = failed.unwrap_err().message;
            assert_eq!(message, "the file is too large", "{packing}");
            assert!(std::fs::metadata(&to).unwrap().len() < 300_000);
        }
        save("gzip", vec![], 0).await.unwrap(); // empty: nothing to unpack
        assert_eq!(std::fs::read(&to).unwrap(), b"");
        std::fs::remove_file(&to).unwrap();
    }

    #[test]
    fn text_in_other_charsets() {
        let with = |kind: &str, body: &[u8]| {
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, kind.parse().unwrap());
            text(&headers, Bytes::copy_from_slice(body)).map_err(|e| e.name)
        };
        assert_eq!(with("text/html", "ż".as_bytes()).unwrap(), "ż");
        let latin2 = "text/html; charset=\"ISO-8859-2\"";
        assert_eq!(with(latin2, b"\xbf").unwrap(), "ż");
        assert_eq!(with("text/html", b"\xbf"), Err("UnicodeDecodeError"));
    }
}
