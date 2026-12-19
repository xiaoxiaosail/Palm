//! Vodka integration. Folder order, host rules and the on/off file names mirror Vodka's
//! own code (`apps/larp/src/mods.rs`, `launcher/src-tauri/src/mods.rs`) and VISE's
//! `docs/launcher-integration.md`, so a mod toggled here shows the same state in Vodka's
//! Mods page and the other way round.

use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{fsx, pe};

pub const GAME_EXE: &str = "game_scarlett_master.exe";
const PROXY: &str = "xinput1_4.dll";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Runner {
    pub exe: PathBuf,
    pub dir: PathBuf,
    /// True for `vodka*.exe`. Other larp-family runners share the loader but are not Vodka.
    pub is_vodka: bool,
    /// What to call it: Vodka, Shadder or the exe's own name.
    pub name: String,
    /// Shadder's `DataDir`, where its saves live.
    pub data_dir: Option<PathBuf>,
    pub version: Option<String>,
    /// Where new native mods go: the extra folder when one is set, else `mods` beside the exe.
    pub native_dir: PathBuf,
    /// Folders Vodka reads, in its order. The first copy of a file name wins.
    pub native_dirs: Vec<PathBuf>,
    pub native_disabled: Option<String>,
    pub launcher_config: Option<PathBuf>,
    pub vise: Option<Vise>,
    pub vicehook_native: bool,
    pub running: bool,
    pub warnings: Vec<String>,
    /// A mod folder the user chose without a supported runner. Palm only copies files into it.
    pub custom: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Vise {
    pub version: Option<String>,
    pub target_build: Option<String>,
    pub enabled: bool,
    pub plugins: String,
    pub scripts: String,
    pub has_luau: bool,
    pub has_vfs: bool,
    pub has_vicehook: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Slot {
    Native,
    Plugin,
    Script,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundMod {
    pub name: String,
    pub path: PathBuf,
    pub slot: Slot,
    pub enabled: bool,
    pub size: u64,
    /// A same-named file in an earlier folder is loaded instead of this one.
    pub shadowed: bool,
}

/// The parts of Vodka's `launcher-config.json` Palm reads. Palm never writes this file.
#[derive(Debug, Default, Clone)]
pub struct LauncherConfig {
    pub path: PathBuf,
    pub runner: Option<PathBuf>,
    pub game: Option<PathBuf>,
    pub mods_dir: Option<PathBuf>,
    pub data: Option<PathBuf>,
    pub native_disabled: bool,
}

pub fn launcher_config(roaming: &Path) -> Option<LauncherConfig> {
    let path = roaming.join("app.skuza.vodka").join("launcher-config.json");
    let json: Value = fsx::read_json(&path).ok()?;
    let dir = |k: &str| json["paths"][k].as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
    json.is_object().then(|| LauncherConfig {
        runner: dir("larpExe"),
        game: dir("gameDir"),
        mods_dir: dir("modsDir"),
        data: dir("dataDir"),
        native_disabled: json["launch"]["disableNativeMods"] == true,
        path,
    })
}

pub fn is_runner_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".exe")
        && (n.starts_with("vodka") || n.starts_with("larp") || is_shadder(&n))
        && !["launcher", "setup", "update", "install", "crash"].iter().any(|w| n.contains(w))
}

/// "Vodka" or "Shadder" from the exe's own name, even when the file is gone.
pub fn kind(exe: &Path) -> Option<&'static str> {
    let n = exe.file_name()?.to_str()?.to_ascii_lowercase();
    if n.starts_with("vodka") {
        Some("Vodka")
    } else if is_shadder(&n) {
        Some("Shadder")
    } else {
        None
    }
}

/// Shadder's engine (`engine\shadder-v10-engine.exe`) is a Vodka-based runner with the same mod folders.
fn is_shadder(lower: &str) -> bool {
    lower.starts_with("shadder") && lower.contains("engine")
}

