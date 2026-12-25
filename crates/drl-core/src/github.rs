//! The optional connection to GitHub and the questions asked there (docs/design/github.md). The token stays in the core:
//! the panel shares its page with the plugins and only gets the account's name.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::BodyExt;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, StatusCode};
use serde_json::{Value, json};

use crate::manager::Manager;
use crate::net::{Client, MAX_REDIRECTS, Url};
use crate::plugins::lock;
use crate::updater::Place;

/// The OAuth App of the organization DeckyReloaded, with the device flow. Public, there is no secret.
const CLIENT_ID: &str = "Ov23lil1Nmus9vuLcbhy";
const FILE: &str = "github.json";
/// An answer that gets nothing for this long has failed.
pub(crate) const STALLED: Duration = Duration::from_secs(60);

#[derive(Default)]
struct State {
    token: Option<String>,
    login: Option<String>,
    /// What GitHub said last: the questions allowed in an hour, those left, and when it starts over (Unix seconds).
    limit: Option<[u64; 3]>,
    /// The code to type at GitHub, and until when.
    code: Option<(String, Instant)>,
    /// Counts the attempts and cancels; an older attempt is not waited for any more.
    attempt: u64,
    /// Why the last attempt failed, as the panel's texts name it.
    failure: Option<&'static str>,
}

#[derive(Clone)]
pub(crate) struct Github {
    manager: Manager,
    api: String,
    web: String,
    /// `None`: the loader is not installed, the token is forgotten when it ends.
    file: Option<PathBuf>,
    state: Arc<Mutex<State>>,
}

pub(crate) struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub data: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.data).unwrap_or_default()
    }
}

/// GitHub's address, or the test server's.
pub(crate) fn server(real: &str) -> String {
    std::env::var("DRL_GITHUB_TEST_URL").unwrap_or_else(|_| real.to_owned())
}

impl Github {
    pub(crate) fn new(manager: Manager, place: Option<&Place>) -> Self {
        let file = place.map(|place| place.dir.join(FILE));
        let saved = file.as_ref().and_then(|file| fs::read(file).ok());
        let saved: Value = saved
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let text = |key: &str| saved[key].as_str().map(str::to_owned);
        let state = State {
            token: text("token"),
            login: text("login"),
            ..Default::default()
        };
        Self {
            manager,
            api: place.map_or_else(|| server("https://api.github.com"), |p| p.api.clone()),
            web: place.map_or_else(|| server("https://github.com"), |p| p.web.clone()),
            file,
            state: Arc::new(Mutex::new(state)),
        }
    }

    /// What the panel shows. Never the token.
    pub(crate) fn value(&self) -> Value {
        let state = lock(&self.state);
        let left = |until: &Instant| until.saturating_duration_since(Instant::now()).as_secs();
        json!({
            "connected": state.token.is_some(),
            "login": state.login,
            "limit": state.limit.map(|[limit, left, reset]| json!({"limit": limit, "left": left, "reset": reset})),
            "code": state.code.as_ref().map(|(code, until)| json!({"code": code, "seconds": left(until)})),
            "failure": state.failure,
        })
    }

    fn changed(&self) {
        self.manager.event("drl/github", json!([self.value()]));
    }

    // ---- connecting ----

    /// Asks for a code and waits in the background until the user has typed it at GitHub.
    pub(crate) async fn connect(&self, client: &Client) -> Result<Value, String> {
        if lock(&self.state).token.is_some() {
            return Ok(self.value());
        }
        let attempt = {
            let mut state = lock(&self.state);
            state.attempt += 1;
            state.attempt
        };
        let form = format!("client_id={CLIENT_ID}");
        let answer = self.sign_in(client, "login/device/code", form).await?;
        let got = answer.json();
        let (Some(device), Some(code)) = (got["device_code"].as_str(), got["user_code"].as_str())
        else {
            return Err(format!("GitHub gave no code ({})", answer.status));
        };
        let valid = Duration::from_secs(got["expires_in"].as_u64().unwrap_or(900).min(3600));
        let until = Instant::now() + valid;
        {
            let mut state = lock(&self.state);
            if state.attempt != attempt {
                drop(state);
                return Ok(self.value()); // the window was closed before the code came
            }
            state.code = Some((code.to_owned(), until));
            state.failure = None;
        }
        let interval = got["interval"].as_u64().unwrap_or(5);
        let (me, client, device) = (self.clone(), client.clone(), device.to_owned());
        tokio::spawn(async move {
            let result = me.wait(&client, &device, interval, until, attempt).await;
            let Some(result) = result else { return };
            me.finish(&client, attempt, result).await;
        });
        self.changed();
        Ok(self.value())
    }

