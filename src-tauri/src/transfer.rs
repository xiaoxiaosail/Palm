//! Copy tracked mods from one runner to another, such as Vodka to Shadder and back. Each mod
//! goes through the normal install, so it gets the same ownership checks, backups and undo.
//! Settings files already in the other runner are kept, never replaced.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Serialize;

use crate::{
    fsx,
    library::{self, Record},
    plan::{Plan, PlannedFile, Root},
    runner::{Runner, same_path},
};

/// Folders and files that belong to one runner: its graphics add-ons, its own trainer, logs.
const NEVER: &[&str] = &["shader-replace", "mods-optional", "logs", "dlss", "dlss-int8", "fsr", "xess", "streamline", "d3d12", "dittosr"];

fn never(rel: &str) -> bool {
    let low = rel.to_ascii_lowercase();
    let top = low.split('/').next().unwrap_or_default();
    NEVER.contains(&top) || low.ends_with(".log") || low.contains("rtxmfg")
}

/// The user's options: settings files, and data files lying loose beside the mods. Data in a
/// mod's own subfolder is part of the mod and follows the source.
fn is_option(root: Root, rel: &str) -> bool {
    let low = rel.to_ascii_lowercase();
    let ext = low.rsplit_once('.').map_or("", |(_, e)| e);
    ["ini", "toml", "cfg", "conf", "yaml", "yml"].contains(&ext) || (ext == "json" && low.matches('/').count() <= usize::from(root == Root::Runner))
}

/// One mod, ready to install into the other runner.
pub struct Piece {
    pub plan: Plan,
    /// Where each planned file is read from, in the same order.
    pub from: Vec<PathBuf>,
    /// Planned files that are switched off in the source.
    pub off: Vec<usize>,
    pub skipped: Vec<(String, String)>,
}

/// The planned place of a file under a runner: its native folder first, then its own folder.
fn place(path: &Path, r: &Runner) -> Option<(Root, String)> {
    let rel = |p: &Path| p.to_string_lossy().replace('\\', "/");
    if let Some(d) = r.native_dirs.iter().chain([&r.native_dir]).find(|d| path.starts_with(d)) {
        return Some((Root::Native, rel(path.strip_prefix(d).ok()?)));
    }
    Some((Root::Runner, rel(path.strip_prefix(&r.dir).ok()?)))
}

pub fn piece(rec: &Record, from: &Runner) -> Piece {
    let mut p = Piece { plan: Plan::default(), from: vec![], off: vec![], skipped: vec![] };
    for f in &rec.files {
        let shown = f.path.display().to_string();
        if f.game {
            p.skipped.push((shown, "这是一个游戏档案。两个运行器共用你的游戏文件夹，所以它已经在那里了。".into()));
            continue;
        }
        let Some((at, on)) = f.locate() else {
            p.skipped.push((shown, format!("在 {} 中缺失。", from.name)));
            continue;
        };
        let Some((root, rel)) = place(&f.path, from) else {
            p.skipped.push((shown, format!("位于 {} 的文件夹之外。", from.name)));
            continue;
        };
        if never(&rel) {
            p.skipped.push((shown, format!("仅属于 {}。", from.name)));
            continue;
        }
        if !on && f.slot.is_some() {
            p.off.push(p.plan.files.len());
        }
        let size = std::fs::metadata(&at).map(|m| m.len()).unwrap_or(0);
        // VISE's game profiles are part of VISE, not settings: it loads nothing without them.
        let keep = is_option(root, &rel) && !(rec.framework.as_deref() == Some("vise") && rel.to_ascii_lowercase().starts_with("profiles/"));
        p.plan.files.push(PlannedFile { src: p.from.len().to_string(), root, rel, size, slot: f.slot, keep_existing: keep });
        p.from.push(at);
    }
    // Settings the mod wrote for itself, which its download never had: the user's choices.
    for at in library::option_files(rec).into_iter().filter(|o| !rec.files.iter().any(|f| same_path(&f.path, o))) {
        if let Some((root, rel)) = place(&at, from).filter(|(_, r)| !never(r)) {
            let size = std::fs::metadata(&at).map(|m| m.len()).unwrap_or(0);
            p.plan.files.push(PlannedFile { src: p.from.len().to_string(), root, rel, size, slot: None, keep_existing: true });
            p.from.push(at);
        }
    }
    // Programs the mod's own setup put in its folder. Palm never copies or runs programs.
    for f in rec.files.iter().filter(|f| f.slot.is_some()) {
        let own = f.path.parent().map(|d| d.join(f.path.file_stem().unwrap_or_default()));
        for e in own.and_then(|d| fsx::walk(&d).ok().map(|w| (d, w))).into_iter().flat_map(|(d, w)| w.into_iter().map(move |r| d.join(r))) {
            if e.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) && !rec.files.iter().any(|r| same_path(&r.path, &e)) {
                p.skipped.push((e.display().to_string(), "这是模组自带的安装程序添加的程序。Palm 不复制程序：请在目标运行器中重新运行该模组的安装程序。".into()));
            }
        }
    }
    p.plan.framework = rec.framework.clone();
    p.plan.manifest_id = rec.manifest_id.clone();
    p.plan.needs.builds = rec.builds.clone();
    let has = |n: &str| rec.needs.iter().any(|x| x == n);
    (p.plan.needs.vise, p.plan.needs.vicehook, p.plan.needs.scripthook) = (has("vise"), has("vicehook"), has("scripthook-vi"));
    p
}

