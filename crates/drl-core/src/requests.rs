//! `/fetch` and `utilities/http_request`: requests the panel and plugins make through the loader, because Steam's
//! page may not make them itself. What the core cannot do as aiohttp does goes to the backend.

use std::time::Duration;

use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{Map, Value, json};

use crate::legacy::truthy;
use crate::net::{Client, Failure, MAX_REDIRECTS, Url, hex};
use crate::routes::RouteError;
use crate::{Body, plain, strip_hop_by_hop};

const TOTAL: Duration = Duration::from_secs(5 * 60);
/// The only origin Decky lets read replies (`main.py`).
pub(crate) const STEAM_ORIGIN: &str = "https://steamloopback.host";

/// What the backend tells about itself in its `hello`.
#[derive(Clone)]
pub struct Identity {
    pub token: String,
    pub user_agent: String,
    /// Empty: the backend did not say, so it keeps the loader's updates.
    pub version: String,
    /// Where this build comes from, for updates.
    pub repo: String,
    pub branch: String,
    /// Empty: not built from a pull request.
    pub pr: String,
    /// The folder with the panel's files (`static`, `locales`).
    pub files: Option<std::path::PathBuf>,
}

// ---- /fetch ----

/// `/fetch` (CONTRACT.md §3.5). `Err`: the backend answers, also a request it refuses.
#[allow(clippy::result_large_err)] // moved straight on to the backend
pub async fn fetch(
    client: &Client,
    identity: &Identity,
    request: Request<Incoming>,
) -> Result<Response<Body>, Request<Incoming>> {
    let query = request.uri().query().unwrap_or_default();
    let url = query_value(query, "auth")
        .filter(|token| *token == identity.token)
        .and_then(|_| query_value(query, "fetch_url"))
        .and_then(|url| Url::parse(&unquote(&url, false))); // decoded twice, as in Decky
    let known = ["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD"];
    let (Some(url), true) = (url, known.contains(&request.method().as_str())) else {
        return Err(request);
    };
    let origin = request.headers().get(header::ORIGIN).cloned();
    let headers = fetch_headers(request.headers(), &identity.user_agent);
    let host = url.host.clone();
    let method = request.method().clone();
    let body = match request.into_body().collect().await {
        Ok(body) => body.to_bytes(),
        Err(_) => return Ok(plain(StatusCode::BAD_REQUEST, "Bad Request")),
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
            return Ok(response);
        }
    };
    let mut response = Response::new(reply.body.boxed());
    *response.status_mut() = reply.status;
    *response.headers_mut() = reply.headers;
    strip_hop_by_hop(response.headers_mut());
    allow_steam(response.headers_mut(), origin);
    Ok(response)
}

fn unquote(text: &str, plus_is_space: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if hex(bytes, i + 1).is_some() => {
                out.extend(hex(bytes, i + 1));
                i += 2;
            }
            b'+' if plus_is_space => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (unquote(key, true) == name).then(|| unquote(value, true))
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

/// CORS as `aiohttp_cors` adds it to the backend's replies, instead of what the server sent.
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
    let Some(origin) = origin.filter(|o| o == STEAM_ORIGIN) else {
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

/// A call the core can make the way aiohttp does; with any other option or address the backend makes it.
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
            Ok((reply.status, unpacked(&reply.headers, &body.to_bytes())?))
        };
        tokio::time::timeout(total, reply)
            .await
            .unwrap_or_else(|_| Err(Failure::new("TimeoutError", "it took too long")))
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
        let text = text(&reply.headers, &body.to_bytes())?;
        let named = reply.named.into_iter().map(|(name, v)| (name, v.into()));
        let headers: Map<String, Value> = named.collect();
        Ok(json!({"status": reply.status.as_u16(), "headers": headers, "body": text}))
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

fn unpacked(headers: &HeaderMap, body: &[u8]) -> Result<Vec<u8>, Failure> {
    let packing = text_header(headers, header::CONTENT_ENCODING).unwrap_or_default();
    unpack(&packing.to_ascii_lowercase(), body).map_err(|e| Failure::new("ContentEncodingError", e))
}

/// The body as aiohttp's `text()` reads it: unpacked, in the charset of `Content-Type`, else UTF-8.
fn text(headers: &HeaderMap, body: &[u8]) -> Result<String, Failure> {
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

fn unpack(packing: &str, body: &[u8]) -> std::io::Result<Vec<u8>> {
    use flate2::read::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};
    use std::io::Read;
    let mut out = Vec::new();
    match packing {
        "gzip" | "x-gzip" if !body.is_empty() => MultiGzDecoder::new(body).read_to_end(&mut out)?,
        // some servers leave out the zlib header
        "deflate" if body.first().is_some_and(|b| b & 0x0f == 8) => {
            ZlibDecoder::new(body).read_to_end(&mut out)?
        }
        "deflate" if !body.is_empty() => DeflateDecoder::new(body).read_to_end(&mut out)?,
        _ => return Ok(body.to_vec()),
    };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values() {
        let query = "auth=t&fetch_url=https%3A%2F%2Fa.b%2F%3Fx%3D1%252B2+3&flag";
        assert_eq!(query_value(query, "auth").as_deref(), Some("t"));
        let url = query_value(query, "fetch_url").unwrap();
        assert_eq!(url, "https://a.b/?x=1%2B2 3");
        assert_eq!(unquote(&url, false), "https://a.b/?x=1+2 3");
        assert_eq!(query_value(query, "flag").as_deref(), Some(""));
        assert_eq!(query_value(query, "other"), None);
        assert_eq!(unquote("50%", false), "50%");
    }

    #[test]
    fn calls_with_other_options_are_the_backends() {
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

    #[test]
    fn text_in_other_charsets() {
        let with = |kind: &str, body: &[u8]| {
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, kind.parse().unwrap());
            text(&headers, body).map_err(|e| e.name)
        };
        assert_eq!(with("text/html", "ż".as_bytes()).unwrap(), "ż");
        let latin2 = "text/html; charset=\"ISO-8859-2\"";
        assert_eq!(with(latin2, b"\xbf").unwrap(), "ż");
        assert_eq!(with("text/html", b"\xbf"), Err("UnicodeDecodeError"));
    }
}
