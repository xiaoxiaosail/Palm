//! The game's saves and crash reports, in the data folder Vodka keeps for the title.
//! Folder rules follow Vodka's `crates/larp-core/src/config.rs`; the crash report format
//! follows `crates/larp-loader/src/crash.rs`.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{fsx, runner::{LauncherConfig, Runner, same_path}};

pub const TITLE: &str = "7952987A";
/// Automatic copies kept. Copies made by hand stay until deleted.
const KEEP: usize = 20;
const MOST: u64 = 1 << 30;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Copy {
    pub id: String,
    pub at: String,
    pub why: String,
    pub by_hand: bool,
    pub size: u64,
    sha: String,
    /// Save folders in order; each one's copy is the folder named by its position.
    from: Vec<PathBuf>,
}

/// Every place this Vodka may keep the title's data. A launcher can point it elsewhere.
pub fn folders(r: &Runner, cfg: Option<&LauncherConfig>, local: &Path) -> Vec<PathBuf> {
    if r.custom {
        return vec![];
    }
    let cfg = cfg.filter(|c| c.runner.as_deref().is_some_and(|p| same_path(p, &r.exe)));
    let env = std::env::var_os("LARP_DATA_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut out: Vec<PathBuf> = vec![];
    // Shadder names its own data folder; the shared larp one belongs to Vodka.
    let larp = r.data_dir.is_none().then(|| local.join("larp").join("data"));
    for base in [r.data_dir.clone(), env, cfg.and_then(|c| c.data.clone()), Some(r.dir.join("data")), larp] {
        let Some(dir) = base.map(|b| b.join(TITLE)).filter(|d| d.is_dir()) else { continue };
        if !out.iter().any(|o| same_path(o, &dir)) {
            out.push(dir);
        }
    }
    out
}

fn read(dir: &Path) -> Result<(String, u64)> {
    let (mut hash, mut size) = (Sha256::new(), 0);
    for rel in fsx::walk(dir)? {
        size += fs::metadata(dir.join(&rel))?.len();
        ensure!(size < MOST, "存档文件夹异常大，因此 Palm 没有复制它");
        hash.update(rel.as_bytes());
        hash.update(fsx::sha256_file(&dir.join(&rel))?);
    }
    Ok((hex::encode(hash.finalize()), size))
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for rel in fsx::walk(from)? {
        fsx::copy_verified(&from.join(&rel), &to.join(&rel))?;
    }
    Ok(())
}

pub fn list(store: &Path) -> Vec<Copy> {
    let mut all: Vec<Copy> = fs::read_dir(store)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| fsx::read_json::<Copy>(&e.path().join("copy.json")).ok().filter(|c| !c.id.is_empty()))
        .collect();
    all.sort_by(|a, b| b.id.cmp(&a.id));
    all
}

/// Copy the saves. Returns `None` when there are none, or when the newest copy already matches.
pub fn keep(store: &Path, titles: &[PathBuf], why: &str, by_hand: bool) -> Result<Option<Copy>> {
    let from: Vec<PathBuf> = titles.iter().map(|t| t.join("saves")).filter(|d| fsx::walk(d).is_ok_and(|f| !f.is_empty())).collect();
    if from.is_empty() {
        return Ok(None);
    }
    let read = || -> Result<(String, u64)> {
        let all = from.iter().map(|d| read(d)).collect::<Result<Vec<_>>>()?;
        Ok((all.iter().map(|(h, _)| h.as_str()).collect::<Vec<_>>().join("+"), all.iter().map(|(_, n)| n).sum()))
    };
    let (sha, size) = read()?;
    let old = list(store);
    if let Some(c) = old.first().filter(|c| c.sha == sha && c.from == from) {
        if !by_hand || c.by_hand {
            return Ok(None);
        }
        // Asked for by hand: keep the automatic copy for good instead of copying it again.
        let c = Copy { by_hand, why: why.into(), ..c.clone() };
        fsx::write_json(&store.join(&c.id).join("copy.json"), &c)?;
        return Ok(Some(c));
    }
    let id = chrono::Utc::now().format("%Y%m%d-%H%M%S%3f").to_string();
    let dir = store.join(&id);
    let copied = || -> Result<Copy> {
        for (i, d) in from.iter().enumerate() {
            copy_dir(d, &dir.join(i.to_string()))?;
        }
        ensure!(read()?.0 == sha, "游戏当时正在写入存档。请重试。");
        let c = Copy { id: id.clone(), at: chrono::Utc::now().to_rfc3339(), why: why.into(), by_hand, size, sha: sha.clone(), from: from.clone() };
        fsx::write_json(&dir.join("copy.json"), &c)?; // last: a copy without it is not listed
        Ok(c)
    };
    let c = copied().inspect_err(|_| {
        let _ = fs::remove_dir_all(&dir);
    })?;
    if !by_hand {
        for c in old.iter().filter(|c| !c.by_hand).skip(KEEP - 1) {
            let _ = fs::remove_dir_all(store.join(&c.id));
        }
    }
    Ok(Some(c))
}

