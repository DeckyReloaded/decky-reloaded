//! Updates of the loader itself (docs/design/installer.md, "Loader updates"). Everything is downloaded and checked
//! before anything is replaced. The version that did the update then watches the new one start, as a separate service,
//! and puts itself back when that fails: nothing in the new version has to work for this.

use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http_body_util::BodyExt;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::installer::check_hash;
use crate::manager::Manager;
use crate::net::{Client, Url};
use crate::plugins::lock;
use crate::requests::Identity;
use crate::routes::RouteError;
use crate::ws::reply;

const SERVICE: &str = "decky-reloaded";
const CORE: &str = "drl-core";
const LOADER: &str = "PluginLoader";
const UNIT: &str = "decky-reloaded.service";
const VERSION: &str = ".loader.version";
/// The version that did not start, until the panel has said so.
const FAILED: &str = ".update-failed";
const FIRST_CHECK: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// A download that gets nothing for this long has failed.
const STALLED: Duration = Duration::from_secs(60);

/// Where the loader is installed and who it asks for new versions; tests use their own.
#[derive(Clone, Debug)]
pub struct Place {
    /// The folder with the programs.
    pub dir: PathBuf,
    /// The service file systemd reads.
    pub unit: PathBuf,
    /// What `${HOMEBREW_FOLDER}` in the service file stands for.
    pub homebrew: String,
    /// The service file is the user's own.
    pub keep_unit: bool,
    pub systemctl: String,
    pub systemd_run: String,
    /// Where the loader answers.
    pub address: String,
    pub api: String,
    pub raw: String,
    pub nightly: String,
    /// The new version must answer this many seconds in a row ...
    pub steady: u32,
    /// ... within this many.
    pub patience: u32,
}

