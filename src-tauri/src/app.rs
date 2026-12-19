//! The commands the interface calls, and the state behind them. Anything that decides
//! whether a file may be written is worked out here again, never taken from the interface.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State as Tauri};
use tauri_plugin_updater::UpdaterExt;

use crate::{
    archive, browser,
    compat::{self, Env, Integrity, Level, Report, VodkaWord},
    defender,
    detect, downloads::{self, Downloads, Item},
    fsx,
    library::{self, Install, Library, Preview, Record},
    net::Net,
    plan::{self, Place, Plan},
    play, policy,
    runner::{self, FoundMod, Runner},
    saves,
    sets::{self, Sets},
    transfer,
    sources::{self, ModInfo, SourceInfo, facts::{self, Facts, IMAGE_HOSTS}, forge, gta6mods},
    txn::BackupSet,
};

const VISE: &str = "github:letilav0/vise";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub runner_exe: Option<PathBuf>,
    /// A separate native mod folder, when Vodka is set up to read one.
    pub mods_dir: Option<PathBuf>,
    pub game_dir: Option<PathBuf>,
    pub download_dir: PathBuf,
    pub onboarded: bool,
    pub sources_off: Vec<String>,
    /// Repositories the user added by link.
    pub links: Vec<ModInfo>,
    pub accent: String,
    pub reduce_motion: bool,
    pub sounds: bool,
    pub start_page: String,
    pub refresh_on_start: bool,
    /// Days to keep backups; 0 keeps them until deleted by hand.
    pub backup_days: u32,
    pub delete_after_install: bool,
    /// Install new Palm versions when the app starts.
    pub auto_update: bool,
    /// The program the Play button starts, when the user chose one.
    pub launcher_exe: Option<PathBuf>,
    /// Copy the game's saves before mods change.
    pub save_copies: bool,
    /// Mods saved for later, by uid.
    pub favourites: Vec<String>,
    /// The user's own notes on mods, by uid.
    pub notes: BTreeMap<String, String>,
    /// Time of the last crash report the user dismissed.
    pub seen_crash: u64,
    /// Other runners set up before, such as Shadder beside Vodka, with their own folders.
    pub targets: Vec<Target>,
    /// The Palm version whose release notes were last shown.
    pub seen_notes: String,
    /// Show the notice about game files each time Palm starts.
    pub startup_notice: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Target {
    pub exe: PathBuf,
    pub mods_dir: Option<PathBuf>,
    pub launcher_exe: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetInfo {
    exe: PathBuf,
    name: String,
    /// Mods Palm tracks there.
    mods: usize,
    current: bool,
    dir: Option<PathBuf>,
    version: Option<String>,
    running: bool,
    /// Where its native mods go.
    mods_dir: Option<PathBuf>,
    /// The game's save folder it uses, when there is one.
    saves: Option<PathBuf>,
    /// Why it cannot be used right now, such as a moved folder.
    error: Option<String>,
    /// Problems Palm found in its folder that stop mods loading.
    warnings: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            runner_exe: None,
            mods_dir: None,
            game_dir: None,
            download_dir: PathBuf::new(),
            onboarded: false,
            sources_off: vec![],
            links: vec![],
            accent: "sunset".into(),
            reduce_motion: false,
            sounds: true,
            start_page: "home".into(),
            refresh_on_start: true,
            backup_days: 0,
            delete_after_install: false,
            auto_update: true,
            launcher_exe: None,
            save_copies: true,
            favourites: vec![],
            notes: BTreeMap::new(),
            seen_crash: 0,
            targets: vec![],
            seen_notes: String::new(),
            startup_notice: true,
        }
    }
}

struct Staged {
    dir: PathBuf,
    info: ModInfo,
    version: Option<String>,
    asset: String,
    integrity: Integrity,
    place: Place,
    variant: Option<String>,
    replace_game: Option<bool>,
    download: Option<String>,
}

pub struct App {
    data: PathBuf,
    net: Arc<Net>,
    downloads: Arc<Downloads>,
    library: Library,
    settings: Mutex<Settings>,
    catalogue: Mutex<Vec<ModInfo>>,
    facts: Mutex<Facts>,
    learning: tokio::sync::Mutex<()>,
    staged: Mutex<HashMap<String, Staged>>,
    /// Held while files are being changed, so changes never overlap.
    busy: Mutex<()>,
    notice: Mutex<Option<String>>,
}

type Res<T> = std::result::Result<T, String>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn say(data: &Path, text: &str) {
    let path = data.join("palm.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = fs::rename(&path, data.join("palm.old.log"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {text}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

/// Run file work off the interface thread, one change at a time, and log failures.
async fn work<T: Send + 'static>(app: AppHandle, what: &'static str, f: impl FnOnce(&App) -> Result<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = app.state::<App>();
        let _one = lock(&s.busy);
        f(&s).map_err(|e| {
            say(&s.data, &format!("{what} 失败：{e:#}"));
            format!("{e:#}")
        })
    })
    .await
    .map_err(|e| format!("{what} 意外中止：{e}"))?
}

fn text(e: anyhow::Error) -> String {
    format!("{e:#}")
}

impl App {
    fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }
    fn save_settings(&self, s: Settings) -> Result<()> {
        fsx::write_json(&self.data.join("settings.json"), &s)?;
        *lock(&self.settings) = s;
        Ok(())
    }
    fn runner(&self) -> Result<Option<Runner>> {
        let s = self.settings();
        let Some(exe) = &s.runner_exe else { return Ok(None) };
        runner::inspect(exe, s.mods_dir.as_deref(), launcher().as_ref()).map(Some)
    }
    /// The current runner or one of the others set up before.
    fn runner_at(&self, exe: &Path) -> Result<Runner> {
        let s = self.settings();
        let extra = if s.runner_exe.as_deref().is_some_and(|e| runner::same_path(e, exe)) {
            s.mods_dir
        } else {
            s.targets.iter().find(|t| runner::same_path(&t.exe, exe)).context("Palm 不认识那个运行器。请先在「设置」中设置好它。")?.mods_dir.clone()
        };
        runner::inspect(exe, extra.as_deref(), launcher().as_ref())
    }
    /// Every runner set up, the current one first.
    fn targets(&self) -> Vec<TargetInfo> {
        let s = self.settings();
        let records = self.library.load().unwrap_or_default();
        s.runner_exe.iter().chain(s.targets.iter().map(|t| &t.exe)).enumerate().map(|(i, exe)| {
            let r = self.runner_at(exe);
            let ok = r.as_ref().ok();
            let dir = ok.map_or_else(|| exe.parent().unwrap_or(exe), |r| r.dir.as_path());
            TargetInfo {
                exe: exe.clone(),
                name: ok.map_or_else(
                    || runner::kind(exe).map_or_else(|| exe.file_stem().unwrap_or_default().to_string_lossy().into_owned(), |k| format!("{k}（未找到）")),
                    |r| r.name.clone(),
                ),
                mods: records.iter().filter(|x| runner::same_path(&x.runner_dir, dir)).count(),
                current: i == 0,
                dir: ok.map(|r| r.dir.clone()),
                version: ok.and_then(|r| r.version.clone()),
                running: ok.is_some_and(|r| r.running),
                mods_dir: ok.map(|r| r.native_dir.clone()),
                saves: ok.and_then(|r| self.titles(r).into_iter().next()).map(|t| t.join("saves")).filter(|p| p.is_dir()),
                warnings: ok.map(|r| r.warnings.clone()).unwrap_or_default(),
                error: r.err().map(text),
            }
        }).collect()
    }
    /// The runner, ready to be changed.
    fn idle_runner(&self) -> Result<Runner> {
        let r = self.runner()?.context("请先设置你的 Vodka 文件夹")?;
        ensure!(!r.running, "Vodka 正在运行。请先关闭游戏。");
        Ok(r)
    }
    /// The game folder, if it really holds the game.
    fn game_dir(&self) -> Option<PathBuf> {
        self.settings().game_dir.filter(|d| runner::validate_game(d).is_ok())
    }
    fn game_build(&self) -> Option<String> {
        runner::game_build(self.settings().game_dir.as_deref()?)
    }
    /// A mod from the catalogue, the user's links or the installed list.
    fn find(&self, uid: &str) -> Result<ModInfo> {
        if let Some(m) = lock(&self.catalogue).iter().find(|m| m.uid == uid) {
            return Ok(m.clone());
        }
        if let Some(m) = self.settings().links.into_iter().find(|m| m.uid == uid) {
            return Ok(m);
        }
        let rec = self.library.load()?.into_iter().find(|r| r.info.uid == uid);
        rec.map(|r| r.info).context("该模组已不在列表中。请刷新「发现」。")
    }
    fn with_env<T>(&self, f: impl FnOnce(&Env) -> Result<T>) -> Result<T> {
        let (runner, build, records) = (self.runner()?, self.game_build(), self.library.load()?);
        let found = runner.as_ref().map(runner::scan).unwrap_or_default();
        f(&Env::new(runner.as_ref(), build.as_deref(), &records, &found))
    }
    /// Discover promises mods that install, so a release that cannot leaves the list.
    fn take_off_list(&self, uid: &str, version: Option<String>) -> Result<()> {
        let mut all = lock(&self.facts);
        let f = all.entry(uid.into()).or_default();
        (f.files, f.bad) = (Some(false), version);
        fsx::write_json(&self.data.join("facts.json"), &*all)
    }
    fn launcher(&self, r: &Runner) -> Option<play::Launcher> {
        let s = self.settings();
        play::find(s.launcher_exe.as_deref(), r, launcher().as_ref(), &local(), s.game_dir.as_deref())
    }
    fn titles(&self, r: &Runner) -> Vec<PathBuf> {
        saves::folders(r, launcher().as_ref(), &local())
    }
    fn save_store(&self) -> PathBuf {
        self.data.join("saves")
    }
    /// Copy the saves before mods change. A failure is logged and never stops the change.
    fn keep_saves(&self, r: &Runner, why: &str) {
        if self.settings().save_copies
            && let Err(e) = saves::keep(&self.save_store(), &self.titles(r), why, false)
        {
            say(&self.data, &format!("备份存档失败：{e:#}"));
        }
    }
    fn drop_stage(&self, token: &str) {
        if let Some(s) = lock(&self.staged).remove(token) {
            let _ = fs::remove_dir_all(s.dir);
        }
    }
    fn review(&self, token: &str) -> Result<(Review, Runner)> {
        let staged = lock(&self.staged);
        let s = staged.get(token).context("本次检查已过期。请重新打开该模组。")?;
        self.with_env(|env| {
            let r = env.runner.context("请先设置你的 Vodka 文件夹")?.clone();
            let mut plan = plan::build(&s.dir, &r, s.variant.as_deref(), s.place)?;
            let game = self.game_dir();
            plan::game_archives(&mut plan, &s.dir, game.as_deref(), s.variant.as_deref(), s.replace_game)?;
            library::share_hook(&mut plan, &s.dir, &r, env.records, &s.info.uid)?;
            let targets = library::targets(&r, &plan, game.as_deref())?;
            let report = compat::full(
                &compat::Candidate { info: &s.info, plan: &plan, stage: &s.dir, targets: &targets, integrity: s.integrity },
                env,
            );
            let installed = env
                .records
                .iter()
                .find(|x| x.info.uid == s.info.uid && runner::same_path(&x.runner_dir, &r.dir))
                .map(|x| x.version.clone().unwrap_or_else(|| "未知版本".into()));
            let review = Review {
                token: token.into(),
                info: s.info.clone(),
                version: s.version.clone(),
                asset: s.asset.clone(),
                targets: targets.iter().map(|t| t.display().to_string()).collect(),
                plan,
                report,
                installed,
            };
            Ok((review, r))
        })
    }
}

