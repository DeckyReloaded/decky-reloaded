//! Updates of the loader itself (docs/design/installer.md, "Loader updates"). Everything is downloaded and checked
//! before anything is replaced. The version that did the update then watches the new one start, as a separate service,
//! and puts itself back when that fails: nothing in the new version has to work for this.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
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
/// The versions that are not put in by themselves when the panel does not work with Steam, one per line: tried so once, or
/// the user went back from them (also dist/decky-reloaded.sh, `note_left`).
const TRIED: &str = ".tried-for-steam";
/// Names the folder with the version kept to switch back to (docs/design/rescue.md).
const PREVIOUS: &str = "previous";
/// There from the change to another version until that one is kept or given up.
const ON_TRIAL: &str = "trial";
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
/// A message waits for the check when the panel does not work with Steam.
const FIX_CHECK: Duration = Duration::from_secs(30);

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
    /// The public keys releases are signed with, PEM (`signature::RELEASE_KEY`).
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
        let unit = Path::new("/etc/systemd/system").join(UNIT);
        Some(Self {
            dir: std::env::current_dir().ok()?,
            pythons: pythons(),
            keep_unit: keeps_own_unit(&unit),
            unit,
            homebrew: var("UNPRIVILEGED_PATH")?,
            systemctl: "systemctl".into(),
            systemd_run: "systemd-run".into(),
            address: address.to_owned(),
            api: server("https://api.github.com"),
            web: server("https://github.com"),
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

    /// Somebody watches the new version, to put the one before back. Not for long: when the device is turned off in the
    /// middle, nobody does any more.
    pub fn on_trial(&self) -> bool {
        let since = fs::metadata(self.file(ON_TRIAL)).and_then(|file| file.modified());
        since.is_ok_and(|since| since.elapsed().unwrap_or_default() < TRIAL)
    }

    /// The version kept to switch back to, when it is whole: its version (`?`: unknown).
    pub(crate) fn kept(&self) -> Option<String> {
        let slot = fs::read_to_string(self.file(PREVIOUS)).ok()?;
        // the one in use: turned off right before the change to another version
        let slot = Some(self.slots()[1]).filter(|other| *other == slot.trim())?;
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

    /// Whether the file `name` has a line with `version`; the installer writes it without the `v` of the tag.
    fn lists(&self, name: &str, version: &str) -> bool {
        let text = fs::read_to_string(self.file(name)).unwrap_or_default();
        let plain = |version: &str| version.trim().trim_start_matches('v').to_owned();
        text.lines().any(|line| plain(line) == plain(version))
    }

    /// Whether `version` is not one to put in by itself (any more), or did not start.
    fn tried(&self, version: &str) -> bool {
        self.lists(TRIED, version) || self.lists(FAILED, version)
    }

    fn note_tried(&self, version: &str) -> io::Result<()> {
        if self.lists(TRIED, version) {
            return Ok(());
        }
        let mut options = fs::OpenOptions::new();
        let mut file = options.create(true).append(true).open(self.file(TRIED))?;
        file.write_all(format!("{version}\n").as_bytes())?;
        file.sync_all()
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
    /// The first of `all`.
    newest: Option<Release>,
    /// As GitHub sent them, for the panel.
    all: Vec<Value>,
    /// Whether `all` was read with prereleases.
    prereleases: Option<bool>,
    updating: bool,
}

/// What is used of GitHub's answer about a release.
#[derive(Clone, Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
}

/// What there is for a panel that does not work with this Steam.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fix {
    /// A newer version, not tried yet.
    Version(String),
    NotYet,
    /// GitHub did not answer, or the version could not be installed.
    Unknown,
    /// The user turned off looking for updates.
    Off,
}

/// Why a version was not put in.
#[derive(Debug)]
pub(crate) enum Failure {
    /// A game runs, or something else changes the versions.
    NotNow(String),
    /// A file of the release did not come.
    Download(String),
    /// Another try would end the same way.
    Other(String),
}

impl<T: Into<String>> From<T> for Failure {
    fn from(message: T) -> Self {
        Self::Other(message.into())
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::NotNow(message) | Self::Download(message) | Self::Other(message)) = self;
        f.write_str(message)
    }
}

