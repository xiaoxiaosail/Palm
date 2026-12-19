//! Installed-mod records, and the install / update / uninstall / undo built on `txn`.
//! Palm only ever removes a file whose record it holds and whose contents it recognises.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::{
    compat::Report,
    fsx,
    plan::{Plan, Root},
    runner::{self, FoundMod, Runner, Slot},
    sources::ModInfo,
    txn::{BackupSet, Progress, Store},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: String,
    /// The change that last wrote this record; tells `recover` whether it was completed.
    pub change: String,
    pub info: ModInfo,
    pub version: Option<String>,
    pub asset: String,
    pub runner_dir: PathBuf,
    pub installed_at: String,
    pub updated_at: String,
    pub files: Vec<RecFile>,
    /// Folders this install created.
    pub dirs: Vec<PathBuf>,
    pub framework: Option<String>,
    pub manifest_id: Option<String>,
    pub needs: Vec<String>,
    /// Game versions the author names, with where that was read.
    pub builds: Option<(Vec<String>, String)>,
    /// The game version it was last known to be used with.
    pub seen_build: Option<String>,
    /// Was already in the folder; Palm only started keeping track of it.
    pub adopted: bool,
    pub report: Option<Report>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecFile {
    pub path: PathBuf,
    pub sha256: String,
    pub slot: Option<Slot>,
    /// Copy of a file that was there before any mod Palm installed.
    pub backup: Option<PathBuf>,
    /// One of the game's own archives. It may go back to the original but is never deleted.
    #[serde(default)]
    pub game: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    On,
    Off,
    Partly,
    /// Nothing in this mod can be switched; it is active while installed.
    Fixed,
    /// One or more of its files are gone.
    Damaged,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub remove: Vec<PathBuf>,
    pub restore: Vec<PathBuf>,
    /// Edited since install, for example by you or by the mod itself.
    pub changed: Vec<PathBuf>,
    pub missing: Vec<PathBuf>,
    /// Game archives changed since, usually by a game update. They stay as they are.
    pub kept: Vec<PathBuf>,
    pub dependents: Vec<String>,
}

fn key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}

impl RecFile {
    fn original(&self) -> Option<PathBuf> {
        self.backup.clone().filter(|b| b.exists())
    }
    fn parked(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(slot) = self.slot {
            out.extend(runner::toggled_path(&self.path, slot, false));
        }
        if self.slot.is_some() || self.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("xinput1_4.dll")) {
            for s in ["off", "disabled"] {
                out.push(PathBuf::from(format!("{}.{s}", self.path.display())));
            }
        }
        // VISE updated while switched off is recorded under its parked name.
        if self.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("xinput1_4.dll.off")) {
            out.push(self.path.with_file_name("xinput1_4.dll"));
        }
        out
    }
    /// Where the file is now, and whether it is switched on.
    pub fn locate(&self) -> Option<(PathBuf, bool)> {
        if self.path.is_file() {
            return Some((self.path.clone(), true));
        }
        self.parked().into_iter().find(|p| p.is_file()).map(|p| (p, false))
    }
}

impl Record {
    pub fn state(&self) -> State {
        let at: Vec<_> = self.files.iter().map(|f| (f.slot, f.locate())).collect();
        if at.iter().any(|(_, l)| l.is_none()) {
            return State::Damaged;
        }
        let on: Vec<bool> = at.iter().filter(|(s, _)| s.is_some()).map(|(_, l)| l.as_ref().unwrap().1).collect();
        match (on.is_empty(), on.iter().all(|o| *o), on.iter().any(|o| *o)) {
            (true, ..) => State::Fixed,
            (_, true, _) => State::On,
            (_, _, true) => State::Partly,
            _ => State::Off,
        }
    }
    pub fn owns(&self, path: &Path) -> bool {
        let k = key(path);
        self.files.iter().any(|f| key(&f.path) == k || f.parked().iter().any(|p| key(p) == k))
    }
}