/// `DataDir` from Shadder's `shadder-*.ini`, one folder above the engine.
fn shadder_data(dir: &Path) -> Option<PathBuf> {
    let top = dir.parent()?;
    let ini = fs::read_dir(top).ok()?.flatten().map(|e| e.path()).find(|p| {
        let n = p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        n.starts_with("shadder") && n.ends_with(".ini")
    })?;
    let text = fs::read_to_string(ini).ok()?;
    let v = text.lines().find_map(|l| l.trim().strip_prefix("DataDir=").map(str::trim))?;
    Some(PathBuf::from(v)).filter(|p| p.is_absolute())
}

pub fn validate_exe(exe: &Path) -> Result<PathBuf> {
    ensure!(exe.is_absolute(), "请选择 vodka.exe 的完整路径");
    let name = exe.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    ensure!(
        !name.to_ascii_lowercase().starts_with("shadder") || is_runner_name(name),
        "那是 Shadder 的启动器。请改为选择同一文件夹中的 engine\\shadder-v10-engine.exe。"
    );
    ensure!(
        is_runner_name(name),
        "{name} 不是受支持的运行器。请选择 vodka.exe 本身，而不是它的启动器或游戏本体程序。"
    );
    ensure!(exe.is_file(), "{} 不存在或无法打开", exe.display());
    let dir = exe.parent().context("运行器没有所在文件夹")?;
    ensure!(
        !dir.join(GAME_EXE).exists() || dir.join("SDL3.dll").exists(),
        "这个文件夹里只有游戏本体。请选择安装 Vodka 的文件夹。"
    );
    Ok(dir.to_path_buf())
}

/// Read the game build from the manifest shipped beside the game. `None` means unknown.
pub fn game_build(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join("MicrosoftGame.Config")).ok()?;
    let re = regex::Regex::new(r#"<Identity[^>]*\sVersion="([\d.]+)""#).unwrap();
    Some(re.captures(&text)?[1].to_string())
}

pub fn validate_game(dir: &Path) -> Result<()> {
    ensure!(dir.is_dir(), "{} 不存在或无法打开", dir.display());
    ensure!(
        dir.join(GAME_EXE).is_file(),
        "这个文件夹中没有 {GAME_EXE}。请选择包含它的文件夹。"
    );
    Ok(())
}

/// Vodka stamps no version into its exe. Its changelog's first release heading is the
/// only local source, beside the exe in a release or at the source root of a local build.
fn version(dir: &Path) -> Option<String> {
    let re = regex::Regex::new(r"(?m)^## (?:v)?(\d+\.\d+\.\d+)").unwrap();
    dir.ancestors().take(3).find_map(|d| {
        let text = fs::read_to_string(d.join("CHANGELOG.md")).ok()?;
        Some(re.captures(&text)?[1].to_string())
    })
}

fn vise(dir: &Path, warnings: &mut Vec<String>) -> Option<Vise> {
    if !dir.join("vise_core.dll").is_file() {
        return None;
    }
    let bundle: Value = fsx::read_json(&dir.join("vise-bundle.json")).unwrap_or_default();
    let (mut plugins, mut scripts) = ("plugins".to_string(), "scripts".to_string());
    for line in fs::read_to_string(dir.join("vise.ini")).unwrap_or_default().lines() {
        let line = line.split([';', '#']).next().unwrap_or_default();
        let Some((k, v)) = line.split_once('=') else { continue };
        let slot = match k.trim().to_ascii_lowercase().as_str() {
            "plugins_dir" => &mut plugins,
            "scripts_dir" => &mut scripts,
            _ => continue,
        };
        match fsx::safe_rel(v.trim()) {
            Ok(rel) => *slot = rel,
            Err(e) => warnings.push(format!("vise.ini：{e}")),
        }
    }
    let plugin = |n: &str| dir.join(&plugins).join(n).is_file();
    // Without the profile for its build VISE loads, matches nothing and runs no plugin or script.
    if let Some(b) = bundle["target_build"].as_str()
        && !dir.join("profiles").join(format!("{b}.json")).is_file()
    {
        warnings.push(format!("VISE 缺少 profiles\\{b}.json，导致 VISE 及其模组无法加载。请更新或重新安装 VISE。"));
    }
    Some(Vise {
        version: bundle["version"].as_str().map(str::to_owned),
        target_build: bundle["target_build"].as_str().map(str::to_owned),
        enabled: dir.join(PROXY).is_file(),
        has_luau: plugin("vise-luau.asi"),
        has_vfs: plugin("vise-vfs.asi"),
        has_vicehook: dir.join("ViceHook.dll").is_file(),
        plugins,
        scripts,
    })
}

