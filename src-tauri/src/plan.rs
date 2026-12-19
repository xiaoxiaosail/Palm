//! Works out where an extracted mod's files belong. It only reads the staging folder;
//! `compat` judges the result and `install` carries it out.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use anyhow::{Result, ensure};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    fsx, pe,
    runner::{Runner, Slot},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Root {
    /// The folder holding the runner's exe.
    Runner,
    /// The native mod folder (`mods`, or the separate one from Settings).
    Native,
    /// The game's own folder. Only ever replaces an existing .rpf, with the user's consent.
    Game,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedFile {
    pub src: String,
    pub root: Root,
    pub rel: String,
    pub size: u64,
    /// Set when a loader picks the file up by itself, so it can be switched on and off.
    pub slot: Option<Slot>,
    /// A settings file VISE says must survive upgrades: only written when absent.
    pub keep_existing: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    #[default]
    Auto,
    Native,
    Plugin,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Needs {
    pub vise: bool,
    /// `(minimum version, where that was read)`.
    pub vise_min: Option<(String, String)>,
    pub vise_min_firm: bool,
    pub vicehook: bool,
    pub scripthook: bool,
    pub vfs: bool,
    pub luau: bool,
    /// Game builds the author names, with where that was read.
    pub builds: Option<(Vec<String>, String)>,
    pub other_mods: Vec<String>,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub files: Vec<PlannedFile>,
    /// Folders in the archive that are alternatives to each other.
    pub variants: Vec<String>,
    pub variant: Option<String>,
    /// Left out, with the reason.
    pub skipped: Vec<(String, String)>,
    /// Helper programs in the download that the mod runs beside the game. Never installed.
    pub programs: Vec<String>,
    pub problems: Vec<String>,
    pub needs: Needs,
    /// `vise` or `vicehook` when the download is that framework itself.
    pub framework: Option<String>,
    pub not_x64: Vec<String>,
    pub unreadable: Vec<String>,
    pub manifest_id: Option<String>,
    /// The mod brings ViceHook, but a copy is already in place and is used instead.
    /// Holds whether the two are identical.
    pub shared_hook: Option<bool>,
    /// The game's own archives this mod would replace.
    pub game: Vec<String>,
    pub replace_game: Option<bool>,
    /// Why archives in the download cannot be placed: a title and what to do.
    pub game_problem: Option<(String, String)>,
}

const STREAM: &[&str] = &["zft", "zdr", "ztd", "zcd", "zdd", "zbn", "zmap", "ztyp", "zmt"];
const PROGRAMS: &[&str] = &["exe", "msi", "bat", "cmd", "ps1", "sh", "py", "vbs", "js", "com", "scr", "reg", "lnk"];
/// System libraries a mod might ship as a stand-in loader.
const PROXIES: &[&str] = &[
    "xinput1_4.dll", "xinput1_3.dll", "xinput9_1_0.dll", "dinput8.dll", "dxgi.dll", "d3d12.dll", "d3d11.dll",
    "winmm.dll", "version.dll", "winhttp.dll", "dsound.dll",
];
const SOURCE: &[&str] = &["c", "cc", "cpp", "h", "hpp", "rs", "cs", "cmake", "gitignore", "gitattributes", "yml", "lib", "pdb"];
const SIDE_DIRS: &[&str] = &[
    "source", "src", "sdk", "docs", "doc", ".github", "tests", "test", "examples", "licenses", "screenshots", "tools",
    "installer", "__macosx", ".git",
];

fn ext(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}
fn base(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).to_ascii_lowercase()
}
fn parent(p: &str) -> &str {
    p.rsplit_once('/').map_or("", |(d, _)| d)
}
/// The part of `p` below folder `dir`, where `""` is the archive's top.
fn under<'a>(p: &'a str, dir: &str) -> Option<&'a str> {
    if dir.is_empty() { Some(p) } else { p.strip_prefix(dir)?.strip_prefix('/') }
}
fn in_side_dir(p: &str) -> bool {
    parent(p).split('/').any(|d| SIDE_DIRS.contains(&d.to_ascii_lowercase().as_str()))
}
fn is_paperwork(p: &str) -> bool {
    let b = base(p);
    let stem = b.split(['.', '-', '_']).next().unwrap_or_default();
    ext(p) == "md"
        || b.ends_with("sums.txt")
        || ["readme", "license", "licence", "notice", "changelog", "install", "credits", "channel", "version", "third"]
            .contains(&stem)
}
/// Parts of VISE that some mods pack along. Mixing them with the installed VISE breaks it.
fn is_vise_part(p: &str) -> bool {
    let b = base(p);
    b == "vise_core.dll" || (b.starts_with("vise-") && b.ends_with(".asi"))
}
/// VISE's own release adds nothing but its `vise-` plugins and an examples folder.
fn is_vise_release(files: &[String], root: &str) -> bool {
    let rels: Vec<String> = files.iter().filter_map(|f| under(f, root)).map(str::to_ascii_lowercase).collect();
    files.iter().all(|f| under(f, root).is_some() || !loadable(f))
        && rels.iter().any(|r| r == "vise_core.dll")
        && rels.iter().any(|r| r == "sha256sums.txt")
        && !rels.iter().any(|r| {
            (parent(r) == "plugins" && ext(r) == "asi" && !is_vise_part(r)) || (parent(r) == "scripts" && ext(r) == "luau")
        })
}
fn loadable(p: &str) -> bool {
    matches!(ext(p).as_str(), "asi" | "dll" | "luau")
}

