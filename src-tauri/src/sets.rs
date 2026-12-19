//! Mod sets: which files are switched on, so a whole selection can be brought back at once.
//! Turning everything off is the empty set, with the present one remembered.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::{
    fsx,
    library::Record,
    runner::{self, FoundMod, Runner},
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Set {
    /// Where each file sits while it is on.
    files: Vec<PathBuf>,
    vise: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sets {
    pub sets: BTreeMap<String, Set>,
    /// What was on before everything was turned off.
    pub before: Option<Set>,
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// VISE's own parts follow VISE's switch, and files Palm tracks without a switch stay put.
fn movable(f: &FoundMod, records: &[Record]) -> bool {
    !f.name.to_ascii_lowercase().starts_with("vise-")
        && !records.iter().any(|r| r.owns(&f.path) && !r.files.iter().any(|x| x.slot.is_some() && x.locate().is_some_and(|(p, _)| same(&p, &f.path))))
}

/// Every file that can be switched, with the place it has while on.
fn all(r: &Runner, records: &[Record]) -> Result<Vec<(FoundMod, PathBuf)>> {
    runner::scan(r)
        .into_iter()
        .filter(|f| movable(f, records))
        .map(|f| Ok((f.clone(), runner::toggled_path(&f.path, f.slot, true)?)))
        .collect()
}

/// A set made with this runner. An empty set (everything off) fits any runner.
pub fn belongs(r: &Runner, set: &Set) -> bool {
    set.files.is_empty() || set.files.iter().any(|f| f.starts_with(&r.dir) || r.native_dirs.iter().chain([&r.native_dir]).any(|d| f.starts_with(d)))
}

pub fn now(r: &Runner, records: &[Record]) -> Result<Set> {
    let files = all(r, records)?.into_iter().filter(|(f, _)| f.enabled).map(|(_, p)| p).collect();
    Ok(Set { files, vise: r.vise.as_ref().is_some_and(|v| v.enabled) })
}

/// Do the files that are on match this set? Files that are gone do not count.
pub fn matches(r: &Runner, records: &[Record], want: &Set) -> Result<bool> {
    let vise = r.vise.as_ref().is_none_or(|v| v.enabled == want.vise);
    Ok(vise && all(r, records)?.iter().all(|(f, p)| f.enabled == want.files.iter().any(|w| same(w, p)) || (!f.enabled && p.exists())))
}

/// Switch files until exactly this set is on. If one cannot be moved, all go back.
pub fn apply(r: &Runner, records: &[Record], want: &Set) -> Result<()> {
    let mut done: Vec<(PathBuf, PathBuf)> = vec![];
    let mut go = || -> Result<()> {
        for (f, on_path) in all(r, records)? {
            let on = want.files.iter().any(|w| same(w, &on_path));
            // A second, parked copy of a file that is already on stays parked.
            if f.enabled == on || (on && on_path.exists()) {
                continue;
            }
            let to = runner::toggle(&f.path, f.slot, on)?;
            done.push((f.path, to));
        }
        if r.vise.as_ref().is_some_and(|v| v.enabled != want.vise) {
            runner::toggle_vise(r, want.vise)?;
        }
        Ok(())
    };
    if let Err(e) = go() {
        for (from, to) in done.iter().rev() {
            if let Some(d) = from.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = fsx::rename_new(to, from);
        }
        return Err(e.context("未做任何更改"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn everything_off_and_back_again() {
        let (_t, exe) = runner::tests::fixture();
        let dir = exe.parent().unwrap();
        for (f, on) in [("mods/a.asi", true), ("mods/b.asi.disabled", false), ("plugins/p.asi", true), ("scripts/s.luau", true)] {
            fs::write(dir.join(f), if on { "on" } else { "off" }).unwrap();
        }
        let look = || runner::inspect(&exe, None, None).unwrap();
        let before = now(&look(), &[]).unwrap();
        assert_eq!((before.files.len(), before.vise), (3, true));
        apply(&look(), &[], &Set::default()).unwrap();
        let r = look();
        assert!(!r.vise.as_ref().unwrap().enabled && runner::scan(&r).iter().all(|f| !f.enabled || f.name.starts_with("vise-")));
        assert!(matches(&r, &[], &Set::default()).unwrap() && !matches(&r, &[], &before).unwrap());
        fs::remove_file(dir.join("scripts/.disabled/s.luau")).unwrap(); // gone meanwhile
        apply(&look(), &[], &before).unwrap();
        assert!(dir.join("mods/a.asi").exists() && dir.join("mods/b.asi.disabled").exists() && dir.join("plugins/p.asi").exists());
        assert!(look().vise.unwrap().enabled && matches(&look(), &[], &before).unwrap());
    }

    #[test]
    fn a_file_that_cannot_move_undoes_the_rest() {
        let (_t, exe) = runner::tests::fixture();
        let mods = exe.parent().unwrap().join("mods");
        for f in ["a.asi", "b.asi", "b.asi.disabled"] {
            fs::write(mods.join(f), f).unwrap();
        }
        let r = runner::inspect(&exe, None, None).unwrap();
        assert!(apply(&r, &[], &Set::default()).is_err());
        assert!(mods.join("a.asi").exists() && !mods.join("a.asi.disabled").exists());
        assert_eq!(fs::read_to_string(mods.join("b.asi")).unwrap(), "b.asi");
    }
}