fn is_running(exe: &Path) -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    // If Windows will not list processes, a running game still holds its files open, which
    // stops the change and rolls it back.
    let Ok(mut sys) = System::new() else { return false };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );
    let want = exe.to_string_lossy().to_ascii_lowercase();
    sys.processes()
        .values()
        .any(|p| p.exe().is_some_and(|e| e.to_string_lossy().to_ascii_lowercase() == want))
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
    }
}

/// The name a custom mod folder goes by, so it is never taken for an official runner.
pub const CUSTOM: &str = "自定义文件夹";

/// A folder the user chose to install mods into. It must exist and take new files.
pub fn custom(dir: &Path) -> Result<Runner> {
    ensure!(dir.is_absolute(), "请输入完整路径，例如 C:\\Games\\mods");
    ensure!(dir.is_dir(), "{} 不存在或不是文件夹", dir.display());
    ensure!(!dir.join(GAME_EXE).exists(), "那是游戏本体的文件夹。请选择一个单独的模组文件夹。");
    let probe = dir.join(".palm-write-check");
    fs::write(&probe, b"").with_context(|| format!("Palm 无法写入 {}", dir.display()))?;
    let _ = fs::remove_file(&probe);
    let mut warnings = Vec::new();
    Ok(Runner {
        is_vodka: false,
        name: CUSTOM.into(),
        data_dir: None,
        version: None,
        vicehook_native: dir.join("ViceHook.dll").is_file(),
        native_dir: dir.to_path_buf(),
        native_dirs: vec![dir.to_path_buf()],
        native_disabled: None,
        launcher_config: None,
        vise: vise(dir, &mut warnings),
        running: false,
        exe: dir.to_path_buf(),
        dir: dir.to_path_buf(),
        warnings,
        custom: true,
    })
}