pub fn build(stage: &Path, r: &Runner, variant: Option<&str>, place: Place) -> Result<Plan> {
    let files = fsx::walk(stage)?;
    ensure!(!files.is_empty(), "压缩包是空的");
    let mut plan = Plan::default();
    read_manifest(stage, &files, &mut plan);

    if let Some(root) = files.iter().find(|f| base(f) == "vise-bundle.json").map(|f| parent(f).to_string())
        && is_vise_release(&files, &root)
    {
        vise_bundle(stage, &files, &root, r, &mut plan)?;
        return Ok(plan);
    }

    // Folder roots that already follow the runner's layout: <root>/{mods,plugins,scripts}/...
    let mut roots: BTreeSet<String> = BTreeSet::new();
    for f in files.iter().filter(|f| !in_side_dir(f) && !is_vise_part(f) && (loadable(f) || STREAM.contains(&ext(f).as_str()) || ext(f) == "meta")) {
        let parts: Vec<_> = f.split('/').collect();
        let hit = parts[..parts.len() - 1]
            .iter()
            .position(|d| ["mods", "plugins", "scripts"].contains(&d.to_ascii_lowercase().as_str()));
        if let Some(i) = hit {
            roots.insert(parts[..i].join("/"));
        }
    }

    if !roots.is_empty() {
        // Some mods keep their own plugin inside the copy of VISE they pack. That folder
        // completes the mod; it is not another version to choose.
        let packs_vise = |root: &String| files.iter().any(|f| under(f, root).is_some_and(|s| s.eq_ignore_ascii_case("vise_core.dll")));
        let (mut packed, mut main): (Vec<String>, Vec<String>) = roots.into_iter().partition(packs_vise);
        if main.is_empty() {
            std::mem::swap(&mut packed, &mut main);
        }
        if let Some(root) = choose(main, variant, &mut plan) {
            for root in std::iter::once(&root).chain(&packed) {
                for f in &files {
                    laid_out(stage, f, root, r, &mut plan);
                }
            }
            let Plan { files: placed, skipped, .. } = &mut plan;
            skipped.retain(|(s, _)| !placed.iter().any(|p| p.src == *s));
            skipped.sort();
            skipped.dedup();
        }
    } else {
        loose(stage, &files, r, variant, place, &mut plan)?;
    }
    plan.programs = helper_programs(&files);

    if plan.files.is_empty() && plan.variants.is_empty() && plan.problems.is_empty() {
        plan.problems.push(if files.iter().any(|f| ext(f) == "rpf" && !in_side_dir(f)) {
            return Ok(plan); // `game_archives` decides
        } else if files.iter().any(|f| ["exe", "msi", "cmd", "bat"].contains(&ext(f).as_str())) {
            "这个下载里只有一个安装程序。Palm 从不运行模组中的文件。请打开模组页面，按照作者的步骤操作。".into()
        } else {
            "Palm 在这个下载中没有找到 Vodka 或 VISE 能够加载的内容。".into()
        });
    }
    inspect_libraries(stage, &mut plan);
    read_docs(stage, &files, &mut plan);
    Ok(plan)
}