pub fn forget(store: &Path, id: &str) -> Result<()> {
    ensure!(list(store).iter().any(|c| c.id == id), "此副本已不存在");
    Ok(fs::remove_dir_all(store.join(id))?)
}

/// Put a copy back where it came from. The caller copies the present saves first.
pub fn restore(store: &Path, id: &str) -> Result<()> {
    let c = list(store).into_iter().find(|c| c.id == id).context("此副本已不存在")?;
    let beside = |d: &Path, s: &str| d.with_file_name(format!("saves.palm-{s}"));
    // Everything is copied before anything is swapped.
    for (i, d) in c.from.iter().enumerate() {
        let new = beside(d, "new");
        let _ = fs::remove_dir_all(&new);
        copy_dir(&store.join(i_dir(&c.id, i)), &new)?;
    }
    let mut done: Vec<&PathBuf> = vec![];
    for d in &c.from {
        let (new, old) = (beside(d, "new"), beside(d, "old"));
        let swap = || -> Result<()> {
            ensure!(!old.exists(), "{} 是之前还原存档时遗留的。请先把它移走。", old.display());
            if d.exists() {
                fsx::rename_new(d, &old)?;
            }
            fsx::rename_new(&new, d).inspect_err(|_| {
                let _ = fsx::rename_new(&old, d);
            })
        };
        if let Err(e) = swap() {
            for d in done {
                if fsx::rename_new(d, &beside(d, "new")).is_ok() {
                    let _ = fsx::rename_new(&beside(d, "old"), d);
                }
            }
            for d in &c.from {
                let _ = fs::remove_dir_all(beside(d, "new"));
            }
            return Err(e.context("你的存档已保持原样"));
        }
        done.push(d);
    }
    for d in &c.from {
        let _ = fs::remove_dir_all(beside(d, "old"));
    }
    Ok(())
}

/// A runner's saves at a glance.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Save slots (`SARC*` folders).
    pub slots: usize,
    /// When the game last wrote a save.
    pub last: Option<String>,
}

pub fn summary(title: &Path) -> Option<Summary> {
    let dir = title.join("saves");
    let files = fsx::walk(&dir).ok().filter(|f| !f.is_empty())?;
    let slots = files
        .iter()
        .filter_map(|f| f.split('/').find(|p| p.starts_with("SARC")))
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let last = files.iter().filter_map(|f| fs::metadata(dir.join(f)).and_then(|m| m.modified()).ok()).max();
    Some(Summary { slots, last: last.map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339()) })
}

/// Replace the saves in `to` with a copy of those in `from`. The caller copies `to`'s saves first.
pub fn import(from: &Path, to: &Path) -> Result<()> {
    let src = from.join("saves");
    ensure!(fsx::walk(&src).is_ok_and(|f| !f.is_empty()), "没有可导入的存档");
    let (dst, new, old) = (to.join("saves"), to.join("saves.palm-new"), to.join("saves.palm-old"));
    ensure!(!old.exists(), "{} 是之前更改时遗留的。请先把它移走。", old.display());
    let _ = fs::remove_dir_all(&new);
    let copied = || -> Result<()> {
        copy_dir(&src, &new)?;
        ensure!(read(&src)?.0 == read(&new)?.0, "游戏当时正在写入存档。请重试。");
        Ok(())
    };
    copied().inspect_err(|_| {
        let _ = fs::remove_dir_all(&new);
    })?;
    if dst.exists() {
        fsx::rename_new(&dst, &old)?;
    }
    if let Err(e) = fsx::rename_new(&new, &dst) {
        let _ = fsx::rename_new(&old, &dst);
        let _ = fs::remove_dir_all(&new);
        return Err(e.context("你的存档已保持原样"));
    }
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

fn i_dir(id: &str, i: usize) -> PathBuf {
    Path::new(id).join(i.to_string())
}

#[derive(Debug, PartialEq)]
pub struct Crash {
    pub at: u64,
    /// Libraries named in the report, the one nearest the fault first.
    pub files: Vec<String>,
}

/// The newest report in any crash log.
pub fn last_crash(titles: &[PathBuf]) -> Option<Crash> {
    titles.iter().filter_map(|t| parse_crash(&tail(&t.join("crashes.log"))?)).max_by_key(|c| c.at)
}

fn tail(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(256 << 10))).ok()?;
    let mut b = vec![];
    f.read_to_end(&mut b).ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