/// A path without `.exe` is a custom mod folder.
pub fn is_custom(path: &Path) -> bool {
    !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

/// Inspect a runner. `extra` is the separate mod folder chosen in Palm, if any.
pub fn inspect(exe: &Path, extra: Option<&Path>, launcher: Option<&LauncherConfig>) -> Result<Runner> {
    if is_custom(exe) {
        return custom(exe);
    }
    let dir = validate_exe(exe)?;
    let mut warnings = Vec::new();
    let default = dir.join("mods");
    // Vodka's launcher config only applies when that launcher starts this very exe.
    let launcher = launcher.filter(|l| l.runner.as_deref().is_some_and(|r| same_path(r, exe)));
    let from_vodka = launcher
        .and_then(|l| l.mods_dir.clone())
        .or_else(|| env::var_os("LARP_MODS_DIR").filter(|v| !v.is_empty()).map(PathBuf::from));
    let mut native_dirs: Vec<PathBuf> = from_vodka.iter().cloned().collect();
    if !native_dirs.iter().any(|d| same_path(d, &default)) {
        native_dirs.push(default.clone());
    }
    let native_dir = match extra {
        Some(chosen) => {
            if !native_dirs.iter().any(|d| same_path(d, chosen)) {
                warnings.push(format!(
                    "Vodka 目前还不会读取 {}。请在 Vodka 的启动器中把它设为额外的模组文件夹，或者在 Palm 的「设置」中清除单独的模组文件夹。",
                    chosen.display()
                ));
            }
            chosen.to_path_buf()
        }
        None => default,
    };
    let native_disabled = if launcher.is_some_and(|l| l.native_disabled) {
        Some("Vodka 的启动器中已关闭原生模组。".to_string())
    } else if env::var("LARP_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        Some("已设置 LARP_NO_MODS=1，因此 Vodka 不会加载任何原生模组。".to_string())
    } else {
        None
    };
    let name = exe.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let vise = vise(&dir, &mut warnings);
    let shadder = is_shadder(&name);
    Ok(Runner {
        is_vodka: name.starts_with("vodka"),
        name: if name.starts_with("vodka") { "Vodka".into() } else if shadder { "Shadder".into() } else { name.trim_end_matches(".exe").into() },
        data_dir: if shadder { shadder_data(&dir) } else { None },
        version: version(&dir),
        vicehook_native: native_dirs.iter().any(|d| d.join("ViceHook.dll").is_file()),
        native_dir,
        native_dirs,
        native_disabled,
        launcher_config: launcher.map(|l| l.path.clone()),
        vise,
        running: is_running(exe),
        exe: exe.to_path_buf(),
        dir,
        warnings,
        custom: false,
    })
}

/// `x.asi.off` and `x.asi.disabled` are both parked forms of `x.asi`.
fn active_name(file: &str) -> (&str, bool) {
    match file.rsplit_once('.') {
        Some((base, s)) if s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("disabled") => (base, false),
        _ => (file, true),
    }
}

fn has_ext(name: &str, exts: &[&str]) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Everything the loaders would pick up, on or off, whoever put it there.
pub fn scan(r: &Runner) -> Vec<FoundMod> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut read = |dir: &Path, slot: Slot, parked: bool, exts: &[&str]| {
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut files: Vec<_> = entries.flatten().collect();
        files.sort_by_key(|e| e.file_name());
        for entry in files {
            let Ok(file) = entry.file_name().into_string() else { continue };
            let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
            let (name, active) = active_name(&file);
            if !meta.is_file() || !has_ext(name, exts) {
                continue;
            }
            let enabled = active && !parked;
            let shadowed = slot == Slot::Native && enabled && !seen.insert(name.to_ascii_lowercase());
            found.push(FoundMod { name: name.into(), path: entry.path(), slot, enabled, size: meta.len(), shadowed });
        }
    };
    for dir in &r.native_dirs {
        read(dir, Slot::Native, false, &["asi", "dll"]);
    }
    if !r.native_dirs.iter().any(|d| same_path(d, &r.native_dir)) {
        read(&r.native_dir, Slot::Native, false, &["asi", "dll"]);
    }
    if let Some(v) = &r.vise {
        for (rel, slot, ext) in [(&v.plugins, Slot::Plugin, "asi"), (&v.scripts, Slot::Script, "luau")] {
            let dir = r.dir.join(rel);
            read(&dir, slot, false, &[ext]);
            read(&dir.join(".disabled"), slot, true, &[ext]);
        }
    }
    found
}

/// The path a loadable file moves to when switched on or off.
pub fn toggled_path(path: &Path, slot: Slot, enable: bool) -> Result<PathBuf> {
    let file = path.file_name().and_then(|n| n.to_str()).context("无法读取文件名")?;
    let (name, _) = active_name(file);
    let parent = path.parent().context("没有上级文件夹")?;
    let in_parked = parent.file_name().is_some_and(|n| n.eq_ignore_ascii_case(".disabled"));
    let home = if in_parked { parent.parent().context("没有上级文件夹")? } else { parent };
    Ok(match (enable, slot) {
        (true, _) => home.join(name),
        (false, Slot::Native) => home.join(format!("{name}.disabled")),
        (false, _) => home.join(".disabled").join(name),
    })
}

/// Move one loadable file on or off. Never replaces a file that is already there.
pub fn toggle(path: &Path, slot: Slot, enable: bool) -> Result<PathBuf> {
    let to = toggled_path(path, slot, enable)?;
    if to == path {
        return Ok(to);
    }
    ensure!(!to.exists(), "{} 已存在，因此未做任何更改", to.display());
    fs::create_dir_all(to.parent().context("没有上级文件夹")?)?;
    fsx::rename_new(path, &to)?;
    // Leave no empty `.disabled` folder behind; this fails harmlessly while others are parked.
    if let Some(parked) = path.parent().filter(|_| enable && slot != Slot::Native && path.parent() != to.parent()) {
        let _ = fs::remove_dir(parked);
    }
    Ok(to)
}

