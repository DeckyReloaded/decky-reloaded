//! Updates of the loader itself (docs/design/installer.md, "Loader updates"). Everything is downloaded and checked
//! before anything is replaced. The version that did the update then watches the new one start, as a separate service,
//! and puts itself back when that fails: nothing in the new version has to work for this.

use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::github::{Answer, Github, request, server};
use crate::installer::check_hash;
use crate::manager::Manager;
use crate::net::Client;
use crate::plugins::lock;
use crate::requests::Identity;
use crate::routes::{self, RouteError};
use crate::signature;
use crate::system::{has_systemd, run};

const SERVICE: &str = "decky-reloaded";
const CORE: &str = "drl-core";
const UNIT: &str = "decky-reloaded.service";
/// The link to the version in use, in one of two folders: the other one has the version before, or a new one until it
/// is in use. Changing the link is one step, so there is always a whole version.
const APP: &str = "app";
const SLOTS: [&str; 2] = ["app-a", "app-b"];
/// The file in a version that names the Python it runs with.
const PYTHON: &str = "python";
/// Where the Pythons are: on SteamOS `/var` is too small for two of them, and `/opt` is on the big partition. Where `/opt`
/// is read-only (Armada) the installer puts them in `/var/opt` instead (dist/decky-reloaded.sh, `find_pythons`).
pub const PYTHONS: &str = "/opt/decky-reloaded";
const PYTHONS_ELSEWHERE: &str = "/var/opt/decky-reloaded";

pub fn pythons() -> PathBuf {
    let opt = Path::new(PYTHONS);
    if opt.is_dir() || !Path::new(PYTHONS_ELSEWHERE).is_dir() {
        opt.into()
    } else {
        PYTHONS_ELSEWHERE.into()
    }
}
/// The version that did not start, until the panel has said so.
pub(crate) const FAILED: &str = ".update-failed";
/// Names the folder with the version kept to switch back to (docs/design/rescue.md).
const PREVIOUS: &str = "previous";
/// A version that has it can switch back by itself, also offline: only such a version is kept.
const SCRIPT: &str = "decky-reloaded.sh";
/// Held by whatever changes the folders of the versions: the core's update until its watcher runs, the watcher until it
/// has decided, and the installer (dist/decky-reloaded.sh, `slot_lock`).
#[cfg_attr(not(unix), allow(dead_code))]
const SLOTS_LOCK: &str = ".slots.lock";
/// More than the watcher takes to decide about a new version.
const TRIAL: Duration = Duration::from_secs(10 * 60);
const FIRST_CHECK: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// Where the loader is installed and who it asks for new versions; tests use their own.
#[derive(Clone, Debug)]
pub struct Place {
    /// The folder with the program: `app` and what it leads to.
    pub dir: PathBuf,
    pub pythons: PathBuf,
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
    pub web: String,
    pub nightly: String,
    /// The public key releases are signed with, PEM (`signature::RELEASE_KEY`).
    pub release_key: String,
    /// The new version must answer this many seconds in a row ...
    pub steady: u32,
    /// ... within this many.
    pub patience: u32,
}