impl Place {
    /// `None`: not started as a systemd service of its own, so the core cannot update it.
    pub fn from_env(address: &str) -> Option<Self> {
        let var = |name: &str| std::env::var(name).ok();
        if !cfg!(target_os = "linux")
            || var("LINUX_SERVICE_MANAGER").is_some_and(|m| m != "systemd")
        {
            return None;
        }
        let server = |real: &str| var("DRL_GITHUB_TEST_URL").unwrap_or_else(|| real.to_owned());
        Some(Self {
            dir: std::env::current_dir().ok()?,
            unit: Path::new("/etc/systemd/system").join(UNIT),
            homebrew: var("UNPRIVILEGED_PATH")?,
            keep_unit: var("KEEP_SYSTEMD_SERVICE").is_some_and(|v| v == "1"),
            systemctl: "systemctl".into(),
            systemd_run: "systemd-run".into(),
            address: address.to_owned(),
            api: server("https://api.github.com"),
            raw: server("https://raw.githubusercontent.com"),
            nightly: server("https://nightly.link"),
            steady: 10,
            patience: 90,
        })
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// The files an update replaces, with what the previous one is kept as.
    fn files(&self) -> [(PathBuf, PathBuf); 4] {
        let pair = |name: &str| (self.file(name), self.file(&format!("{name}.prev")));
        let unit = (self.unit.clone(), self.file(&format!("{UNIT}.prev")));
        [pair(CORE), pair(LOADER), unit, pair(VERSION)]
    }

    async fn systemctl(&self, args: &[&str]) -> Result<(), String> {
        run(&self.systemctl, args).await.map(drop)
    }
}

async fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program).args(args).output().await;
    let output = output.map_err(|e| format!("{program}: {e}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    let error = String::from_utf8_lossy(&output.stderr);
    Err(format!("{program} {}: {}", args.join(" "), error.trim()))
}

/// What is known about versions, and whether one is being installed.
#[derive(Default)]
struct State {
    newest: Value,
    all: Vec<Value>,
    updating: bool,
}

#[derive(Clone)]
pub struct Updater {
    manager: Manager,
    place: Option<Arc<Place>>,
    state: Arc<Mutex<State>>,
}

/// A new version, checked and ready to be put in place.
struct Build {
    version: String,
    core: Vec<u8>,
    loader: Vec<u8>,
    /// `None`: the service file is the user's own.
    unit: Option<String>,
}

impl Updater {
    pub fn new(manager: Manager, place: Option<Place>) -> Self {
        Self {
            manager,
            place: place.map(Arc::new),
            state: Arc::default(),
        }
    }

    /// Looks for a new version 30 s after the start and then every 6 hours, unless the user turned it off.
    pub fn check_regularly(&self, client: Client) {
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(FIRST_CHECK).await;
            loop {
                let on = me.manager.settings(|s| s.get("updateAutoCheck").cloned());
                if on != Some(Some(Value::Bool(false)))
                    && let Some((identity, place)) = me.known()
                    && let Err(e) = me.check(&client, &identity, &place).await
                {
                    eprintln!("core: could not check for updates: {e}");
                }
                tokio::time::sleep(CHECK_EVERY).await;
            }
        });
    }

    fn known(&self) -> Option<(Identity, Arc<Place>)> {
        let identity = self.manager.identity().filter(|i| !i.version.is_empty())?;
        Some((identity, self.place.clone()?))
    }

    // ---- routes ----

    /// The answer to a call that needs no waiting; `None`: not one, or the backend's.
    pub fn call(&self, route: &str, args: &[Value]) -> Option<Result<Value, RouteError>> {
        match (route, args) {
            ("updater/get_version_info", []) => Some(Ok(self.info(&self.known()?.0))),
            // once: the panel says it and it is over
            ("drl/failed_update", []) => {
                let file = self.place.as_ref()?.file(FAILED);
                let version = fs::read_to_string(&file).ok();
                let _ = fs::remove_file(&file);
                Some(Ok(version.into()))
            }
            _ => None,
        }
    }

    /// Starts a call that is answered later; `false`: not one, or the backend's.
    pub(crate) fn start_call(
        &self,
        client: Option<&Client>,
        route: &str,
        args: &[Value],
        id: i64,
        token: u64,
    ) -> bool {
        let Some(route) = route.strip_prefix("updater/") else {
            return false;
        };
        let (Some((identity, place)), Some(client)) = (self.known(), client.cloned()) else {
            return false;
        };
        let known = match (route, args) {
            ("check_for_updates" | "do_update" | "get_testing_versions", []) => true,
            ("do_restart" | "do_shutdown", []) => true,
            ("download_testing_version", [pr, Value::String(_)]) => pr.is_i64(),
            _ => false,
        };
        if !known {
            return false;
        }
        let (me, route, args) = (self.clone(), route.to_owned(), args.to_vec());
        tokio::spawn(async move {
            let result = match route.as_str() {
                "check_for_updates" => me.check(&client, &identity, &place).await,
                "get_testing_versions" => testing_versions(&client, &identity, &place).await,
                "do_restart" => restart(&place).await.map(|()| Value::Null),
                "do_shutdown" => {
                    let args = ["stop", "--no-block", SERVICE];
                    place.systemctl(&args).await.map(|()| Value::Null)
                }
                _ => me.update(&client, &identity, &place, &args).await,
            };
            let result = result.map_err(|message| {
                eprintln!("core: {route}: {message}");
                RouteError {
                    name: "UpdateError",
                    message,
                }
            });
            lock(&me.manager.processes.frontend).finish(id, token, reply(id, result));
        });
        true
    }

    fn info(&self, identity: &Identity) -> Value {
        let state = lock(&self.state);
        let pr = Some(&identity.pr).filter(|pr| !pr.is_empty());
        json!({
            "current": identity.version, "repo": identity.repo, "gitBranch": identity.branch, "gitPR": pr,
            "remote": state.newest, "all": state.all,
            "updatable": !["unknown", "dev"].contains(&identity.version.as_str()), "supported": true,
        })
    }

    async fn check(
        &self,
        client: &Client,
        identity: &Identity,
        place: &Place,
    ) -> Result<Value, String> {
        let url = format!("{}/repos/{}/releases", place.api, identity.repo);
        let releases = get_json(client, &url, &identity.user_agent).await?;
        let prereleases = self.wants_prereleases(&identity.version)?;
        let releases = releases.as_array().ok_or("GitHub sent no list")?;
        let all: Vec<Value> = releases
            .iter()
            .filter(|release| is_offered(release, prereleases))
            .cloned()
            .collect();
        {
            let mut state = lock(&self.state);
            state.newest = all.first().cloned().unwrap_or(Value::Null);
            state.all = all;
        }
        self.manager.event("loader/notify_updates", json!([]));
        Ok(self.info(identity))
    }

    /// The setting `branch`; not set yet: as the installed version is.
    fn wants_prereleases(&self, version: &str) -> Result<bool, String> {
        let branch = self
            .manager
            .settings(|s| match s.get("branch").and_then(Value::as_i64) {
                Some(branch) if branch != -1 => branch,
                _ => {
                    let branch = i64::from(version.starts_with('v') && version.contains("-pre"));
                    if let Err(e) = s.set("branch", branch.into()) {
                        eprintln!("core: cannot write the update channel: {e}");
                    }
                    branch
                }
            });
        match branch {
            None | Some(0) => Ok(false),
            Some(1) => Ok(true),
            Some(_) => Err("no valid branch found".into()),
        }
    }

    // ---- updating ----

    /// `args`: empty for the newest version, or the number and commit of a pull request.
    async fn update(
        &self,
        client: &Client,
        identity: &Identity,
        place: &Arc<Place>,
        args: &[Value],
    ) -> Result<Value, String> {
        if std::mem::replace(&mut lock(&self.state).updating, true) {
            return Err("an update is already running".into());
        }
        let done = async {
            let build = match args {
                [pr, Value::String(commit)] => {
                    self.testing_build(client, identity, place, pr, commit)
                        .await?
                }
                _ => self.newest_build(client, identity, place).await?,
            };
            let version = build.version.clone();
            put_in_place(place, build).await?;
            eprintln!("core: updated to {version}, restarting");
            self.manager.event("updater/finish_download", json!([]));
            watch_from_outside(place, &version).await
        }
        .await;
        lock(&self.state).updating = false;
        done.map(|()| Value::Null)
    }

    async fn newest_build(
        &self,
        client: &Client,
        identity: &Identity,
        place: &Place,
    ) -> Result<Build, String> {
        let release = lock(&self.state).newest.clone();
        let version = release["tag_name"].as_str();
        let version = version.ok_or("no new version is known, check for updates first")?;
        let asset = |name: &str| -> Result<(String, u64, String), String> {
            let name = for_this_cpu(name);
            let assets = release["assets"].as_array();
            let asset = assets.and_then(|all| all.iter().find(|a| a["name"] == name));
            let asset = asset.ok_or(format!("{name} not found in release {version}"))?;
            let hash = asset["digest"]
                .as_str()
                .and_then(|d| d.strip_prefix("sha256:"));
            Ok((
                text(asset, "browser_download_url")?,
                asset["size"].as_u64().unwrap_or(0),
                hash.filter(|hash| !hash.is_empty())
                    .ok_or(format!("{name} has no checksum in the release"))?
                    .to_owned(),
            ))
        };
        let (core, loader) = (asset(CORE)?, asset(LOADER)?);
        let unit = unit(client, identity, place, version).await?;
        let mut progress = Progress::new(self, core.1 + loader.1);
        let mut files = vec![];
        for (name, (url, _, hash)) in [(CORE, core), (LOADER, loader)] {
            let data = download(client, &url, &identity.user_agent, &mut progress).await;
            let data = data.map_err(|e| format!("{name}: {e}"))?;
            check_hash(&data, &hash).map_err(|e| format!("{name}: {e}"))?;
            files.push(data);
        }
        let [core, loader] = files.try_into().map_err(|_| "two files")?;
        Ok(Build {
            version: version.to_owned(),
            core,
            loader,
            unit,
        })
    }

    /// What GitHub built for a commit of a pull request. These builds have no published checksum.
    async fn testing_build(
        &self,
        client: &Client,
        identity: &Identity,
        place: &Place,
        pr: &Value,
        commit: &str,
    ) -> Result<Build, String> {
        let is_commit = commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_commit {
            return Err(format!("\"{commit}\" is not a commit"));
        }
        let (repo, agent) = (&identity.repo, &identity.user_agent);
        let actions = format!("{}/repos/{repo}/actions", place.api);
        let runs = get_json(client, &format!("{actions}/runs?head_sha={commit}"), agent).await?;
        let arch = match cfg!(target_arch = "aarch64") {
            true => "arm64",
            false => "x86_64",
        };
        let mut found = vec![];
        for (file, workflow) in [
            (CORE, "Builder (core)".to_owned()),
            (LOADER, format!("Builder (Linux, {arch})")),
        ] {
            let run = runs["workflow_runs"].as_array().and_then(|runs| {
                let mut runs = runs.iter();
                runs.find(|r| r["name"] == workflow && r["conclusion"] == "success")
            });
            let run = run.and_then(|run| run["id"].as_u64());
            let run = run.ok_or(format!("{workflow} has not built this commit"))?;
            let url = format!("{actions}/runs/{run}/artifacts");
            let artifacts = get_json(client, &url, agent).await?;
            let name = for_this_cpu(file);
            let artifact = artifacts["artifacts"]
                .as_array()
                .and_then(|all| all.iter().find(|a| a["name"] == name));
            let id = artifact.and_then(|a| a["id"].as_u64());
            let id = id.ok_or(format!("{name} is no longer kept on GitHub"))?;
            let size = artifact.and_then(|a| a["size_in_bytes"].as_u64());
            found.push((file, id, size.unwrap_or(0)));
        }
        let unit = unit(client, identity, place, commit).await?;
        let mut progress = Progress::new(self, found.iter().map(|f| f.2).sum());
        let mut files = vec![];
        for (file, id, _) in found {
            let url = format!("{}/{repo}/actions/artifacts/{id}.zip", place.nightly);
            let zip = download(client, &url, agent, &mut progress).await;
            let zip = zip.map_err(|e| format!("{file}: {e}"))?;
            files.push(from_zip(&zip, file).map_err(|e| format!("{file}: {e}"))?);
        }
        let [core, loader] = files.try_into().map_err(|_| "two files")?;
        Ok(Build {
            version: format!("PR-{pr}"),
            core,
            loader,
            unit,
        })
    }
}

