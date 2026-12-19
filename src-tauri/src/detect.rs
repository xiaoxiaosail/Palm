//! Finds candidate game and runner folders. Several installs can exist, so this only
//! suggests: the user picks one, and nothing is assumed from a fixed path.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use serde::Serialize;
use serde_json::Value;

use crate::{
    fsx,
    runner::{self, GAME_EXE},
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub path: PathBuf,
    /// Where Palm learned about it, in plain words.
    pub found_by: String,
    /// Game build or runner version, when it can be read.
    pub version: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Found {
    pub games: Vec<Candidate>,
    pub runners: Vec<Candidate>,
}

impl Found {
    fn game(&mut self, dir: PathBuf, by: &str) {
        if runner::validate_game(&dir).is_ok() && !self.games.iter().any(|c| runner::same_path(&c.path, &dir)) {
            let version = runner::game_build(&dir);
            self.games.push(Candidate { path: dir, found_by: by.into(), version });
        }
    }
    fn runner(&mut self, exe: PathBuf, by: &str) {
        if !self.runners.iter().any(|c| runner::same_path(&c.path, &exe))
            && let Ok(r) = runner::inspect(&exe, None, None)
        {
            self.runners.push(Candidate { path: exe, found_by: by.into(), version: r.version });
        }
    }
}

fn skip(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with(['$', '.'])
        || ["windows", "users", "programdata", "system volume information", "recovery", "node_modules", "winsxs"]
            .contains(&n.as_str())
}

/// Bounded search: folder names only, `depth` levels deep, links not followed.
fn sweep(dir: &Path, depth: u8, found: &mut Found) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let Ok(name) = entry.file_name().into_string() else { continue };
        if kind.is_file() {
            if name.eq_ignore_ascii_case(GAME_EXE) {
                found.game(dir.to_path_buf(), "在本机找到");
            } else if runner::is_runner_name(&name) {
                found.runner(entry.path(), "在本机找到");
            }
        } else if kind.is_dir() && depth > 0 && !skip(&name) {
            sweep(&entry.path(), depth - 1, found);
        }
    }
}

pub fn run(local: &Path, roaming: &Path, roots: &[PathBuf]) -> Found {
    let mut found = Found::default();
    if let Some(l) = runner::launcher_config(roaming) {
        l.runner.into_iter().for_each(|p| found.runner(p, "Vodka 启动器"));
        l.game.into_iter().for_each(|p| found.game(p, "Vodka 启动器"));
    }
    let al = local.join("AmericasLauncher");
    let cfg: Value = fsx::read_json(&al.join("config.json")).unwrap_or_default();
    if let Some(dir) = cfg["GameFolder"].as_str().filter(|s| !s.is_empty()) {
        found.game(dir.into(), "AmericasLauncher");
    }
    let custom = cfg["CustomRunnersDir"].as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
    for base in [Some(al.join("sources")), custom].into_iter().flatten() {
        for entry in fs::read_dir(base).into_iter().flatten().flatten() {
            let release = entry.path().join("target").join("release");
            for exe in ["vodka.exe", "larp.exe"] {
                found.runner(release.join(exe), "AmericasLauncher 构建产物");
            }
        }
    }
    if let Some(dir) = env::var_os("LARP_GAME_DIR").filter(|v| !v.is_empty()) {
        found.game(dir.into(), "LARP_GAME_DIR");
    }
    for root in roots {
        sweep(root, 3, &mut found);
    }
    found
}

/// Every drive, plus the user's Desktop, Downloads and Documents, which the drive sweep skips.
pub fn drives() -> Vec<PathBuf> {
    let home = env::var_os("USERPROFILE").map(PathBuf::from);
    let mine = home.iter().flat_map(|h| ["Desktop", "Downloads", "Documents"].map(|d| h.join(d)));
    ('C'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))).chain(mine).filter(|p| p.is_dir()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_every_install_once_and_reads_the_build() {
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("drive/Games/VI/game");
        let vodka = t.path().join("drive/Games/Vodka");
        let built = t.path().join("local/AmericasLauncher/sources/vodka/target/release");
        for d in [&game, &vodka, &built] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(game.join(GAME_EXE), "MZ").unwrap();
        fs::write(game.join("MicrosoftGame.Config"), r#"<Identity Name="x" Version="1.0.2.1" />"#).unwrap();
        fs::write(vodka.join("vodka.exe"), "MZ").unwrap();
        fs::write(vodka.join("vodka-launcher.exe"), "MZ").unwrap();
        fs::write(vodka.join("CHANGELOG.md"), "# Changelog\n\n## 0.7.5 - notes").unwrap();
        fs::write(built.join("vodka.exe"), "MZ").unwrap();
        let cfg = serde_json::json!({ "GameFolder": game });
        fs::write(t.path().join("local/AmericasLauncher/config.json"), cfg.to_string()).unwrap();
        let f = run(&t.path().join("local"), &t.path().join("roaming"), &[t.path().join("drive")]);
        assert_eq!(f.games.len(), 1);
        assert_eq!(f.games[0].version.as_deref(), Some("1.0.2.1"));
        assert_eq!(f.runners.len(), 2, "{:?}", f.runners);
        assert!(f.runners.iter().any(|r| r.version.as_deref() == Some("0.7.5")));
    }
}