impl Place {
    /// `None`: not started as a systemd service of its own, so the core cannot update it.
    pub fn from_env(address: &str) -> Option<Self> {
        let var = |name: &str| std::env::var(name).ok();
        if !has_systemd() {
            return None;
        }
        Some(Self {
            dir: std::env::current_dir().ok()?,
            pythons: pythons(),
            unit: Path::new("/etc/systemd/system").join(UNIT),
            homebrew: var("UNPRIVILEGED_PATH")?,
            keep_unit: var("KEEP_SYSTEMD_SERVICE").is_some_and(|v| v == "1"),
            systemctl: "systemctl".into(),
            systemd_run: "systemd-run".into(),
            address: address.to_owned(),
            api: server("https://api.github.com"),
            web: server("https://github.com"),
            nightly: server("https://nightly.link"),
            release_key: signature::RELEASE_KEY.into(),
            steady: 10,
            patience: 90,
        })
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// The folder in use and the other one.
    fn slots(&self) -> [&'static str; 2] {
        let used = fs::read_link(self.file(APP)).unwrap_or_default();
        match used == Path::new(SLOTS[1]) {
            true => [SLOTS[1], SLOTS[0]],
            false => SLOTS,
        }
    }

    /// The version before is still there, to go back to. Not for long: when the device is turned off in the middle,
    /// nobody watches the new version any more.
    pub fn on_trial(&self) -> bool {
        let switched = fs::symlink_metadata(self.file(APP)).and_then(|link| link.modified());
        let age = switched.map(|at| at.elapsed().unwrap_or_default());
        age.is_ok_and(|age| age < TRIAL)
            && SLOTS.iter().all(|slot| self.file(slot).is_dir())
            && !self.file(PREVIOUS).exists() // a kept version is not one to go back to by itself
    }

    /// The version kept to switch back to, when it is whole: its version (`?`: unknown).
    pub(crate) fn kept(&self) -> Option<String> {
        let slot = fs::read_to_string(self.file(PREVIOUS)).ok()?;
        let slot = SLOTS.into_iter().find(|s| *s == slot.trim())?;
        let python = fs::read_to_string(self.file(slot).join(PYTHON)).ok()?;
        let whole =
            self.file(slot).join(SCRIPT).is_file() && self.pythons.join(python.trim()).is_dir();
        whole.then(|| packed_version(&self.file(slot)).unwrap_or_else(|| "?".into()))
    }

    /// `None`: another change of the versions' folders is under way. `wait`: until it is over.
    pub(crate) fn lock_slots(&self, wait: bool) -> Option<SlotsLock> {
        #[cfg(unix)]
        {
            use nix::fcntl::{Flock, FlockArg};
            let mut options = fs::OpenOptions::new();
            options.create(true).truncate(false).write(true);
            let file = options.open(self.file(SLOTS_LOCK)).ok()?;
            let how = match wait {
                true => FlockArg::LockExclusive,
                false => FlockArg::LockExclusiveNonblock,
            };
            Flock::lock(file, how).ok()
        }
        #[cfg(not(unix))]
        {
            let _ = wait;
            Some(SlotsLock)
        }
    }

    /// The service file of the version before, until the new one works.
    fn old_unit(&self) -> PathBuf {
        self.file(&format!("{UNIT}.prev"))
    }

    async fn systemctl(&self, args: &[&str]) -> Result<(), String> {
        run(&self.systemctl, args).await.map(drop)
    }
}

#[cfg(unix)]
pub(crate) type SlotsLock = nix::fcntl::Flock<fs::File>;
#[cfg(not(unix))]
pub(crate) struct SlotsLock;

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
    pub(crate) github: Github,
}

/// A new version, checked and ready to be put in place.
struct Build {
    version: String,
    /// The packed program.
    app: Vec<u8>,
    /// The packed Python and its name, unless it is there already.
    python: Option<(String, Vec<u8>)>,
}

