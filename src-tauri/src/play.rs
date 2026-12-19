//! Starting the game. Palm does not build a command line of its own: launch options such
//! as resolution live in the launcher people already use, so Palm starts that launcher.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::Value;

use crate::{fsx, runner::{self, LauncherConfig, Runner}};

const VODKA: &str = "vodka-launcher.exe";
const AMERICAS: &str = "AmericasLauncher.exe";
const SHADDER: &str = "Shadder.exe";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Launcher {
    pub path: PathBuf,
    pub name: String,
    /// It starts the game by itself. Otherwise it only opens, and the user presses its own Play.
    pub direct: bool,
}

pub fn validate(exe: &Path) -> Result<()> {
    ensure!(
        exe.is_absolute() && exe.is_file() && exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")),
        "请选择启动器的 .exe 文件"
    );
    Ok(())
}

/// The launcher the user chose, or the one that belongs to this copy of Vodka.
pub fn find(chosen: Option<&Path>, r: &Runner, cfg: Option<&LauncherConfig>, local: &Path, game: Option<&Path>) -> Option<Launcher> {
    let americas = local.join("AmericasLauncher");
    let path = match chosen {
        Some(p) => Some(p.to_path_buf()).filter(|p| p.is_file()),
        None if r.dir.starts_with(&americas) => {
            let json: Value = fsx::read_json(&americas.join("config.json")).unwrap_or_default();
            let saved = json["GameFolder"].as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
            let near = saved.iter().map(PathBuf::as_path).chain(game).flat_map(|d| d.ancestors().take(2));
            near.chain([americas.as_path()]).map(|d| d.join(AMERICAS)).find(|p| p.is_file())
        }
        None if r.name == "Shadder" => r.dir.parent().map(|d| d.join(SHADDER)).filter(|p| p.is_file()),
        None => Some(r.dir.join(VODKA)).filter(|p| p.is_file()),
    }?;
    let file = path.file_name()?.to_string_lossy().into_owned();
    // Quick play uses the launcher's saved settings, so they must point at this copy of Vodka.
    let direct = file.eq_ignore_ascii_case(VODKA) && cfg.and_then(|c| c.runner.as_deref()).is_some_and(|p| runner::same_path(p, &r.exe));
    let name = match file.to_ascii_lowercase().as_str() {
        "vodka-launcher.exe" => "Vodka 启动器".into(),
        "americaslauncher.exe" => "AmericasLauncher".into(),
        _ => file[..file.len() - 4].into(),
    };
    Some(Launcher { path, name, direct })
}

/// Start it the way Explorer would, so a launcher that asks for administrator rights can.
pub fn start(l: &Launcher) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(hwnd: isize, verb: *const u16, file: *const u16, args: *const u16, dir: *const u16, show: i32) -> isize;
    }
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<_>>();
    let (file, dir) = (wide(l.path.as_os_str()), wide(l.path.parent().context("没有所在文件夹")?.as_os_str()));
    let args = wide(if l.direct { "--play" } else { "" }.as_ref());
    // SAFETY: every pointer is null or a live NUL-terminated buffer; 1 is SW_SHOWNORMAL.
    let code = unsafe { ShellExecuteW(0, std::ptr::null(), file.as_ptr(), args.as_ptr(), dir.as_ptr(), 1) };
    if code <= 32 {
        bail!("Windows 无法启动 {}（代码 {code}）", l.path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn plays_directly_only_when_the_launcher_starts_this_vodka() {
        let (t, exe) = runner::tests::fixture();
        let r = runner::inspect(&exe, None, None).unwrap();
        assert_eq!(find(None, &r, None, t.path(), None), None);
        fs::write(r.dir.join(VODKA), "MZ").unwrap();
        assert!(!find(None, &r, None, t.path(), None).unwrap().direct);
        let mut cfg = LauncherConfig { runner: Some(exe.clone()), ..Default::default() };
        assert!(find(None, &r, Some(&cfg), t.path(), None).unwrap().direct);
        cfg.runner = Some(t.path().join("other/vodka.exe"));
        assert!(!find(None, &r, Some(&cfg), t.path(), None).unwrap().direct);
    }

    #[test]
    fn finds_americas_launcher_beside_the_game_it_set_up() {
        let t = tempfile::tempdir().unwrap();
        let (al, game) = (t.path().join("AmericasLauncher"), t.path().join("VI/game"));
        let rel = al.join("sources/vodka/target/release");
        fs::create_dir_all(&rel).unwrap();
        fs::create_dir_all(&game).unwrap();
        fs::write(rel.join("vodka.exe"), "MZ").unwrap();
        fs::write(al.join("config.json"), serde_json::json!({ "GameFolder": game }).to_string()).unwrap();
        fs::write(t.path().join("VI").join(AMERICAS), "MZ").unwrap();
        let r = runner::inspect(&rel.join("vodka.exe"), None, None).unwrap();
        let l = find(None, &r, None, t.path(), None).unwrap();
        assert_eq!((l.name.as_str(), l.direct), ("AmericasLauncher", false));
    }
}