fn is_offered(release: &Value, prereleases: bool) -> bool {
    let tag = release["tag_name"].as_str().unwrap_or_default();
    let is_prerelease = release["prerelease"] == true || tag.contains("-pre");
    tag.starts_with('v') && (prereleases || !is_prerelease)
}

/// Files for arm64 have it in their name, those for x86_64 do not.
fn for_this_cpu(name: &str) -> String {
    match cfg!(target_arch = "aarch64") {
        true => format!("{name}-arm64"),
        false => name.to_owned(),
    }
}

fn text(value: &Value, key: &str) -> Result<String, String> {
    let text = value[key].as_str().map(str::to_owned);
    text.ok_or(format!("GitHub's answer has no {key}"))
}

async fn testing_versions(
    client: &Client,
    identity: &Identity,
    place: &Place,
) -> Result<Value, String> {
    let url = format!("{}/repos/{}/pulls?state=open", place.api, identity.repo);
    let pulls = get_json(client, &url, &identity.user_agent).await?;
    let pulls = pulls.as_array().ok_or("GitHub sent no list")?;
    let versions = pulls.iter().map(|pr| {
        json!({
            "id": pr["number"], "name": pr["title"], "link": pr["html_url"], "head_sha": pr["head"]["sha"],
        })
    });
    Ok(versions.collect())
}