/// Switch VISE itself on or off, after confirming the proxy really is VISE's.
pub fn toggle_vise(r: &Runner, enable: bool) -> Result<()> {
    ensure!(r.vise.is_some(), "VISE 未安装");
    let on = r.dir.join(PROXY);
    let offs: Vec<_> =
        ["off", "disabled"].iter().map(|s| r.dir.join(format!("{PROXY}.{s}"))).filter(|p| p.exists()).collect();
    ensure!(
        on.exists() as usize + offs.len() == 1,
        "应当恰好有一个 xinput1_4.dll（启用或停用状态）。请先处理多余的副本。"
    );
    let from = if on.exists() { on.clone() } else { offs[0].clone() };
    ensure!(is_vise_proxy(&from), "{} 不是 VISE 的加载器，因此未做改动", from.display());
    let to = if enable { on } else { r.dir.join(format!("{PROXY}.off")) };
    if from != to { fsx::rename_new(&from, &to) } else { Ok(()) }
}

/// VISE's proxy is recognised by the bootstrap symbol it looks up, as Vodka does.
pub fn is_vise_proxy(path: &Path) -> bool {
    let needle = b"vise_core_bootstrap\0";
    fs::metadata(path).is_ok_and(|m| m.len() < 16 << 20)
        && fs::read(path).is_ok_and(|b| b.starts_with(b"MZ") && b.windows(needle.len()).any(|w| w == needle))
}

