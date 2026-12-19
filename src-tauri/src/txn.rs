//! All-or-nothing file changes.
//!
//! A journal naming every file is on disk before anything is touched. Order of work:
//!   1. copy each existing target into the backup set and verify the copy
//!   2. copy each new file beside its target as `<name>.palm-new` and verify it
//!   3. mark the journal `applying`, then swap the files in
//!   4. run the caller's commit (saving the install record) and drop the journal
//! Any error undoes the work. After a crash or power cut, `recover` does the same from
//! the journal the next time Palm starts.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::fsx;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    pub target: PathBuf,
    /// The file to put there. `None` removes the target.
    pub put: Option<PathBuf>,
    pub put_sha: Option<String>,
    /// Verified copy of what was there before.
    pub undo: Option<PathBuf>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Journal {
    id: String,
    label: String,
    applying: bool,
    steps: Vec<Step>,
    made_dirs: Vec<PathBuf>,
}

/// Kept beside the backup copies so a set can be listed and restored later.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSet {
    pub id: String,
    pub label: String,
    pub at: String,
    pub files: Vec<BackupFile>,
    /// The install record these files belonged to, so an update or uninstall can be undone.
    #[serde(default)]
    pub record: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFile {
    pub target: PathBuf,
    pub copy: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Store {
    pub journal: PathBuf,
    pub backups: PathBuf,
}

pub type Progress<'a> = &'a dyn Fn(usize, usize, &str);

#[cfg(test)]
thread_local! {
    /// Stop dead after this many swaps, leaving the disk as a power cut would.
    pub static CRASH_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

fn temp_name(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".palm-new");
    target.with_file_name(name)
}

fn place(from: &Path, target: &Path) -> Result<()> {
    let tmp = temp_name(target);
    fsx::copy_verified(from, &tmp)?;
    fs::rename(&tmp, target).with_context(|| format!("正在替换 {}。游戏是否仍在运行？", target.display()))
}

impl Store {
    pub fn pending(&self) -> bool {
        self.journal.exists()
    }

    /// Carry out `changes` as one unit. `commit` gets the finished steps and must save the
    /// caller's own state; if it fails the files are put back.
    pub fn run(
        &self,
        id: &str,
        label: &str,
        changes: Vec<(PathBuf, Option<PathBuf>)>,
        progress: Progress,
        commit: impl FnOnce(&[Step]) -> Result<()>,
    ) -> Result<()> {
        ensure!(!self.pending(), "上一次更改被中断了。请重启 Palm，以便先撤销该更改。");
        let set = self.backups.join(id);
        let size = |p: &Path| fs::metadata(p).map_or(0, |m| m.len());
        let space: Vec<_> = changes
            .iter()
            .flat_map(|(t, put)| [(set.clone(), size(t)), (t.clone(), put.as_deref().map_or(0, size))])
            .collect();
        fsx::ensure_space(&space)?;
        let mut journal = Journal { id: id.into(), label: label.into(), ..Default::default() };
        for (i, (target, put)) in changes.into_iter().enumerate() {
            let undo = target.exists().then(|| set.join(format!("{i:04}")));
            let put_sha = put.as_deref().map(fsx::sha256_file).transpose()?;
            journal.steps.push(Step { target, put, put_sha, undo });
        }
        fsx::write_json(&self.journal, &journal)?;
        match self.apply(&mut journal, &set, progress) {
            Ok(()) => {}
            #[cfg(test)]
            Err(e) if e.to_string() == "simulated crash" => return Err(e),
            Err(e) => return Err(self.fail(&journal, e)),
        }
        if let Err(e) = commit(&journal.steps) {
            return Err(self.fail(&journal, e));
        }
        fs::remove_file(&self.journal).context("关闭更改日志")
    }

    fn fail(&self, journal: &Journal, cause: anyhow::Error) -> anyhow::Error {
        match self.undo(journal) {
            Ok(()) => cause.context("未做任何更改：所有文件均已还原"),
            Err(e) => cause.context(format!(
                "还原文件也失败了（{e:#}）。请关闭游戏并重启 Palm 后重试。副本位于 {}",
                self.backups.join(&journal.id).display()
            )),
        }
    }

    fn apply(&self, j: &mut Journal, set: &Path, progress: Progress) -> Result<()> {
        let total = j.steps.len();
        let mut kept = BackupSet {
            id: j.id.clone(),
            label: j.label.clone(),
            at: chrono::Utc::now().to_rfc3339(),
            files: vec![],
            record: None,
        };
        for (i, s) in j.steps.iter().enumerate() {
            if let Some(undo) = &s.undo {
                progress(i, total, "备份中");
                fsx::copy_verified(&s.target, undo)?;
                kept.files.push(BackupFile { target: s.target.clone(), copy: undo.clone() });
            }
        }
        if !kept.files.is_empty() {
            fsx::write_json(&set.join("set.json"), &kept)?;
        }
        for i in 0..total {
            let Some(put) = j.steps[i].put.clone() else { continue };
            progress(i, total, "复制中");
            let target = j.steps[i].target.clone();
            let dir = target.parent().context("没有上级文件夹")?;
            let missing: Vec<_> = dir.ancestors().take_while(|d| !d.exists()).map(Path::to_path_buf).collect();
            if !missing.is_empty() {
                // Journal first: undo tolerates a folder that was never made, not an unknown one.
                j.made_dirs.extend(missing.into_iter().rev());
                fsx::write_json(&self.journal, j)?;
                fs::create_dir_all(dir).with_context(|| format!("正在创建 {}", dir.display()))?;
            }
            let sha = fsx::copy_verified(&put, &temp_name(&target))?;
            ensure!(Some(&sha) == j.steps[i].put_sha.as_ref(), "{} 在安装过程中发生了变化", put.display());
        }
        j.applying = true;
        fsx::write_json(&self.journal, j)?;
        for (i, s) in j.steps.iter().enumerate() {
            #[cfg(test)]
            if CRASH_AFTER.get() == Some(i) {
                anyhow::bail!("simulated crash");
            }
            progress(i, total, if s.put.is_some() { "安装中" } else { "移除中" });
            if s.put.is_some() {
                fs::rename(temp_name(&s.target), &s.target)
                    .with_context(|| format!("正在替换 {}。游戏是否仍在运行？", s.target.display()))?;
            } else if s.target.exists() {
                fs::remove_file(&s.target)
                    .with_context(|| format!("正在移除 {}。游戏是否仍在运行？", s.target.display()))?;
            }
        }
        Ok(())
    }

    fn undo(&self, j: &Journal) -> Result<()> {
        let mut first = None;
        for s in &j.steps {
            let _ = fs::remove_file(temp_name(&s.target));
            if !j.applying {
                continue;
            }
            let back = (|| match &s.undo {
                Some(copy) => {
                    // Skip files the swap never reached.
                    if s.target.exists() && fsx::sha256_file(&s.target)? == fsx::sha256_file(copy)? {
                        return Ok(());
                    }
                    place(copy, &s.target)
                }
                // Only remove what this change put there.
                None if s.target.exists() && Some(fsx::sha256_file(&s.target)?) == s.put_sha => {
                    fs::remove_file(&s.target).with_context(|| format!("正在移除 {}", s.target.display()))
                }
                None => Ok(()),
            })();
            if let Err(e) = back {
                first.get_or_insert(e);
            }
        }
        if let Some(e) = first {
            return Err(e); // journal and copies stay for the next attempt
        }
        for d in j.made_dirs.iter().rev() {
            let _ = fs::remove_dir(d);
        }
        let _ = fs::remove_dir_all(self.backups.join(&j.id));
        fs::remove_file(&self.journal).context("关闭更改日志")
    }

    /// Undo a change that was cut short. `committed` tells whether its record was saved,
    /// in which case only the journal is left over. Returns what was undone.
    pub fn recover(&self, committed: impl Fn(&str) -> bool) -> Result<Option<String>> {
        if !self.pending() {
            return Ok(None);
        }
        let j: Journal = fsx::read_json(&self.journal)?;
        if committed(&j.id) {
            fs::remove_file(&self.journal)?;
            return Ok(None);
        }
        self.undo(&j)?;
        Ok(Some(j.label))
    }

    pub fn sets(&self) -> Vec<BackupSet> {
        let mut sets: Vec<BackupSet> = fs::read_dir(&self.backups)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| fsx::read_json::<BackupSet>(&e.path().join("set.json")).ok())
            .filter(|s| !s.id.is_empty())
            .collect();
        sets.sort_by(|a, b| b.at.cmp(&a.at));
        sets
    }

    pub fn drop_set(&self, id: &str) -> Result<()> {
        ensure!(fsx::safe_name(id), "无效的备份名称");
        let dir = self.backups.join(id);
        if dir.exists() {
            fs::remove_dir_all(&dir).with_context(|| format!("正在删除 {}", dir.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fx {
        t: tempfile::TempDir,
        store: Store,
    }
    impl Fx {
        fn new() -> Self {
            let t = tempfile::tempdir().unwrap();
            let store = Store { journal: t.path().join("d/journal.json"), backups: t.path().join("d/backups") };
            for (f, b) in [("game/keep.ini", "original"), ("game/old.asi", "old"), ("new/a", "A"), ("new/b", "B")] {
                let p = t.path().join(f);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, b).unwrap();
            }
            Fx { t, store }
        }
        fn p(&self, s: &str) -> PathBuf {
            self.t.path().join(s)
        }
        fn changes(&self) -> Vec<(PathBuf, Option<PathBuf>)> {
            vec![
                (self.p("game/keep.ini"), Some(self.p("new/a"))),
                (self.p("game/sub/deep/b.asi"), Some(self.p("new/b"))),
                (self.p("game/old.asi"), None),
            ]
        }
        fn untouched(&self) {
            assert_eq!(fsx::walk(&self.p("game")).unwrap(), ["keep.ini", "old.asi"]);
            assert_eq!(fs::read_to_string(self.p("game/keep.ini")).unwrap(), "original");
            assert_eq!(fs::read_to_string(self.p("game/old.asi")).unwrap(), "old");
            assert!(!self.p("game/sub").exists());
            assert!(!self.store.pending());
        }
    }

    #[test]
    fn applies_everything_and_keeps_verified_copies() {
        let f = Fx::new();
        f.store.run("t1", "x", f.changes(), &|_, _, _| {}, |_| Ok(())).unwrap();
        assert_eq!(fsx::walk(&f.p("game")).unwrap(), ["keep.ini", "sub/deep/b.asi"]);
        assert_eq!(f.store.sets()[0].files.len(), 2);
        assert!(!f.store.pending());
    }

    #[test]
    fn failed_commit_puts_everything_back() {
        let f = Fx::new();
        let e = f.store.run("t1", "x", f.changes(), &|_, _, _| {}, |_| anyhow::bail!("disk full")).unwrap_err();
        assert!(format!("{e:#}").contains("disk full"));
        f.untouched();
    }

    #[test]
    fn a_crash_at_any_point_is_undone_on_next_start() {
        for at in 0..3 {
            let f = Fx::new();
            CRASH_AFTER.set(Some(at));
            assert!(f.store.run("t1", "Installing X", f.changes(), &|_, _, _| {}, |_| Ok(())).is_err());
            CRASH_AFTER.set(None);
            assert!(f.store.pending());
            assert!(f.store.run("t2", "y", vec![], &|_, _, _| {}, |_| Ok(())).is_err(), "blocked until recovered");
            assert_eq!(f.store.recover(|_| false).unwrap().as_deref(), Some("Installing X"));
            f.untouched();
        }
    }

    #[test]
    fn a_saved_record_means_the_change_stands() {
        let f = Fx::new();
        f.store.run("t1", "x", f.changes(), &|_, _, _| {}, |_| Ok(())).unwrap();
        fsx::write_json(&f.store.journal, &Journal { id: "t1".into(), applying: true, ..Default::default() }).unwrap();
        assert_eq!(f.store.recover(|id| id == "t1").unwrap(), None);
        assert!(f.p("game/sub/deep/b.asi").exists() && !f.store.pending());
    }

    #[test]
    fn a_locked_file_stops_the_change_and_rolls_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = Fx::new();
        // Share reads only, as a running game does: the copy works, the removal fails.
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(f.p("game/old.asi")).unwrap();
        assert!(f.store.run("t1", "x", f.changes(), &|_, _, _| {}, |_| Ok(())).is_err());
        drop(held);
        f.untouched();
    }
}