// ---- downloading ----

struct Progress<'a> {
    updater: &'a Updater,
    total: u64,
    received: u64,
    percent: u64,
}

impl<'a> Progress<'a> {
    fn new(updater: &'a Updater, total: u64) -> Self {
        Self {
            updater,
            total: total.max(1),
            received: 0,
            percent: 0,
        }
    }

    fn add(&mut self, bytes: usize) {
        self.received += bytes as u64;
        let percent = (self.received * 100 / self.total).min(100);
        if percent != self.percent {
            self.percent = percent;
            let event = "updater/update_download_percentage";
            self.updater.manager.event(event, json!([percent]));
        }
    }
}

async fn get(
    client: &Client,
    url: &str,
    agent: &str,
    mut received: impl FnMut(usize),
) -> Result<(StatusCode, Vec<u8>), String> {
    let address = Url::parse(url).ok_or(format!("{url} is not an address the core can use"))?;
    let mut headers = HeaderMap::new();
    if let Ok(agent) = HeaderValue::from_str(agent) {
        headers.insert(header::USER_AGENT, agent);
    }
    headers.insert(header::ACCEPT, HeaderValue::from_static("*/*"));
    let version = HeaderValue::from_static("2022-11-28");
    headers.insert("x-github-api-version", version);
    let stalled = |_| "the server stopped answering".to_owned();
    let reply = client.send(Method::GET, address, headers, Default::default());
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
    Ok((reply.status, data))
}