/// Match .rpf files in the download to the game's own archives. They are placed only once
/// the user has said yes (`replace`), because this changes the game itself.
pub fn game_archives(plan: &mut Plan, stage: &Path, game: Option<&Path>, wanted: Option<&str>, replace: Option<bool>) -> Result<()> {
    if plan.framework.is_some() || (!plan.variants.is_empty() && plan.variant.is_none()) {
        return Ok(());
    }
    // Inside a `mods` folder a loader reads the archive itself, so the game stays as it is.
    let for_loader = |f: &str| parent(f).split('/').any(|d| ["mods", "plugins", "scripts"].contains(&d.to_ascii_lowercase().as_str()));
    let mut found: Vec<String> =
        fsx::walk(stage)?.into_iter().filter(|f| ext(f) == "rpf" && !in_side_dir(f) && !for_loader(f)).collect();
    if let Some(v) = &plan.variant {
        found.retain(|f| under(f, v).is_some() || !plan.variants.iter().any(|o| under(f, o).is_some()));
    }
    if found.is_empty() {
        return Ok(());
    }
    let own: Vec<String> = match game {
        Some(g) => fsx::walk(g)?.into_iter().filter(|f| ext(f) == "rpf").collect(),
        None => vec![],
    };
    let mut hits: Vec<(String, String)> = Vec::new();
    let mut lost = Vec::new();
    for f in found {
        match same_archive(&f, &own) {
            Some(g) => hits.push((f, g)),
            None => lost.push(f),
        }
    }
    // The same archive in several folders means alternatives, such as "High" and "Low".
    let twice = |g: &String| hits.iter().filter(|(_, o)| o == g).count() > 1;
    if hits.iter().any(|(_, g)| twice(g)) {
        let dirs: BTreeSet<String> = hits.iter().filter(|(_, g)| twice(g)).map(|(f, _)| parent(f).to_string()).collect();
        let Some(dir) = choose(dirs.iter().cloned().collect(), wanted, plan) else { return Ok(()) };
        hits.retain(|(f, _)| parent(f) == dir || !dirs.contains(parent(f)));
    }
    plan.files.retain(|p| !hits.iter().any(|(f, _)| *f == p.src));
    if hits.is_empty() {
        let placed = |f: &String| plan.files.iter().any(|p| p.src == *f);
        lost.retain(|f| !placed(f));
        if !lost.is_empty() {
            plan.game_problem = Some(if game.is_none() {
                ("请先设置游戏文件夹".into(), "这个模组会替换游戏原始档案，而 Palm 不知道你的游戏在哪里。请在「设置」中设置游戏文件夹。".into())
            } else {
                ("没有匹配的游戏文件".into(), format!("你的游戏中没有与 {} 匹配的文件，因此 Palm 无法判断它属于哪里。请查看模组页面。", lost.join("、")))
            });
        }
        return Ok(());
    }
    plan.game = hits.iter().map(|(_, g)| g.clone()).collect();
    plan.replace_game = replace;
    for (f, g) in hits {
        if replace == Some(true) {
            push(stage, plan, &f, Root::Game, g, None);
        } else {
            plan.skipped.push((f, "会替换游戏自带的档案文件。".into()));
        }
    }
    Ok(())
}

/// The game archive with the same name and the longest matching folder path. A tie is no match.
fn same_archive(f: &str, own: &[String]) -> Option<String> {
    let shared = |g: &str| f.rsplit('/').zip(g.rsplit('/')).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
    let best = own.iter().map(|g| shared(g)).max().filter(|n| *n > 0)?;
    let mut at = own.iter().filter(|g| shared(g) == best);
    at.next().filter(|_| at.next().is_none()).cloned()
}

/// One alternative: use it. Several: take the user's choice, else the one naming Vodka.
fn choose(options: Vec<String>, wanted: Option<&str>, plan: &mut Plan) -> Option<String> {
    if options.len() == 1 {
        return options.into_iter().next();
    }
    let vodka: Vec<_> = options.iter().filter(|o| o.to_ascii_lowercase().contains("vodka")).cloned().collect();
    let pick = wanted
        .and_then(|w| options.iter().find(|o| *o == w).cloned())
        .or_else(|| (vodka.len() == 1).then(|| vodka[0].clone()));
    plan.variants = options;
    plan.variant = pick.clone();
    pick
}

fn push(stage: &Path, plan: &mut Plan, src: &str, root: Root, rel: String, slot: Option<Slot>) {
    let size = fs::metadata(stage.join(src)).map(|m| m.len()).unwrap_or(0);
    plan.files.push(PlannedFile { src: src.into(), root, rel, size, slot, keep_existing: false });
}

fn refuse(f: &str, plan: &mut Plan) -> bool {
    if PROGRAMS.contains(&ext(f).as_str()) {
        plan.skipped.push((f.into(), "程序或脚本。Palm 不会安装或运行这类文件。".into()));
        return true;
    }
    if SOURCE.contains(&ext(f).as_str()) {
        plan.skipped.push((f.into(), "源代码，不属于模组本体。".into()));
        return true;
    }
    if is_vise_part(f) {
        plan.skipped.push((f.into(), "VISE 的组成部分。Palm 会单独安装 VISE，以免版本混杂。".into()));
        plan.needs.vise = true;
        return true;
    }
    if PROXIES.contains(&base(f).as_str()) || base(f).ends_with("_proxy.dll") {
        plan.skipped.push((f.into(), "替代系统库。它会替换你的运行器所使用的加载器。".into()));
        return true;
    }
    false
}