fn local() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default()
}

fn launcher() -> Option<runner::LauncherConfig> {
    runner::launcher_config(Path::new(&std::env::var_os("APPDATA")?))
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    token: String,
    info: ModInfo,
    version: Option<String>,
    asset: String,
    plan: Plan,
    targets: Vec<String>,
    report: Report,
    /// Version already installed, when this is an update or reinstall.
    installed: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Boot {
    settings: Settings,
    version: &'static str,
    data_dir: PathBuf,
    runner: Option<Runner>,
    runner_error: Option<String>,
    launcher: Option<play::Launcher>,
    game_build: Option<String>,
    game_error: Option<String>,
    sources: Vec<SourceInfo>,
    notice: Option<String>,
    targets: Vec<TargetInfo>,
    /// Palm was updated since the release notes were last shown.
    show_notes: bool,
    /// The Windows account name, for the welcome on Home. Shown only inside the app.
    user_name: Option<String>,
}

/// The Windows account name with a capital first letter, so "josiah" greets as "Josiah".
fn user_name() -> Option<String> {
    let n = std::env::var("USERNAME").ok()?;
    let mut c = n.trim().chars();
    let first = c.next()?;
    Some(first.to_uppercase().chain(c).collect())
}

fn boot_now(s: &App) -> Boot {
    let settings = s.settings();
    let (runner, runner_error) = match s.runner() {
        Ok(r) => (r, None),
        Err(e) => (None, Some(text(e))),
    };
    Boot {
        version: env!("CARGO_PKG_VERSION"),
        data_dir: s.data.clone(),
        launcher: runner.as_ref().and_then(|r| s.launcher(r)),
        runner,
        runner_error,
        game_build: s.game_build(),
        game_error: settings.game_dir.as_deref().and_then(|d| runner::validate_game(d).err()).map(text),
        sources: sources::all().iter().map(|x| x.info()).collect(),
        notice: lock(&s.notice).clone(),
        targets: s.targets(),
        show_notes: settings.onboarded && settings.seen_notes != env!("CARGO_PKG_VERSION"),
        user_name: user_name(),
        settings,
    }
}

#[tauri::command(async)]
fn boot(s: Tauri<App>) -> Boot {
    let mut set = s.settings();
    let n = set.targets.len();
    let all: Vec<PathBuf> = set.runner_exe.iter().cloned().chain(set.targets.iter().map(|o| o.exe.clone())).collect();
    set.targets.retain(|t| !gone_twin(&t.exe, all.iter()));
    if set.targets.len() != n {
        let _ = s.save_settings(set);
    }
    boot_now(&s)
}

/// A runner whose exe is gone while another of its kind works, like Shadder v10 after v11 was set up.
fn gone_twin<'a>(exe: &Path, all: impl Iterator<Item = &'a PathBuf>) -> bool {
    let kind = runner::kind(exe);
    !exe.is_file() && kind.is_some() && all.filter(|o| o.is_file()).any(|o| runner::kind(o) == kind)
}

#[tauri::command(async)]
fn dismiss_notice(s: Tauri<App>) {
    *lock(&s.notice) = None;
}

#[tauri::command(async)]
fn save_settings(s: Tauri<App>, settings: Settings) -> Res<Boot> {
    let mut new = settings;
    (|| -> Result<()> {
        let old = s.settings();
        if let Some(e) = new.runner_exe.as_ref().filter(|e| old.runner_exe.as_ref() != Some(e)) {
            runner::inspect(e, None, None)?;
        }
        if let Some(d) = new.game_dir.as_ref().filter(|d| old.game_dir.as_ref() != Some(d)) {
            runner::validate_game(d)?;
        }
        if let Some(d) = new.mods_dir.as_ref().filter(|d| old.mods_dir.as_ref() != Some(d)) {
            ensure!(d.is_absolute() && d.is_dir(), "{} 不是 Palm 可以打开的文件夹", d.display());
            ensure!(!d.join(runner::GAME_EXE).exists(), "那是游戏本体的文件夹。请选择一个单独的模组文件夹。");
        }
        if let Some(p) = new.launcher_exe.as_ref().filter(|p| old.launcher_exe.as_ref() != Some(p)) {
            play::validate(p)?;
        }
        ensure!(new.download_dir.is_absolute(), "请为下载文件夹选择一个完整路径");
        fs::create_dir_all(&new.download_dir).with_context(|| format!("无法使用 {}", new.download_dir.display()))?;
        // Added through `add_link`, which checks them.
        new.links = old.links;
        // Switching runner keeps the old one, with its own folders, and brings back the new one's.
        new.targets = old.targets.clone();
        if new.runner_exe.as_ref() != old.runner_exe.as_ref() {
            let back = new.runner_exe.as_ref().and_then(|e| new.targets.iter().position(|t| runner::same_path(&t.exe, e)));
            let back = back.map(|i| new.targets.remove(i)).unwrap_or_default();
            (new.mods_dir, new.launcher_exe) = (back.mods_dir, back.launcher_exe);
            if let Some(exe) = old.runner_exe.clone() {
                new.targets.retain(|t| !runner::same_path(&t.exe, &exe));
                new.targets.insert(0, Target { exe, mods_dir: old.mods_dir.clone(), launcher_exe: old.launcher_exe.clone() });
            }
        }
        s.save_settings(new)
    })()
    .map_err(text)?;
    Ok(boot_now(&s))
}

#[tauri::command]
async fn find_folders() -> Res<detect::Found> {
    tauri::async_runtime::spawn_blocking(|| {
        let dir = |k: &str| std::env::var_os(k).map(PathBuf::from).unwrap_or_default();
        detect::run(&dir("LOCALAPPDATA"), &dir("APPDATA"), &detect::drives())
    })
    .await
    .map_err(|e| e.to_string())
}