/// Asks whether a version nobody asked for may still be put in now.
pub(crate) type MayStart<'a> =
    &'a (dyn Fn() -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> + Sync + 'a);

async fn ask(may_start: Option<MayStart<'_>>) -> Result<(), Failure> {
    match may_start {
        Some(may_start) if !may_start().await => Err(Failure::NotNow(
            "not now, a game was started or Steam is busy".into(),
        )),
        _ => Ok(()),
    }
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
                if me.checks_by_itself()
                    && let Some((identity, place)) = me.known()
                    && let Err(e) = me.check(&client, &identity, &place).await
                {
                    eprintln!("core: could not check for updates: {e}");
                }
                tokio::time::sleep(CHECK_EVERY).await;
            }
        });
    }

    fn checks_by_itself(&self) -> bool {
        let on = self.manager.settings(|s| s.get("updateAutoCheck").cloned());
        on != Some(Some(Value::Bool(false)))
    }

    /// The newest version of the user's channel the last check found, when it is newer than this one.
    pub(crate) fn newer(&self) -> Option<String> {
        let version = self.manager.identity()?.version;
        let newest = lock(&self.state).newest.as_ref()?.tag_name.clone();
        is_older(&version, &newest).then_some(newest)
    }

    /// A version to put in without asking, because the panel does not work with this Steam.
    pub(crate) fn fix(&self) -> Option<String> {
        let place = self.place.as_ref()?;
        self.newer()
            .filter(|version| self.checks_by_itself() && !place.tried(version))
    }

    /// The usual check, at once.
    pub(crate) async fn look_for_fix(&self, client: &Client) -> Fix {
        if !self.checks_by_itself() {
            return Fix::Off;
        }
        let Some((identity, place)) = self.known() else {
            return Fix::Unknown;
        };
        let checking = tokio::time::timeout(FIX_CHECK, self.check(client, &identity, &place));
        let checked = match checking.await {
            Ok(checked) => checked.map(drop),
            Err(_) => Err(format!("no answer in {FIX_CHECK:?}")),
        };
        if let Err(e) = &checked {
            eprintln!("core: could not check for updates: {e}");
        }
        match self.fix() {
            Some(version) => Fix::Version(version),
            None if checked.is_ok() => Fix::NotYet,
            None => Fix::Unknown,
        }
    }

    /// Puts in what `fix` found, as an update by hand. The only attempt for that version, unless its files did not come
    /// or `may_start` said no.
    pub(crate) async fn install_fix(
        &self,
        client: &Client,
        version: &str,
        may_start: MayStart<'_>,
    ) -> Result<(), Failure> {
        let (identity, place) = self.known().ok_or("not installed")?;
        let done = self
            .update(client, &identity, &place, Some(may_start))
            .await;
        if let Err(Failure::Other(_)) = &done {
            let _ = place.note_tried(version);
        }
        done.map(drop)
    }

    /// Something changes the installed version, or it has not shown yet that it works.
    pub(crate) fn is_busy(&self) -> bool {
        let place = self.place.as_ref();
        self.is_updating()
            || place.is_some_and(|place| place.on_trial() || place.lock_slots(false).is_none())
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
            // plugins ask it for Decky's version, as they read `DECKY_VERSION`
            ("updater/get_version_info", []) => {
                let identity = self.known()?.0;
                let mut info = self.info(&identity);
                info["current"] = identity.decky.into();
                Some(Ok(info))
            }
            ("drl/version_info", []) => Some(Ok(self.info(&self.known()?.0))),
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
        let route = route.to_owned();
        Some(Box::pin(async move {
            let result = match route.as_str() {
                "check_for_updates" => me.check(&client, &identity, &place).await,
                // Decky's routes for builds of pull requests, which are not signed: there are none here
                "get_testing_versions" => Ok(json!([])),
                "download_testing_version" => Err(
                    "builds of pull requests are not signed, only releases can be installed".into(),
                ),
                "do_restart" => restart(&place).await.map(|()| Value::Null),
                "do_shutdown" => {
                    let args = ["stop", "--no-block", SERVICE];
                    place.systemctl(&args).await.map(|()| Value::Null)
                }
                _ => {
                    let done = me.update(&client, &identity, &place, None).await;
                    done.map_err(|e| e.to_string())
                }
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
            "remote": state.all.first(), "all": state.all,
            // after a switch from beta to stable: the newest is a step back, not an update
            "older": state.newest.as_ref().is_some_and(|newest| is_older(&newest.tag_name, &identity.version)),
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
        let switched = {
            let mut state = lock(&self.state);
            let before = state.prereleases.replace(prereleases);
            let switched = before.is_some_and(|before| before != prereleases);
            if switched {
                // the other channel's version is not one to install any more, also when GitHub does not answer now
                state.newest = None;
                state.all.clear();
            }
            switched
        };
        let releases = self.releases(client, identity, place).await;
        if switched && releases.is_err() {
            self.manager.event("loader/notify_updates", json!([]));
        }
        let mut releases = releases?;
        releases.retain(|(release, _)| is_offered(release, prereleases));
        // the highest number, not the last published: a fix for an old version must not take beta users back
        releases.sort_by_key(|(release, _)| std::cmp::Reverse(version_key(&release.tag_name)));
        {
            let mut state = lock(&self.state);
            // else the channel was switched meanwhile, and that check has the answer
            if state.prereleases == Some(prereleases) {
                state.newest = releases.first().map(|(release, _)| release.clone());
                state.all = releases.into_iter().map(|(_, sent)| sent).collect();
            }
        }
        self.manager.event("loader/notify_updates", json!([]));
        Ok(self.info(identity))
    }

    /// All releases, each also as GitHub sent it.
    async fn releases(
        &self,
        client: &Client,
        identity: &Identity,
        place: &Place,
    ) -> Result<Vec<(Release, Value)>, String> {
        let url = format!("{}/repos/{}/releases", place.api, identity.repo);
        let sent: Vec<Value> = get_json(&self.github, client, &url).await?;
        let read = sent.into_iter().map(|sent| {
            let release = Release::deserialize(&sent);
            Ok((release.map_err(not_readable)?, sent))
        });
        read.collect()
    }

    /// The setting `branch`; not set yet: as the installed version is.
    fn wants_prereleases(&self, version: &str) -> Result<bool, String> {
        match channel(&self.manager, version) {
            None | Some(0) => Ok(false),
            Some(1) => Ok(true),
            Some(TESTING) => {
                // Decky's nightly channel, from a folder copied from Decky
                if let Some(Err(e)) = self.manager.settings(|s| s.set("branch", 0.into())) {
                    eprintln!("core: cannot write the update channel: {e}");
                }
                Ok(false)
            }
            Some(_) => Err("no valid branch found".into()),
        }
    }

    // ---- updating ----

    async fn update(
        &self,
        client: &Client,
        identity: &Identity,
        place: &Arc<Place>,
        may_start: Option<MayStart<'_>>,
    ) -> Result<Value, Failure> {
        if std::mem::replace(&mut lock(&self.state).updating, true) {
            return Err(Failure::NotNow("an update is already running".into()));
        }
        let done = async {
            let _slots = place.lock_slots(false).ok_or_else(|| Failure::NotNow(
                "DeckyReloaded is being changed by its installer or the rescue page, try again in a few minutes".into(),
            ))?;
            let build = self.newest_build(client, identity, place).await?;
            let version = build.version.clone();
            ask(may_start).await?;
            if is_older(&version, &identity.version)
                && let Err(e) = place.note_tried(&identity.version)
            {
                eprintln!("core: cannot note that {} was left: {e}", identity.version);
            }
            put_in_place(place, build, may_start).await?;
            eprintln!("core: updated to {version}, restarting");
            self.manager.event("updater/finish_download", json!([]));
            watch_from_outside(place, &version).await.map_err(Failure::from)
        }
        .await;
        lock(&self.state).updating = false;
        if done.is_err() {
            // whoever started it: the panel shows the progress of every update
            self.manager.event("updater/update_failed", json!([]));
        }
        done.map(|()| Value::Null)
    }

    async fn newest_build(
        &self,
        client: &Client,
        identity: &Identity,
        place: &Place,
    ) -> Result<Build, Failure> {
        let release = lock(&self.state).newest.clone();
        let Release {
            tag_name: version,
            assets,
            ..
        } = release.ok_or("no new version is known, check for updates first")?;
        let files = wanted(place, &assets)?;
        let mut progress = Progress::new(self, files.iter().map(|f| f.size).sum());
        let mut signed = vec![];
        for name in [signature::SUMS, signature::SIGNATURE] {
            let asset = assets.iter().find(|asset| asset.name == name);
            let asset = asset.ok_or(format!("the release is not signed: it has no {name}"))?;
            let url = &asset.browser_download_url;
            let file = download(client, url, &identity.user_agent, &mut progress).await;
            signed.push(file.map_err(|e| Failure::Download(format!("{name}: {e}")))?);
        }
        let sums = signature::signed_sums(&place.release_key, &signed[0], &signed[1])?;
        let mut data = vec![];
        for asset in files {
            let name = &asset.name;
            let hash = sums
                .get(name)
                .ok_or(format!("{name} is not in the signed checksums"))?;
            let url = &asset.browser_download_url;
            enough_room(place, name, asset.size)?;
            let file = download(client, url, &identity.user_agent, &mut progress).await;
            let file = file.map_err(|e| Failure::Download(format!("{name}: {e}")))?;
            check_hash(&file, hash).map_err(|e| format!("{name}: {e}"))?;
            data.push((name.clone(), file));
        }
        Ok(Build::new(&version, data)?)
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

/// The end of the names of files for this CPU.
fn packed_for() -> String {
    let cpu = match cfg!(target_arch = "aarch64") {
        true => "arm64",
        false => "x86_64",
    };
    format!("-{cpu}.tar.gz")
}

/// What an update has to download for this CPU (scripts/pack.sh): the program, and its Python when that is not there yet.
fn wanted<'a>(place: &Place, assets: &'a [Asset]) -> Result<Vec<&'a Asset>, String> {
    let end = packed_for();
    let find = |start: &str| {
        let mut assets = assets.iter();
        let found = assets.find(|a| a.name.starts_with(start) && a.name.ends_with(&end));
        found.ok_or(format!("{start}…{end} not found"))
    };
    let (app, python) = (find("decky-reloaded")?, find("python-")?);
    let there = python.name.strip_suffix(&end).unwrap_or(&python.name);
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

/// `v1.0.0-pre.2`, `v0.2.0-pre1` and `0.1.0` in order: numbers first, a prerelease before its release. `None` for anything
/// else (`dev`, a pull request's build), which sorts below every version.
fn version_key(version: &str) -> Option<(u64, u64, u64, u64)> {
    let version = version.strip_prefix('v').unwrap_or(version);
    let (base, pre) = match version.split_once('-') {
        Some((base, pre)) => {
            let number = pre.strip_prefix("pre")?;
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
fn is_older(tag: &str, version: &str) -> bool {
    version_key(tag)
        .zip(version_key(version))
        .is_some_and(|(tag, version)| tag < version)
}

fn is_prerelease_tag(tag: &str) -> bool {
    tag.contains("-pre")
}

fn is_offered(release: &Release, prereleases: bool) -> bool {
    let tag = &release.tag_name;
    let is_prerelease = release.prerelease || is_prerelease_tag(tag);
    tag.starts_with('v') && !release.draft && (prereleases || !is_prerelease)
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

/// The rescue page has its own text for it.
pub(crate) const GITHUB_LIMIT: &str =
    "GitHub allows no more requests for now, try again in an hour";

fn not_readable(e: serde_json::Error) -> String {
    format!("GitHub's answer is not readable: {e}")
}

async fn get_json<T: DeserializeOwned>(
    github: &Github,
    client: &Client,
    url: &str,
) -> Result<T, String> {
    let Answer { status, data, .. } = github.get(client, url, None).await?;
    if status == 403 || status == 429 {
        return Err(GITHUB_LIMIT.into());
    }
    if status != 200 {
        return Err(format!("GitHub answered {status}"));
    }
    serde_json::from_slice(&data).map_err(not_readable)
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

// ---- replacing ----

/// Renamed first: a delete that is cut off leaves no half of the folder under its name. What it leaves is not needed
/// either, so the next update removes it.
fn remove_whole(dir: &Path) {
    let mut removed = dir.as_os_str().to_owned();
    removed.push(".removed");
    let _ = fs::remove_dir_all(&removed);
    if let Err(e) = fs::rename(dir, &removed).and_then(|()| fs::remove_dir_all(&removed))
        && e.kind() != io::ErrorKind::NotFound
    {
        eprintln!("core: cannot remove {}: {e}", dir.display());
    }
}

async fn put_in_place(
    place: &Arc<Place>,
    build: Build,
    may_start: Option<MayStart<'_>>,
) -> Result<(), Failure> {
    let [used, new] = place.slots();
    let result: Result<(), Failure> = async {
        // the version kept goes only now, when a whole new one is here: a failed download leaves it
        let _ = fs::remove_file(place.file(PREVIOUS));
        unpack(place, place.file(new), &build.app).await?;
        // The signed checksums do not name a version: an old signed build under a new tag would be taken for it
        let packed = packed_version(&place.file(new));
        if packed.as_deref() != Some(build.version.trim_start_matches('v')) {
            return Err(format!(
                "the release {} holds version {}",
                build.version,
                packed.as_deref().unwrap_or("unknown")
            )
            .into());
        }
        let python = fs::read_to_string(place.file(new).join(PYTHON));
        let python = python.map_err(|e| format!("the new version names no Python: {e}"))?;
        let used_python = fs::read_to_string(place.file(used).join(PYTHON)).unwrap_or_default();
        let needed = [used_python.trim(), python.trim()];
        for entry in fs::read_dir(&place.pythons).into_iter().flatten().flatten() {
            if !needed.iter().any(|name| entry.file_name() == *name) {
                remove_whole(&entry.path()); // the kept version's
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
            let pythons = place.pythons.to_string_lossy();
            run("sync", &["-f", &pythons]).await?; // the new name too
        }
        if !python.is_dir() {
            return Err(format!("the new version needs {}", python.display()).into());
        }
        if run("getenforce", &[]).await.is_ok_and(|s| s == "Enforcing") {
            let core = place.file(new).join(CORE);
            run("chcon", &["-t", "bin_t", &core.to_string_lossy()]).await?;
        }
        ask(may_start).await?; // unpacking takes a while too
        if may_start.is_some() {
            // Without this note it could be tried again and again. Not before: a device turned off while it unpacks has
            // not tried it
            let noted = place.note_tried(&build.version);
            noted.map_err(|e| format!("cannot note the attempt: {e}"))?;
        }
        replace(place, new).map_err(|e| format!("cannot replace the installed version: {e}"))?;
        Ok(())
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

/// Does the service file say that it is the user's own? The file and not the environment, like the installer: Armada sets
/// the variable for Decky Loader's service, and our second name is the name of that one.
fn keeps_own_unit(unit: &Path) -> bool {
    fs::read_to_string(unit).is_ok_and(|text| {
        text.lines()
            .any(|line| line.starts_with("Environment=KEEP_SYSTEMD_SERVICE=1"))
    })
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
    let used = note_version_before(place).and_then(|()| use_slot(place, slot));
    if used.is_err() {
        end_trial(place);
        let _ = fs::remove_file(place.file(PREVIOUS));
        put_unit_back(place)?;
    }
    used
}

/// The version in use ran: until the new one works, the rescue page and the installer can switch back to it, also when
/// the device is turned off now and nobody watches the new one any more.
fn note_version_before(place: &Place) -> io::Result<()> {
    let mut file = fs::File::create(place.file(PREVIOUS))?;
    file.write_all(place.slots()[0].as_bytes())?;
    file.sync_all()?;
    fs::write(place.file(ON_TRIAL), "")
}

fn end_trial(place: &Place) {
    let _ = fs::remove_file(place.file(ON_TRIAL));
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
    end_trial(place);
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
            remove_whole(&entry.path());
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
/// systemd can have it back between two questions, so only answers with the same token count: each start makes a new one.
async fn starts(place: &Place) -> bool {
    let mut in_a_row = 0;
    let mut before = None;
    for _ in 0..place.patience {
        let answer = tokio::time::timeout(Duration::from_secs(2), token(&place.address)).await;
        let token = answer.ok().and_then(Result::ok).flatten();
        in_a_row = match token {
            Some(_) if token == before => in_a_row + 1,
            Some(_) => 1,
            None => 0,
        };
        before = token;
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
async fn token(address: &str) -> io::Result<Option<Vec<u8>>> {
    let mut stream = tokio::net::TcpStream::connect(address).await?;
    let request =
        format!("GET /auth/token HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut answer = vec![];
    stream.take(64 * 1024).read_to_end(&mut answer).await?;
    let ready = answer.get(..12).is_some_and(|s| s.ends_with(b" 200"));
    let body = answer.windows(4).position(|end| end == b"\r\n\r\n");
    Ok(body.filter(|_| ready).map(|at| answer.split_off(at + 4)))
}

/// Decky's nightly channel; not here.
const TESTING: i64 = 2;

/// The update channel from the settings; the first time the one this version belongs to, as in Decky.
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
    use super::{is_older, keeps_own_unit, packed_version, version_key};

    #[test]
    fn only_the_service_file_says_that_it_is_the_users_own() {
        let unit = std::env::temp_dir().join(format!("drl-own-unit-{}", std::process::id()));
        assert!(!keeps_own_unit(&unit));
        std::fs::write(&unit, include_str!("../../../dist/decky-reloaded.service")).unwrap();
        assert!(!keeps_own_unit(&unit));
        std::fs::write(&unit, "[Service]\nEnvironment=KEEP_SYSTEMD_SERVICE=1\n").unwrap();
        assert!(keeps_own_unit(&unit));
        std::fs::remove_file(&unit).unwrap();
    }

    #[test]
    fn the_version_a_build_was_packed_as() {
        let app = std::env::temp_dir().join(format!("drl-packed-version-{}", std::process::id()));
        let info = app.join("backend/decky_loader-1.0.0-pre.1.dist-info");
        std::fs::create_dir_all(&info).unwrap();
        assert_eq!(packed_version(&app), None);
        std::fs::write(
            info.join("METADATA"),
            "Metadata-Version: 2.1\nName: decky_loader\nVersion: 1.0.0-pre.1\n",
        )
        .unwrap();
        assert_eq!(packed_version(&app).as_deref(), Some("1.0.0-pre.1"));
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
        assert!(is_older("v1.0.0-pre.2", "v1.0.0"));
        assert!(is_older("v1.0.0-pre.2", "v1.0.0-pre.10"));
        assert!(is_older("v0.9.0", "v1.0.0-pre.1"));
        assert!(!is_older("v1.0.0", "v1.0.0-pre.3"));
        assert_eq!(version_key("v1.0.0-beta.1"), None);
    }
}