/// Copy the source files into a stage folder, named as the plan expects.
pub fn stage(p: &Piece, dir: &Path) -> Result<()> {
    for (i, from) in p.from.iter().enumerate() {
        fsx::copy_verified(from, &dir.join(i.to_string()))?;
    }
    Ok(())
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    /// The version already tracked in the other runner, when it is there.
    pub there: Option<String>,
    pub add: usize,
    /// Different files already there. They are backed up first.
    pub replace: Vec<String>,
    /// Already there and identical; Palm starts tracking them.
    pub same: usize,
    /// Settings already there, kept as they are.
    pub keep: Vec<String>,
    pub skipped: Vec<(String, String)>,
    /// Why this mod cannot be copied.
    pub blocked: Option<String>,
}

/// The version `to` already has of this mod, when it is newer than the one being copied.
pub fn newer_there(rec: &Record, all: &[Record], to: &Runner) -> Option<String> {
    let have = crate::plan::first_version(rec.version.as_deref()?)?;
    all.iter()
        .filter(|o| o.info.uid == rec.info.uid && same_path(&o.runner_dir, &to.dir))
        .filter_map(|o| o.version.clone())
        .find(|v| crate::plan::first_version(v).is_some_and(|t| crate::plan::cmp_version(&t, &have).is_gt()))
}