#[derive(Serialize, Clone)]
pub struct Listed {
    #[serde(flatten)]
    info: ModInfo,
    vodka: VodkaWord,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceState {
    id: &'static str,
    count: usize,
    fetched_at: Option<u64>,
    stale: Option<String>,
    error: Option<String>,
}

#[derive(Serialize)]
pub struct Catalogue {
    mods: Vec<Listed>,
    sources: Vec<SourceState>,
}

/// Everything the active sources list, before the GTA VI check.
async fn gather(s: &App, fresh: bool) -> (Vec<ModInfo>, Vec<SourceState>) {
    let settings = s.settings();
    let mut mods: Vec<ModInfo> = settings.links.clone();
    let mut states = vec![];
    for src in sources::all() {
        let id = src.info().id;
        if settings.sources_off.iter().any(|o| o == id) {
            continue;
        }
        match src.list(&s.net, fresh).await {
            Ok(l) => {
                for m in l.mods.into_iter().filter(|m| !policy::unlisted(m)) {
                    // The first source to list a repository wins; PortWatch carries test results.
                    if !mods.iter().any(|o| o.uid == m.uid || gta6mods::same(&m, o)) {
                        mods.push(m);
                    }
                }
                states.push(SourceState { id, count: 0, fetched_at: Some(l.fetched_at), stale: l.stale, error: None });
            }
            Err(e) => {
                say(&s.data, &format!("来源 {id}：{e:#}"));
                states.push(SourceState { id, count: 0, fetched_at: None, stale: None, error: Some(text(e)) });
            }
        }
    }
    (mods, states)
}

/// What Discover shows: only listings proven to be GTA VI mods with a file Palm can install.
#[tauri::command]
async fn catalogue(s: Tauri<'_, App>, fresh: bool) -> Res<Catalogue> {
    let (mut mods, mut states) = gather(&s, fresh).await;
    {
        let facts = lock(&s.facts);
        mods.retain(|m| facts::verified(m, facts.get(&m.uid)));
        for m in &mut mods {
            if let Some(f) = facts.get(&m.uid).filter(|f| f.at > 1) {
                m.image.clone_from(&f.image);
            }
        }
    }
    for st in &mut states {
        st.count = mods.iter().filter(|m| m.source == st.id).count();
    }
    lock(&s.catalogue).clone_from(&mods);
    Ok(Catalogue {
        mods: mods.into_iter().map(|info| Listed { vodka: compat::vodka_word(&info), info }).collect(),
        sources: states,
    })
}

/// Check listings that are new or changed. Returns whether the catalogue may look different.
#[tauri::command]
async fn verify_listings(s: Tauri<'_, App>) -> Res<bool> {
    // Two runs at once would ask every question twice.
    let Ok(_one) = s.learning.try_lock() else { return Ok(false) };
    let (mods, _) = gather(&s, false).await;
    let known = lock(&s.facts).clone();
    let new = facts::learn(&s.net, &mods, &known).await;
    if new.is_empty() {
        return Ok(false);
    }
    let changed = new.iter().any(|(uid, f)| known.get(uid).is_none_or(|o| (o.vi, &o.image, o.files) != (f.vi, &f.image, f.files)));
    let mut all = lock(&s.facts);
    all.extend(new);
    fsx::write_json(&s.data.join("facts.json"), &*all).map_err(text)?;
    Ok(changed)
}

#[tauri::command]
async fn releases(s: Tauri<'_, App>, uid: String, fresh: bool) -> Res<Vec<forge::Release>> {
    let m = s.find(&uid).map_err(text)?;
    if m.repo.is_empty() && m.source == gta6mods::ID {
        return gta6mods::versions(&s.net, &m, fresh).await.map_err(text);
    }
    forge::releases(&s.net, &m, fresh).await.map_err(text)
}
#[tauri::command]
async fn readme(s: Tauri<'_, App>, uid: String) -> Res<String> {
    let m = s.find(&uid).map_err(text)?;
    forge::readme(&s.net, &m).await.map_err(text)
}

#[tauri::command(async)]
fn precheck(s: Tauri<App>, uid: String) -> Res<Report> {
    let m = s.find(&uid).map_err(text)?;
    s.with_env(|env| Ok(compat::before_download(&m, env))).map_err(text)
}

#[tauri::command]
async fn add_link(s: Tauri<'_, App>, link: String) -> Res<Listed> {
    let m = forge::from_link(&s.net, &link).await.map_err(text)?;
    if policy::unlisted(&m) {
        return Err("Palm 不支持这个仓库。".into());
    }
    let mut set = s.settings();
    let known = lock(&s.catalogue).iter().any(|o| o.uid == m.uid);
    if !known {
        set.links.push(m.clone());
        s.save_settings(set).map_err(text)?;
        lock(&s.catalogue).push(m.clone());
    }
    let info = s.find(&m.uid).map_err(text)?;
    Ok(Listed { vodka: compat::vodka_word(&info), info })
}

#[tauri::command(async)]
fn remove_link(s: Tauri<App>, uid: String) -> Res<()> {
    let mut set = s.settings();
    set.links.retain(|m| m.uid != uid);
    lock(&s.catalogue).retain(|m| m.uid != uid || m.source != "link");
    s.save_settings(set).map_err(text)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    /// The queued download, or nothing when it has to be done by hand.
    id: Option<String>,
    manual: Option<String>,
}

/// Queue a mod's download: the named file, or the best one for Vodka when none is named.
/// The address is always looked up here; the interface never supplies one.
#[tauri::command]
async fn download(s: Tauri<'_, App>, uid: String, tag: Option<String>, asset: Option<String>) -> Res<Started> {
    let m = s.find(&uid).map_err(text)?;
    if policy::unlisted(&m) {
        return Err(policy::refused(&m).unwrap_or("Palm 不支持这个模组。").into());
    }
    if m.repo.is_empty() {
        return Ok(Started { id: None, manual: Some("该网站允许人工下载，但不允许程序自动下载。".into()) });
    }
    let all = forge::releases(&s.net, &m, false).await.map_err(text)?;
    let (tag, a) = match (tag, asset) {
        (Some(tag), Some(asset)) => {
            let rel = all.into_iter().find(|r| r.tag == tag).ok_or("该发布版本已不存在。请刷新后重试。")?;
            (tag, rel.assets.into_iter().find(|a| a.name == asset).ok_or("该文件已不存在。请刷新后重试。")?)
        }
        _ => match forge::best(&all) {
            Some((r, a)) => (r.tag.clone(), a.clone()),
            None => {
                let why = match all.iter().flat_map(|r| &r.assets).next() {
                    Some(_) => "作者只提供了 Palm 无法自动安装的形式（例如安装程序）。",
                    None => "作者没有附带可供下载的文件。",
                };
                return Ok(Started { id: None, manual: Some(why.into()) });
            }
        },
    };
    if let Some(why) = a.unusable {
        return Err(why);
    }
    if policy::refused_files([a.name.as_str()].into_iter()).is_some() {
        return Err("Palm 不支持这个模组。".into());
    }
    let id = s.downloads.add(&s.settings().download_dir, m, Some(tag), a.name, a.url, a.size, a.sha256).map_err(text)?;
    Ok(Started { id: Some(id), manual: None })
}
#[tauri::command(async)]
fn list_downloads(s: Tauri<App>) -> Vec<Item> {
    s.downloads.list()
}

// Async so that starting a transfer has the runtime it needs.
#[tauri::command]
async fn download_action(s: Tauri<'_, App>, id: String, action: String) -> Res<()> {
    match action.as_str() {
        "start" => s.downloads.start(&id),
        "pause" => s.downloads.pause(&id),
        "cancel" => s.downloads.cancel(&id),
        "clear" => s.downloads.clear_done(false),
        "clear-files" => s.downloads.clear_done(true),
        _ => return Err("未知操作".into()),
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum From {
    Download(String),
    File(PathBuf),
    /// A file the user got from a listed mod's own page.
    Page { uid: String, path: PathBuf },
}

/// Unpack into a private staging folder and report on what is inside. Changes nothing else.
#[tauri::command]
async fn prepare(app: AppHandle, from: From) -> Res<Review> {
    work(app, "读取模组", move |s| {
        let (path, mut info, version, integrity, download) = match from {
            From::Download(id) => {
                let i = s.downloads.get(&id)?;
                ensure!(i.state == downloads::State::Done, "这个下载尚未完成");
                let integrity = match &i.sha256 {
                    Some(want) => {
                        ensure!(fsx::sha256_file(&i.path)?.eq_ignore_ascii_case(want), "文件在下载后被改动过。请重新下载。");
                        Integrity::Verified
                    }
                    None => Integrity::NoChecksum,
                };
                (i.path, i.info, i.version, integrity, Some(id))
            }
            From::Page { uid, path } => {
                let info = s.find(&uid)?;
                ensure!(!policy::unlisted(&info), "Palm 不支持这个模组。");
                let version = info.version.clone();
                (path, info, version, Integrity::Local, None)
            }
            From::File(path) => {
                let name = path.file_name().and_then(|n| n.to_str()).context("无法读取文件名")?;
                let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
                let version = plan::first_version(stem);
                // The same mod in a newer file should count as an update, so leave the version out.
                let cut = version.as_ref().and_then(|v| stem.find(v.as_str())).unwrap_or(stem.len());
                let title = stem[..cut].trim_end_matches(['v', 'V']).trim_end_matches(['-', '_', ' ', '.']);
                let title = if title.is_empty() { stem } else { title };
                let info = ModInfo {
                    uid: format!("file:{}", title.to_lowercase()),
                    source: "file".into(),
                    name: title.replace(['_', '-'], " "),
                    category: "unsorted".into(),
                    ..Default::default()
                };
                (path, info, version, Integrity::Local, None)
            }
        };
        if let Some(threat) = defender::scan(&path) {
            say(&s.data, &format!("{} 被 Windows 安全中心标记：{threat}", info.name));
            if let Some(id) = &download {
                let _ = fs::remove_file(&path);
                s.downloads.cancel(id);
                s.take_off_list(&info.uid, version.clone())?;
            }
            bail!("Windows 安全中心将此下载标记为 {threat}，因此 Palm 没有安装它。");
        }
        let token = format!("{}", chrono::Utc::now().timestamp_micros());
        let dir = s.data.join("staging").join(&token);
        let opened = archive::extract(&path, &dir).and_then(|_| {
            if info.source == "file" {
                name_from_contents(&dir, &mut info)?;
            }
            Ok(())
        });
        if let Err(e) = opened {
            let _ = fs::remove_dir_all(&dir);
            return Err(e);
        }
        let asset = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let from_source = download.is_some(); // a file the user picked may be the wrong one
        lock(&s.staged).insert(token.clone(), Staged { dir, info, version, asset, integrity, place: Place::Auto, variant: None, replace_game: None, download });
        let review = s.review(&token);
        if review.is_err() {
            s.drop_stage(&token);
        }
        let (r, _) = review?;
        if from_source && r.report.never_installable() {
            s.take_off_list(&r.info.uid, r.version.clone())?;
        }
        Ok(r)
    })
    .await
}

/// A file picked from disk says little; its mod.json or first heading may say more. The
/// heading also lets the policy check see what the mod calls itself.
fn name_from_contents(dir: &Path, info: &mut ModInfo) -> Result<()> {
    let files = fsx::walk(dir)?;
    let shallow = |want: &str| {
        files.iter().filter(|f| f.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case(want))).min_by_key(|f| f.matches('/').count())
    };
    if let Some(f) = shallow("readme.md").or_else(|| shallow("readme.txt")) {
        let body = String::from_utf8_lossy(&fs::read(dir.join(f))?).into_owned();
        if let Some(h) = body.lines().map(str::trim).find(|l| !l.is_empty()) {
            info.summary = h.trim_start_matches('#').trim().chars().take(200).collect();
        }
    }
    if files.iter().any(|f| f.to_lowercase().ends_with("vise-bundle.json")) {
        // One record for VISE however it arrives.
        (info.uid, info.name) = (VISE.into(), "VISE".into());
        info.category = "hooks".into();
    } else if let Some(f) = shallow("mod.json") {
        let m: serde_json::Value = fsx::read_json(&dir.join(f)).unwrap_or_default();
        if let Some(n) = m["name"].as_str().filter(|n| !n.trim().is_empty()) {
            info.name = n.chars().take(80).collect();
        }
        if let Some(id) = m["id"].as_str() {
            info.uid = format!("file:{}", id.to_lowercase());
        }
    }
    Ok(())
}

#[tauri::command]
async fn choose(app: AppHandle, token: String, variant: Option<String>, place: Place, replace_game: Option<bool>) -> Res<Review> {
    work(app, "检查模组", move |s| {
        if let Some(st) = lock(&s.staged).get_mut(&token) {
            (st.variant, st.place, st.replace_game) = (variant, place, replace_game);
        }
        s.review(&token).map(|(r, _)| r)
    })
    .await
}

#[tauri::command(async)]
fn discard(s: Tauri<App>, token: String) {
    s.drop_stage(&token);
}

fn progress(app: &AppHandle) -> impl Fn(usize, usize, &str) + use<> {
    let app = app.clone();
    move |i, n, what| {
        let _ = app.emit("progress", serde_json::json!({ "done": i, "total": n, "what": what }));
    }
}

#[tauri::command]
async fn install(app: AppHandle, token: String, accepted: bool) -> Res<Record> {
    let tell = progress(&app);
    work(app, "安装", move |s| {
        let (review, r) = s.review(&token)?;
        ensure!(!r.running, "Vodka 正在运行。请先关闭游戏。");
        // A missing mod it needs may have been added by hand under another name, so the user may go on.
        if let Some(b) = review.report.findings.iter().find(|f| f.level == Level::Block && !(accepted && f.fix.as_deref() == Some("mods"))) {
            bail!("{}. {}", b.title, b.detail);
        }
        ensure!(
            accepted || !review.report.findings.iter().any(|f| f.level == Level::Warn),
            "检查发现了一个可能的问题。请先阅读并确认后再安装。"
        );
        let (dir, download) = {
            let st = lock(&s.staged);
            let st = st.get(&token).context("本次检查已过期")?;
            (st.dir.clone(), st.download.clone())
        };
        s.keep_saves(&r, &format!("安装 {} 之前", review.info.name));
        let rec = s.library.install(
            Install {
                runner: &r,
                game: s.game_dir().as_deref(),
                stage: &dir,
                plan: &review.plan,
                info: &review.info,
                version: review.version,
                asset: review.asset,
                report: review.report,
                game_build: s.game_build(),
            },
            &tell,
        )?;
        s.drop_stage(&token);
        say(&s.data, &format!("已安装 {} {}（{} 个文件）", rec.info.name, rec.version.as_deref().unwrap_or(""), rec.files.len()));
        if let Some(id) = download.filter(|_| s.settings().delete_after_install)
            && let Ok(i) = s.downloads.get(&id)
        {
            let _ = fs::remove_file(&i.path);
            s.downloads.cancel(&id);
        }
        Ok(rec)
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledMod {
    record: Record,
    state: library::State,
    health: Report,
    vodka: VodkaWord,
}

#[tauri::command(async)]
fn installed(s: Tauri<App>) -> Res<Vec<InstalledMod>> {
    // Mods without a noted game version get the present one. Skipped while files are being changed.
    if let (Some(build), Ok(_one)) = (s.game_build(), s.busy.try_lock())
        && let Err(e) = s.library.note_build(&build, None)
    {
        say(&s.data, &format!("无法记录游戏版本：{e:#}"));
    }
    let make = |env: &Env| {
        // Test results move on after install, so use the current listing where there is one.
        let now = lock(&s.catalogue);
        // Each runner has its own list; without one, everything is shown.
        let here = |r: &Record| env.runner.is_none_or(|x| runner::same_path(&r.runner_dir, &x.dir));
        Ok(env
            .records
            .iter()
            .filter(|r| here(r))
            .map(|r| {
                let mut r = r.clone();
                if let Some(m) = now.iter().find(|m| m.uid == r.info.uid) {
                    r.info = m.clone();
                }
                InstalledMod { state: r.state(), health: compat::health(&r, env), vodka: compat::vodka_word(&r.info), record: r }
            })
            .collect())
    };
    // A missing Vodka folder must not hide the list.
    s.with_env(make)
        .or_else(|_| make(&Env::new(None, None, &s.library.load()?, &[])))
        .map_err(text)
}

/// The user says these mods still work after the game changed.
#[tauri::command]
async fn still_works(app: AppHandle, ids: Vec<String>) -> Res<()> {
    work(app, "记录游戏版本", move |s| {
        let build = s.game_build().context("Palm 无法读取你的游戏版本")?;
        s.library.note_build(&build, Some(&ids))
    })
    .await
}

#[tauri::command(async)]
fn uninstall_preview(s: Tauri<App>, id: String) -> Res<Preview> {
    s.library.preview_uninstall(&id).map_err(text)
}

#[tauri::command]
async fn uninstall(app: AppHandle, id: String, remove_changed: bool) -> Res<Vec<PathBuf>> {
    let tell = progress(&app);
    work(app, "卸载", move |s| {
        // The folder may be gone; the mod can still be taken off the list then.
        if let Ok(Some(r)) = s.runner() {
            ensure!(!r.running, "Vodka 正在运行。请先关闭游戏。");
            s.keep_saves(&r, "卸载模组之前");
        }
        let kept = s.library.uninstall(&id, remove_changed, &tell)?;
        say(&s.data, &format!("已卸载 {id}，保留了 {} 个改动过的文件", kept.len()));
        Ok(kept)
    })
    .await
}

#[tauri::command]
async fn set_enabled(app: AppHandle, id: String, on: bool) -> Res<()> {
    work(app, "切换模组开关", move |s| {
        s.idle_runner()?;
        s.library.set_enabled(&id, on)
    })
    .await
}

#[derive(Serialize)]
pub struct Update {
    tag: String,
    at: Option<String>,
}

#[derive(Serialize)]
pub struct Updates {
    updates: BTreeMap<String, Update>,
    errors: Vec<String>,
}

#[tauri::command]
async fn check_updates(s: Tauri<'_, App>) -> Res<Updates> {
    let mut out = Updates { updates: BTreeMap::new(), errors: vec![] };
    for r in s.library.load().map_err(text)? {
        let Some(have) = &r.version else { continue };
        if r.info.repo.is_empty() {
            // Its site gives the version in the listing; there are no releases to ask for.
            let listed = lock(&s.catalogue).iter().find(|m| m.uid == r.info.uid).cloned();
            if let Some(tag) = listed.as_ref().and_then(|m| m.version.clone()).filter(|v| is_newer(v, have)) {
                out.updates.insert(r.id, Update { tag, at: listed.and_then(|m| m.updated) });
            }
            continue;
        }
        match forge::releases(&s.net, &r.info, true).await {
            Ok(list) => {
                let pre = list.iter().any(|x| x.tag == *have && x.prerelease);
                let newest = list.into_iter().find(|x| (pre || !x.prerelease) && x.assets.iter().any(|a| a.unusable.is_none()));
                if let Some(n) = newest.filter(|n| is_newer(&n.tag, have)) {
                    out.updates.insert(r.id, Update { tag: n.tag, at: n.at });
                }
            }
            Err(e) => out.errors.push(format!("{}: {e:#}", r.info.name)),
        }
    }
    Ok(out)
}

/// Tags with numbers compare by number; anything else counts as new when it differs.
fn is_newer(tag: &str, have: &str) -> bool {
    match (plan::first_version(tag), plan::first_version(have)) {
        (Some(a), Some(b)) => plan::cmp_version(&a, &b).is_gt(),
        _ => tag != have,
    }
}

#[derive(Serialize)]
pub struct Loose {
    #[serde(flatten)]
    found: FoundMod,
    /// The installed mod it belongs to, when Palm tracks it.
    owner: Option<String>,
}

#[tauri::command(async)]
fn mod_files(s: Tauri<App>) -> Res<Vec<Loose>> {
    s.with_env(|env| {
        Ok(env
            .found
            .iter()
            .map(|f| Loose { found: f.clone(), owner: env.records.iter().find(|r| r.owns(&f.path)).map(|r| r.info.name.clone()) })
            .collect())
    })
    .map_err(text)
}

fn scanned(r: &Runner, path: &Path) -> Result<FoundMod> {
    runner::scan(r).into_iter().find(|f| f.path == path).context("该文件已不存在")
}

#[tauri::command]
async fn toggle_file(app: AppHandle, path: PathBuf, on: bool) -> Res<()> {
    work(app, "切换文件开关", move |s| {
        let f = scanned(&s.idle_runner()?, &path)?;
        runner::toggle(&f.path, f.slot, on).map(|_| ())
    })
    .await
}

#[tauri::command]
async fn toggle_vise(app: AppHandle, on: bool) -> Res<()> {
    work(app, "切换 VISE 开关", move |s| runner::toggle_vise(&s.idle_runner()?, on)).await
}

#[tauri::command]
async fn adopt(app: AppHandle, path: PathBuf) -> Res<Record> {
    work(app, "添加到你的列表", move |s| {
        let r = s.runner()?.context("请先设置你的 Vodka 文件夹")?;
        let f = scanned(&r, &path)?;
        let stem = f.name.split('.').next().unwrap_or(&f.name).to_string();
        let info = ModInfo {
            uid: format!("file:{}", f.name.to_lowercase()),
            source: "file".into(),
            name: stem.replace(['_', '-'], " "),
            category: "unsorted".into(),
            ..Default::default()
        };
        s.library.adopt(&r, &f, info)
    })
    .await
}

/// Palm's own releases, newest first, with their notes.
#[tauri::command]
async fn palm_notes(s: Tauri<'_, App>, fresh: bool) -> Res<Vec<forge::Release>> {
    let palm = ModInfo { forge: "github".into(), repo: "xiaoxiaosail/Palm".into(), ..Default::default() };
    forge::releases(&s.net, &palm, fresh).await.map_err(text)
}

#[tauri::command(async)]
fn notes_seen(s: Tauri<App>) -> Res<()> {
    let mut set = s.settings();
    set.seen_notes = env!("CARGO_PKG_VERSION").into();
    s.save_settings(set).map_err(text)
}

/// Set up Vodka or Shadder without switching to it. One of each is kept: a new one replaces the old.
#[tauri::command(async)]
fn add_target(s: Tauri<App>, exe: PathBuf) -> Res<Boot> {
    (|| -> Result<()> {
        let r = runner::inspect(&exe, None, None)?;
        ensure!(r.name == "Vodka" || r.name == "Shadder" || r.custom, "此处支持 Vodka、Shadder 或自定义文件夹");
        let mut set = s.settings();
        let cur = set.runner_exe.as_ref().and_then(|e| runner::inspect(e, None, None).ok());
        if cur.is_none_or(|c| c.name == r.name) {
            // Takes the place of the current one of the same kind, or of none.
            if !set.runner_exe.as_ref().is_some_and(|e| runner::same_path(e, &exe)) {
                (set.runner_exe, set.mods_dir, set.launcher_exe) = (Some(exe), None, None);
            }
        } else {
            // By name, so an old copy that is gone (Shadder v10 after updating to v11) is replaced too.
            set.targets.retain(|t| runner::kind(&t.exe) != Some(r.name.as_str()));
            set.targets.push(Target { exe, ..Default::default() });
        }
        s.save_settings(set)
    })()
    .map_err(text)?;
    Ok(boot_now(&s))
}

#[tauri::command(async)]
fn forget_target(s: Tauri<App>, exe: PathBuf) -> Res<Boot> {
    let mut set = s.settings();
    set.targets.retain(|t| !runner::same_path(&t.exe, &exe));
    s.save_settings(set).map_err(text)?;
    Ok(boot_now(&s))
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Copied {
    id: String,
    name: String,
    /// Set when it replaced a version already there: undo restores that. Otherwise undo uninstalls it.
    undo_set: Option<String>,
    error: Option<String>,
}

impl App {
    fn two(&self, from: &Path, to: &Path) -> Result<(Runner, Runner)> {
        let (a, b) = (self.runner_at(from)?, self.runner_at(to)?);
        ensure!(!runner::same_path(&a.dir, &b.dir), "请选择两个不同的运行器");
        Ok((a, b))
    }
}

/// What copying every mod tracked in `from` into `to` would change.
#[tauri::command(async)]
fn copy_preview(s: Tauri<App>, from: PathBuf, to: PathBuf) -> Res<Vec<transfer::Item>> {
    (|| {
        let (a, b) = s.two(&from, &to)?;
        let all = s.library.load()?;
        let mine: Vec<Record> = all.iter().filter(|r| runner::same_path(&r.runner_dir, &a.dir)).cloned().collect();
        Ok(transfer::preview(&mine, &all, &a, &b))
    })()
    .map_err(text)
}

/// Install these mods from `from` into `to`, one at a time. A mod that fails is reported and the rest go on.
#[tauri::command]
async fn copy_mods(app: AppHandle, from: PathBuf, to: PathBuf, ids: Vec<String>) -> Res<Vec<Copied>> {
    let tell = progress(&app);
    work(app, "复制模组", move |s| {
        let (a, b) = s.two(&from, &to)?;
        ensure!(!b.running, "{} 正在运行。请先关闭游戏。", b.name);
        s.keep_saves(&b, "复制模组之前");
        let mut recs: Vec<Record> =
            s.library.load()?.into_iter().filter(|r| ids.contains(&r.id) && runner::same_path(&r.runner_dir, &a.dir)).collect();
        recs.sort_by_key(|r| r.framework.is_none()); // VISE and ViceHook before the mods that use them
        let mut out = vec![];
        for rec in recs {
            let one = || -> Result<(String, Option<String>)> {
                // Never undo an update made in the other runner.
                if let Some(v) = transfer::newer_there(&rec, &s.library.load()?, &b) {
                    bail!("{} 已经有更新的版本（{v}）", b.name);
                }
                let mut p = transfer::piece(&rec, &a);
                ensure!(!p.plan.files.is_empty(), "其中没有可以复制的内容");
                let targets = library::targets(&b, &p.plan, None)?;
                let off: Vec<PathBuf> = p.off.iter().map(|&i| targets[i].clone()).collect();
                let dir = s.data.join("copying");
                let _ = fs::remove_dir_all(&dir);
                transfer::stage(&p, &dir)?;
                let all = s.library.load()?;
                let was = all.iter().any(|o| o.info.uid == rec.info.uid && runner::same_path(&o.runner_dir, &b.dir));
                library::share_hook(&mut p.plan, &dir, &b, &all, &rec.info.uid)?;
                let job = Install {
                    runner: &b,
                    game: None,
                    stage: &dir,
                    plan: &p.plan,
                    info: &rec.info,
                    version: rec.version.clone(),
                    asset: rec.asset.clone(),
                    report: rec.report.clone().unwrap_or_default(),
                    game_build: s.game_build(),
                };
                let new = s.library.install(job, &tell);
                let _ = fs::remove_dir_all(&dir);
                let new = new?;
                // Parts that are off in the source are off here too.
                for f in new.files.iter().filter(|f| off.contains(&f.path)) {
                    if let (Some(slot), Some((at, true))) = (f.slot, f.locate()) {
                        runner::toggle(&at, slot, false)?;
                    }
                }
                Ok((new.id, was.then_some(new.change)))
            };
            let name = rec.info.name.clone();
            out.push(match one() {
                Ok((id, undo_set)) => Copied { id, name, undo_set, error: None },
                Err(e) => Copied { id: rec.id.clone(), name, undo_set: None, error: Some(format!("{e:#}")) },
            });
        }
        let ok = out.iter().filter(|c| c.error.is_none()).count();
        say(&s.data, &format!("已复制的模组：{} 个中的 {ok} 个（{} → {}）", out.len(), a.dir.display(), b.dir.display()));
        Ok(out)
    })
    .await
}

/// Take back a copy: uninstall what it added and restore what it updated. Returns what failed.
#[tauri::command]
async fn copy_undo(app: AppHandle, to: PathBuf, done: Vec<Copied>) -> Res<Vec<String>> {
    let tell = progress(&app);
    work(app, "撤销复制", move |s| {
        let b = s.runner_at(&to)?;
        ensure!(!b.running, "{} 正在运行。请先关闭游戏。", b.name);
        let mut failed = vec![];
        for c in done.iter().rev().filter(|c| c.error.is_none()) {
            let r = match &c.undo_set {
                Some(set) => s.library.restore(set, &tell),
                None => s.library.uninstall(&c.id, false, &tell).map(|_| ()),
            };
            if let Err(e) = r {
                failed.push(format!("{}: {e:#}", c.name));
            }
        }
        say(&s.data, &format!("已撤销复制到 {} 的操作，{} 个失败", b.dir.display(), failed.len()));
        Ok(failed)
    })
    .await
}

/// Start the game through the user's launcher.
#[tauri::command(async)]
fn start_game(s: Tauri<App>) -> Res<()> {
    let r = s.idle_runner().map_err(text)?;
    let l = s.launcher(&r).ok_or("请先在「设置」中选择你的启动器")?;
    play::start(&l).map_err(text)?;
    say(&s.data, &format!("已启动 {}", l.name));
    Ok(())
}

#[tauri::command(async)]
fn save_list(s: Tauri<App>) -> Vec<saves::Copy> {
    saves::list(&s.save_store())
}

/// Copy the saves now. False when the newest copy is already the same.
#[tauri::command]
async fn save_now(app: AppHandle) -> Res<bool> {
    work(app, "复制存档", |s| {
        let titles = s.titles(&s.idle_runner()?);
        ensure!(titles.iter().any(|t| t.join("saves").is_dir()), "Palm 还没有找到存档。请先游玩并保存一次。");
        Ok(saves::keep(&s.save_store(), &titles, "由你手动保存", true)?.is_some())
    })
    .await
}

#[tauri::command]
async fn save_restore(app: AppHandle, id: String) -> Res<()> {
    work(app, "恢复存档", move |s| {
        let r = s.idle_runner()?;
        // Not optional here: restoring must itself be possible to undo.
        saves::keep(&s.save_store(), &s.titles(&r), "恢复存档之前", true)?;
        saves::restore(&s.save_store(), &id)?;
        say(&s.data, &format!("已恢复存档 {id}"));
        Ok(())
    })
    .await
}

#[tauri::command]
async fn save_forget(app: AppHandle, id: String) -> Res<()> {
    work(app, "删除存档副本", move |s| saves::forget(&s.save_store(), &id)).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerSaves {
    exe: PathBuf,
    name: String,
    saves: Option<saves::Summary>,
}

impl App {
    /// Where a runner keeps its saves, even before the game has saved there once.
    fn save_home(&self, r: &Runner) -> Option<PathBuf> {
        if r.custom {
            return None;
        }
        self.titles(r).into_iter().next().or_else(|| Some(r.data_dir.clone().unwrap_or_else(|| local().join("larp").join("data")).join(saves::TITLE)))
    }
}

/// Saves in every runner set up, except a custom folder.
#[tauri::command(async)]
fn runner_saves(s: Tauri<App>) -> Vec<RunnerSaves> {
    s.targets()
        .into_iter()
        .filter_map(|t| {
            let r = s.runner_at(&t.exe).ok().filter(|r| !r.custom)?;
            let saves = s.save_home(&r).and_then(|d| saves::summary(&d));
            Some(RunnerSaves { exe: t.exe, name: t.name, saves })
        })
        .collect()
}

#[derive(Serialize)]
pub struct ModName {
    id: String,
    name: String,
}

/// Mods on in `from` that `to` does not have: a save made with them may need them.
#[tauri::command(async)]
fn saves_missing_mods(s: Tauri<App>, from: PathBuf, to: PathBuf) -> Res<Vec<ModName>> {
    (|| {
        let (a, b) = s.two(&from, &to)?;
        let all = s.library.load()?;
        let has = |uid: &str| all.iter().any(|o| o.info.uid == uid && runner::same_path(&o.runner_dir, &b.dir));
        Ok(all
            .iter()
            .filter(|r| runner::same_path(&r.runner_dir, &a.dir) && r.state() != library::State::Off && !has(&r.info.uid))
            .map(|r| ModName { id: r.id.clone(), name: r.info.name.clone() })
            .collect())
    })()
    .map_err(text)
}

/// Replace `to`'s saves with a copy of `from`'s, after copying `to`'s saves to Palm's backups.
#[tauri::command]
async fn import_saves(app: AppHandle, from: PathBuf, to: PathBuf) -> Res<()> {
    work(app, "导入存档", move |s| {
        let (a, b) = s.two(&from, &to)?;
        ensure!(!a.running && !b.running, "请先关闭游戏。");
        let src = s.save_home(&a).context("这个运行器没有存档")?;
        let dst = s.save_home(&b).context("自定义文件夹没有存档")?;
        saves::keep(&s.save_store(), &s.titles(&b), &format!("从 {} 导入存档之前", a.name), true)?;
        fs::create_dir_all(&dst)?;
        saves::import(&src, &dst)?;
        say(&s.data, &format!("已把 {} 的存档导入到 {}", a.name, b.name));
        Ok(())
    })
    .await
}

#[derive(Serialize)]
pub struct SetInfo {
    name: String,
    /// What is on right now is exactly this set.
    active: bool,
}

#[derive(Serialize)]
pub struct ModSets {
    sets: Vec<SetInfo>,
    /// Everything was turned off and can be turned back on.
    paused: bool,
}

impl App {
    fn sets_file(&self) -> PathBuf {
        self.data.join("sets.json")
    }
}

#[tauri::command(async)]
fn mod_sets(s: Tauri<App>) -> Res<ModSets> {
    (|| -> Result<ModSets> {
        let all: Sets = fsx::read_json(&s.sets_file())?;
        let (r, records) = (s.runner()?, s.library.load()?);
        let is = |x: &sets::Set| r.as_ref().is_some_and(|r| sets::matches(r, &records, x).unwrap_or(false));
        let mine = |x: &sets::Set| r.as_ref().is_some_and(|r| sets::belongs(r, x));
        Ok(ModSets {
            paused: all.before.as_ref().is_some_and(mine),
            sets: all.sets.iter().filter(|(_, x)| mine(x)).map(|(n, x)| SetInfo { name: n.clone(), active: is(x) }).collect(),
        })
    })()
    .map_err(text)
}

/// `save`, `use` or `delete` the named set; `off` turns everything off and `back` undoes that.
#[tauri::command]
async fn set_action(app: AppHandle, action: String, name: String) -> Res<()> {
    work(app, "更改模组组合", move |s| {
        let mut all: Sets = fsx::read_json(&s.sets_file())?;
        let records = s.library.load()?;
        match action.as_str() {
            "save" => {
                let name = name.trim().to_string();
                ensure!(!name.is_empty() && name.chars().count() <= 40, "请给组合起一个名字（最多 40 个字符）");
                let r = s.runner()?.context("请先设置你的 Vodka 文件夹")?;
                all.sets.insert(name, sets::now(&r, &records)?);
            }
            "delete" => {
                all.sets.remove(&name);
            }
            "use" | "off" | "back" => {
                let r = s.idle_runner()?;
                let want = match action.as_str() {
                    "use" => all.sets.get(&name).cloned().context("这个组合已不存在")?,
                    "back" => all.before.clone().context("所有模组都已恢复")?,
                    _ => Default::default(),
                };
                ensure!(sets::belongs(&r, &want), "该组合是为另一个运行器创建的。请先切换到那个运行器。");
                s.keep_saves(&r, "切换模组之前");
                let present = sets::now(&r, &records)?;
                if action == "off" {
                    // Written first: if Palm stops halfway, what was on is still known.
                    ensure!(present != Default::default(), "没有已启用的模组可供关闭");
                    ensure!(all.before.as_ref().is_none_or(|b| sets::belongs(&r, b)), "你在另一个运行器上关闭的模组仍未恢复。请先在那里重新开启。");
                    all.before = Some(present);
                    fsx::write_json(&s.sets_file(), &all)?;
                    if let Err(e) = sets::apply(&r, &records, &want) {
                        all.before = None;
                        fsx::write_json(&s.sets_file(), &all)?;
                        return Err(e);
                    }
                } else {
                    sets::apply(&r, &records, &want)?;
                    all.before = None;
                }
                say(&s.data, &format!("模组组合：{action} {name}"));
            }
            _ => bail!("未知操作"),
        }
        fsx::write_json(&s.sets_file(), &all)
    })
    .await
}

#[derive(Serialize)]
pub struct Suspect {
    /// The installed mod, when Palm manages it.
    id: Option<String>,
    name: String,
    on: bool,
}

#[derive(Serialize)]
pub struct CrashInfo {
    at: u64,
    /// Mods with a file in the crash report, the one nearest the fault first.
    named: Vec<Suspect>,
    /// The mod installed or updated last before the crash.
    newest: Option<Suspect>,
}

/// The last game crash, from Vodka's own report, unless it was dismissed.
#[tauri::command(async)]
fn last_crash(s: Tauri<App>) -> Res<Option<CrashInfo>> {
    s.with_env(|env| {
        let Some(r) = env.runner else { return Ok(None) };
        let Some(c) = saves::last_crash(&s.titles(r)).filter(|c| c.at > s.settings().seen_crash) else { return Ok(None) };
        let suspect = |r: &Record| Suspect { id: Some(r.id.clone()), name: r.info.name.clone(), on: r.state() != library::State::Off };
        let mut named: Vec<Suspect> = vec![];
        for file in &c.files {
            // A name with spaces is cut at the last one in the report.
            let is = |n: &str| n.eq_ignore_ascii_case(file) || n.to_lowercase().ends_with(&format!(" {}", file.to_lowercase()));
            let Some(f) = env.found.iter().find(|f| is(&f.name)) else { continue };
            let x = match env.records.iter().find(|r| r.owns(&f.path)) {
                Some(r) => suspect(r),
                None => Suspect { id: None, name: f.name.clone(), on: f.enabled },
            };
            if !named.iter().any(|n| n.name == x.name) {
                named.push(x);
            }
        }
        let crashed = chrono::DateTime::from_timestamp(c.at as i64, 0).unwrap_or_default().to_rfc3339();
        let newest = env.records.iter().filter(|r| !r.adopted && r.updated_at < crashed).max_by(|a, b| a.updated_at.cmp(&b.updated_at)).map(suspect);
        Ok(Some(CrashInfo { at: c.at, named, newest }))
    })
    .map_err(text)
}

const OPTIONS_MOST: u64 = 512 << 10;

impl App {
    fn option_file(&self, id: &str, path: &Path) -> Result<String> {
        let rec = self.library.load()?.into_iter().find(|r| r.id == id).context("该模组已不再安装")?;
        ensure!(library::option_files(&rec).iter().any(|p| p == path), "这不是该模组的设置文件");
        ensure!(fs::metadata(path)?.len() <= OPTIONS_MOST, "此文件太大，无法在 Palm 中编辑");
        fs::read_to_string(path).context("Palm 只能编辑纯 UTF-8 文本")
    }
}

#[tauri::command(async)]
fn options_list(s: Tauri<App>, id: String) -> Res<Vec<PathBuf>> {
    let rec = s.library.load().map_err(text)?.into_iter().find(|r| r.id == id);
    Ok(rec.map(|r| library::option_files(&r)).unwrap_or_default())
}

#[tauri::command(async)]
fn options_read(s: Tauri<App>, id: String, path: PathBuf) -> Res<String> {
    s.option_file(&id, &path).map_err(text)
}

/// `was` is the text the user started from, so a change the mod made meanwhile is not lost.
#[tauri::command]
async fn options_write(app: AppHandle, id: String, path: PathBuf, was: String, now: String) -> Res<()> {
    work(app, "保存模组设置", move |s| {
        ensure!(s.option_file(&id, &path)? == was, "文件在你编辑期间发生了变化。请关闭后重新打开。");
        ensure!(now.len() as u64 <= OPTIONS_MOST, "此文件太大，无法在 Palm 中编辑");
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) && serde_json::from_str::<serde_json::Value>(&was).is_ok() {
            serde_json::from_str::<serde_json::Value>(&now).context("内容已不是合法的 JSON，因此未保存")?;
        }
        fsx::write_atomic(&path, now.as_bytes())
    })
    .await
}

/// New files in the browser's download folder that may be the mod the user is getting.
#[tauri::command(async)]
fn browser_files(app: AppHandle, uid: String, since: u64) -> Res<Vec<browser::Found>> {
    let s = app.state::<App>();
    // Only a test build looks elsewhere.
    let test = std::env::var_os("PALM_DOWNLOADS").filter(|_| cfg!(debug_assertions)).map(PathBuf::from);
    let dir = test.map_or_else(|| app.path().download_dir().map_err(|e| e.to_string()), Ok)?;
    Ok(browser::arrived(&dir, since, &s.find(&uid).map_err(text)?))
}

#[tauri::command(async)]
fn backups(s: Tauri<App>) -> Vec<BackupSet> {
    s.library.store.sets()
}

#[tauri::command]
async fn restore_backup(app: AppHandle, id: String) -> Res<()> {
    let tell = progress(&app);
    work(app, "恢复", move |s| {
        s.idle_runner()?;
        s.library.restore(&id, &tell)
    })
    .await
}

#[tauri::command]
async fn purge_backups(app: AppHandle, days: u32) -> Res<usize> {
    work(app, "删除备份", move |s| s.library.purge(i64::from(days))).await
}

#[tauri::command(async)]
fn log_tail(s: Tauri<App>) -> String {
    let all = fs::read_to_string(s.data.join("palm.log")).unwrap_or_default();
    let lines: Vec<_> = all.lines().collect();
    lines[lines.len().saturating_sub(300)..].join("\n")
}

/// Plain text for bug reports. The user's profile folder is shortened so it holds no name.
#[tauri::command(async)]
fn diagnostics(s: Tauri<App>) -> String {
    use std::fmt::Write;
    let b = boot_now(&s);
    let mut o = format!("Palm {}\n", b.version);
    let show = |p: &Option<PathBuf>| p.as_ref().map_or("未设置".into(), |p| p.display().to_string());
    let _ = writeln!(o, "Vodka: {} {}", show(&b.settings.runner_exe), b.runner_error.unwrap_or_default());
    let _ = writeln!(o, "额外模组文件夹：{}", show(&b.settings.mods_dir));
    let _ = writeln!(o, "游戏：{} 版本 {} {}", show(&b.settings.game_dir), b.game_build.as_deref().unwrap_or("未知"), b.game_error.unwrap_or_default());
    if let Some(r) = &b.runner {
        let _ = writeln!(o, "Vodka 版本：{}，运行中：{}，原生模组已关闭：{}", r.version.as_deref().unwrap_or("未知"), r.running, r.native_disabled.is_some());
        match &r.vise {
            Some(v) => {
                let _ = writeln!(o, "VISE：{} 已启用：{}", v.version.as_deref().unwrap_or("未知版本"), v.enabled);
            }
            None => o.push_str("VISE：未安装\n"),
        }
        for f in runner::scan(r) {
            let _ = writeln!(o, "  {:?} {} {}", f.slot, f.name, if f.enabled { "开" } else { "关" });
        }
    }
    match s.library.load() {
        Ok(rs) => {
            for r in rs {
                let _ = writeln!(o, "已安装：{} {} {:?}", r.info.name, r.version.as_deref().unwrap_or(""), r.state());
            }
        }
        Err(e) => {
            let _ = writeln!(o, "已安装列表：{e:#}");
        }
    }
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    if home.is_empty() { o } else { o.replace(&home, "%USERPROFILE%") }
}

#[tauri::command(async)]
fn clear_cache(s: Tauri<App>) -> Res<()> {
    s.net.clear().map_err(text)
}

/// Only an installed copy can replace itself; a bare palm.exe has no uninstaller beside it.
fn is_installed() -> bool {
    std::env::current_exe().is_ok_and(|e| e.with_file_name("uninstall.exe").is_file())
}

/// The newest Palm version, when it is newer than this one.
#[tauri::command]
async fn app_update(app: AppHandle) -> Res<Option<String>> {
    if !is_installed() {
        return Err("这份 Palm 不是通过安装程序安装的，因此无法自我更新。请运行一次安装程序。".into());
    }
    let found = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| format!("无法检查新版本：{e}"))?;
    Ok(found.map(|u| u.version))
}

/// Download the new version, check its signature, then hand over to the installer, which
/// closes Palm and starts it again. Never begins while mod files are being changed.
#[tauri::command]
async fn app_update_install(app: AppHandle) -> Res<()> {
    let fail = |e: tauri_plugin_updater::Error| format!("更新失败：{e}");
    let Some(update) = app.updater().map_err(fail)?.check().await.map_err(fail)? else { return Ok(()) };
    let bytes = update.download(|_, _| {}, || {}).await.map_err(fail)?;
    work(app, "更新 Palm", move |s| {
        say(&s.data, &format!("正在将 Palm 更新到 {}", update.version));
        update.install(bytes).map_err(Into::into)
    })
    .await
}

#[tauri::command(async)]
fn open_url(url: String) -> Res<()> {
    let u = reqwest::Url::parse(&url).map_err(|_| "不是有效的网址")?;
    if u.scheme() != "https" {
        return Err("Palm 只打开安全的网页链接（https）。".into());
    }
    std::process::Command::new("rundll32.exe").arg("url.dll,FileProtocolHandler").arg(u.as_str()).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// Show a file in Explorer, or open a folder. Never opens a file itself.
#[tauri::command(async)]
fn reveal(path: PathBuf) -> Res<()> {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("explorer.exe");
    if path.is_dir() {
        cmd.arg(&path);
    } else if path.exists() {
        // Explorer reads its own command line and wants the quotes exactly here.
        cmd.raw_arg(format!("/select,\"{}\"", path.display()));
    } else {
        return Err(format!("{} 已不存在", path.display()));
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Thumbnails go through the same cache as everything else. Only plain pictures pass.
async fn thumb(net: &Net, url: &str) -> Result<(Vec<u8>, &'static str)> {
    let u = reqwest::Url::parse(url)?;
    ensure!(u.scheme() == "https" && u.host_str().is_some_and(|h| IMAGE_HOSTS.contains(&h)), "不允许的主机");
    let b = net.get(u.as_str(), 7 * 86_400, 12 << 20, false).await?.bytes;
    let kind = match b.get(..12).context("空图片")? {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xFF, 0xD8, ..] => "image/jpeg",
        [b'G', b'I', b'F', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => "image/webp",
        _ => return Err(anyhow!("不是有效的图片")),
    };
    Ok((b, kind))
}

fn setup(app: &AppHandle) -> Result<()> {
    // PALM_DATA keeps a second, separate set of data, for testing or a portable copy.
    let data = match std::env::var_os("PALM_DATA") {
        Some(d) => PathBuf::from(d),
        None => app.path().app_data_dir()?,
    };
    fs::create_dir_all(&data)?;
    let _ = fs::remove_dir_all(data.join("staging"));
    let mut notes = vec![];
    let mut settings: Settings = fsx::read_json(&data.join("settings.json")).unwrap_or_else(|e| {
        let _ = fs::rename(data.join("settings.json"), data.join("settings.damaged.json"));
        notes.push(format!("你的设置文件已损坏并被重置。旧文件保留为 settings.damaged.json。（{e:#}）"));
        Settings::default()
    });
    if settings.download_dir.as_os_str().is_empty() {
        settings.download_dir = data.join("downloads");
    }
    // A new install has nothing to catch up on; release notes show after updates only.
    if !settings.onboarded && settings.seen_notes.is_empty() {
        settings.seen_notes = env!("CARGO_PKG_VERSION").into();
        let _ = fsx::write_json(&data.join("settings.json"), &settings);
    }
    let library = Library::new(&data);
    match library.recover() {
        Ok(Some(what)) => notes.push(format!("「{what}」上次被中断。Palm 已将所有文件恢复原状。")),
        Ok(None) => {}
        Err(e) => notes.push(format!("被中断的更改还无法撤销：{e:#}。请关闭游戏并重新启动 Palm。")),
    }
    if settings.backup_days > 0
        && let Err(e) = library.purge(i64::from(settings.backup_days))
    {
        say(&data, &format!("删除旧备份失败：{e:#}"));
    }
    for n in &notes {
        say(&data, n);
    }
    let net = Arc::new(Net::new(data.join("cache"))?);
    let out = app.clone();
    let notify = Box::new(move |items: &[Item]| {
        let _ = out.emit("downloads", items);
    });
    let list = data.join("downloads.json");
    let downloads = Downloads::new(list.clone(), net.clone(), notify).or_else(|e| {
        say(&data, &format!("下载列表已重置：{e:#}"));
        let _ = fs::rename(&list, data.join("downloads.damaged.json"));
        let out = app.clone();
        Downloads::new(list, net.clone(), Box::new(move |i: &[Item]| {
            let _ = out.emit("downloads", i);
        }))
    })?;
    say(&data, concat!("Palm ", env!("CARGO_PKG_VERSION"), " 已启动"));
    app.manage(App {
        net,
        downloads,
        library,
        settings: Mutex::new(settings),
        catalogue: Mutex::default(),
        facts: Mutex::new(facts::load(&data.join("facts.json"))),
        learning: tokio::sync::Mutex::default(),
        staged: Mutex::default(),
        busy: Mutex::default(),
        notice: Mutex::new((!notes.is_empty()).then(|| notes.join("\n"))),
        data,
    });
    Ok(())
}

pub fn run() {
    let mut app = tauri::Builder::default();
    // Two copies writing the same records would damage them. A test build with its own data
    // may run beside the installed Palm.
    if !cfg!(debug_assertions) || std::env::var_os("PALM_DATA").is_none() {
        app = app.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }));
    }
    app.plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol("thumb", |ctx, req, reply| {
            let app = ctx.app_handle().clone();
            let url = req.uri().query().and_then(|q| q.strip_prefix("u=")).and_then(|q| hex::decode(q).ok()).and_then(|b| String::from_utf8(b).ok());
            tauri::async_runtime::spawn(async move {
                let got = match url {
                    Some(u) => thumb(&app.state::<App>().net, &u).await,
                    None => Err(anyhow!("没有地址")),
                };
                let r = tauri::http::Response::builder();
                let r = match got {
                    Ok((b, kind)) => r.header("Content-Type", kind).header("Cache-Control", "max-age=86400").body(b),
                    Err(_) => r.status(404).body(vec![]),
                };
                reply.respond(r.expect("valid response"));
            });
        })
        .setup(|app| Ok(setup(app.handle())?))
        .invoke_handler(tauri::generate_handler![
            boot, dismiss_notice, save_settings, find_folders, catalogue, verify_listings, releases, readme, precheck, add_link, remove_link,
            download, list_downloads, download_action, prepare, choose, discard, install, installed, still_works, uninstall_preview,
            uninstall, set_enabled, check_updates, mod_files, toggle_file, toggle_vise, adopt, backups, restore_backup,
            purge_backups, log_tail, diagnostics, clear_cache, app_update, app_update_install, open_url, reveal,
            start_game, save_list, save_now, save_restore, save_forget, mod_sets, set_action, last_crash,
            options_list, options_read, options_write, browser_files, palm_notes, notes_seen, add_target, forget_target, copy_preview, copy_mods, copy_undo, runner_saves, saves_missing_mods, import_saves
        ])
        .run(tauri::generate_context!())
        .expect("Palm 无法启动");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gone_runner_is_dropped_only_when_a_working_one_of_its_kind_is_set_up() {
        let t = tempfile::tempdir().unwrap();
        let new = t.path().join("shadder-v11-engine.exe");
        fs::write(&new, "MZ").unwrap();
        let old = t.path().join("gone").join("shadder-v10-engine.exe");
        let vodka = t.path().join("vodka.exe");
        assert!(gone_twin(&old, [&new].into_iter()));
        assert!(!gone_twin(&old, [&vodka].into_iter()));
        assert!(!gone_twin(&new, [&new].into_iter()));
    }

    #[test]
    fn newer_means_a_higher_number() {
        assert!(is_newer("v0.10.0", "v0.9.2") && !is_newer("v0.9.0", "v0.9.2") && !is_newer("1.0", "v1.0.0"));
        assert!(is_newer("nightly-b", "nightly-a") && !is_newer("x", "x"));
    }

    #[test]
    fn local_files_are_named_by_what_they_hold() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("README.md"), "\n# Free GTA+ for all\ntext").unwrap();
        fs::write(t.path().join("mod.json"), r#"{"id":"A.B","name":"Nice"}"#).unwrap();
        let mut i = ModInfo { name: "x".into(), ..Default::default() };
        name_from_contents(t.path(), &mut i).unwrap();
        assert_eq!((i.name.as_str(), i.uid.as_str()), ("Nice", "file:a.b"));
        assert!(policy::refused(&i).is_some());
    }
}