async fn get_json(client: &Client, url: &str, agent: &str) -> Result<Value, String> {
    let (status, data) = get(client, url, agent, |_| {}).await?;
    if status == 403 || status == 429 {
        return Err("GitHub allows no more requests for now, try again in an hour".into());
    }
    if status != 200 {
        return Err(format!("GitHub answered {status}"));
    }
    serde_json::from_slice(&data).map_err(|e| format!("GitHub's answer is not readable: {e}"))
}

async fn download(
    client: &Client,
    url: &str,
    agent: &str,
    progress: &mut Progress<'_>,
) -> Result<Vec<u8>, String> {
    match get(client, url, agent, |bytes| progress.add(bytes)).await? {
        (status, data) if status == 200 => Ok(data),
        (status, _) => Err(format!("the download failed: {status}")),
    }
}

fn from_zip(zip: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(zip)).map_err(|e| e.to_string())?;
    let mut file = zip.by_name(name).map_err(|e| e.to_string())?;
    let mut data = vec![];
    file.read_to_end(&mut data).map_err(|e| e.to_string())?;
    Ok(data)
}

/// The service file of `version` (a tag or a commit), so it always fits the programs.
async fn unit(
    client: &Client,
    identity: &Identity,
    place: &Place,
    version: &str,
) -> Result<Option<String>, String> {
    if place.keep_unit {
        return Ok(None);
    }
    let url = format!("{}/{}/{version}/dist/{UNIT}", place.raw, identity.repo);
    let (status, data) = get(client, &url, &identity.user_agent, |_| {}).await?;
    let unit = String::from_utf8_lossy(&data);
    if status != 200 || !unit.contains("[Service]") || !unit.contains("ExecStart=") {
        return Err(format!(
            "the service file could not be downloaded: {status}"
        ));
    }
    Ok(Some(unit.replace("${HOMEBREW_FOLDER}", &place.homebrew)))
}

// ---- replacing ----

const FILES: [&str; 4] = [CORE, LOADER, UNIT, VERSION]; // in the order of `Place::files`

async fn put_in_place(place: &Arc<Place>, build: Build) -> Result<(), String> {
    let result = async {
        let writing = tokio::task::spawn_blocking({
            let place = place.clone();
            move || write_new(&place, build)
        });
        let written = writing.await.map_err(|e| e.to_string())?;
        written.map_err(|e| format!("cannot write the new version: {e}"))?;
        if run("getenforce", &[]).await.is_ok_and(|s| s == "Enforcing") {
            let (core, loader) = (new_file(place, CORE), new_file(place, LOADER));
            let (core, loader) = (core.to_string_lossy(), loader.to_string_lossy());
            run("chcon", &["-t", "bin_t", &core, &loader]).await?;
        }
        replace(place).map_err(|e| format!("cannot replace the installed version: {e}"))
    }
    .await;
    if result.is_err() {
        for name in FILES {
            let _ = fs::remove_file(new_file(place, name));
        }
    }
    result
}

/// Next to the file it will replace, so that is one step.
fn new_file(place: &Place, name: &str) -> PathBuf {
    match name {
        UNIT => place.unit.with_extension("service.new"),
        _ => place.file(&format!("{name}.new")),
    }
}