/// Map one file of an archive that already has `mods`, `plugins` or `scripts` folders.
fn laid_out(stage: &Path, f: &str, root: &str, r: &Runner, plan: &mut Plan) {
    let Some(rel) = under(f, root) else { return };
    let Some((top, rest)) = rel.split_once('/') else {
        if loadable(f) {
            plan.skipped.push((f.into(), "位于模组自身文件夹之外。".into()));
        }
        return;
    };
    let top = top.to_ascii_lowercase();
    if !["mods", "plugins", "scripts"].contains(&top.as_str()) {
        if loadable(f) && !in_side_dir(f) {
            plan.skipped.push((f.into(), "位于模组自身的文件夹之外。".into()));
        }
        return;
    }
    if refuse(f, plan) || (is_paperwork(f) && !rest.contains('/')) {
        return;
    }
    let direct = !rest.contains('/');
    let vise_dir = |pick: fn(&crate::runner::Vise) -> &String, default: &str| {
        r.vise.as_ref().map_or(default.to_string(), |v| pick(v).clone())
    };
    match top.as_str() {
        "plugins" => {
            let slot = (direct && ext(f) == "asi").then_some(Slot::Plugin);
            push(stage, plan, f, Root::Runner, format!("{}/{rest}", vise_dir(|v| &v.plugins, "plugins")), slot);
            plan.needs.vise = true;
        }
        "scripts" => {
            let slot = (direct && ext(f) == "luau").then_some(Slot::Script);
            push(stage, plan, f, Root::Runner, format!("{}/{rest}", vise_dir(|v| &v.scripts, "scripts")), slot);
            plan.needs.vise = true;
            plan.needs.luau |= ext(f) == "luau";
        }
        _ => {
            let first = rest.split('/').next().unwrap_or_default().to_ascii_lowercase();
            if !direct && ["stream", "common", "platform", "g"].contains(&first.as_str()) {
                // VISE's file overrides always live beside the runner, not in a separate folder.
                push(stage, plan, f, Root::Runner, format!("mods/{rest}"), None);
                plan.needs.vise = true;
                plan.needs.vfs = true;
            } else {
                let slot = (direct && matches!(ext(f).as_str(), "asi" | "dll")).then_some(Slot::Native);
                push(stage, plan, f, Root::Native, rest.to_string(), slot);
            }
        }
    }
}

/// Archives (or single files) without a layout: place each library by what it links to.
fn loose(stage: &Path, files: &[String], r: &Runner, variant: Option<&str>, place: Place, plan: &mut Plan) -> Result<()> {
    let usable: Vec<&String> = files.iter().filter(|f| !in_side_dir(f)).collect();
    let mut dirs: BTreeSet<String> = usable.iter().filter(|f| loadable(f)).map(|f| parent(f).to_string()).collect();
    // A folder below another one that has loadable files is part of it, not an alternative.
    let all = dirs.clone();
    dirs.retain(|d| !all.iter().any(|o| o != d && under(d, o).is_some()));

    if dirs.is_empty() {
        for f in usable.iter().filter(|f| STREAM.contains(&ext(f).as_str())) {
            push(stage, plan, f, Root::Runner, format!("mods/stream/{f}"), None);
            plan.needs.vise = true;
            plan.needs.vfs = true;
        }
        return Ok(());
    }
    let Some(dir) = choose(dirs.into_iter().collect(), variant, plan) else { return Ok(()) };

    // Libraries in one folder travel together: a plugin finds its helper DLLs beside it.
    let libs: Vec<_> = usable
        .iter()
        .filter(|f| parent(f) == dir && matches!(ext(f).as_str(), "asi" | "dll"))
        .map(|f| (base(f), pe::inspect(&stage.join(f)).unwrap_or_default()))
        .collect();
    let has_host = libs.iter().any(|(n, _)| n == "vicehook.dll");
    let is_vise = libs.iter().any(|(_, p)| p.exports("vise_plugin_init"));
    let wants_hook = libs.iter().any(|(_, p)| p.imports_from("vicehook.dll"));
    let vise_hosts_hook = !has_host && !r.vicehook_native && r.vise.as_ref().is_some_and(|v| v.has_vicehook);
    let as_plugin = match place {
        Place::Native => false,
        Place::Plugin => true,
        Place::Auto => is_vise || (wants_hook && vise_hosts_hook),
    };
    if has_host && libs.iter().all(|(n, _)| n.starts_with("vice")) {
        plan.framework = Some("vicehook".into());
    }
    let (plugins, scripts) =
        r.vise.as_ref().map_or(("plugins".into(), "scripts".into()), |v| (v.plugins.clone(), v.scripts.clone()));
    let has_lib = !libs.is_empty();
    for f in usable {
        let Some(rel) = under(f, &dir) else { continue };
        if refuse(f, plan) {
            continue;
        }
        if is_paperwork(f) && !rel.contains('/') {
            continue;
        }
        let direct = !rel.contains('/');
        if ext(f) == "luau" || !has_lib {
            let slot = (direct && ext(f) == "luau").then_some(Slot::Script);
            push(stage, plan, f, Root::Runner, format!("{scripts}/{rel}"), slot);
            plan.needs.vise = true;
            plan.needs.luau = true;
        } else if as_plugin {
            let slot = (direct && ext(f) == "asi").then_some(Slot::Plugin);
            push(stage, plan, f, Root::Runner, format!("{plugins}/{rel}"), slot);
            plan.needs.vise = true;
        } else {
            let slot = (direct && matches!(ext(f).as_str(), "asi" | "dll")).then_some(Slot::Native);
            push(stage, plan, f, Root::Native, rel.to_string(), slot);
        }
    }
    Ok(())
}