/// What an existing native library needs, for the Vodka page.
pub fn needs_vicehook(path: &Path) -> bool {
    pe::inspect(path).is_some_and(|p| p.imports_from("vicehook.dll"))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A runner folder with VISE, shaped like the real ones. No real install is touched.
    pub fn fixture() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("runner");
        fs::create_dir_all(dir.join("mods")).unwrap();
        fs::create_dir_all(dir.join("plugins")).unwrap();
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::write(dir.join("vodka.exe"), "MZ").unwrap();
        fs::write(dir.join("SDL3.dll"), "MZsdl").unwrap();
        fs::write(dir.join("vise_core.dll"), "MZ").unwrap();
        fs::write(dir.join("ViceHook.dll"), "MZ").unwrap();
        fs::write(dir.join(PROXY), b"MZ..vise_core_bootstrap\0..").unwrap();
        fs::write(dir.join("plugins/vise-luau.asi"), "MZ").unwrap();
        fs::write(dir.join("plugins/vise-vfs.asi"), "MZ").unwrap();
        fs::write(dir.join("vise-bundle.json"), r#"{"version":"0.6.2","target_build":"1.0.2.1"}"#).unwrap();
        fs::create_dir_all(dir.join("profiles")).unwrap();
        fs::write(dir.join("profiles/1.0.2.1.json"), "{}").unwrap();
        let exe = dir.join("vodka.exe");
        (t, exe)
    }

    #[test]
    fn toggles_use_vodkas_own_names_and_round_trip() {
        let (_t, exe) = fixture();
        let dir = exe.parent().unwrap();
        for (rel, slot, off) in [
            ("mods/a.asi", Slot::Native, "mods/a.asi.disabled"),
            ("plugins/p.asi", Slot::Plugin, "plugins/.disabled/p.asi"),
            ("scripts/s.luau", Slot::Script, "scripts/.disabled/s.luau"),
        ] {
            fs::write(dir.join(rel), "x").unwrap();
            let parked = toggle(&dir.join(rel), slot, false).unwrap();
            assert_eq!(parked, dir.join(off));
            let r = inspect(&exe, None, None).unwrap();
            assert!(scan(&r).iter().any(|m| m.path == parked && !m.enabled));
            assert_eq!(toggle(&parked, slot, true).unwrap(), dir.join(rel));
        }
    }

    #[test]
    fn toggle_refuses_to_replace() {
        let (_t, exe) = fixture();
        let mods = exe.parent().unwrap().join("mods");
        fs::write(mods.join("a.asi"), "new").unwrap();
        fs::write(mods.join("a.asi.disabled"), "old").unwrap();
        assert!(toggle(&mods.join("a.asi"), Slot::Native, false).is_err());
        assert_eq!(fs::read_to_string(mods.join("a.asi.disabled")).unwrap(), "old");
    }

    #[test]
    fn launcher_settings_apply_only_to_the_runner_it_starts() {
        let (t, exe) = fixture();
        let extra = t.path().join("extra");
        fs::create_dir_all(&extra).unwrap();
        fs::write(extra.join("x.asi"), "1").unwrap();
        fs::write(exe.parent().unwrap().join("mods/X.ASI"), "2").unwrap();
        let mut l = LauncherConfig {
            runner: Some(exe.clone()),
            mods_dir: Some(extra.clone()),
            native_disabled: true,
            ..Default::default()
        };
        let r = inspect(&exe, None, Some(&l)).unwrap();
        assert_eq!(r.native_dirs[0], extra);
        assert!(r.native_disabled.is_some());
        let shadowed: Vec<_> = scan(&r).into_iter().filter(|m| m.shadowed).collect();
        assert_eq!(shadowed.len(), 1);
        assert_eq!(shadowed[0].name, "X.ASI");
        l.runner = Some(t.path().join("other.exe"));
        let r = inspect(&exe, None, Some(&l)).unwrap();
        assert_eq!(r.native_dirs.len(), 1);
        assert!(r.native_disabled.is_none());
    }

    #[test]
    fn vise_toggle_checks_the_proxy() {
        let (_t, exe) = fixture();
        let r = inspect(&exe, None, None).unwrap();
        assert_eq!(r.vise.as_ref().unwrap().version.as_deref(), Some("0.6.2"));
        toggle_vise(&r, false).unwrap();
        assert!(r.dir.join("xinput1_4.dll.off").exists());
        toggle_vise(&r, true).unwrap();
        fs::write(r.dir.join(PROXY), "MZ someone else").unwrap();
        assert!(toggle_vise(&r, false).is_err());
    }

    #[test]
    fn shadder_engine_is_a_runner_with_its_own_data_folder() {
        let t = tempfile::tempdir().unwrap();
        let top = t.path().join("SHADDER-v10.0-Windows");
        let eng = top.join("engine");
        fs::create_dir_all(eng.join("mods")).unwrap();
        fs::write(top.join("Shadder.exe"), "MZ").unwrap();
        fs::write(eng.join("shadder-v10-engine.exe"), "MZ").unwrap();
        let data = t.path().join("data");
        fs::write(top.join("shadder-v10.ini"), format!("GameExe=C:\\x\\game_scarlett_master.exe\nDataDir={}\n", data.display())).unwrap();
        assert!(validate_exe(&top.join("Shadder.exe")).unwrap_err().to_string().contains("engine"));
        let r = inspect(&eng.join("shadder-v10-engine.exe"), None, None).unwrap();
        assert_eq!((r.name.as_str(), r.is_vodka), ("Shadder", false));
        assert_eq!(r.data_dir, Some(data));
        assert_eq!(r.native_dir, eng.join("mods"));
    }

    #[test]
    fn refuses_launchers_and_the_game_itself() {
        let (_t, exe) = fixture();
        let dir = exe.parent().unwrap();
        for n in ["vodka-launcher.exe", GAME_EXE] {
            fs::write(dir.join(n), "MZ").unwrap();
            assert!(validate_exe(&dir.join(n)).is_err());
        }
        assert!(validate_exe(Path::new("vodka.exe")).is_err());
    }

    #[test]
    fn a_custom_folder_is_its_own_mod_folder_and_never_an_official_runner() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("my mods");
        fs::create_dir_all(&dir).unwrap();
        let r = inspect(&dir, None, None).unwrap();
        assert!(r.custom && !r.is_vodka);
        assert_eq!((r.name.as_str(), &r.native_dir, &r.dir), (CUSTOM, &dir, &dir));
        assert!(!dir.join(".palm-write-check").exists());
        assert!(inspect(&t.path().join("missing"), None, None).unwrap_err().to_string().contains("不存在"));
        assert!(inspect(Path::new("relative"), None, None).is_err());
        fs::write(dir.join(GAME_EXE), "MZ").unwrap();
        assert!(inspect(&dir, None, None).unwrap_err().to_string().contains("游戏"));
    }
}