fn write_new(place: &Place, build: Build) -> io::Result<()> {
    for (name, data, mode) in [
        (CORE, Some(build.core), 0o755),
        (LOADER, Some(build.loader), 0o755),
        (UNIT, build.unit.map(String::into_bytes), 0o644),
        (VERSION, Some(build.version.into_bytes()), 0o644),
    ] {
        let path = new_file(place, name);
        remove(&path)?; // of an update that was cut off
        let Some(data) = data else { continue };
        let mut file = fs::File::create_new(&path)?;
        io::Write::write_all(&mut file, &data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        file.sync_all()?;
    }
    Ok(())
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Puts every `.new` file in place and keeps what was there as `.prev`; when one fails, the old ones are back.
fn replace(place: &Place) -> io::Result<()> {
    let files = place.files();
    for (file, prev) in &files {
        remove(prev)?;
        if file.exists() {
            // a copy for the service file: its folder can be another file system
            fs::hard_link(file, prev).or_else(|_| fs::copy(file, prev).map(drop))?;
        }
    }
    let moved = files.iter().zip(FILES).try_for_each(|((file, _), name)| {
        let new = new_file(place, name);
        match new.exists() {
            true => fs::rename(new, file),
            false => Ok(()),
        }
    });
    if moved.is_err() {
        put_back(place)?;
    }
    moved
}

fn put_back(place: &Place) -> io::Result<()> {
    for (file, prev) in place.files() {
        if prev.exists() {
            fs::rename(&prev, &file).or_else(|_| {
                fs::copy(&prev, &file)?;
                fs::remove_file(&prev)
            })?;
        }
    }
    Ok(())
}

// ---- the first start of the new version ----

async fn restart(place: &Place) -> Result<(), String> {
    place.systemctl(&["daemon-reload"]).await?;
    place.systemctl(&["restart", "--no-block", SERVICE]).await
}

/// Starts this version's core again next to the service, to restart that and watch it. Without `systemd-run` the
/// service only restarts, as in Decky.
async fn watch_from_outside(place: &Place, version: &str) -> Result<(), String> {
    let core = place.file(&format!("{CORE}.prev"));
    let args = [
        "--collect",
        "--unit=decky-reloaded-update",
        "--description=DeckyReloaded update",
        &core.to_string_lossy(),
        "--watch-update",
        version,
        &place.dir.to_string_lossy(),
        &place.unit.to_string_lossy(),
        &place.systemctl,
        &place.address,
        &place.steady.to_string(),
        &place.patience.to_string(),
    ];
    match run(&place.systemd_run, &args).await {
        Ok(_) => Ok(()),
        Err(e) => {
            eprintln!("core: nobody watches the new version start: {e}");
            restart(place).await
        }
    }
}

/// `drl-core --watch-update …`: what `watch_from_outside` starts.
pub async fn watch(args: &[String]) -> Result<(), String> {
    let [version, dir, unit, systemctl, address, steady, patience] = args else {
        return Err("wrong arguments".into());
    };
    let number = |text: &String| text.parse().map_err(|_| format!("{text} is not a number"));
    let place = Place {
        dir: dir.into(),
        unit: unit.into(),
        homebrew: String::new(),
        keep_unit: false,
        systemctl: systemctl.clone(),
        systemd_run: String::new(),
        address: address.clone(),
        api: String::new(),
        raw: String::new(),
        nightly: String::new(),
        steady: number(steady)?,
        patience: number(patience)?,
    };
    place.systemctl(&["daemon-reload"]).await?;
    let restarted = place.systemctl(&["restart", SERVICE]).await;
    if let Err(e) = &restarted {
        eprintln!("core: {e}");
    }
    if restarted.is_ok() && starts(&place).await {
        eprintln!("core: {version} works");
        return Ok(());
    }
    eprintln!("core: {version} does not start, going back to the version before");
    let _ = place.systemctl(&["stop", SERVICE]).await;
    put_back(&place).map_err(|e| format!("cannot put the old version back: {e}"))?;
    fs::write(place.file(FAILED), version).map_err(|e| e.to_string())?;
    let _ = place.systemctl(&["reset-failed", SERVICE]).await; // else systemd can refuse to start it again
    place.systemctl(&["daemon-reload"]).await?;
    place.systemctl(&["start", SERVICE]).await
}

/// Whether the loader answers for a while without a break: one that crashes again and again also answers now and then.
async fn starts(place: &Place) -> bool {
    let mut in_a_row = 0;
    for _ in 0..place.patience {
        let answer = tokio::time::timeout(Duration::from_secs(2), answers(&place.address)).await;
        in_a_row = match answer {
            Ok(Ok(true)) => in_a_row + 1,
            _ => 0,
        };
        if in_a_row >= place.steady {
            return true;
        }
        // systemd has given up on it, so waiting longer only leaves the user without plugins
        if place.systemctl(&["is-failed", SERVICE]).await.is_ok() {
            return false;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    false
}

/// The backend answers this one, through the core, once all plugins are loaded.
async fn answers(address: &str) -> io::Result<bool> {
    let mut stream = tokio::net::TcpStream::connect(address).await?;
    let request =
        format!("GET /auth/token HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut status = [0; 12];
    stream.read_exact(&mut status).await?;
    Ok(status.ends_with(b" 200"))
}