/// VISE's own release, following its launcher integration guide: check SHA256SUMS, strip
/// the single top folder, keep user settings. Its .cmd installer is never run.
fn vise_bundle(stage: &Path, files: &[String], root: &str, r: &Runner, plan: &mut Plan) -> Result<()> {
    plan.framework = Some("vise".into());
    let at = |rel: &str| if root.is_empty() { rel.to_string() } else { format!("{root}/{rel}") };
    let bundle: Value = fsx::read_json(&stage.join(at("vise-bundle.json")))?;
    ensure!(bundle["schema"] == "vise.bundle_manifest.v1", "未知的 VISE bundle 格式");
    if bundle["platform"] != "windows-x64" {
        plan.problems.push("这个 VISE 下载不是面向 Windows 的。".into());
        return Ok(());
    }
    if let Some(b) = bundle["target_build"].as_str() {
        plan.needs.builds = Some((vec![b.into()], "VISE 的 bundle 文件".into()));
    }
    let sums = fs::read_to_string(stage.join(at("SHA256SUMS.txt"))).unwrap_or_default();
    ensure!(!sums.trim().is_empty(), "缺少 VISE 的 SHA256SUMS.txt，无法校验这个 bundle");
    let mut listed = BTreeSet::new();
    for line in sums.lines().filter(|l| !l.trim().is_empty()) {
        let (hash, name) = line.split_once(char::is_whitespace).unwrap_or_default();
        let name = fsx::safe_rel(name.trim().trim_start_matches('*'))?;
        let real = fsx::sha256_file(&stage.join(at(&name)))?;
        ensure!(real.eq_ignore_ascii_case(hash), "{name} 与 VISE 自己的校验和不一致");
        listed.insert(name.to_ascii_lowercase());
    }
    let keep: Vec<String> = bundle["preserved_user_files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let off = r.dir.join("xinput1_4.dll.off").exists() && !r.dir.join("xinput1_4.dll").exists();
    for f in files {
        let Some(rel) = under(f, root) else { continue };
        let low = rel.to_ascii_lowercase();
        let top = low.split('/').next().unwrap_or_default();
        let wanted = matches!(top, "profiles" | "plugins" | "scripts" | "mods")
            || ["xinput1_4.dll", "vise_core.dll", "vicehook.dll", "vise.ini", "vise-bundle.json"].contains(&low.as_str());
        if !wanted || PROGRAMS.contains(&ext(f).as_str()) {
            continue;
        }
        ensure!(listed.contains(&low), "{rel} 不在 VISE 的校验和列表中");
        // Upgrading while VISE is switched off must not switch it back on.
        let dest = if low == "xinput1_4.dll" && off { "xinput1_4.dll.off".into() } else { rel.to_string() };
        push(stage, plan, f, Root::Runner, dest, None);
        let last = plan.files.last_mut().expect("just pushed");
        last.keep_existing = top == "mods" || keep.iter().any(|k| low == *k || (k.ends_with('/') && low.starts_with(k)));
    }
    Ok(())
}

/// Keystone's `mod.json`, or GTA6-Mods.io's `6mods.json`.
fn read_manifest(stage: &Path, files: &[String], plan: &mut Plan) {
    read_6mods(stage, files, plan);
    let Some(f) = files.iter().filter(|f| base(f) == "mod.json" && !in_side_dir(f)).min_by_key(|f| f.len()) else { return };
    let Ok(m) = fsx::read_json::<Value>(&stage.join(f)) else { return };
    if m["spec"] != 1 {
        return;
    }
    let from = "模组的 mod.json".to_string();
    plan.manifest_id = m["id"].as_str().map(str::to_owned);
    let list = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|b| b.as_str().map(str::to_owned)).collect() };
    let builds = list(&m["builds"]);
    if !builds.is_empty() && !builds.iter().any(|b| b == "*") {
        plan.needs.builds = Some((builds.iter().map(|b| b.trim_start_matches("xbox-").to_string()).collect(), from.clone()));
    }
    plan.needs.conflicts = list(&m["conflicts"]);
    plan.needs.other_mods = m["requires"].as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect();
    match m["framework"]["id"].as_str() {
        Some("vise") => {
            plan.needs.vise = true;
            let min = m["framework"]["version"].as_str().and_then(first_version);
            plan.needs.vise_min_firm = min.is_some();
            plan.needs.vise_min = min.map(|v| (v, from));
        }
        Some("vicehook") => plan.needs.vicehook = true,
        Some("scripthook-vi") => plan.needs.scripthook = true,
        _ => {}
    }
}