    /// The token, or why there is none; `None`: the user gave up or asked for another code.
    async fn wait(
        &self,
        client: &Client,
        device: &str,
        mut interval: u64,
        until: Instant,
        attempt: u64,
    ) -> Option<Result<String, &'static str>> {
        let grant = "urn:ietf:params:oauth:grant-type:device_code";
        loop {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            if lock(&self.state).attempt != attempt {
                return None;
            }
            if Instant::now() > until {
                return Some(Err("expired"));
            }
            let form = format!("client_id={CLIENT_ID}&device_code={device}&grant_type={grant}");
            let path = "login/oauth/access_token";
            let Ok(answer) = self.sign_in(client, path, form).await else {
                continue; // no network for a moment
            };
            let got = answer.json();
            if let Some(token) = got["access_token"].as_str() {
                return Some(Ok(token.to_owned()));
            }
            match got["error"].as_str() {
                Some("slow_down") => interval = got["interval"].as_u64().unwrap_or(interval + 5),
                Some("expired_token") => return Some(Err("expired")),
                Some("access_denied") => return Some(Err("denied")),
                Some("authorization_pending") | None => {}
                Some(other) => {
                    eprintln!("core: GitHub refused to connect: {other}");
                    return Some(Err("failed"));
                }
            }
        }
    }

    async fn finish(&self, client: &Client, attempt: u64, result: Result<String, &'static str>) {
        let token = match result {
            Ok(token) => token,
            Err(failure) => return self.give_up(attempt, Some(failure)),
        };
        let url = format!("{}/user", self.api);
        let user = self.ask(client, &url, Some(&token), None).await;
        let login = user
            .ok()
            .and_then(|u| u.json()["login"].as_str().map(str::to_owned));
        let kept = {
            let mut state = lock(&self.state);
            if state.attempt != attempt {
                Err(None) // cancelled in the meantime
            } else if let Err(e) = self.save(&token, login.as_deref()) {
                eprintln!("core: could not save the connection to GitHub: {e}");
                Err(Some("failed"))
            } else {
                state.token = Some(token.clone());
                state.login = login;
                state.code = None;
                Ok(())
            }
        };
        match kept {
            Ok(()) => self.changed(),
            Err(failure) => {
                let _ = self.revoke(client, &token).await;
                self.give_up(attempt, failure);
            }
        }
    }

    fn give_up(&self, attempt: u64, failure: Option<&'static str>) {
        {
            let mut state = lock(&self.state);
            if state.attempt != attempt {
                return;
            }
            state.code = None;
            state.failure = failure;
        }
        self.changed();
    }

    /// Stops waiting for the code to be typed.
    pub(crate) fn cancel(&self) {
        {
            let mut state = lock(&self.state);
            state.attempt += 1;
            state.code = None;
            state.failure = None;
        }
        self.changed();
    }

    // ---- the token ----

    fn save(&self, token: &str, login: Option<&str>) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let new = file.with_extension("new");
        let _ = fs::remove_file(&new);
        let mut writing = private(&new)?;
        writing.write_all(
            json!({"token": token, "login": login})
                .to_string()
                .as_bytes(),
        )?;
        writing.sync_all()?;
        fs::rename(&new, file)
    }

    /// Forgets `token`, unless there is another one by now.
    fn forget(&self, token: &str) {
        {
            let mut state = lock(&self.state);
            if state.token.as_deref() != Some(token) {
                return;
            }
            (state.token, state.login, state.limit) = (None, None, None);
            if let Some(file) = &self.file
                && let Err(e) = fs::remove_file(file)
            {
                eprintln!("core: could not delete {}: {e}", file.display());
            }
        }
        self.changed();
    }

    /// Forgets the token and cancels it at GitHub. `false`: it could not be cancelled and stays valid there.
    pub(crate) async fn disconnect(&self, client: &Client) -> bool {
        let Some(token) = lock(&self.state).token.clone() else {
            return true;
        };
        self.forget(&token);
        let revoked = self.revoke(client, &token).await;
        if let Err(e) = &revoked {
            eprintln!("core: GitHub did not cancel the connection: {e}");
        }
        revoked.is_ok()
    }

    /// Needs no secret: who has the token may cancel it.
    async fn revoke(&self, client: &Client, token: &str) -> Result<(), String> {
        let url = format!("{}/credentials/revoke", self.api);
        let mut headers = self.headers();
        let kind = HeaderValue::from_static("application/json");
        headers.insert(header::CONTENT_TYPE, kind);
        let body = json!({"credentials": [token]}).to_string();
        let answer = request(client, Method::POST, &url, headers, body, |_| {}).await?;
        match answer.status.is_success() {
            true => Ok(()),
            false => Err(answer.status.to_string()),
        }
    }

    // ---- questions ----

    fn headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        let agent = self.manager.identity().map(|i| i.user_agent.clone());
        let agent = agent.and_then(|agent| HeaderValue::from_str(&agent).ok());
        let agent = agent.unwrap_or(HeaderValue::from_static("DeckyReloaded")); // GitHub refuses requests without
        headers.insert(header::USER_AGENT, agent);
        let version = HeaderValue::from_static("2022-11-28");
        headers.insert("x-github-api-version", version);
        headers
    }

    async fn sign_in(&self, client: &Client, path: &str, form: String) -> Result<Answer, String> {
        let mut headers = self.headers();
        let kind = HeaderValue::from_static("application/x-www-form-urlencoded");
        headers.insert(header::CONTENT_TYPE, kind);
        let json = HeaderValue::from_static("application/json");
        headers.insert(header::ACCEPT, json);
        let url = format!("{}/{path}", self.web);
        request(client, Method::POST, &url, headers, form, |_| {}).await
    }

    async fn ask(
        &self,
        client: &Client,
        url: &str,
        token: Option<&str>,
        etag: Option<&str>,
    ) -> Result<Answer, String> {
        let mut headers = self.headers();
        let json = HeaderValue::from_static("application/vnd.github+json");
        headers.insert(header::ACCEPT, json);
        if let Some(token) = token {
            let value = HeaderValue::from_str(&format!("Bearer {token}"));
            let mut value = value.map_err(|_| "the token is not readable")?;
            value.set_sensitive(true);
            headers.insert(header::AUTHORIZATION, value); // `Client` drops it when a redirect leads to another host
        }
        if let Some(etag) = etag.and_then(|etag| HeaderValue::from_str(etag).ok()) {
            headers.insert(header::IF_NONE_MATCH, etag);
        }
        let answer = request(client, Method::GET, url, headers, String::new(), |_| {}).await?;
        let number = |name: &str| answer.headers.get(name)?.to_str().ok()?.parse().ok();
        let limit = ["limit", "remaining", "reset"].map(|n| number(&format!("x-ratelimit-{n}")));
        if let [Some(limit), Some(left), Some(reset)] = limit {
            lock(&self.state).limit = Some([limit, left, reset]);
        }
        Ok(answer)
    }

    /// A question to the API, with the token when there is one. `url` starts with the API's address.
    pub(crate) async fn get(
        &self,
        client: &Client,
        url: &str,
        etag: Option<&str>,
    ) -> Result<Answer, String> {
        let token = lock(&self.state).token.clone();
        let answer = self.ask(client, url, token.as_deref(), etag).await?;
        match token {
            // the user took it back at GitHub, or it was not used for a year
            Some(token) if answer.status == 401 => {
                self.forget(&token);
                self.ask(client, url, None, etag).await
            }
            _ => Ok(answer),
        }
    }

    /// The releases of a repository for the store, as GitHub answers: what they mean is decided in the panel.
    pub(crate) async fn releases(
        &self,
        client: &Client,
        repo: &str,
        etag: Option<&str>,
    ) -> Result<Value, String> {
        if !is_repo(repo) {
            return Err(format!("{repo} is not a repository"));
        }
        let url = format!("{}/repos/{repo}/releases?per_page=30", self.api);
        let answer = self.get(client, &url, etag).await?;
        let names = ["etag", "x-ratelimit-remaining", "x-ratelimit-reset"];
        let headers = names.iter().filter_map(|name| {
            let value = answer.headers.get(*name)?.to_str().ok()?;
            Some(((*name).to_owned(), Value::from(value)))
        });
        Ok(json!({
            "status": answer.status.as_u16(),
            "headers": headers.collect::<serde_json::Map<_, _>>(),
            "body": String::from_utf8_lossy(&answer.data),
        }))
    }
}