/// What copying each of `records` from `from` to `to` would change, without changing anything.
pub fn preview(records: &[Record], all: &[Record], from: &Runner, to: &Runner) -> Vec<Item> {
    records
        .iter()
        .map(|rec| {
            let p = piece(rec, from);
            let there = all.iter().find(|o| o.info.uid == rec.info.uid && same_path(&o.runner_dir, &to.dir));
            let mut it = Item {
                id: rec.id.clone(),
                name: rec.info.name.clone(),
                version: rec.version.clone(),
                there: there.map(|t| t.version.clone().unwrap_or_else(|| "未知版本".into())),
                skipped: p.skipped.clone(),
                ..Default::default()
            };
            if let Some(v) = newer_there(rec, all, to) {
                it.blocked = Some(format!("{} 已经有更新的版本（{v}）。复制会撤销那次更新。", to.name));
                return it;
            }
            if p.plan.files.is_empty() {
                it.blocked = Some("其中没有可以复制的内容。".into());
                return it;
            }
            let targets = match library::targets(to, &p.plan, None) {
                Ok(t) => t,
                Err(e) => {
                    it.blocked = Some(format!("{e:#}"));
                    return it;
                }
            };
            for ((f, target), src) in p.plan.files.iter().zip(&targets).zip(&p.from) {
                let shown = target.display().to_string();
                if let Some(o) = all.iter().find(|o| o.info.uid != rec.info.uid && o.owns(target)) {
                    it.blocked = Some(format!("{shown} 在目标位置属于 {}。请先卸载它。", o.info.name));
                } else if !target.exists() {
                    it.add += 1;
                } else if matches!((fsx::sha256_file(target), fsx::sha256_file(src)), (Ok(a), Ok(b)) if a == b) {
                    it.same += 1;
                } else if f.keep_existing {
                    it.keep.push(shown);
                } else {
                    it.replace.push(shown);
                }
            }
            it
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compat::Report,
        library::{Install, Library},
        plan::{self, Place},
        runner::{self, tests::fixture},
        sources::ModInfo,
    };
    use std::fs;

    #[test]
    fn copies_a_mod_keeps_settings_there_and_can_be_undone() {
        let (t, exe) = fixture();
        let (_t2, exe2) = fixture();
        let (a, b) = (runner::inspect(&exe, None, None).unwrap(), runner::inspect(&exe2, None, None).unwrap());
        let lib = Library::new(&t.path().join("data"));
        let stage = t.path().join("stage");
        for (f, body) in [("mods/es.asi", "MZ new"), ("mods/es.ini", "price=1"), ("mods/es/data.json", "{}")] {
            fs::create_dir_all(stage.join(f).parent().unwrap()).unwrap();
            fs::write(stage.join(f), body).unwrap();
        }
        let plan = plan::build(&stage, &a, None, Place::Auto).unwrap();
        let info = ModInfo { uid: "es".into(), name: "ES".into(), ..Default::default() };
        let job = |r, stage, plan| Install { runner: r, game: None, stage, plan, info: &info, version: Some("1.2".into()), asset: "es.zip".into(), report: Report::default(), game_build: None };
        let rec = lib.install(job(&a, &stage, &plan), &|_, _, _| {}).unwrap();
        lib.set_enabled(&rec.id, false).unwrap();

        // Shadder already holds a hand-copied older version, with its own prices.
        fs::write(b.dir.join("mods/es.asi"), "MZ old").unwrap();
        fs::write(b.dir.join("mods/es.ini"), "price=9").unwrap();
        fs::write(b.dir.join("shader-replace.log"), "x").unwrap();
        let before: Vec<_> = fsx::walk(&b.dir).unwrap().into_iter().map(|f| (f.clone(), fs::read(b.dir.join(&f)).unwrap())).collect();

        let all = lib.load().unwrap();
        let it = &preview(&all, &all, &a, &b)[0];
        assert_eq!((it.add, it.same, it.replace.len(), it.keep.len()), (1, 0, 1, 1), "{it:?}");

        // Settings the mod wrote for itself in its own folder travel too.
        fs::write(a.dir.join("mods/es/es.toml"), "look=0").unwrap();
        fs::write(a.dir.join("mods/es/tool.exe"), "MZ").unwrap();
        let p = piece(&all[0], &a);
        assert!(p.skipped.iter().any(|(f, _)| f.ends_with("tool.exe")), "a program left behind is named");
        let dir = t.path().join("copy");
        super::stage(&p, &dir).unwrap();
        let copied = lib.install(job(&b, &dir, &p.plan), &|_, _, _| {}).unwrap();
        assert_eq!(fs::read_to_string(b.dir.join("mods/es.asi")).unwrap(), "MZ new");
        assert_eq!(fs::read_to_string(b.dir.join("mods/es.ini")).unwrap(), "price=9");
        assert_eq!(fs::read_to_string(b.dir.join("mods/es/data.json")).unwrap(), "{}");
        assert_eq!(fs::read_to_string(b.dir.join("mods/es/es.toml")).unwrap(), "look=0");
        assert_eq!(p.off.len(), 1, "the source copy is switched off");

        // An older copy in the source never replaces a newer one there.
        let all = lib.load().unwrap();
        let mut older = all.iter().find(|r| same_path(&r.runner_dir, &a.dir)).unwrap().clone();
        older.version = Some("1.1".into());
        assert_eq!(newer_there(&older, &all, &b).as_deref(), Some("1.2"));
        assert!(preview(&[older.clone()], &all, &a, &b)[0].blocked.as_deref().is_some_and(|w| w.contains("更新的版本")));
        older.version = Some("1.2".into());
        assert!(newer_there(&older, &all, &b).is_none(), "the same version may be copied again");

        lib.uninstall(&copied.id, false, &|_, _, _| {}).unwrap();
        let after: Vec<_> = fsx::walk(&b.dir).unwrap().into_iter().map(|f| (f.clone(), fs::read(b.dir.join(&f)).unwrap())).collect();
        assert_eq!(after, before);
        assert_eq!(lib.load().unwrap().len(), 1, "the source mod stays");
    }

    #[test]
    fn vise_profiles_travel_as_part_of_vise_but_its_ini_stays_the_users() {
        let (t, exe) = fixture();
        let a = runner::inspect(&exe, None, None).unwrap();
        let lib = Library::new(&t.path().join("data"));
        let stage = t.path().join("stage");
        for f in ["profiles/9.9.json", "vise.ini"] {
            fs::create_dir_all(stage.join(f).parent().unwrap()).unwrap();
            fs::write(stage.join(f), "{}").unwrap();
        }
        let mut plan = Plan { framework: Some("vise".into()), ..Default::default() };
        for f in ["profiles/9.9.json", "vise.ini"] {
            plan.files.push(PlannedFile { src: f.into(), root: Root::Runner, rel: f.into(), size: 2, slot: None, keep_existing: false });
        }
        let info = ModInfo { uid: "vise".into(), name: "VISE".into(), ..Default::default() };
        let job = Install { runner: &a, game: None, stage: &stage, plan: &plan, info: &info, version: Some("0.8.0".into()), asset: "v.zip".into(), report: Report::default(), game_build: None };
        let rec = lib.install(job, &|_, _, _| {}).map_err(|e| format!("{e:#}")).unwrap();
        let p = piece(&rec, &a);
        let kept = |rel: &str| p.plan.files.iter().find(|f| f.rel.eq_ignore_ascii_case(rel)).map(|f| f.keep_existing);
        assert_eq!(kept("profiles/9.9.json"), Some(false), "a copy must bring the profile, or VISE loads nothing");
        assert_eq!(kept("vise.ini"), Some(true));
    }

    #[test]
    fn runner_only_folders_and_logs_never_travel() {
        assert!(never("shader-replace/a.hlsl") && never("mods-optional/worldsmith.dll") && never("x.log") && never("RTXMFG.ini"));
        assert!(!never("mods/vi_radio.asi") && !never("profiles/a.json"));
        let (n, r) = (Root::Native, Root::Runner);
        assert!(is_option(n, "es.ini") && is_option(n, "vi_radio_state.json") && is_option(r, "plugins/x.json"));
        assert!(!is_option(n, "gps/data.json") && !is_option(r, "plugins/x/data.json") && !is_option(n, "a.txt"));
    }
}