/// GTA6-Mods.io's `6mods.json`: other mods it needs, such as SixCore, and the game versions it names.
fn read_6mods(stage: &Path, files: &[String], plan: &mut Plan) {
    let Some(f) = files.iter().filter(|f| base(f) == "6mods.json" && !in_side_dir(f)).min_by_key(|f| f.len()) else { return };
    let Ok(m) = fsx::read_json::<Value>(&stage.join(f)) else { return };
    let list = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|b| b.as_str().map(str::to_owned)).collect() };
    plan.needs.other_mods.extend(list(&m["requires"]));
    let builds = list(&m["gameBuilds"]);
    if !builds.is_empty() {
        plan.needs.builds = Some((builds, "模组的 6mods.json".into()));
    }
}

/// Programs that come with a mod and do part of its work, as opposed to its installer.
fn helper_programs(files: &[String]) -> Vec<String> {
    let mut out: Vec<String> = files
        .iter()
        .filter(|f| !in_side_dir(f))
        .filter_map(|f| f.rsplit('/').next())
        .filter(|n| n.to_ascii_lowercase().ends_with(".exe"))
        .filter(|n| !["setup", "install", "unins", "uninstall", "vc_redist", "redist", "dotnet"].iter().any(|p| n.to_ascii_lowercase().starts_with(p)))
        .map(str::to_owned)
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn first_version(s: &str) -> Option<String> {
    Regex::new(r"\d+(?:\.\d+)+").unwrap().find(s).map(|m| m.as_str().to_string())
}

fn inspect_libraries(stage: &Path, plan: &mut Plan) {
    for f in plan.files.iter().filter(|f| matches!(ext(&f.src).as_str(), "asi" | "dll")) {
        match pe::inspect(&stage.join(&f.src)) {
            Some(p) => {
                // Helpers no loader touches, such as .NET libraries, may be built differently.
                if !p.x64 && f.slot.is_some() {
                    plan.not_x64.push(f.rel.clone());
                }
                plan.needs.vicehook |= p.imports_from("vicehook.dll");
                plan.needs.scripthook |= p.imports.iter().any(|i| i.starts_with("scripthook"));
            }
            None => plan.unreadable.push(f.rel.clone()),
        }
    }
    if plan.framework.as_deref() == Some("vicehook") {
        plan.needs.vicehook = false;
    }
}

/// Version needs written in prose. Useful, but only ever a warning: wording can mislead.
pub fn read_text_needs(text: &str, from: &str, needs: &mut Needs) {
    if needs.vise_min.is_none() {
        let re = Regex::new(
            r"(?i)(?:requires?|needs?|minimum|at least|built for|>=)[^\n]{0,40}?\bVISE\b[^\d\n]{0,14}(\d+\.\d+(?:\.\d+)?)|\bVISE\b[^\d\n]{0,6}(\d+\.\d+(?:\.\d+)?)\s*(?:\+|or (?:newer|later|higher|above))",
        )
        .unwrap();
        let mut found: Vec<String> =
            re.captures_iter(text).filter_map(|c| c.get(1).or(c.get(2)).map(|m| m.as_str().to_string())).collect();
        found.sort_by(|a, b| cmp_version(a, b));
        needs.vise_min = found.pop().map(|v| (v, from.to_string()));
    }
    if needs.builds.is_none() {
        let re = Regex::new(r"\b1\.0\.\d{1,2}\.\d{1,2}\b").unwrap();
        let builds: BTreeSet<String> = re.find_iter(text).map(|m| m.as_str().to_string()).collect();
        if !builds.is_empty() {
            needs.builds = Some((builds.into_iter().collect(), from.to_string()));
        }
    }
}

fn read_docs(stage: &Path, files: &[String], plan: &mut Plan) {
    let mut by_depth: BTreeMap<usize, Vec<&String>> = BTreeMap::new();
    for f in files.iter().filter(|f| base(f).starts_with("readme") || base(f).starts_with("install.")) {
        if matches!(ext(f).as_str(), "md" | "txt") {
            by_depth.entry(f.matches('/').count()).or_default().push(f);
        }
    }
    for f in by_depth.into_iter().next().map(|(_, v)| v).unwrap_or_default() {
        if fs::metadata(stage.join(f)).is_ok_and(|m| m.len() < 1 << 20)
            && let Ok(bytes) = fs::read(stage.join(f))
        {
            read_text_needs(&String::from_utf8_lossy(&bytes), &format!("模组的 {}", base(f)), &mut plan.needs);
        }
    }
}

/// Compare dotted versions number by number, ignoring a leading `v` and any suffix.
pub fn cmp_version(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<u64> {
        let core = s.trim_start_matches(['v', 'V']).split(['-', '+', ' ']).next().unwrap_or_default().to_string();
        let mut v: Vec<u64> = core.split('.').map(|p| p.parse().unwrap_or(0)).collect();
        while v.last() == Some(&0) {
            v.pop();
        }
        v
    };
    parts(a).cmp(&parts(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{self, tests::fixture};

    fn plan_for(files: &[(&str, &str)], variant: Option<&str>) -> Plan {
        let (t, exe) = fixture();
        let stage = t.path().join("stage");
        for (f, body) in files {
            let p = stage.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        let r = runner::inspect(&exe, None, None).unwrap();
        build(&stage, &r, variant, Place::Auto).unwrap()
    }
    fn rels(p: &Plan) -> Vec<String> {
        p.files.iter().map(|f| format!("{:?}:{}", f.root, f.rel)).collect()
    }

    // Layouts below copy real releases: Pool+, Radio Wheel, Palmshift, MKTrainerVI, Kerosene.
    #[test]
    fn runner_shaped_archives_keep_their_layout() {
        let p = plan_for(&[("plugins/PoolPlus.asi", "MZ"), ("plugins/PoolPlus.ini", ""), ("scripts/hud.luau", ""), ("README.md", "Requires VISE 0.5.0 or newer")], None);
        assert_eq!(rels(&p), ["Runner:plugins/PoolPlus.asi", "Runner:plugins/PoolPlus.ini", "Runner:scripts/hud.luau"]);
        assert!(p.needs.vise && p.needs.luau);
        assert_eq!(p.needs.vise_min.unwrap().0, "0.5.0");
    }

    #[test]
    fn nested_plugins_folder_inside_mods_is_not_a_root() {
        let p = plan_for(&[("mods/RadioWheel.asi", "MZ"), ("mods/menyooStuff/plugins/Menu.dll", "MZ"), ("mods/RadioWheel/off.png", "")], None);
        assert!(p.variants.is_empty());
        assert_eq!(rels(&p), ["Native:menyooStuff/plugins/Menu.dll", "Native:RadioWheel.asi", "Native:RadioWheel/off.png"]);
        assert_eq!(p.files.iter().filter(|f| f.slot.is_some()).count(), 1);
    }

    #[test]
    fn source_folders_and_installers_are_left_out() {
        let p = plan_for(&[("bin/scripts/app.luau", ""), ("source/src/scripts/app.luau", ""), ("source/tests/test.luau", ""), ("Install.ps1", "")], None);
        assert_eq!(rels(&p), ["Runner:scripts/app.luau"]);
    }

    #[test]
    fn proxies_and_programs_are_never_placed() {
        let p = plan_for(&[("bin/xinput1_4.dll", "MZ"), ("mods/Kerosene.asi", "MZ"), ("mods/Kerosene/update.bat", ""), ("sdl3/SDL3.dll", "MZ")], None);
        assert_eq!(rels(&p), ["Native:Kerosene.asi"]);
        assert!(p.skipped.iter().any(|(f, _)| f.ends_with("xinput1_4.dll")));
        assert!(p.skipped.iter().any(|(f, _)| f.ends_with("update.bat")));
    }

    #[test]
    fn loose_library_skips_paperwork() {
        let p = plan_for(&[("mk.dll", "MZ"), ("CHANNEL.txt", ""), ("LICENSE", ""), ("README.txt", ""), ("Setup.cmd", ""), ("themes/a.json", "")], None);
        assert_eq!(rels(&p), ["Native:mk.dll", "Native:themes/a.json"]);
    }

    #[test]
    fn alternatives_need_a_choice_but_vodka_is_recognised() {
        let files = [("LarpCity/x.asi", "MZ"), ("VIctory/x.asi", "MZ")];
        let p = plan_for(&files, None);
        assert!(p.files.is_empty() && p.variants.len() == 2 && p.variant.is_none());
        assert_eq!(rels(&plan_for(&files, Some("VIctory"))), ["Native:x.asi"]);
        let p = plan_for(&[("LarpCity/x.asi", "MZ"), ("Vodka/x.asi", "MZ")], None);
        assert_eq!(p.variant.as_deref(), Some("Vodka"));
    }

    #[test]
    fn unsupported_contents_explain_themselves() {
        assert!(plan_for(&[("Setup.exe", "MZ")], None).problems[0].contains("安装程序"));
    }

    fn with_game(files: &[(&str, &str)], own: Option<&[&str]>, wanted: Option<&str>, replace: Option<bool>) -> Plan {
        let t = tempfile::tempdir().unwrap();
        let (stage, game) = (t.path().join("s"), t.path().join("g"));
        let write = |p: std::path::PathBuf| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        };
        files.iter().for_each(|(f, _)| write(stage.join(f)));
        own.into_iter().flatten().for_each(|f| write(game.join(f)));
        let mut p = plan_for(files, wanted);
        game_archives(&mut p, &stage, own.map(|_| game.as_path()), wanted, replace).unwrap();
        p
    }

    #[test]
    fn game_archives_wait_for_a_yes() {
        let own: &[&str] = &["data.rpf", "x/pack.rpf", "y/pack.rpf"];
        let files = [("My Mod/DATA.rpf", ""), ("My Mod/mod.asi", "MZ")];
        let p = with_game(&files, Some(own), None, None);
        assert_eq!((rels(&p), p.game.clone()), (vec!["Native:mod.asi".to_string()], vec!["data.rpf".to_string()]));
        assert_eq!(rels(&with_game(&files, Some(own), None, Some(false))), ["Native:mod.asi"]);
        assert_eq!(rels(&with_game(&files, Some(own), None, Some(true))), ["Native:mod.asi", "Game:data.rpf"]);
        // The folder settles which one; without it Palm does not guess.
        assert_eq!(with_game(&[("y/pack.rpf", "")], Some(own), None, Some(true)).game, ["y/pack.rpf"]);
        assert!(with_game(&[("pack.rpf", "")], Some(own), None, Some(true)).game_problem.is_some());
        assert!(with_game(&[("new.rpf", "")], Some(own), None, Some(true)).files.is_empty());
        assert!(with_game(&[("data.rpf", "")], None, None, Some(true)).game_problem.unwrap().0.contains("游戏文件夹"));
    }

    #[test]
    fn versions_of_a_game_archive_need_a_choice() {
        let files = [("High/data.rpf", ""), ("Low/data.rpf", "")];
        let p = with_game(&files, Some(&["data.rpf"]), None, Some(true));
        assert!(p.files.is_empty() && p.variants == ["High", "Low"] && p.variant.is_none());
        let p = with_game(&files, Some(&["data.rpf"]), Some("Low"), Some(true));
        assert_eq!((p.files.len(), p.files[0].src.as_str()), (1, "Low/data.rpf"));
    }

    #[test]
    fn overrides_go_beside_the_runner_and_need_vfs() {
        let p = plan_for(&[("mods/stream/car.zft", ""), ("mods/common/data/handling.meta", "")], None);
        assert_eq!(rels(&p), ["Runner:mods/common/data/handling.meta", "Runner:mods/stream/car.zft"]);
        assert!(p.needs.vfs);
    }

    // As packed by Mimi's Police Overhaul, Modmee and Leonida Exchange.
    #[test]
    fn mods_that_pack_vise_along_get_only_their_own_files() {
        let files = [
            ("payload/editor/plugins/modmee.asi", "MZ"),
            ("payload/runtime/plugins/vise-luau.asi", "MZ"),
            ("payload/runtime/vise_core.dll", "MZ"),
            ("payload/runtime/vise-bundle.json", "{}"),
            ("payload/runtime/SHA256SUMS.txt", "x"),
        ];
        let p = plan_for(&files, None);
        assert_eq!(rels(&p), ["Runner:plugins/modmee.asi"]);
        assert!(p.variants.is_empty() && p.framework.is_none() && p.needs.vise);
        let p = plan_for(&[("plugins/M.asi", "MZ"), ("plugins/vise-luau.asi", "MZ"), ("vise_core.dll", "MZ"), ("vise-bundle.json", "{}"), ("SHA256SUMS.txt", "x")], None);
        assert_eq!(rels(&p), ["Runner:plugins/M.asi"]);
        let p = plan_for(&[("L/scripts/l.luau", ""), ("L/runtime/plugins/L.asi", "MZ"), ("L/runtime/plugins/vise-vfs.asi", "MZ"), ("L/runtime/vise_core.dll", "MZ")], None);
        assert_eq!(rels(&p), ["Runner:scripts/l.luau", "Runner:plugins/L.asi"]);
        assert!(p.variants.is_empty() && !p.skipped.iter().any(|(f, _)| f.ends_with("L.asi")));
    }

    #[test]
    fn source_code_beside_a_mod_is_left_out() {
        let p = plan_for(&[("F.dll", "MZ"), ("F.ini", ""), ("radio.cpp", ""), (".gitignore", ""), ("a_proxy.dll", "MZ")], None);
        assert_eq!(rels(&p), ["Native:F.dll", "Native:F.ini"]);
    }

    #[test]
    fn versions_compare_by_number() {
        use std::cmp::Ordering::*;
        assert_eq!(cmp_version("v0.10.1", "0.9.9"), Greater);
        assert_eq!(cmp_version("1.0", "1.0.0"), Equal);
        assert_eq!(cmp_version("0.4.0-beta", "0.5"), Less);
    }
}