impl Updater {
    pub fn new(manager: Manager, place: Option<Place>) -> Self {
        Self {
            github: Github::new(manager.clone(), place.as_ref()),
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

    /// Where the loader is installed; `None`: the core cannot change its versions (no systemd).
    pub(crate) fn place(&self) -> Option<Arc<Place>> {
        self.place.clone()
    }

    pub(crate) fn is_updating(&self) -> bool {
        lock(&self.state).updating
    }

    /// What the loader itself takes on the disk; empty: it was not installed.
    pub(crate) fn folders(&self) -> Vec<PathBuf> {
        let place = self.place.iter();
        place
            .flat_map(|place| [place.dir.clone(), place.pythons.clone()])
            .collect()
    }

    fn known(&self) -> Option<(Identity, Arc<Place>)> {
        Some((self.manager.identity()?, self.place.clone()?))
    }

    // ---- routes ----

    /// The answer to a call that needs no waiting; `None`: not one, or one to refuse.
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

    /// Starts a call that is answered later; `false`: not one, or one to refuse.
    pub(crate) fn later(
        &self,
        client: &Client,
        route: &str,
        args: &[Value],
    ) -> Option<routes::Answer> {
        let route = route.strip_prefix("updater/")?;
        let (identity, place) = self.known()?;
        let known = match (route, args) {
            ("check_for_updates" | "do_update" | "get_testing_versions", []) => true,
            ("do_restart" | "do_shutdown", []) => true,
            ("download_testing_version", [pr, Value::String(_)]) => pr.is_i64(),
            _ => false,
        };
        if !known {
            return None;
        }
        let (me, client) = (self.clone(), client.clone());
        let (route, args) = (route.to_owned(), args.to_vec());
        Some(Box::pin(async move {
            let result = match route.as_str() {
                "check_for_updates" => me.check(&client, &identity, &place).await,
                "get_testing_versions" => {
                    testing_versions(&me.github, &client, &identity, &place).await
                }
                "do_restart" => restart(&place).await.map(|()| Value::Null),
                "do_shutdown" => {
                    let args = ["stop", "--no-block", SERVICE];
                    place.systemctl(&args).await.map(|()| Value::Null)
                }
                _ => me.update(&client, &identity, &place, &args).await,
            };
            result.map_err(|message| {
                eprintln!("core: {route}: {message}");
                RouteError {
                    name: "UpdateError",
                    message,
                }
            })
        }))
    }

    fn info(&self, identity: &Identity) -> Value {
        let state = lock(&self.state);
        let pr = Some(&identity.pr).filter(|pr| !pr.is_empty());
        json!({
            "current": identity.version, "repo": identity.repo, "gitBranch": identity.branch, "gitPR": pr,
            "remote": state.newest, "all": state.all,
            // after a switch from beta to stable: the newest is a step back, not an update
            "older": state.newest["tag_name"].as_str().is_some_and(|newest| is_older(newest, &identity.version)),
            "updatable": !["unknown", "dev"].contains(&identity.version.as_str()), "supported": true,
        })
    }

    async fn check(
        &self,
        client: &Client,
        identity: &Identity,
        place: &Place,
    ) -> Result<Value, String> {
        // first: Decky's testing channel becomes stable also when GitHub cannot be reached
        let prereleases = self.wants_prereleases(&identity.version)?;
        let url = format!("{}/repos/{}/releases", place.api, identity.repo);
        let releases = get_json(&self.github, client, &url).await?;
        let releases = releases.as_array().ok_or("GitHub sent no list")?;
        let mut all: Vec<Value> = releases
            .iter()
            .filter(|release| is_offered(release, prereleases))
            .cloned()
            .collect();
        // the highest number, not the last published: a fix for an old version must not take beta users back
        all.sort_by_key(|release| {
            std::cmp::Reverse(version_key(
                release["tag_name"].as_str().unwrap_or_default(),
            ))
        });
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
        match channel(&self.manager, version) {
            None | Some(0) => Ok(false),
            Some(1) => Ok(true),
            Some(TESTING) => {
                // Decky's nightly channel, from a folder copied from Decky: stable until there is one here
                if let Some(Err(e)) = self.manager.settings(|s| s.set("branch", 0.into())) {
                    eprintln!("core: cannot write the update channel: {e}");
                }
                Ok(false)
            }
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
            let _slots = place.lock_slots(false).ok_or(
                "DeckyReloaded is being changed by its installer or the rescue page, try again in a few minutes",
            )?;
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
        let assets = release["assets"].as_array();
        let files = wanted(place, assets)?;
        let mut progress = Progress::new(self, files.iter().map(|f| f.size).sum());
        let mut signed = vec![];
        for name in [signature::SUMS, signature::SIGNATURE] {
            let asset = assets
                .into_iter()
                .flatten()
                .find(|asset| asset["name"] == name);
            let asset = asset.ok_or(format!("the release is not signed: it has no {name}"))?;
            let url = text(asset, "browser_download_url")?;
            let file = download(client, &url, &identity.user_agent, &mut progress).await;
            signed.push(file.map_err(|e| format!("{name}: {e}"))?);
        }
        let sums = signature::signed_sums(&place.release_key, &signed[0], &signed[1])?;
        let mut data = vec![];
        for File { name, asset, size } in &files {
            let hash = sums
                .get(*name)
                .ok_or(format!("{name} is not in the signed checksums"))?;
            let url = text(asset, "browser_download_url")?;
            enough_room(place, name, *size)?;
            let file = download(client, &url, &identity.user_agent, &mut progress).await;
            let file = file.map_err(|e| format!("{name}: {e}"))?;
            check_hash(&file, hash).map_err(|e| format!("{name}: {e}"))?;
            data.push((name.to_string(), file));
        }
        Build::new(version, data)
    }

    /// What GitHub built for a commit of a pull request. These builds are not signed, so a release build refuses them
    /// (docs/design/installer.md, "Signed releases").
    async fn testing_build(
        &self,
        client: &Client,
        identity: &Identity,
        place: &Place,
        pr: &Value,
        commit: &str,
    ) -> Result<Build, String> {
        if !cfg!(debug_assertions) {
            return Err(
                "builds of pull requests are not signed, only releases can be installed".into(),
            );
        }
        let is_commit = commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_commit {
            return Err(format!("\"{commit}\" is not a commit"));
        }
        let (repo, agent) = (&identity.repo, &identity.user_agent);
        let actions = format!("{}/repos/{repo}/actions", place.api);
        let runs = get_json(
            &self.github,
            client,
            &format!("{actions}/runs?head_sha={commit}"),
        )
        .await?;
        let run = runs["workflow_runs"].as_array().and_then(|runs| {
            let mut runs = runs.iter();
            runs.find(|r| r["name"] == WORKFLOW && r["conclusion"] == "success")
        });
        let run = run.and_then(|run| run["id"].as_u64());
        let run = run.ok_or(format!("{WORKFLOW} has not built this commit"))?;
        let url = format!("{actions}/runs/{run}/artifacts");
        let artifacts = get_json(&self.github, client, &url).await?;
        let files = wanted(place, artifacts["artifacts"].as_array())?;
        let mut progress = Progress::new(self, files.iter().map(|f| f.size).sum());
        let mut data = vec![];
        for File { name, asset, size } in &files {
            let id = asset["id"].as_u64().ok_or("GitHub's answer has no id")?;
            enough_room(place, name, *size)?;
            let url = format!("{}/{repo}/actions/artifacts/{id}.zip", place.nightly);
            let zip = download(client, &url, agent, &mut progress).await;
            let zip = zip.map_err(|e| format!("{name}: {e}"))?;
            let file = from_zip(&zip, name).map_err(|e| format!("{name}: {e}"))?;
            data.push((name.to_string(), file));
        }
        Build::new(&format!("PR-{pr}"), data)
    }
}

impl Build {
    /// `files`: what `wanted` asked for.
    fn new(version: &str, files: Vec<(String, Vec<u8>)>) -> Result<Self, String> {
        let mut files = files.into_iter();
        Ok(Self {
            version: version.to_owned(),
            app: files.next().ok_or("no files")?.1,
            python: files.next(),
        })
    }
}

/// The workflow that builds what `wanted` looks for.
const WORKFLOW: &str = "Builder";

struct File<'a> {
    name: &'a str,
    asset: &'a Value,
    size: u64,
}

/// The end of the names of files for this CPU.
fn packed_for() -> String {
    let cpu = match cfg!(target_arch = "aarch64") {
        true => "arm64",
        false => "x86_64",
    };
    format!("-{cpu}.tar.gz")
}

/// What an update has to download for this CPU (scripts/pack.sh): the program, and its Python when that is not there yet.
fn wanted<'a>(place: &Place, assets: Option<&'a Vec<Value>>) -> Result<Vec<File<'a>>, String> {
    let end = packed_for();
    let find = |start: &str| {
        let mut files = assets.into_iter().flatten().filter_map(|asset| {
            let size = [&asset["size"], &asset["size_in_bytes"]];
            let name = asset["name"].as_str()?;
            let matches = name.starts_with(start) && name.ends_with(&end);
            let size = size.iter().find_map(|s| s.as_u64()).unwrap_or(0);
            matches.then_some(File { name, asset, size })
        });
        files.next().ok_or(format!("{start}…{end} not found"))
    };
    let (app, python) = (find("decky-reloaded")?, find("python-")?);
    let there = python.name.strip_suffix(&end).unwrap_or(python.name);
    Ok(match place.pythons.join(there).exists() {
        true => vec![app],
        false => vec![app, python],
    })
}