fn is_repo(repo: &str) -> bool {
    let is_name = |name: &str| {
        let allowed = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        !name.is_empty() && name.chars().all(allowed) && name != "." && name != ".."
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| is_name(owner) && is_name(name))
}

/// A new file only its owner may read, from its first byte on.
fn private(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// `received`: told the size of every piece as it comes.
pub(crate) async fn request(
    client: &Client,
    method: Method,
    url: &str,
    headers: HeaderMap,
    body: String,
    mut received: impl FnMut(usize),
) -> Result<Answer, String> {
    let address = Url::parse(url).ok_or(format!("{url} is not an address the core can use"))?;
    let stalled = |_| "the server stopped answering".to_owned();
    let reply = client.send(method, address, headers, body.into(), Some(MAX_REDIRECTS));
    let reply = tokio::time::timeout(STALLED, reply)
        .await
        .map_err(stalled)?;
    let mut reply = reply.map_err(|e| e.message)?;
    let mut data = vec![];
    while let Some(frame) = tokio::time::timeout(STALLED, reply.body.frame())
        .await
        .map_err(stalled)?
    {
        let frame = frame.map_err(|e| format!("the connection was lost: {e}"))?;
        if let Some(bytes) = frame.data_ref() {
            data.extend_from_slice(bytes);
            received(bytes.len());
        }
    }
    Ok(Answer {
        status: reply.status,
        headers: reply.headers,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    type Script = Arc<Mutex<VecDeque<(&'static str, String)>>>;
    type Asked = Arc<Mutex<Vec<String>>>;

    /// Answers the requests one after the other with status line and headers, and a body. Keeps what was asked.
    async fn fake(script: Vec<(&'static str, String)>) -> (String, Script, Asked) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (script, asked): (Script, Asked) =
            (Arc::new(Mutex::new(script.into())), Arc::default());
        let (answers, seen) = (script.clone(), asked.clone());
        tokio::spawn(async move {
            loop {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut head = vec![];
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(s.read_u8().await.unwrap());
                }
                let mut text = String::from_utf8(head).unwrap().to_lowercase();
                let length = text.split("content-length: ").nth(1);
                let length = length.and_then(|l| l.split("\r\n").next()?.parse().ok());
                let mut body = vec![0; length.unwrap_or(0)];
                s.read_exact(&mut body).await.unwrap();
                text.push_str(std::str::from_utf8(&body).unwrap());
                lock(&seen).push(text);
                let next = lock(&answers).pop_front();
                let (head, body) = next.unwrap_or(("500 Nothing left", String::new()));
                let length = body.len();
                let reply = format!(
                    "HTTP/1.1 {head}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
                );
                s.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        (url, script, asked)
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn github(name: &str, url: &str) -> (Github, Dir) {
        let dir = std::env::temp_dir().join(format!("drl-github-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let github = Github {
            api: url.to_owned(),
            web: url.to_owned(),
            file: Some(dir.join(FILE)),
            ..Github::new(Manager::new(dir.clone()), None)
        };
        (github, Dir(dir))
    }

    fn code() -> (&'static str, String) {
        let code =
            json!({"device_code": "D", "user_code": "WDJB-MJHT", "expires_in": 900, "interval": 0});
        ("200 OK", code.to_string())
    }

    fn error(name: &str) -> (&'static str, String) {
        ("200 OK", json!({"error": name, "interval": 0}).to_string())
    }

    fn token() -> (&'static str, String) {
        ("200 OK", json!({"access_token": "gho_secret"}).to_string())
    }

    async fn until(github: &Github, done: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..500 {
            let value = github.value();
            if done(&value) {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{}", github.value());
    }

    #[tokio::test]
    async fn connects_asks_with_the_token_and_disconnects() {
        let user = json!({"login": "someone"}).to_string();
        let limited = "200 OK\r\nX-RateLimit-Limit: 5000\r\nX-RateLimit-Remaining: 4999\r\nX-RateLimit-Reset: 9\r\nETag: \"e\"";
        let (url, _, asked) = fake(vec![
            code(),
            error("authorization_pending"),
            error("slow_down"),
            token(),
            ("200 OK", user),
            (limited, "[]".into()),
            ("202 Accepted", String::new()),
        ])
        .await;
        let (github, dir) = github("connect", &url);
        let client = Client::new();
        let shown = github.connect(&client).await.unwrap();
        assert_eq!(shown["code"]["code"], "WDJB-MJHT");
        assert_eq!(shown["connected"], false);

        let shown = until(&github, |v| v["connected"] == true).await;
        assert_eq!(shown["login"], "someone");
        assert_eq!(shown["code"], Value::Null);
        assert!(!shown.to_string().contains("gho_secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.0.join(FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let got = github.releases(&client, "a/b.c", Some("\"old\"")).await;
        let got = got.unwrap();
        assert_eq!((&got["status"], &got["body"]), (&json!(200), &json!("[]")));
        assert_eq!(got["headers"]["etag"], "\"e\"");
        assert_eq!(github.value()["limit"]["left"], 4999);

        assert!(github.disconnect(&client).await);
        assert_eq!(github.value()["connected"], false);
        assert!(!dir.0.join(FILE).exists());

        let asked = lock(&asked).clone();
        assert_eq!(asked.len(), 7);
        assert!(
            asked[3].contains("device_code=d&grant_type=") || asked[3].contains("device_code=D")
        );
        assert!(asked[4].starts_with("get /user "));
        assert!(asked[5].starts_with("get /repos/a/b.c/releases?per_page=30 "));
        assert!(asked[5].contains("authorization: bearer gho_secret"));
        assert!(asked[5].contains("if-none-match: \"old\""));
        assert!(asked[6].starts_with("post /credentials/revoke "));
        assert!(asked[6].contains("{\"credentials\":[\"gho_secret\"]}"));
        assert!(
            !asked[6].contains("authorization:"),
            "GitHub answers 403 then"
        );
    }

    #[tokio::test]
    async fn says_why_it_failed() {
        for (answer, failure) in [
            ("access_denied", "denied"),
            ("expired_token", "expired"),
            ("device_flow_disabled", "failed"),
        ] {
            let (url, ..) = fake(vec![code(), error(answer)]).await;
            let (github, _dir) = github(answer, &url);
            github.connect(&Client::new()).await.unwrap();
            let shown = until(&github, |v| v["code"].is_null()).await;
            assert_eq!(
                (&shown["failure"], &shown["connected"]),
                (&json!(failure), &json!(false))
            );
        }
        let (url, ..) = fake(vec![("404 Not Found", "{}".into())]).await;
        let (github, _dir) = github("no-code", &url);
        assert!(github.connect(&Client::new()).await.is_err());
    }

    #[tokio::test]
    async fn a_code_that_comes_after_cancelling_is_not_shown() {
        let (url, _, asked) = fake(vec![code(), token()]).await;
        let (github, _dir) = github("early", &url);
        let connecting = {
            let github = github.clone();
            tokio::spawn(async move { github.connect(&Client::new()).await })
        };
        while lock(&github.state).attempt == 0 {
            tokio::task::yield_now().await;
        }
        github.cancel();
        let shown = connecting.await.unwrap().unwrap();
        assert_eq!(shown["code"], Value::Null);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(lock(&asked).len(), 1);
    }

    #[tokio::test]
    async fn a_token_given_after_cancelling_is_cancelled_too() {
        let (url, script, asked) = fake(vec![code()]).await;
        let (github, dir) = github("cancel", &url);
        let client = Client::new();
        github.connect(&client).await.unwrap();
        let attempt = lock(&github.state).attempt;
        github.cancel();
        assert_eq!(github.value()["code"], Value::Null);
        tokio::time::sleep(Duration::from_millis(50)).await;
        lock(&asked).clear();
        lock(&script).extend([("200 OK", "{}".into()), ("202 Accepted", String::new())]);
        github.finish(&client, attempt, Ok("gho_late".into())).await;
        assert_eq!(github.value()["connected"], false);
        assert!(!dir.0.join(FILE).exists());
        assert!(lock(&asked)[1].contains("gho_late"));
    }

    #[tokio::test]
    async fn a_refused_token_is_forgotten_and_the_question_asked_without() {
        let (url, _, asked) = fake(vec![
            ("401 Unauthorized", "{}".into()),
            ("200 OK", "[]".into()),
        ])
        .await;
        let (github, dir) = github("refused", &url);
        github.save("gho_old", Some("someone")).unwrap();
        lock(&github.state).token = Some("gho_old".into());
        let got = github.releases(&Client::new(), "a/b", None).await.unwrap();
        assert_eq!(got["status"], 200);
        assert_eq!(github.value()["connected"], false);
        assert!(!dir.0.join(FILE).exists());
        assert!(!lock(&asked)[1].contains("authorization:"));
    }

    #[tokio::test]
    async fn another_host_does_not_get_the_token() {
        let (other, _, asked) = fake(vec![("200 OK", "[]".into())]).await;
        let head = format!("302 Found\r\nLocation: {other}/x");
        let (url, ..) = fake(vec![(head.leak(), String::new())]).await;
        let (github, _dir) = github("redirect", &url);
        lock(&github.state).token = Some("gho_secret".into());
        github.releases(&Client::new(), "a/b", None).await.unwrap();
        assert!(!lock(&asked)[0].contains("gho_secret"));
    }

    #[test]
    fn only_repositories_become_addresses() {
        for good in ["a/b", "Some-One/decky_x.y"] {
            assert!(is_repo(good), "{good}");
        }
        for bad in [
            "", "a", "a/", "/b", "a/b/c", "../user", "a/..", "a/b?x", "a/b#", "a/ b", "a/%2e",
        ] {
            assert!(!is_repo(bad), "{bad}");
        }
    }
}