/// Settings people edit by hand or that mods rewrite. An update keeps the user's version.
pub fn is_settings(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["ini", "toml", "json", "cfg", "conf", "txt", "xml", "yaml", "yml"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Text files with a mod's options: its own, or ones it made beside itself.
pub fn option_files(rec: &Record) -> Vec<PathBuf> {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let opts = |p: &Path| is_settings(p) && !name(p).ends_with(".txt") && name(p) != "mod.json" && name(p) != "vise-bundle.json";
    let mut out: Vec<PathBuf> = rec.files.iter().filter(|f| !f.game && opts(&f.path) && f.path.is_file()).map(|f| f.path.clone()).collect();
    for f in rec.files.iter().filter(|f| f.slot.is_some()) {
        // Beside it, or in its own folder: plugins\ExtendedShops.asi writes plugins\ExtendedShops\ExtendedShops.ini.
        let dirs = f.path.parent().map(|d| [d.to_path_buf(), d.join(f.path.file_stem().unwrap_or_default())]);
        for e in dirs.into_iter().flatten().filter_map(|d| fs::read_dir(d).ok()).flatten().flatten() {
            let p = e.path();
            if p.is_file() && opts(&p) && stem(&p) == stem(&f.path) && !out.iter().any(|o| name(o) == name(&p)) {
                out.push(p);
            }
        }
    }
    out
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    format!("{}-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S%3f"), N.fetch_add(1, Ordering::Relaxed))
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Absolute destination of each planned file.
pub fn targets(r: &Runner, plan: &Plan, game: Option<&Path>) -> Result<Vec<PathBuf>> {
    plan.files
        .iter()
        .map(|f| {
            let root = match f.root {
                Root::Runner => &r.dir,
                Root::Native => &r.native_dir,
                Root::Game => game.context("请先在「设置」中设置游戏文件夹")?,
            };
            fsx::join_checked(root, &f.rel)
        })
        .collect()
}

fn is_hook(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("vicehook.dll"))
}

/// Several mods bring ViceHook.dll to the same place. The first copy is kept and shared.
pub fn share_hook(plan: &mut Plan, stage: &Path, r: &Runner, records: &[Record], uid: &str) -> Result<()> {
    if plan.framework.is_some() {
        return Ok(());
    }
    let at = plan.files.iter().position(|f| f.root == Root::Native && f.rel.eq_ignore_ascii_case("vicehook.dll"));
    let Some(i) = at else { return Ok(()) };
    let target = fsx::join_checked(&r.native_dir, &plan.files[i].rel)?;
    let own = records.iter().any(|o| o.info.uid == uid && o.owns(&target));
    if !target.is_file() || own {
        return Ok(());
    }
    let f = plan.files.remove(i);
    plan.shared_hook = Some(fsx::sha256_file(&stage.join(&f.src))? == fsx::sha256_file(&target)?);
    plan.needs.vicehook = true;
    Ok(())
}

/// The mod that takes over a shared ViceHook when the one that brought it goes.
fn heir(rec: &Record, others: &[Record]) -> Option<usize> {
    let shares = |o: &Record| o.runner_dir == rec.runner_dir && o.needs.iter().any(|n| n == "vicehook");
    if rec.framework.is_some() { None } else { others.iter().position(shares) }
}

pub struct Install<'a> {
    pub runner: &'a Runner,
    pub game: Option<&'a Path>,
    pub stage: &'a Path,
    pub plan: &'a Plan,
    pub info: &'a ModInfo,
    pub version: Option<String>,
    pub asset: String,
    pub report: Report,
    pub game_build: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Library {
    pub path: PathBuf,
    pub store: Store,
}

impl Library {
    pub fn new(data: &Path) -> Self {
        Self {
            path: data.join("installed.json"),
            store: Store { journal: data.join("change-in-progress.json"), backups: data.join("backups") },
        }
    }
    pub fn load(&self) -> Result<Vec<Record>> {
        fsx::read_json(&self.path)
    }
    fn save(&self, records: &[Record]) -> Result<()> {
        fsx::write_json(&self.path, &records)
    }
    pub fn recover(&self) -> Result<Option<String>> {
        let records = self.load()?;
        self.store.recover(|id| records.iter().any(|r| r.change == id) || self.gone_marker(id))
    }
    /// An uninstall leaves no record behind, so a finished one is noted in its backup set.
    fn gone_marker(&self, id: &str) -> bool {
        fsx::read_json::<BackupSet>(&self.store.backups.join(id).join("set.json")).is_ok_and(|s| s.record.is_some())
            && self.load().is_ok_and(|rs| {
                let set: BackupSet = fsx::read_json(&self.store.backups.join(id).join("set.json")).unwrap_or_default();
                let was = set.record.as_ref().and_then(|r| r["id"].as_str()).unwrap_or_default();
                !rs.iter().any(|r| r.id == was)
            })
    }
    fn tag_set(&self, id: &str, record: &Record) -> Result<()> {
        let path = self.store.backups.join(id).join("set.json");
        if !path.exists() {
            return Ok(());
        }
        let mut set: BackupSet = fsx::read_json(&path)?;
        set.record = Some(serde_json::to_value(record)?);
        fsx::write_json(&path, &set)
    }

    pub fn install(&self, job: Install, progress: Progress) -> Result<Record> {
        let mut records = self.load()?;
        let r = job.runner;
        let paths = targets(r, job.plan, job.game)?;
        ensure!(!paths.is_empty(), "没有可安装的内容");
        let old = records.iter().position(|x| x.info.uid == job.info.uid && runner::same_path(&x.runner_dir, &r.dir));
        let old = old.map(|i| records.remove(i));
        let mut seen = HashSet::new();
        for p in &paths {
            ensure!(seen.insert(key(p)), "这个模组中有两个文件要放到同一位置：{}", p.display());
            if let Some(o) = records.iter().find(|o| o.owns(p)) {
                bail!("{} 属于 {}。请先卸载它。", p.display(), o.info.name);
            }
        }
        let prev: HashMap<String, &RecFile> =
            old.iter().flat_map(|o| &o.files).map(|f| (key(&f.path), f)).collect();
        let (mut changes, mut files, mut dirs) = (Vec::new(), Vec::new(), Vec::new());
        for (f, path) in job.plan.files.iter().zip(&paths) {
            let src = job.stage.join(&f.src);
            let before = prev.get(&key(path)).copied();
            if f.keep_existing && path.exists() && before.is_none() {
                continue; // the user's own file: neither replaced nor claimed
            }
            let sha256 = fsx::sha256_file(&src)?;
            let here = before.and_then(RecFile::locate);
            let game = f.root == Root::Game;
            ensure!(!game || path.is_file(), "{} 已不在你的游戏文件夹中", path.display());
            let mut backup = before.and_then(|b| b.backup.clone());
            if game
                && let (Some(b), Some((at, _))) = (before, &here)
                && fsx::sha256_file(at)? != b.sha256
            {
                backup = None; // a game update replaced it, so that newer file is the original now
            }
            let mut rec = RecFile { path: path.clone(), sha256, slot: f.slot, backup, game };
            if let (Some(b), Some((at, _))) = (before, &here)
                && (f.keep_existing || is_settings(path))
                && fsx::sha256_file(at)? != b.sha256
            {
                rec.sha256 = b.sha256.clone(); // still counts as changed by the user
                files.push(rec);
                continue;
            }
            // Updating a mod that is switched off leaves it off.
            let to = match &here {
                Some((at, false)) => at.clone(),
                _ => path.clone(),
            };
            for d in to.ancestors().skip(1).take_while(|d| !d.exists()) {
                if !dirs.iter().any(|x: &PathBuf| x == d) {
                    dirs.push(d.to_path_buf());
                }
            }
            changes.push((to, Some(src)));
            files.push(rec);
        }
        // Files the new version no longer ships.
        for b in prev.values().filter(|b| !seen.contains(&key(&b.path))) {
            if is_hook(&b.path) && old.as_ref().is_some_and(|o| heir(o, &records).is_some()) {
                continue;
            }
            if let Some((at, _)) = b.locate()
                && fsx::sha256_file(&at)? == b.sha256
                && (!b.game || b.original().is_some())
            {
                changes.push((at, b.backup.clone()));
            }
        }
        dirs.extend(old.iter().flat_map(|o| o.dirs.clone()));
        let change = new_id();
        let label = format!("{} {}", if old.is_some() { "更新" } else { "安装" }, job.info.name);
        let mut record = Record {
            id: old.as_ref().map_or_else(|| change.clone(), |o| o.id.clone()),
            change: change.clone(),
            info: job.info.clone(),
            version: job.version,
            asset: job.asset,
            runner_dir: r.dir.clone(),
            installed_at: old.as_ref().map_or_else(now, |o| o.installed_at.clone()),
            updated_at: now(),
            files,
            dirs,
            framework: job.plan.framework.clone(),
            manifest_id: job.plan.manifest_id.clone(),
            needs: need_names(job.plan),
            builds: job.plan.needs.builds.clone(),
            seen_build: job.game_build,
            adopted: false,
            report: Some(job.report),
        };
        self.store.run(&change, &label, changes, progress, |steps| {
            for s in steps {
                if let Some(f) = record.files.iter_mut().find(|f| f.path == s.target)
                    && (!prev.contains_key(&key(&f.path)) || (f.game && f.backup.is_none()))
                {
                    f.backup = s.undo.clone();
                }
            }
            if let Some(o) = &old {
                self.tag_set(&change, o)?;
            }
            records.push(record.clone());
            self.save(&records)
        })?;
        Ok(record)
    }

    pub fn preview_uninstall(&self, id: &str) -> Result<Preview> {
        let records = self.load()?;
        let rec = records.iter().find(|r| r.id == id).context("该模组已不再安装")?;
        let mut p = Preview::default();
        let others: Vec<Record> = records.iter().filter(|o| o.id != id).cloned().collect();
        let passed_on = heir(rec, &others).is_some();
        for f in rec.files.iter().filter(|f| !(passed_on && is_hook(&f.path))) {
            match f.locate() {
                None => p.missing.push(f.path.clone()),
                Some((at, _)) if f.game && (f.original().is_none() || fsx::sha256_file(&at)? != f.sha256) => p.kept.push(at),
                Some((at, _)) if fsx::sha256_file(&at)? != f.sha256 => p.changed.push(at),
                Some((at, _)) => {
                    if f.backup.as_ref().is_some_and(|b| b.exists()) {
                        p.restore.push(f.path.clone());
                    }
                    p.remove.push(at);
                }
            }
        }
        if let Some(fw) = &rec.framework {
            p.dependents = records
                .iter()
                .filter(|o| o.id != id && o.runner_dir == rec.runner_dir && o.needs.contains(fw))
                .map(|o| o.info.name.clone())
                .collect();
        }
        Ok(p)
    }

    /// Returns the files left in place because they changed since install.
    pub fn uninstall(&self, id: &str, remove_changed: bool, progress: Progress) -> Result<Vec<PathBuf>> {
        let mut records = self.load()?;
        let i = records.iter().position(|r| r.id == id).context("该模组已不再安装")?;
        let rec = records.remove(i);
        let (mut changes, mut kept) = (Vec::new(), Vec::new());
        let heir = heir(&rec, &records);
        for f in &rec.files {
            if let Some(h) = heir.filter(|_| is_hook(&f.path)) {
                records[h].files.push(f.clone());
                continue;
            }
            let Some((at, on)) = f.locate() else { continue };
            if (f.game && f.original().is_none()) || ((!remove_changed || f.game) && fsx::sha256_file(&at)? != f.sha256) {
                kept.push(at);
                continue;
            }
            let original = f.original();
            if on || original.is_none() {
                changes.push((at, original));
            } else {
                changes.push((at, None));
                changes.push((f.path.clone(), original));
            }
        }
        // A folder another mod still uses passes to that mod, which removes it later.
        for d in &rec.dirs {
            if let Some(o) = records.iter_mut().find(|o| o.files.iter().any(|f| f.path.starts_with(d)) && !o.dirs.contains(d)) {
                o.dirs.push(d.clone());
            }
        }
        let change = new_id();
        self.store.run(&change, &format!("卸载 {}", rec.info.name), changes, progress, |_| {
            self.tag_set(&change, &rec)?;
            self.save(&records)
        })?;
        prune(&rec.dirs);
        Ok(kept)
    }

    pub fn set_enabled(&self, id: &str, on: bool) -> Result<()> {
        let records = self.load()?;
        let rec = records.iter().find(|r| r.id == id).context("该模组已不再安装")?;
        let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
        let files: Vec<_> = rec.files.iter().filter_map(|f| f.slot.map(|s| (f, s))).collect();
        ensure!(!files.is_empty(), "这个模组没有可以开关的部分。请改为卸载。");
        for (f, slot) in files {
            let Some((at, is_on)) = f.locate() else { continue };
            if is_on == on {
                continue;
            }
            match runner::toggle(&at, slot, on) {
                Ok(to) => done.push((at, to)),
                Err(e) => {
                    for (from, to) in done.iter().rev() {
                        let _ = fsx::rename_new(to, from);
                    }
                    return Err(e.context("没有任何更改"));
                }
            }
        }
        Ok(())
    }

    /// Start tracking a file that was already in a mod folder.
    pub fn adopt(&self, r: &Runner, found: &FoundMod, info: ModInfo) -> Result<Record> {
        let mut records = self.load()?;
        ensure!(!records.iter().any(|x| x.owns(&found.path)), "Palm 已经在跟踪这个文件");
        ensure!(
            !records.iter().any(|x| x.info.uid == info.uid && x.runner_dir == r.dir),
            "{} 已存在于你的已安装列表中",
            info.name
        );
        let id = new_id();
        let rec = Record {
            change: id.clone(),
            id,
            info,
            version: None,
            asset: found.name.clone(),
            runner_dir: r.dir.clone(),
            installed_at: now(),
            updated_at: now(),
            files: vec![RecFile {
                path: runner::toggled_path(&found.path, found.slot, true)?,
                sha256: fsx::sha256_file(&found.path)?,
                slot: Some(found.slot),
                backup: None,
                game: false,
            }],
            dirs: vec![],
            framework: None,
            manifest_id: None,
            needs: if found.slot == Slot::Native { vec![] } else { vec!["vise".into()] },
            builds: None,
            seen_build: None,
            adopted: true,
            report: None,
        };
        records.push(rec.clone());
        self.save(&records)?;
        Ok(rec)
    }

    /// Note the game version mods are used with: for these mods, or for all that have none yet.
    pub fn note_build(&self, build: &str, ids: Option<&[String]>) -> Result<()> {
        let mut records = self.load()?;
        let mut changed = false;
        for r in &mut records {
            if ids.map_or(r.seen_build.is_none(), |ids| ids.contains(&r.id)) {
                r.seen_build = Some(build.into());
                changed = true;
            }
        }
        if changed { self.save(&records) } else { Ok(()) }
    }

    /// Undo an update or an uninstall from its backup set.
    pub fn restore(&self, set_id: &str, progress: Progress) -> Result<()> {
        let mut records = self.load()?;
        let set = self.store.sets().into_iter().find(|s| s.id == set_id).context("这个备份已不存在")?;
        let old: Record = serde_json::from_value(
            set.record.clone().context("这些文件属于一个已安装的模组。卸载该模组即可将其恢复。")?,
        )?;
        let cur = records.iter().position(|r| r.id == old.id).map(|i| records.remove(i));
        let mut changes: Vec<(PathBuf, Option<PathBuf>)> =
            set.files.iter().map(|f| (f.target.clone(), Some(f.copy.clone()))).collect();
        let coming: HashSet<String> = set.files.iter().map(|f| key(&f.target)).collect();
        for (t, _) in &changes {
            if let Some(o) = records.iter().find(|r| r.owns(t)) {
                bail!("{} 现在属于 {}。请先卸载它。", t.display(), o.info.name);
            }
        }
        for f in old.files.iter().filter(|f| f.game && coming.contains(&key(&f.path)) && f.path.is_file()) {
            let now = fsx::sha256_file(&f.path)?;
            let ours = cur.iter().flat_map(|c| &c.files).any(|c| key(&c.path) == key(&f.path) && c.sha256 == now);
            let original = f.original().map(|b| fsx::sha256_file(&b)).transpose()?;
            ensure!(
                ours || original.as_ref() == Some(&now),
                "{} 自那以后发生了变化（可能是游戏更新导致的）。请改为重新安装该模组。",
                f.path.display()
            );
        }
        for f in cur.iter().flat_map(|c| &c.files) {
            if old.files.iter().any(|o| key(&o.path) == key(&f.path)) {
                continue;
            }
            if let Some((at, _)) = f.locate()
                && !coming.contains(&key(&at))
                && fsx::sha256_file(&at)? == f.sha256
                && (!f.game || f.original().is_some())
            {
                changes.push((at, f.backup.clone()));
            }
        }
        let change = new_id();
        self.store.run(&change, &format!("恢复 {}", old.info.name), changes, progress, |_| {
            if let Some(c) = &cur {
                self.tag_set(&change, c)?;
            }
            let mut back = old.clone();
            // A shared file may have passed to another mod meanwhile.
            back.files.retain(|f| !records.iter().any(|r| r.owns(&f.path)));
            back.change = change.clone();
            records.push(back);
            self.save(&records)
        })
    }

    /// Delete backup sets older than `days`, except ones an installed mod still needs.
    pub fn purge(&self, days: i64) -> Result<usize> {
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        let sets = self.store.sets();
        let mut holders: Vec<Record> = self.load()?;
        holders.extend(
            sets.iter().filter(|s| s.at > cutoff).filter_map(|s| serde_json::from_value(s.record.clone()?).ok()),
        );
        let mut n = 0;
        for s in sets.iter().filter(|s| s.at <= cutoff) {
            let dir = self.store.backups.join(&s.id);
            let held = holders.iter().flat_map(|r| &r.files).any(|f| f.backup.as_ref().is_some_and(|b| b.starts_with(&dir)));
            if !held {
                self.store.drop_set(&s.id)?;
                n += 1;
            }
        }
        Ok(n)
    }
}

pub fn need_names(plan: &Plan) -> Vec<String> {
    [(plan.needs.vise, "vise"), (plan.needs.vicehook, "vicehook"), (plan.needs.scripthook, "scripthook-vi")]
        .into_iter()
        .filter(|(on, n)| *on && plan.framework.as_deref() != Some(n))
        .map(|(_, n)| n.to_string())
        .chain(plan.needs.other_mods.iter().map(|m| format!("mod:{m}")))
        .chain(plan.programs.iter().map(|p| format!("program:{p}")))
        .collect()
}

/// Remove folders an install created, deepest first, only while they are empty.
fn prune(dirs: &[PathBuf]) {
    let mut dirs = dirs.to_vec();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = fs::remove_dir(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        plan::{self, Place},
        runner::tests::fixture,
        txn::CRASH_AFTER,
    };

    struct Fx {
        t: tempfile::TempDir,
        exe: PathBuf,
        lib: Library,
        n: usize,
    }
    impl Fx {
        fn new() -> Self {
            let (t, exe) = fixture();
            let lib = Library::new(&t.path().join("data"));
            Fx { t, exe, lib, n: 0 }
        }
        fn runner(&self) -> Runner {
            runner::inspect(&self.exe, None, None).unwrap()
        }
        fn p(&self, rel: &str) -> PathBuf {
            self.exe.parent().unwrap().join(rel)
        }
        fn read(&self, rel: &str) -> String {
            fs::read_to_string(self.p(rel)).unwrap()
        }
        fn install(&mut self, uid: &str, files: &[(&str, &str)]) -> Result<Record> {
            self.n += 1;
            let stage = self.t.path().join(format!("stage{}", self.n));
            for (f, b) in files {
                fs::create_dir_all(stage.join(f).parent().unwrap()).unwrap();
                fs::write(stage.join(f), b).unwrap();
            }
            let r = self.runner();
            let mut plan = plan::build(&stage, &r, None, Place::Auto)?;
            let game = self.t.path().join("game");
            fs::create_dir_all(&game)?;
            plan::game_archives(&mut plan, &stage, Some(&game), None, Some(true))?;
            share_hook(&mut plan, &stage, &r, &self.lib.load()?, uid)?;
            let info = ModInfo { uid: uid.into(), name: uid.into(), ..Default::default() };
            self.lib.install(
                Install { runner: &r, game: Some(&game), stage: &stage, plan: &plan, info: &info, version: None, asset: "a.zip".into(), report: Report::default(), game_build: Some("1.0.2.1".into()) },
                &|_, _, _| {},
            )
        }
        fn snapshot(&self) -> Vec<(String, String)> {
            let d = self.exe.parent().unwrap();
            fsx::walk(d).unwrap().into_iter().map(|f| (f.clone(), fsx::sha256_file(&d.join(f)).unwrap())).collect()
        }
    }

    #[test]
    fn uninstall_returns_the_folder_to_exactly_what_it_was() {
        let mut f = Fx::new();
        fs::write(f.p("mods/shared.toml"), "mine").unwrap();
        fs::write(f.p("mods/vi_radio.asi"), "not palm's").unwrap();
        let before = f.snapshot();
        let r = f.install("a", &[("mods/a.asi", "MZ"), ("mods/A/x.png", "p"), ("mods/shared.toml", "theirs")]).unwrap();
        assert_eq!(f.read("mods/shared.toml"), "theirs");
        assert_eq!(f.lib.preview_uninstall(&r.id).unwrap().restore.len(), 1);
        assert!(f.lib.uninstall(&r.id, false, &|_, _, _| {}).unwrap().is_empty());
        assert_eq!(f.snapshot(), before);
        assert!(!f.p("mods/A").exists());
        assert!(f.lib.load().unwrap().is_empty());
    }

    #[test]
    fn uninstall_keeps_edited_files_unless_told_otherwise() {
        let mut f = Fx::new();
        let r = f.install("a", &[("mods/a.asi", "MZ"), ("mods/a.ini", "v=1")]).unwrap();
        fs::write(f.p("mods/a.ini"), "v=2").unwrap();
        fs::write(f.p("mods/a.log"), "made by the mod").unwrap();
        assert_eq!(f.lib.uninstall(&r.id, false, &|_, _, _| {}).unwrap(), [f.p("mods/a.ini")]);
        assert_eq!(f.read("mods/a.ini"), "v=2");
        assert!(f.p("mods/a.log").exists() && !f.p("mods/a.asi").exists());
    }

    #[test]
    fn one_mod_cannot_take_anothers_file_even_when_that_one_is_off() {
        let mut f = Fx::new();
        let a = f.install("a", &[("mods/same.asi", "MZ1")]).unwrap();
        f.lib.set_enabled(&a.id, false).unwrap();
        let e = f.install("b", &[("mods/SAME.asi", "MZ2")]).unwrap_err();
        assert!(e.to_string().contains("属于 a"), "{e}");
    }

    #[test]
    fn update_keeps_settings_and_off_state_and_can_be_undone() {
        let mut f = Fx::new();
        let a = f.install("a", &[("mods/a.asi", "MZ1"), ("mods/a.ini", "d"), ("mods/old.dll", "MZo")]).unwrap();
        fs::write(f.p("mods/a.ini"), "mine").unwrap();
        f.lib.set_enabled(&a.id, false).unwrap();
        let before = f.snapshot();
        let b = f.install("a", &[("mods/a.asi", "MZ2"), ("mods/a.ini", "d2"), ("mods/new.dll", "MZn")]).unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(f.read("mods/a.asi.disabled"), "MZ2");
        assert!(!f.p("mods/a.asi").exists() && !f.p("mods/old.dll.disabled").exists());
        assert_eq!(f.read("mods/a.ini"), "mine");
        let set = f.lib.store.sets().into_iter().find(|s| s.label.starts_with("更新")).unwrap();
        f.lib.restore(&set.id, &|_, _, _| {}).unwrap();
        assert_eq!(f.snapshot(), before);
        assert_eq!(f.lib.load().unwrap().len(), 1);
    }

    #[test]
    fn an_uninstall_can_be_undone() {
        let mut f = Fx::new();
        let a = f.install("a", &[("plugins/a.asi", "MZ"), ("scripts/a.luau", "x")]).unwrap();
        let before = f.snapshot();
        f.lib.uninstall(&a.id, false, &|_, _, _| {}).unwrap();
        let set = f.lib.store.sets().into_iter().find(|s| s.label.starts_with("卸载")).unwrap();
        f.lib.restore(&set.id, &|_, _, _| {}).unwrap();
        assert_eq!(f.snapshot(), before);
        assert_eq!(f.lib.load().unwrap()[0].state(), State::On);
    }

    #[test]
    fn a_power_cut_during_update_leaves_the_old_version_working() {
        let mut f = Fx::new();
        f.install("a", &[("mods/a.asi", "MZ1"), ("mods/b.dll", "MZ1")]).unwrap();
        let before = f.snapshot();
        CRASH_AFTER.set(Some(1));
        assert!(f.install("a", &[("mods/a.asi", "MZ2"), ("mods/b.dll", "MZ2")]).is_err());
        CRASH_AFTER.set(None);
        assert_ne!(f.snapshot(), before);
        assert!(f.lib.recover().unwrap().is_some());
        assert_eq!(f.snapshot(), before);
    }

    #[test]
    fn toggling_covers_every_loader_and_reports_damage() {
        let mut f = Fx::new();
        let a = f.install("a", &[("mods/a.asi", "MZ"), ("plugins/p.asi", "MZ"), ("scripts/s.luau", "")]).unwrap();
        f.lib.set_enabled(&a.id, false).unwrap();
        assert!(f.p("plugins/.disabled/p.asi").exists() && f.p("mods/a.asi.disabled").exists());
        assert_eq!(f.lib.load().unwrap()[0].state(), State::Off);
        f.lib.set_enabled(&a.id, true).unwrap();
        assert_eq!(f.lib.load().unwrap()[0].state(), State::On);
        fs::remove_file(f.p("mods/a.asi")).unwrap();
        assert_eq!(f.lib.load().unwrap()[0].state(), State::Damaged);
    }

    #[test]
    fn adopting_then_uninstalling_keeps_a_copy() {
        let f = Fx::new();
        fs::write(f.p("mods/radio.asi"), "MZ radio").unwrap();
        let r = f.runner();
        let found = runner::scan(&r).into_iter().find(|m| m.name == "radio.asi").unwrap();
        let info = ModInfo { uid: "local:radio.asi".into(), name: "radio".into(), ..Default::default() };
        let rec = f.lib.adopt(&r, &found, info).unwrap();
        f.lib.uninstall(&rec.id, false, &|_, _, _| {}).unwrap();
        assert!(!f.p("mods/radio.asi").exists());
        let set = f.lib.store.sets().remove(0);
        assert_eq!(fs::read_to_string(&set.files[0].copy).unwrap(), "MZ radio");
    }

    #[test]
    fn a_shared_vicehook_stays_until_the_last_mod_that_needs_it_goes() {
        let mut f = Fx::new();
        let before = f.snapshot();
        let a = f.install("kerosene", &[("mods/K.asi", "MZ"), ("mods/ViceHook.dll", "MZ hook")]).unwrap();
        let b = f.install("riptide", &[("mods/R.asi", "MZ"), ("mods/ViceHook.dll", "MZ newer")]).unwrap();
        assert_eq!((a.files.len(), b.files.len()), (2, 1));
        assert_eq!(f.lib.preview_uninstall(&a.id).unwrap().remove.len(), 1);
        f.lib.uninstall(&a.id, false, &|_, _, _| {}).unwrap();
        assert_eq!(f.read("mods/ViceHook.dll"), "MZ hook");
        f.lib.uninstall(&b.id, false, &|_, _, _| {}).unwrap();
        assert_eq!(f.snapshot(), before);
    }

    #[test]
    fn a_shared_folder_goes_with_the_last_mod_in_it() {
        let mut f = Fx::new();
        let before = f.snapshot();
        let a = f.install("a", &[("mods/A.asi", "MZ"), ("mods/shared/a.txt", "")]).unwrap();
        let b = f.install("b", &[("mods/B.asi", "MZ"), ("mods/shared/b.txt", "")]).unwrap();
        let dir = a.files.iter().find(|f| f.path.ends_with("a.txt")).unwrap().path.parent().unwrap().to_path_buf();
        f.lib.uninstall(&a.id, false, &|_, _, _| {}).unwrap();
        assert!(dir.exists());
        f.lib.uninstall(&b.id, false, &|_, _, _| {}).unwrap();
        assert!(!dir.exists());
        assert_eq!(f.snapshot(), before);
    }

    #[test]
    fn a_replaced_game_archive_comes_back_and_is_never_deleted() {
        let mut f = Fx::new();
        let rpf = f.t.path().join("game/data.rpf");
        fs::create_dir_all(rpf.parent().unwrap()).unwrap();
        let now = || fs::read_to_string(&rpf).unwrap();
        fs::write(&rpf, "game 1").unwrap();

        let a = f.install("a", &[("data.rpf", "mod 1")]).unwrap();
        assert_eq!(now(), "mod 1");
        f.install("a", &[("data.rpf", "mod 2")]).unwrap();
        assert!(f.install("b", &[("data.rpf", "other")]).is_err());
        f.lib.uninstall(&a.id, false, &|_, _, _| {}).unwrap();
        assert_eq!(now(), "game 1");
        let set = f.lib.store.sets().into_iter().find(|s| s.label.starts_with("卸载")).unwrap();
        f.lib.restore(&set.id, &|_, _, _| {}).unwrap();
        assert_eq!(now(), "mod 2");

        // A game update writes a new archive: no stale original may overwrite it.
        fs::write(&rpf, "game 2").unwrap();
        assert_eq!(f.lib.preview_uninstall(&a.id).unwrap().kept.len(), 1);
        f.install("a", &[("data.rpf", "mod 3")]).unwrap();
        f.lib.uninstall(&a.id, false, &|_, _, _| {}).unwrap();
        assert_eq!(now(), "game 2");
        let b = f.install("a", &[("data.rpf", "mod 4")]).unwrap();
        fs::write(&rpf, "game 3").unwrap();
        assert_eq!(f.lib.uninstall(&b.id, true, &|_, _, _| {}).unwrap().len(), 1);
        assert_eq!(now(), "game 3");
        assert!(f.lib.restore(&set.id, &|_, _, _| {}).is_err());

        // Without the original there is nothing to put back, so the file stays.
        let c = f.install("a", &[("data.rpf", "mod 5")]).unwrap();
        fs::remove_file(c.files[0].backup.as_ref().unwrap()).unwrap();
        f.lib.uninstall(&c.id, true, &|_, _, _| {}).unwrap();
        assert_eq!(now(), "mod 5");
    }

    #[test]
    fn purge_never_drops_originals_in_use() {
        let mut f = Fx::new();
        fs::write(f.p("mods/x.ini"), "mine").unwrap();
        let a = f.install("a", &[("mods/x.ini", "t"), ("mods/a.asi", "MZ")]).unwrap();
        assert_eq!(f.lib.purge(-1).unwrap(), 0);
        f.lib.uninstall(&a.id, false, &|_, _, _| {}).unwrap();
        assert_eq!(f.read("mods/x.ini"), "mine");
        assert_eq!(f.lib.purge(-1).unwrap(), 2);
    }
}