/// Before anything is downloaded; unpacked the files are about three times as large.
fn enough_room(place: &Place, name: &str, size: u64) -> Result<(), String> {
    #[cfg(unix)]
    {
        let dir = match name.starts_with("python-") {
            true => place.pythons.as_path(),
            false => place.dir.as_path(),
        };
        let there = dir.ancestors().find(|d| d.exists()).unwrap_or(dir);
        let free = nix::sys::statvfs::statvfs(there).map_err(|e| e.to_string())?;
        #[allow(clippy::useless_conversion)] // not the same type on every CPU
        let free = u64::from(free.blocks_available()) * u64::from(free.fragment_size());
        if free < size * 4 {
            return Err(format!(
                "not enough free space in {}: {} MB more are needed",
                there.display(),
                (size * 4 - free).div_ceil(1_000_000)
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = (place, name, size);
    Ok(())
}

/// `v1.0.0-rc.2`, `v0.2.0-pre1` and `0.1.0` in order: numbers first, a prerelease before its release. `None` for anything
/// else (`dev`, a pull request's build), which sorts below every version.
fn version_key(version: &str) -> Option<(u64, u64, u64, u64)> {
    let version = version.strip_prefix('v').unwrap_or(version);
    let (base, pre) = match version.split_once('-') {
        Some((base, pre)) => {
            let number = pre.strip_prefix("rc").or(pre.strip_prefix("pre"))?;
            (base, number.trim_start_matches('.').parse().ok()?)
        }
        None => (version, u64::MAX),
    };
    let mut numbers = base.split(['.', '+']).map(str::parse::<u64>);
    Some((
        numbers.next()?.ok()?,
        numbers.next()?.ok()?,
        numbers.next()?.ok()?,
        pre,
    ))
}

/// Anything that is no version is never older.
pub(crate) fn is_older(tag: &str, version: &str) -> bool {
    version_key(tag)
        .zip(version_key(version))
        .is_some_and(|(tag, version)| tag < version)
}

fn is_prerelease_tag(tag: &str) -> bool {
    tag.contains("-pre") || tag.contains("-rc")
}

fn is_offered(release: &Value, prereleases: bool) -> bool {
    let tag = release["tag_name"].as_str().unwrap_or_default();
    let is_prerelease = release["prerelease"] == true || is_prerelease_tag(tag);
    tag.starts_with('v') && (prereleases || !is_prerelease)
}

fn text(value: &Value, key: &str) -> Result<String, String> {
    let text = value[key].as_str().map(str::to_owned);
    text.ok_or(format!("GitHub's answer has no {key}"))
}

async fn testing_versions(
    github: &Github,
    client: &Client,
    identity: &Identity,
    place: &Place,
) -> Result<Value, String> {
    let url = format!("{}/repos/{}/pulls?state=open", place.api, identity.repo);
    let pulls = get_json(github, client, &url).await?;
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

async fn get_json(github: &Github, client: &Client, url: &str) -> Result<Value, String> {
    let Answer { status, data, .. } = github.get(client, url, None).await?;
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
    let mut headers = HeaderMap::new();
    if let Ok(agent) = HeaderValue::from_str(agent) {
        headers.insert(header::USER_AGENT, agent);
    }
    headers.insert(header::ACCEPT, HeaderValue::from_static("*/*"));
    let received = |bytes| progress.add(bytes);
    let answer = request(client, Method::GET, url, headers, String::new(), received).await?;
    match answer.status {
        StatusCode::OK => Ok(answer.data),
        status => Err(format!("the download failed: {status}")),
    }
}

fn from_zip(zip: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(zip)).map_err(|e| e.to_string())?;
    let mut file = zip.by_name(name).map_err(|e| e.to_string())?;
    let mut data = vec![];
    file.read_to_end(&mut data).map_err(|e| e.to_string())?;
    Ok(data)
}

// ---- replacing ----

async fn put_in_place(place: &Arc<Place>, build: Build) -> Result<(), String> {
    let [used, new] = place.slots();
    let result = async {
        // the version kept goes only now, when a whole new one is here: a failed download leaves it
        let _ = fs::remove_file(place.file(PREVIOUS));
        unpack(place, place.file(new), &build.app).await?;
        // The signed checksums do not name a version: an old signed build under a new tag would be taken for it
        if !build.version.starts_with("PR-") {
            let packed = packed_version(&place.file(new));
            if packed.as_deref() != Some(build.version.trim_start_matches('v')) {
                return Err(format!(
                    "the release {} holds version {}",
                    build.version,
                    packed.as_deref().unwrap_or("unknown")
                ));
            }
        }
        let python = fs::read_to_string(place.file(new).join(PYTHON));
        let python = python.map_err(|e| format!("the new version names no Python: {e}"))?;
        let used_python = fs::read_to_string(place.file(used).join(PYTHON)).unwrap_or_default();
        let needed = [used_python.trim(), python.trim()];
        for entry in fs::read_dir(&place.pythons).into_iter().flatten().flatten() {
            if !needed.iter().any(|name| entry.file_name() == *name) {
                let _ = fs::remove_dir_all(entry.path()); // the kept version's
            }
        }
        let python = place.pythons.join(python.trim());
        if let Some((name, packed)) = &build.python
            && name.strip_suffix(&packed_for()) == python.file_name().and_then(|n| n.to_str())
        {
            fs::create_dir_all(&place.pythons).map_err(|e| e.to_string())?;
            let half = python.with_extension("new");
            let unpacked = match unpack(place, half.clone(), packed).await {
                Ok(()) => fs::rename(&half, &python).map_err(|e| e.to_string()),
                Err(e) => Err(e),
            };
            if unpacked.is_err() {
                let _ = fs::remove_dir_all(&half);
            }
            unpacked?;
        }
        if !python.is_dir() {
            return Err(format!("the new version needs {}", python.display()));
        }
        if run("getenforce", &[]).await.is_ok_and(|s| s == "Enforcing") {
            let core = place.file(new).join(CORE);
            run("chcon", &["-t", "bin_t", &core.to_string_lossy()]).await?;
        }
        replace(place, new).map_err(|e| format!("cannot replace the installed version: {e}"))
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_dir_all(place.file(new));
    }
    result
}

/// The version an unpacked build was made as (scripts/pack.sh writes it into `backend/decky_loader-<version>.dist-info`).
fn packed_version(app: &Path) -> Option<String> {
    let backend = fs::read_dir(app.join("backend")).ok()?;
    let info = backend.flatten().find(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.starts_with("decky_loader-") && name.ends_with(".dist-info")
    })?;
    let metadata = fs::read_to_string(info.path().join("METADATA")).ok()?;
    metadata
        .lines()
        .find_map(|line| line.strip_prefix("Version: "))
        .map(|version| version.trim().to_owned())
}

/// The one folder in a packed file, as `dir`.
async fn unpack(place: &Place, dir: PathBuf, packed: &[u8]) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("cannot write the new version: {e}");
    let file = place.file("update.tar.gz");
    let done = async {
        match fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(failed(&e)),
            _ => {}
        }
        fs::create_dir(&dir).map_err(|e| failed(&e))?;
        fs::write(&file, packed).map_err(|e| failed(&e))?;
        let (file, dir) = (file.to_string_lossy(), dir.to_string_lossy());
        let args = [
            "-xzf",
            &file,
            "-C",
            &dir,
            "--strip-components=1",
            "--no-same-owner",
        ];
        run("tar", &args).await.map_err(|e| failed(&e))?;
        // what is on the disk must be whole before anything leads there
        run("sync", &["-f", &dir]).await.map(drop)
    };
    let done = done.await;
    let _ = fs::remove_file(&file);
    done
}

/// Puts the version in `slot` in use, and its service file unless that is the user's own.
fn replace(place: &Place, slot: &str) -> io::Result<()> {
    let old = place.old_unit();
    if place.keep_unit {
        let _ = fs::remove_file(&old);
    } else {
        let unit = fs::read_to_string(place.file(slot).join(UNIT))?;
        fs::copy(&place.unit, &old)?;
        write_unit(place, &unit.replace("${HOMEBREW_FOLDER}", &place.homebrew))?;
    }
    let used = use_slot(place, slot);
    if used.is_err() {
        put_unit_back(place)?;
    }
    used
}

/// In one step: a full disk must not leave half of it.
fn write_unit(place: &Place, text: &str) -> io::Result<()> {
    let new = place.unit.with_extension("service.new");
    fs::write(&new, text)?;
    fs::rename(&new, &place.unit)
}

fn use_slot(place: &Place, slot: &str) -> io::Result<()> {
    let link = place.file("app.new");
    let _ = fs::remove_file(&link);
    #[cfg(unix)]
    std::os::unix::fs::symlink(slot, &link)?;
    #[cfg(not(unix))]
    let _ = slot;
    fs::rename(&link, place.file(APP))
}

fn put_unit_back(place: &Place) -> io::Result<()> {
    let old = place.old_unit();
    if old.exists() {
        write_unit(place, &fs::read_to_string(&old)?)?;
        fs::remove_file(&old)?;
    }
    Ok(())
}

fn put_back(place: &Place) -> io::Result<()> {
    let [new, old] = place.slots();
    use_slot(place, old)?;
    let _ = fs::remove_dir_all(place.file(new)); // first: the disk may be full
    put_unit_back(place)?;
    clean_up(place, false);
    Ok(())
}

/// Removes what is not needed. With `keep` the other version stays as `previous`, to switch back to, when it can do
/// that itself (docs/design/rescue.md); only a version that ran is kept, so never after a failure.
fn clean_up(place: &Place, keep: bool) {
    let [used, other] = place.slots();
    let Ok(python) = fs::read_to_string(place.file(used).join(PYTHON)) else {
        return;
    };
    let _ = fs::remove_file(place.old_unit());
    let other_python = fs::read_to_string(place.file(other).join(PYTHON)).ok();
    let other_python = other_python.filter(|_| keep && place.file(other).join(SCRIPT).is_file());
    let kept = other_python.is_some() && fs::write(place.file(PREVIOUS), other).is_ok();
    if !kept {
        let _ = fs::remove_file(place.file(PREVIOUS));
        let _ = fs::remove_dir_all(place.file(other));
    }
    let needed = [
        Some(python.trim()),
        other_python.as_deref().map(str::trim).filter(|_| kept),
    ];
    for entry in fs::read_dir(&place.pythons).into_iter().flatten().flatten() {
        if !needed
            .iter()
            .flatten()
            .any(|name| entry.file_name() == *name)
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

// ---- the first start of the new version ----

async fn restart(place: &Place) -> Result<(), String> {
    place.systemctl(&["daemon-reload"]).await?;
    place.systemctl(&["restart", "--no-block", SERVICE]).await
}

/// Starts this version's core again next to the service, to restart that and watch it. Without `systemd-run` the
/// service only restarts, as in Decky.
async fn watch_from_outside(place: &Place, version: &str) -> Result<(), String> {
    let [_, old] = place.slots();
    let core = place.file(old).join(CORE);
    let args = [
        "--collect",
        "--unit=decky-reloaded-update",
        "--description=DeckyReloaded update",
        &core.to_string_lossy(),
        "--watch-update",
        version,
        &place.dir.to_string_lossy(),
        &place.pythons.to_string_lossy(),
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
    let [
        version,
        dir,
        pythons,
        unit,
        systemctl,
        address,
        steady,
        patience,
    ] = args
    else {
        return Err("wrong arguments".into());
    };
    let number = |text: &String| text.parse().map_err(|_| format!("{text} is not a number"));
    let place = Place {
        dir: dir.into(),
        pythons: pythons.into(),
        unit: unit.into(),
        homebrew: String::new(),
        keep_unit: false,
        systemctl: systemctl.clone(),
        systemd_run: String::new(),
        address: address.clone(),
        api: String::new(),
        web: String::new(),
        nightly: String::new(),
        release_key: String::new(),
        steady: number(steady)?,
        patience: number(patience)?,
    };
    place.systemctl(&["daemon-reload"]).await?;
    let restarted = place.systemctl(&["restart", SERVICE]).await;
    if let Err(e) = &restarted {
        eprintln!("core: {e}");
    }
    // the core that started this held it until it stopped; nothing else takes it while this unit runs
    let _slots = place.lock_slots(true);
    if restarted.is_ok() && starts(&place).await {
        eprintln!("core: {version} works");
        clean_up(&place, true);
        return Ok(());
    }
    eprintln!("core: {version} does not start, going back to the version before");
    let _ = place.systemctl(&["stop", SERVICE]).await;
    // whatever fails here, a loader that starts is better than none
    if let Err(e) = put_back(&place) {
        eprintln!("core: cannot put the old version back: {e}");
    }
    if let Err(e) = fs::write(place.file(FAILED), version) {
        eprintln!("core: cannot note that {version} failed: {e}");
    }
    let _ = place.systemctl(&["reset-failed", SERVICE]).await; // else systemd can refuse to start it again
    if let Err(e) = place.systemctl(&["daemon-reload"]).await {
        eprintln!("core: {e}");
    }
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

/// Answered once all plugins are loaded.
async fn answers(address: &str) -> io::Result<bool> {
    let mut stream = tokio::net::TcpStream::connect(address).await?;
    let request =
        format!("GET /auth/token HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut status = [0; 12];
    stream.read_exact(&mut status).await?;
    Ok(status.ends_with(b" 200"))
}

/// The update channel from the settings; the first time the one this version belongs to, as in Decky.
/// Decky's nightly channel; not here before the public start.
const TESTING: i64 = 2;

pub(crate) fn channel(manager: &Manager, version: &str) -> Option<i64> {
    manager.settings(|s| match s.get("branch").and_then(Value::as_i64) {
        Some(branch) if branch != -1 => branch,
        _ => {
            let branch = i64::from(version.starts_with('v') && is_prerelease_tag(version));
            if let Err(e) = s.set("branch", branch.into()) {
                eprintln!("core: cannot write the update channel: {e}");
            }
            branch
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{is_older, packed_version, version_key};

    #[test]
    fn the_version_a_build_was_packed_as() {
        let app = std::env::temp_dir().join(format!("drl-packed-version-{}", std::process::id()));
        let info = app.join("backend/decky_loader-1.0.0-rc.1.dist-info");
        std::fs::create_dir_all(&info).unwrap();
        assert_eq!(packed_version(&app), None);
        std::fs::write(
            info.join("METADATA"),
            "Metadata-Version: 2.1\nName: decky_loader\nVersion: 1.0.0-rc.1\n",
        )
        .unwrap();
        assert_eq!(packed_version(&app).as_deref(), Some("1.0.0-rc.1"));
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn a_stable_version_before_the_installed_beta_is_older() {
        assert!(is_older("v0.1.0", "v0.2.0-pre1"));
        assert!(is_older("v0.2.0-pre1", "v0.2.0"));
        assert!(is_older("v0.2.0-pre1", "0.2.0-pre2"));
        assert!(is_older("v0.9.9", "v0.10.0"));
        assert!(!is_older("v0.2.0", "v0.2.0-pre1"));
        assert!(!is_older("v0.2.0", "v0.2.0"));
        assert!(!is_older("v0.1.0", "0.1.0.post5.dev0+g1234567")); // a build after the tag is no newer version
        assert!(!is_older("v0.1.0", "dev"));
        assert!(!is_older("nightly", "v0.2.0"));
        assert!(is_older("v1.0.0-rc.2", "v1.0.0"));
        assert!(is_older("v1.0.0-rc.2", "v1.0.0-rc.10"));
        assert!(is_older("v0.9.0", "v1.0.0-rc.1"));
        assert!(!is_older("v1.0.0", "v1.0.0-rc.3"));
        assert_eq!(version_key("v1.0.0-beta.1"), None);
    }
}