fn parse_crash(log: &str) -> Option<Crash> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^unix time (\d+), process (\d+)").unwrap());
    static FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)([^\s\\/:]+\.(?:asi|dll))(?:\.disabled|\.off)?\+0x").unwrap());
    let last = HEAD.captures_iter(log).last()?;
    // One crash can write several reports, all from the same process.
    let first = HEAD.captures_iter(log).find(|c| c[2] == last[2])?;
    let mut files: Vec<String> = vec![];
    for c in FILE.captures_iter(&log[first.get(0)?.start()..]) {
        if !files.iter().any(|f| f.eq_ignore_ascii_case(&c[1])) {
            files.push(c[1].into());
        }
    }
    Some(Crash { at: last[1].parse().ok()?, files })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(t: &Path) -> PathBuf {
        let d = t.join("data").join(TITLE);
        fs::create_dir_all(d.join("saves/a/blobs")).unwrap();
        fs::write(d.join("saves/a/manifest"), "one").unwrap();
        d
    }

    #[test]
    fn importing_replaces_the_saves_and_leaves_nothing_beside_them() {
        let t = tempfile::tempdir().unwrap();
        let a = title(&t.path().join("a"));
        let b = t.path().join("b").join(TITLE);
        fs::create_dir_all(b.join("saves/old")).unwrap();
        fs::write(b.join("saves/old/x"), "old").unwrap();
        import(&a, &b).unwrap();
        assert_eq!(fs::read_to_string(b.join("saves/a/manifest")).unwrap(), "one");
        assert!(!b.join("saves/old").exists());
        assert_eq!(fs::read_dir(&b).unwrap().count(), 1);
        assert!(summary(&b).is_some_and(|s| s.slots == 0 && s.last.is_some()));
        let empty = t.path().join("c").join(TITLE);
        fs::create_dir_all(&empty).unwrap();
        assert!(import(&empty, &b).is_err());
        assert_eq!(fs::read_to_string(b.join("saves/a/manifest")).unwrap(), "one", "untouched after a failed import");
    }

    #[test]
    fn saves_round_trip_and_unchanged_ones_are_not_copied_again() {
        let t = tempfile::tempdir().unwrap();
        let (d, store) = (title(t.path()), t.path().join("store"));
        let dirs = [d.clone()];
        let first = keep(&store, &dirs, "x", false).unwrap().unwrap();
        assert!(keep(&store, &dirs, "x", false).unwrap().is_none());
        assert!(keep(&store, &dirs, "mine", true).unwrap().is_some_and(|c| c.by_hand && c.id == first.id), "kept for good");
        assert!(keep(&store, &dirs, "mine", true).unwrap().is_none());
        assert_eq!(list(&store).len(), 1);
        fs::write(d.join("saves/a/manifest"), "two").unwrap();
        fs::write(d.join("saves/new"), "n").unwrap();
        assert!(keep(&store, &dirs, "y", true).unwrap().is_some());
        restore(&store, &first.id).unwrap();
        assert_eq!(fs::read_to_string(d.join("saves/a/manifest")).unwrap(), "one");
        assert!(!d.join("saves/new").exists());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "nothing left beside the saves");
        assert_eq!(list(&store).len(), 2);
        forget(&store, &first.id).unwrap();
        assert!(restore(&store, &first.id).is_err() && forget(&store, "../x").is_err());
    }

    #[test]
    fn old_automatic_copies_go_but_copies_by_hand_stay() {
        let t = tempfile::tempdir().unwrap();
        let (d, store) = (title(t.path()), t.path().join("store"));
        for i in 0..KEEP + 4 {
            fs::write(d.join("saves/a/manifest"), i.to_string()).unwrap();
            keep(&store, &[d.clone()], "x", i == 0).unwrap().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        let all = list(&store);
        assert_eq!((all.len(), all.iter().filter(|c| c.by_hand).count()), (KEEP + 1, 1));
    }

    #[test]
    fn a_locked_save_leaves_everything_in_place() {
        let t = tempfile::tempdir().unwrap();
        let (d, store) = (title(t.path()), t.path().join("store"));
        let c = keep(&store, &[d.clone()], "x", false).unwrap().unwrap();
        fs::write(d.join("saves/a/manifest"), "two").unwrap();
        let open = fs::File::open(d.join("saves/a/manifest")).unwrap();
        assert!(restore(&store, &c.id).is_err());
        drop(open);
        assert_eq!(fs::read_to_string(d.join("saves/a/manifest")).unwrap(), "two");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
    }

    #[test]
    fn crash_reports_name_the_libraries_of_the_last_crash_only() {
        let log = "unix time 100, process 7\nlarp: unhandled exception 0xc0000005 at old.asi+0x1\n\
                   unix time 200, process 9\nlarp: unhandled exception 0xc0000005 at game.exe+0x5\n  #0  vi_radio.asi+0x10\n  #1  ViceHook.dll+0x2\n\
                   unix time 201, process 9\n  #0  VI_RADIO.asi+0x99\n";
        let c = parse_crash(log).unwrap();
        assert_eq!((c.at, c.files), (201, vec!["vi_radio.asi".to_string(), "ViceHook.dll".into()]));
        assert_eq!(parse_crash(""), None);
    }
}
