//! Compatibility report. Every finding says how Palm knows it, and "nothing found" is
//! never turned into "works": unknowns are listed beside the checks that passed.

use std::{
    cell::OnceCell,
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    fsx, keys,
    library::{self, Record, State},
    plan::{Plan, Root, cmp_version},
    policy,
    runner::{FoundMod, Runner, Slot},
    sources::ModInfo,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Checked and fine.
    Pass,
    /// Could not be checked.
    Unknown,
    Warn,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Basis {
    /// Palm looked at the files on this PC.
    Checked,
    /// People who ran it said so.
    Testers,
    /// The mod's author wrote it.
    Author,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub level: Level,
    pub title: String,
    pub detail: String,
    /// What could happen if ignored.
    pub risk: String,
    pub advice: String,
    pub files: Vec<String>,
    pub mods: Vec<String>,
    pub basis: Basis,
    /// `vise` when installing VISE would settle it, `seen` when the user can confirm it works.
    pub fix: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    #[default]
    Green,
    Yellow,
    Red,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Report {
    pub verdict: Verdict,
    pub findings: Vec<Finding>,
}

const NOT_INSTALLABLE: &str = "Palm 无法安装这个下载";
const FOR_VIPER: &str = "为 VIper 制作";
const WRONG_SYSTEM: &str = "为错误的系统构建";
const GAME_MOVED: &str = "你的游戏版本已变化";
const REPLACES_GAME: &str = "会替换游戏文件";

impl Report {
    /// The download itself is the problem, whatever else is on this PC.
    pub fn never_installable(&self) -> bool {
        self.findings.iter().any(|f| [NOT_INSTALLABLE, FOR_VIPER, WRONG_SYSTEM].contains(&f.title.as_str()))
    }
    fn add(&mut self, level: Level, basis: Basis, title: impl Into<String>, detail: impl Into<String>) -> &mut Finding {
        self.findings.push(Finding {
            level,
            basis,
            title: title.into(),
            detail: detail.into(),
            risk: String::new(),
            advice: String::new(),
            files: vec![],
            mods: vec![],
            fix: None,
        });
        self.findings.last_mut().unwrap()
    }
    fn close(mut self) -> Self {
        self.findings.sort_by_key(|f| std::cmp::Reverse(f.level));
        self.verdict = match self.findings.first().map(|f| f.level) {
            Some(Level::Block) => Verdict::Red,
            Some(Level::Warn) => Verdict::Yellow,
            _ => Verdict::Green,
        };
        self
    }
}

impl Finding {
    fn risk(&mut self, s: impl Into<String>) -> &mut Self {
        self.risk = s.into();
        self
    }
    fn advice(&mut self, s: impl Into<String>) -> &mut Self {
        self.advice = s.into();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Integrity {
    /// Matched a SHA-256 published by the host.
    Verified,
    /// The host publishes no checksum.
    NoChecksum,
    /// Picked from this PC.
    Local,
}

/// Hotkeys per installed mod, by record id.
type Keys = HashMap<String, Vec<String>>;

pub struct Env<'a> {
    pub runner: Option<&'a Runner>,
    pub game_build: Option<&'a str>,
    pub records: &'a [Record],
    pub found: &'a [FoundMod],
    keys: OnceCell<Keys>,
}

impl<'a> Env<'a> {
    pub fn new(runner: Option<&'a Runner>, game_build: Option<&'a str>, records: &'a [Record], found: &'a [FoundMod]) -> Self {
        Self { runner, game_build, records, found, keys: OnceCell::new() }
    }
    /// Other mods that are switched on in this Vodka folder. Ones that are off cannot clash.
    fn active(&self, uid: &str) -> impl Iterator<Item = &'a Record> {
        let (records, runner, uid) = (self.records, self.runner, uid.to_string());
        records
            .iter()
            .filter(move |r| r.info.uid != uid && r.state() != State::Off && runner.is_none_or(|x| crate::runner::same_path(&x.dir, &r.runner_dir)))
    }
    /// Read once, and only when a check needs them.
    fn keys(&self) -> &Keys {
        self.keys.get_or_init(|| self.records.iter().map(|r| (r.id.clone(), read_keys(&library::option_files(r)))).collect())
    }
}

fn read_keys(files: &[PathBuf]) -> Vec<String> {
    let mut all: Vec<String> = files.iter().flat_map(|p| keys::read_file(p)).collect();
    all.sort();
    all.dedup();
    all
}

/// What testers and the author say about Vodka. Shown on cards and inside reports.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VodkaWord {
    /// works | mixed | broken | early | author | none
    pub kind: &'static str,
    pub yes: u32,
    pub total: u32,
    pub text: String,
}

pub fn vodka_word(info: &ModInfo) -> VodkaWord {
    let Some(w) = info.works.iter().find(|w| w.build == "vodka") else {
        return VodkaWord { kind: "none", yes: 0, total: 0, text: "没有 Vodka 测试结果".into() };
    };
    let (yes, n) = (w.yes, w.n);
    let of = format!("{yes}/{n}");
    // PortWatch's own rule: three answers make a verdict, and three in four must say yes.
    let (kind, text) = if n >= 3 && yes * 4 >= n * 3 {
        ("works", format!("Vodka 测试 {of} 可用"))
    } else if n >= 3 && yes * 4 <= n {
        ("broken", format!("Vodka 不可用：只有 {of} 位测试者说可用"))
    } else if n >= 3 {
        ("mixed", format!("Vodka 表现不一：{of} 位测试者说可用"))
    } else if w.dev && n == 1 {
        if yes == 1 {
            ("author", "只有作者本人在 Vodka 上确认过可用".into())
        } else {
            ("broken", "作者称它在 Vodka 上不可用".into())
        }
    } else if yes == 0 {
        ("broken", format!("尝试过的 {n} 位测试者都表示在 Vodka 上不可用"))
    } else {
        ("early", format!("Vodka 测试 {of} 可用，但样本太少，无法确定"))
    };
    VodkaWord { kind, yes, total: n, text }
}

fn vodka_finding(info: &ModInfo, r: Option<&Runner>, out: &mut Report) {
    if r.is_some_and(|r| r.custom) {
        out.add(Level::Unknown, Basis::None, "自定义文件夹，不是官方运行器", "Palm 只会把文件复制到你选择的文件夹中。它无法判断哪个程序会加载这些文件，也无法判断它们在那里能否正常工作。");
        return;
    }
    if let Some(r) = r.filter(|r| !r.is_vodka) {
        out.add(Level::Unknown, Basis::None, format!("{} 不是 Vodka", r.name), "Palm 的测试结果仅针对 Vodka。基于 Vodka 的其它运行器表现可能不同。");
        return;
    }
    let w = vodka_word(info);
    match w.kind {
        "works" => {
            out.add(Level::Pass, Basis::Testers, w.text, "来自 PortWatch 测试者的反馈。他们的 Vodka、模组和游戏版本可能与你的不同。");
        }
        "broken" | "mixed" => {
            out.add(Level::Warn, Basis::Testers, w.text, "来自 PortWatch 测试者的反馈。")
                .risk("它可能毫无效果，或者在游戏启动时崩溃。")
                .advice("安装前请先阅读模组页面上的已知问题。");
        }
        "none" => {
            out.add(Level::Unknown, Basis::None, w.text, "还没有人反馈它能否在 Vodka 上运行，所以 Palm 无法判断。");
        }
        _ => {
            out.add(Level::Unknown, if w.kind == "author" { Basis::Author } else { Basis::Testers }, w.text, "PortWatch 需要至少 3 份反馈才能给出结论。");
        }
    }
}

/// Checks possible before download, from listing details alone.
pub fn before_download(info: &ModInfo, env: &Env) -> Report {
    let mut out = Report::default();
    runner_ready(env, &mut out);
    if let Some(why) = policy::refused(info) {
        out.add(Level::Block, Basis::Checked, "Palm 不会安装这类模组", why);
    }
    unreviewed(info, &mut out);
    vodka_finding(info, env.runner, &mut out);
    rivals(info, env, &mut out);
    out.close()
}

fn runner_ready(env: &Env, out: &mut Report) {
    let Some(r) = env.runner else {
        out.add(Level::Block, Basis::Checked, "尚未设置 Vodka 文件夹", "Palm 还不知道该把模组装到哪里。")
            .advice("请在「设置」中选择你的 vodka.exe。");
        return;
    };
    if r.running {
        out.add(Level::Block, Basis::Checked, "Vodka 正在运行", "游戏运行期间无法安全地更改模组。")
            .risk("正在被占用的文件可能会处于替换到一半的状态。")
            .advice("关闭游戏后重新检查。");
    }
}

/// Native mods are programs. Palm cannot judge what one does, and says so.
fn unreviewed(info: &ModInfo, out: &mut Report) {
    if info.source != "portwatch" {
        out.add(Level::Unknown, Basis::None, "未经任何人审核", "没有任何模组网站审核过它。模组以程序形式运行，拥有与你账户相同的权限，因此只在你信任作者时才安装。");
    }
}

/// Two trainers at once is the most common clash, and needs no file overlap.
fn rivals(info: &ModInfo, env: &Env, out: &mut Report) {
    if info.category != "menus" {
        return;
    }
    let others: Vec<String> = env
        .active(&info.uid)
        .filter(|r| r.info.category == "menus")
        .map(|r| r.info.name.clone())
        .collect();
    if !others.is_empty() {
        let f = out.add(Level::Warn, Basis::Checked, "你已经有一个模组菜单", "模组菜单经常共用快捷键，并修改相同的游戏数值。");
        f.mods = others;
        f.risk("按键可能会同时打开两个菜单，而且一个菜单可能覆盖另一个的设置。")
            .advice("请先关闭另一个菜单，或者给它们设置不同的按键。");
    }
}

/// The same hotkey in two mods' settings files.
fn hotkeys(mine: &[String], info: &ModInfo, env: &Env, out: &mut Report) {
    let (mut mods, mut shared, mut pairs) = (vec![], vec![], vec![]);
    for r in env.active(&info.uid) {
        let same: Vec<&String> = env.keys().get(&r.id).into_iter().flatten().filter(|k| mine.contains(k)).collect();
        if !same.is_empty() {
            pairs.push(format!("{}: {}", r.info.name, same.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", ")));
            mods.push(r.info.name.clone());
            shared.extend(same);
        }
    }
    if mods.is_empty() {
        return;
    }
    // A shared letter often means nothing, so on its own it is only mentioned.
    let level = if shared.iter().all(|k| keys::is_plain(k)) { Level::Unknown } else { Level::Warn };
    let f = out.add(level, Basis::Checked, "与其他模组使用了相同的按键", format!("它们的设置文件中出现了相同的按键。{}。", pairs.join("；")));
    f.mods = mods;
    f.risk("按一次键可能会同时触发两个模组。").advice("请更改其中一个模组的按键：我的模组 → 打开该模组 → 模组设置。");
}

pub struct Candidate<'a> {
    pub info: &'a ModInfo,
    pub plan: &'a Plan,
    pub stage: &'a Path,
    pub targets: &'a [PathBuf],
    pub integrity: Integrity,
}

/// The full check, run on the extracted files right before every install.
pub fn full(c: &Candidate, env: &Env) -> Report {
    let mut out = Report::default();
    runner_ready(env, &mut out);
    let Some(r) = env.runner else { return out.close() };
    let plan = c.plan;

    for p in &plan.problems {
        out.add(Level::Block, Basis::Checked, NOT_INSTALLABLE, p.clone());
    }
    if !plan.variants.is_empty() && plan.variant.is_none() {
        out.add(Level::Block, Basis::Checked, "请选择版本", "这个下载包包含该模组的多个版本，适用于不同的环境。")
            .advice("请选择与你的环境匹配的版本。如果没有任何版本提到 Vodka，请查看模组页面。");
    }
    if let Some(why) = policy::refused(c.info).or_else(|| policy::refused_files(plan.files.iter().map(|f| f.rel.as_str()))) {
        out.add(Level::Block, Basis::Checked, "Palm 不会安装这类模组", why);
    }

    if let Some((title, detail)) = &plan.game_problem {
        let level = if plan.files.is_empty() { Level::Block } else { Level::Warn };
        out.add(level, Basis::Checked, title.clone(), detail.clone());
    }
    if !plan.game.is_empty() && plan.replace_game != Some(false) {
        let level = if plan.replace_game.is_none() { Level::Block } else { Level::Warn };
        let f = out.add(level, Basis::Checked, REPLACES_GAME, "这个模组会用自带的文件替换部分游戏原始文件。");
        f.files = plan.game.clone();
        f.risk("如果它是为其他游戏版本制作的，游戏可能无法启动。游戏更新也可能使其失效。")
            .advice("Palm 会先复制原始文件，并在你卸载模组时恢复它们。");
    }

    match c.integrity {
        Integrity::Verified => {
            out.add(Level::Pass, Basis::Checked, "下载文件完整", "它与发布时公布的 SHA-256 一致。这只能证明文件完整，并不能证明它安全。");
        }
        Integrity::NoChecksum => {
            out.add(Level::Unknown, Basis::None, "没有可对比的校验和", "该来源没有为这个文件公布 SHA-256，所以 Palm 无法确认它下载后未被改动。");
        }
        Integrity::Local => {
            out.add(Level::Unknown, Basis::None, "来自你电脑的文件", "Palm 无法判断这个文件的来源，也无法判断它是否被改动过。");
        }
    }

    let viper: Vec<String> = plan
        .files
        .iter()
        .filter(|f| f.slot.is_some() && f.rel.rsplit('/').next().is_some_and(|n| n.to_lowercase().starts_with("viper_")))
        .map(|f| f.rel.clone())
        .collect();
    if !viper.is_empty() {
        let f = out.add(Level::Block, Basis::Checked, FOR_VIPER, "VIper 是另一种模组加载器，Vodka 无法直接运行这些文件。");
        f.files = viper;
        f.risk("模组可能毫无效果，或者导致游戏崩溃。").advice("请寻找这个模组的 Vodka、ViceHook 或 VISE 版本。");
    }
    unreviewed(c.info, &mut out);
    files_overlap(c, r, env, &mut out);
    libraries(plan, &mut out);
    frameworks(c, r, &mut out);
    builds(plan, env, &mut out);
    declared(plan, env, &mut out);
    vodka_finding(c.info, Some(r), &mut out);
    rivals(c.info, env, &mut out);
    // An update keeps the settings already there, so those are the ones that count.
    let settings: Vec<PathBuf> = plan
        .files
        .iter()
        .zip(c.targets)
        .filter(|(_, to)| library::is_settings(to))
        .map(|(f, to)| if to.is_file() && (f.keep_existing || env.records.iter().any(|r| r.info.uid == c.info.uid && r.owns(to))) { to.clone() } else { c.stage.join(&f.src) })
        .collect();
    hotkeys(&read_keys(&settings), c.info, env, &mut out);

    if plan.files.iter().any(|f| f.slot == Some(Slot::Native))
        && let Some(why) = &r.native_disabled
    {
        out.add(Level::Warn, Basis::Checked, "原生模组已关闭", why.clone())
            .risk("模组会被安装，但永远不会加载。")
            .advice("请在 Vodka 中开启原生（Native）模组。");
    }
    for w in &r.warnings {
        out.add(Level::Warn, Basis::Checked, "Vodka 配置需要注意", w.clone());
    }
    let helpers = plan.programs.clone();
    if !helpers.is_empty() && !plan.files.is_empty() {
        let f = out.add(Level::Warn, Basis::Checked, format!("需要 {}，但 Palm 不会安装", helpers.join("、")), "Palm 只安装游戏端的文件。这个模组还带有一个必须运行才能生效的自己的程序。");
        f.files = helpers;
        f.fix = Some("program".into());
        f.risk("没有那个程序，模组将毫无效果。")
            .advice("如果你信任它，请按照模组页面或 README 的说明安装该程序。");
    }
    if !plan.skipped.is_empty() && !plan.files.is_empty() {
        let programs = plan.skipped.iter().any(|(f, _)| f.to_ascii_lowercase().ends_with(".exe"));
        let level = if programs { Level::Unknown } else { Level::Pass };
        let f = out.add(level, Basis::Checked, "部分文件已被跳过", "Palm 不会安装模组附带的程序、脚本或替代系统库。");
        f.files = plan.skipped.iter().map(|(p, _)| p.clone()).collect();
        if programs {
            f.risk("如果模组依赖某个辅助程序，它的一部分功能可能无法使用。")
                .advice("请查看模组页面，确认该程序是否只是安装器。");
        }
    }
    let stale = old_programs(plan, c.stage, r);
    if !stale.is_empty() {
        let f = out.add(Level::Warn, Basis::Checked, "旧版辅助程序仍然保留", "Palm 不会安装程序，因此旧版本的副本仍留在原处，与这个版本并不一致。");
        f.files = stale;
        f.risk("模组可能会调用旧程序，从而失败或表现异常。")
            .advice("如果你信任它，请在安装后自行从下载包中复制该程序。");
    }
    out.close()
}

/// Programs Palm leaves out that already sit, different, where this mod's files go.
fn old_programs(plan: &Plan, stage: &Path, r: &Runner) -> Vec<String> {
    let mut out = vec![];
    for (f, _) in plan.skipped.iter().filter(|(f, _)| f.to_ascii_lowercase().ends_with(".exe")) {
        let parts: Vec<&str> = f.split('/').collect();
        // The longest tail of its archive path, two parts at least, that exists under the runner.
        let found = (0..parts.len().saturating_sub(1))
            .flat_map(|i| [&r.dir, &r.native_dir].map(|root| root.join(parts[i..].join("/"))))
            .find(|p| p.is_file());
        if let Some(p) = found
            && !matches!((fsx::sha256_file(&p), fsx::sha256_file(&stage.join(f))), (Ok(a), Ok(b)) if a == b)
        {
            out.push(p.display().to_string());
        }
    }
    out
}

fn files_overlap(c: &Candidate, r: &Runner, env: &Env, out: &mut Report) {
    let others: Vec<&Record> =
        env.records.iter().filter(|o| !(o.info.uid == c.info.uid && o.runner_dir == r.dir)).collect();
    let mine = env.records.iter().find(|o| o.info.uid == c.info.uid && o.runner_dir == r.dir);
    let before = out.findings.len();
    let (mut owned, mut owners, mut differ, mut vital) = (vec![], vec![], vec![], vec![]);
    for (f, path) in c.plan.files.iter().zip(c.targets) {
        if let Some(o) = others.iter().find(|o| o.owns(path)) {
            owned.push(f.rel.clone());
            if !owners.contains(&o.info.name) {
                owners.push(o.info.name.clone());
            }
            continue;
        }
        if !path.exists() || f.keep_existing || mine.is_some_and(|m| m.owns(path)) {
            continue;
        }
        if f.root == Root::Game {
            continue; // has its own finding
        }
        let same = matches!((fsx::sha256_file(path), fsx::sha256_file(&c.stage.join(&f.src))), (Ok(a), Ok(b)) if a == b);
        let loader = c.plan.framework.is_some();
        if !loader && path.parent() == Some(r.dir.as_path()) {
            vital.push(f.rel.clone());
        } else if !same {
            differ.push(f.rel.clone());
        }
    }
    if !owned.is_empty() {
        let f = out.add(Level::Block, Basis::Checked, "另一个模组使用了相同的文件", format!("{} 已经安装了这些文件。", owners.join("、")));
        f.files = owned;
        f.mods = owners;
        f.risk("替换它们会破坏那个模组，而且之后移除任何一个都会破坏另一个。")
            .advice("请先卸载另一个模组，或保留你现有的这个。");
    }
    if !vital.is_empty() {
        let f = out.add(Level::Block, Basis::Checked, "会替换 Vodka 的部分文件", "这些文件属于运行器本身。");
        f.files = vital;
        f.risk("Vodka 可能会无法启动。").advice("请寻找为 Vodka 制作的该模组版本。");
    }
    if !differ.is_empty() {
        let f = out.add(Level::Warn, Basis::Checked, "会替换已存在的文件", "这些文件不是 Palm 安装的，所以 Palm 不知道它们从何而来。");
        f.files = differ;
        f.risk("使用这些文件的东西可能会发生变化或停止工作。")
            .advice("Palm 会先备份它们，并在你卸载时恢复。");
    }

    // The same library under two loaders, or in two folders, is loaded twice or hidden.
    let (mut twice, mut hidden) = (vec![], vec![]);
    for (f, path) in c.plan.files.iter().zip(c.targets) {
        let Some(slot) = f.slot else { continue };
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        for e in env.found.iter().filter(|e| e.enabled && e.name.to_lowercase() == name && e.path != *path) {
            if mine.is_some_and(|m| m.owns(&e.path)) {
                continue;
            }
            let shown = e.path.display().to_string();
            if slot == Slot::Native && e.slot == Slot::Native { hidden.push(shown) } else { twice.push(shown) }
        }
    }
    if !twice.is_empty() {
        let f = out.add(Level::Warn, Basis::Checked, "同一个模组会被加载两次", "另一个加载器的文件夹中已经启用了同名文件。");
        f.files = twice;
        f.risk("两份副本同时运行通常会让游戏崩溃，或让每个操作都执行两次。")
            .advice("请先在「我的模组」页面关闭另一份副本。");
    }
    if !hidden.is_empty() {
        let f = out.add(Level::Warn, Basis::Checked, "另一份副本使用了相同的名称", "Vodka 只加载第一个同名文件，其余都会跳过。");
        f.files = hidden;
        f.risk("你可能一直在运行另一个版本。").advice("请移除或关闭你不想要的那份副本。");
    }
    if !c.plan.files.is_empty() && out.findings.len() == before {
        out.add(Level::Pass, Basis::Checked, "没有文件冲突", format!("它的 {} 个文件与模组文件夹中的现有内容没有冲突。", c.plan.files.len()));
    }
}

fn libraries(plan: &Plan, out: &mut Report) {
    if !plan.not_x64.is_empty() {
        let f = out.add(Level::Block, Basis::Checked, WRONG_SYSTEM, "这些库文件不是 64 位 Windows 文件，Vodka 无法加载它们。");
        f.files = plan.not_x64.clone();
        f.advice("请寻找 Windows x64 版本的下载。");
    }
    if !plan.unreadable.is_empty() {
        let f = out.add(Level::Warn, Basis::Checked, "损坏或异常的库文件", "Palm 无法将这些文件作为 Windows 库读取。");
        f.files = plan.unreadable.clone();
        f.risk("它们很可能会加载失败。").advice("请重新下载模组，或联系作者。");
    }
}

fn frameworks(c: &Candidate, r: &Runner, out: &mut Report) {
    let n = &c.plan.needs;
    let own = c.plan.framework.as_deref();
    if own == Some("vise") {
        vise_itself(r, out);
    }
    if n.vise && own != Some("vise") {
        match &r.vise {
            None => {
                let f = out.add(Level::Block, Basis::Checked, "需要 VISE", "这个模组由 VISE 加载，但你的 Vodka 文件夹中没有 VISE。");
                f.fix = Some("vise".into());
                f.risk("没有它，模组将毫无效果。").advice("请先安装 VISE。");
            }
            Some(v) => {
                if !v.enabled {
                    out.add(Level::Warn, Basis::Checked, "VISE 已关闭", "VISE 已安装，但它的加载器被关闭了。")
                        .risk("模组将无法加载。")
                        .advice("请在「我的模组」页面开启 VISE。");
                }
                for (need, has, part) in [(n.luau, v.has_luau, "vise-luau.asi"), (n.vfs, v.has_vfs, "vise-vfs.asi")] {
                    if need && !has {
                        let f = out.add(Level::Block, Basis::Checked, format!("需要 VISE 的 {part}"), "VISE 的这一部分缺失或已关闭。");
                        f.files = vec![part.into()];
                        f.fix = Some("vise".into());
                        f.risk("模组的文件将被忽略。").advice("请开启它，或重新安装 VISE。");
                    }
                }
                vise_version(n.vise_min.as_ref(), n.vise_min_firm, v.version.as_deref(), out);
            }
        }
    }
    let brings: Vec<String> = c
        .plan
        .files
        .iter()
        .filter(|f| own != Some("vise") && f.rel.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case("vicehook.dll")))
        .map(|f| f.rel.clone())
        .collect();
    if let Some(same) = c.plan.shared_hook {
        if same {
            out.add(Level::Pass, Basis::Checked, "与你已有的 ViceHook 相同", "它自带的是同一个副本，因此你现有的副本可继续供两者共用。");
        } else {
            let f = out.add(Level::Warn, Basis::Checked, "自带不同版本的 ViceHook", "Palm 会保留你已有的副本，因为其他模组也在使用它。");
            f.files = vec!["ViceHook.dll".into()];
            f.risk("如果模组需要更新的 ViceHook，它可能无法启动。")
                .advice("如果无法启动，请更新带来 ViceHook 的那个模组，或先卸载该模组。");
        }
    } else if n.vicehook {
        if !brings.is_empty() {
            out.add(Level::Pass, Basis::Checked, "自带 ViceHook", "ViceHook.dll 包含在此下载中。");
        } else if r.vicehook_native {
            out.add(Level::Pass, Basis::Checked, "已找到 ViceHook", "ViceHook.dll 在你的 mods 文件夹中。");
        } else if r.vise.as_ref().is_some_and(|v| v.has_vicehook) {
            out.add(Level::Pass, Basis::Checked, "通过 VISE 找到了 ViceHook", "VISE 自带 ViceHook。为更新版 ViceHook 编写的模组可能仍需要原版。");
        } else if own != Some("vicehook") {
            let f = out.add(Level::Block, Basis::Checked, "需要 ViceHook", "它的库文件链接到 ViceHook.dll，但该文件尚未安装。");
            f.fix = Some("vise".into());
            f.risk("Windows 将拒绝加载该模组。").advice("请安装包含 ViceHook 的 VISE，或单独安装 ViceHook。");
        }
    }
    if !brings.is_empty() && r.vise.as_ref().is_some_and(|v| v.enabled && v.has_vicehook) {
        let f = out.add(Level::Warn, Basis::Checked, "VISE 已经提供 ViceHook", "这个下载自带一份副本，会导致两个脚本挂钩同时生效。");
        f.files = brings;
        f.risk("模组可能挂接到错误的挂钩上，游戏也可能崩溃。")
            .advice("如果游戏出现异常，请在「我的模组」页面关闭 VISE，或卸载此模组。");
    }
    if n.scripthook {
        if r.vise.is_some() {
            out.add(Level::Unknown, Basis::None, "使用 ScriptHook VI", "VISE 包含一个 ScriptHook VI 兼容层。Palm 无法判断它是否支持此模组。");
        } else {
            let f = out.add(Level::Block, Basis::Checked, "需要 ScriptHook VI", "ScriptHook VI 和 VISE 的兼容版本都没有安装。");
            f.fix = Some("vise".into());
            f.advice("请先安装 VISE。");
        }
    }
}

fn vise_version(min: Option<&(String, String)>, firm: bool, have: Option<&str>, out: &mut Report) {
    let Some((min, from)) = min else {
        out.add(Level::Unknown, Basis::None, "未注明 VISE 版本", "模组没有说明需要哪个 VISE 版本。");
        return;
    };
    match have {
        Some(h) if cmp_version(h, min).is_ge() => {
            out.add(Level::Pass, Basis::Author, format!("VISE {h} 版本足够新"), format!("根据 {from}，它需要 {min} 或更新版本。"));
        }
        Some(h) => {
            let f = out.add(if firm { Level::Block } else { Level::Warn }, Basis::Author, format!("需要 VISE {min}"), format!("你当前是 {h}。该要求来自 {from}。"));
            f.fix = Some("vise".into());
            f.risk("模组可能无法加载，或者会崩溃。").advice("请先更新 VISE。");
        }
        None => {
            let f = out.add(Level::Warn, Basis::None, format!("需要 VISE {min}"), "你的 VISE 没有版本文件，所以它很可能低于 0.3.1。");
            f.fix = Some("vise".into());
            f.risk("模组可能无法加载，或者会崩溃。").advice("请先更新 VISE。");
        }
    }
}

/// Follows VISE's launcher integration guide, sections 2 to 4.
fn vise_itself(r: &Runner, out: &mut Report) {
    let proxy = r.dir.join("xinput1_4.dll");
    if proxy.exists() && !crate::runner::is_vise_proxy(&proxy) {
        let f = out.add(Level::Block, Basis::Checked, "VISE 的位置被另一个加载器占用", "你的 Vodka 文件夹中的 xinput1_4.dll 属于其他东西。");
        f.files = vec!["xinput1_4.dll".into()];
        f.risk("替换它会导致那个加载器以及它运行的所有模组被关闭。").advice("请先移除那个加载器。");
    }
    let others = [".vise-manage-manifest.json", ".vise-stage-manifest.json"];
    if let Some(m) = others.iter().find(|m| r.dir.join(m).exists()) {
        let f = out.add(Level::Block, Basis::Checked, "VISE 由其自带的工具管理", "这个 VISE 是用 vise-manage 安装的，它会校验文件哈希。");
        f.files = vec![(*m).into()];
        f.risk("如果 Palm 替换了它的文件，Vodka 将不再识别 VISE。").advice("请用安装它的工具来更新 VISE。");
    } else if r.vise.is_some() {
        out.add(Level::Pass, Basis::Checked, "将更新你现有的 VISE", "你的 vise.ini、插件设置、脚本和其他模组都会保持原样。");
    }
}

fn builds(plan: &Plan, env: &Env, out: &mut Report) {
    match (&plan.needs.builds, env.game_build) {
        (Some((want, from)), Some(have)) if want.iter().any(|w| w == have) => {
            out.add(Level::Pass, Basis::Author, format!("适用于你的游戏版本（{have}）"), format!("依据：{from}。"));
        }
        (Some((want, from)), Some(have)) => {
            let firm = from.contains("mod.json") || from.contains("bundle");
            out.add(if firm { Level::Block } else { Level::Warn }, Basis::Author, "适用于不同的游戏版本", format!("你当前是 {have}。{from} 写明的是 {}。", want.join("、")))
                .risk("挂钩游戏代码的模组在其他版本上通常会崩溃。")
                .advice("请寻找注明支持你当前版本的发布。");
        }
        (Some((want, _)), None) => {
            out.add(Level::Unknown, Basis::None, "你的游戏版本未知", format!("模组注明的是 {}。请在「设置」中设置游戏文件夹，Palm 才能对比。", want.join("、")));
        }
        (None, _) => {
            out.add(Level::Unknown, Basis::None, "未注明游戏版本", "模组没有说明它是为哪个游戏版本制作的。");
        }
    }
}

/// A game update can break a mod that worked before.
fn game_moved(rec: &Record, env: &Env, out: &mut Report) {
    let Some(have) = env.game_build else { return };
    let named = rec.builds.as_ref();
    if named.is_some_and(|(want, _)| want.iter().any(|w| w == have)) {
        return;
    }
    let Some(seen) = rec.seen_build.as_deref().filter(|s| *s != have) else { return };
    let detail = match named {
        Some((want, from)) => format!("它上次出现时游戏版本是 {seen}，现在你的版本是 {have}。{from} 注明的是 {}。", want.join("、")),
        None => format!("它上次出现时游戏版本是 {seen}，现在你的版本是 {have}。模组没有说明支持哪些版本。"),
    };
    out.add(Level::Warn, Basis::Checked, GAME_MOVED, detail)
        .risk("挂钩游戏代码的模组在游戏更新后经常会崩溃。")
        .advice("请检查是否有更新。如果它对你仍然可用，请点击「它仍然可用」。")
        .fix = Some("seen".into());
}

/// Is an installed mod still in order? Looks at the disk only, never the network.
pub fn health(rec: &Record, env: &Env) -> Report {
    let mut out = Report::default();
    let missing: Vec<String> =
        rec.files.iter().filter(|f| f.locate().is_none()).map(|f| f.path.display().to_string()).collect();
    if !missing.is_empty() {
        let f = out.add(Level::Warn, Basis::Checked, "文件缺失", "Palm 之外的东西删除或重命名了这些文件。");
        f.files = missing;
        f.risk("模组可能无法工作。").advice("请重新安装，或卸载它以清除记录。");
    }
    let Some(r) = env.runner.filter(|r| crate::runner::same_path(&r.dir, &rec.runner_dir)) else {
        out.add(Level::Unknown, Basis::None, "位于另一个 Vodka 文件夹", format!("安装在 {}，这不是「设置」中选择的文件夹。", rec.runner_dir.display()));
        return out.close();
    };
    let vise = r.vise.as_ref();
    let has = |n: &str| match n {
        "vise" => vise.is_some_and(|v| v.enabled),
        "vicehook" => r.vicehook_native || vise.is_some_and(|v| v.has_vicehook),
        _ => vise.is_some(),
    };
    for (id, name) in [("vise", "VISE"), ("vicehook", "ViceHook"), ("scripthook-vi", "ScriptHook VI")] {
        if rec.needs.iter().any(|n| n == id) && !has(id) {
            let f = out.add(Level::Block, Basis::Checked, format!("{name} 缺失或已关闭"), "没有它，该模组无法加载。");
            if vise.is_none() {
                f.fix = Some("vise".into());
            }
            f.advice("请安装它，或在「我的模组」页面将其开启。");
        }
    }
    let wanted: Vec<String> = rec.needs.iter().filter_map(|n| n.strip_prefix("mod:")).filter(|m| !mod_present(m, env)).map(str::to_owned).collect();
    if !wanted.is_empty() {
        let f = out.add(Level::Block, Basis::Author, format!("需要 {}", wanted.join("、")), "模组声明需要这些，但当前运行器中没有。");
        f.mods = wanted;
        f.fix = Some("mods".into());
        f.risk("没有它们，模组将无法加载。").advice("请在当前运行器中安装它们。");
    }
    let programs: Vec<String> = rec.needs.iter().filter_map(|n| n.strip_prefix("program:")).map(str::to_owned).collect();
    if !programs.is_empty() {
        let f = out.add(Level::Unknown, Basis::Checked, format!("还需要 {} 在运行", programs.join("、")), "Palm 只安装了游戏端文件。模组自带的程序需要你自己安装设置。");
        f.files = programs;
        f.fix = Some("program".into());
        f.advice("如果你信任它，请按照模组的 README 安装设置该程序。");
    }
    if rec.files.iter().any(|f| f.slot == Some(Slot::Native))
        && let Some(why) = &r.native_disabled
    {
        out.add(Level::Warn, Basis::Checked, "原生模组已关闭", why.clone()).advice("请在 Vodka 中开启原生（Native）模组。");
    }
    let clash: Vec<String> = env
        .found
        .iter()
        .filter(|f| f.enabled && !rec.owns(&f.path))
        .filter(|f| rec.files.iter().any(|m| m.slot.is_some() && m.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case(&f.name))))
        .map(|f| f.path.display().to_string())
        .collect();
    if !clash.is_empty() {
        let f = out.add(Level::Warn, Basis::Checked, "另一份副本使用了相同的名称", "只有一个会被加载，或者两个都加载并发生冲突。");
        f.files = clash;
        f.advice("请在「我的模组」页面关闭你不想要的那份副本。");
    }
    if rec.state() != State::Off {
        rivals(&rec.info, env, &mut out);
        hotkeys(env.keys().get(&rec.id).map_or(&[], Vec::as_slice), &rec.info, env, &mut out);
    }
    game_moved(rec, env, &mut out);
    vodka_finding(&rec.info, Some(r), &mut out);
    out.close()
}

/// Is a mod another one needs here, by its manifest id, its GTA6-Mods.io name, or its `6mods-<id>` library?
fn mod_present(id: &str, env: &Env) -> bool {
    let Some(r) = env.runner else { return false };
    let here = |rec: &&crate::library::Record| crate::runner::same_path(&rec.runner_dir, &r.dir);
    env.records.iter().filter(here).any(|rec| rec.manifest_id.as_deref() == Some(id) || rec.info.uid == format!("gta6mods:{id}"))
        || r.native_dirs.iter().any(|d| ["dll", "asi"].iter().any(|x| d.join(format!("6mods-{id}.{x}")).is_file()))
}

/// Links between mods from `mod.json`, in both directions where records allow.
fn declared(plan: &Plan, env: &Env, out: &mut Report) {
    let have = |id: &String| env.records.iter().find(|r| r.manifest_id.as_ref() == Some(id));
    let missing: Vec<String> = plan.needs.other_mods.iter().filter(|id| !mod_present(id, env)).cloned().collect();
    if !missing.is_empty() {
        let f = out.add(Level::Block, Basis::Author, format!("需要 {}", missing.join("、")), "模组声明需要这些，但 Palm 在当前运行器中没有找到它们。");
        f.mods = missing;
        f.fix = Some("mods".into());
        f.risk("没有它们，模组将无法加载。").advice("请先安装它们，再安装这个模组。");
    }
    let clash: Vec<String> = plan.needs.conflicts.iter().filter_map(|id| have(id).map(|r| r.info.name.clone())).collect();
    if !clash.is_empty() {
        let f = out.add(Level::Block, Basis::Author, "已知与已安装的模组冲突", "作者将其列为不兼容。");
        f.mods = clash;
        f.advice("请先卸载另一个模组。");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        library,
        plan::{self, Place},
        runner::{self, tests::fixture},
        sources::Works,
    };
    use std::fs;

    fn check(setup: impl Fn(&Path), files: &[(&str, &str)], build: Option<&str>, info: ModInfo) -> Report {
        let (t, exe) = fixture();
        setup(exe.parent().unwrap());
        let stage = t.path().join("s");
        for (f, b) in files {
            fs::create_dir_all(stage.join(f).parent().unwrap()).unwrap();
            fs::write(stage.join(f), b).unwrap();
        }
        let r = runner::inspect(&exe, None, None).unwrap();
        let plan = plan::build(&stage, &r, None, Place::Auto).unwrap();
        let targets = library::targets(&r, &plan, None).unwrap();
        let found = runner::scan(&r);
        full(
            &Candidate { info: &info, plan: &plan, stage: &stage, targets: &targets, integrity: Integrity::Verified },
            &Env::new(Some(&r), build, &[], &found),
        )
    }
    fn has(r: &Report, level: Level, title: &str) -> bool {
        r.findings.iter().any(|f| f.level == level && f.title.contains(title))
    }
    fn works(yes: u32, n: u32, dev: bool) -> ModInfo {
        ModInfo { works: vec![Works { build: "vodka".into(), name: "vodka".into(), yes, n, dev }], ..Default::default() }
    }

    #[test]
    fn an_older_helper_program_left_behind_is_named() {
        let old = |d: &Path| {
            fs::create_dir_all(d.join("plugins/ES/converter")).unwrap();
            fs::write(d.join("plugins/ES/converter/esconvert.exe"), "MZ 1.1.2").unwrap();
        };
        let files = [("plugins/ES.asi", "MZ"), ("plugins/ES/converter/esconvert.exe", "MZ 1.2.1")];
        assert!(has(&check(old, &files, None, ModInfo::default()), Level::Warn, "旧版辅助程序"));
        assert!(!has(&check(|_| {}, &files, None, ModInfo::default()), Level::Warn, "旧版辅助程序"));
    }

    #[test]
    fn a_6mods_requirement_and_a_helper_program_are_named() {
        let gps = [("6mods.json", r#"{"format":1,"requires":["sixcore"],"gameBuilds":["1.0.2.1"]}"#), ("game/6mods-gps.dll", "MZ")];
        assert!(has(&check(|_| {}, &gps, Some("1.0.2.1"), ModInfo::default()), Level::Block, "需要 sixcore"));
        let sixcore = |d: &Path| {
            fs::create_dir_all(d.join("mods")).unwrap();
            fs::write(d.join("mods/6mods-sixcore.dll"), "MZ").unwrap();
        };
        assert!(!has(&check(sixcore, &gps, Some("1.0.2.1"), ModInfo::default()), Level::Block, "需要 sixcore"));
        let rpc = [("scripts/discord_rpc.luau", ""), ("gta6_rpc.exe", "MZ"), ("install.cmd", "")];
        let r = check(|_| {}, &rpc, None, ModInfo::default());
        assert!(has(&r, Level::Warn, "需要 gta6_rpc.exe"), "{:#?}", r.findings.iter().map(|f| (&f.title, &f.files)).collect::<Vec<_>>());
        let setup = [("scripts/a.luau", ""), ("setup.exe", "MZ")];
        assert!(!has(&check(|_| {}, &setup, None, ModInfo::default()), Level::Warn, "Palm 不会安装"));
    }

    #[test]
    fn green_still_lists_what_is_unknown() {
        let r = check(|_| {}, &[("scripts/a.luau", "")], Some("1.0.2.1"), ModInfo::default());
        assert_eq!(r.verdict, Verdict::Green, "{:#?}", r.findings);
        for t in ["没有 Vodka 测试结果", "未注明游戏版本", "未注明 VISE 版本"] {
            assert!(has(&r, Level::Unknown, t), "{t}");
        }
    }

    #[test]
    fn missing_or_old_vise_is_caught() {
        let gone = |d: &Path| fs::remove_file(d.join("vise_core.dll")).unwrap();
        let r = check(gone, &[("scripts/a.luau", "")], None, ModInfo::default());
        assert!(r.verdict == Verdict::Red && has(&r, Level::Block, "需要 VISE"));
        let r = check(|_| {}, &[("scripts/a.luau", ""), ("README.md", "Requires VISE 0.7.0+")], None, ModInfo::default());
        assert!(r.verdict == Verdict::Yellow && has(&r, Level::Warn, "需要 VISE 0.7.0"));
        let manifest = r#"{"spec":1,"id":"a.b","framework":{"id":"vise","version":">=0.7"},"builds":["xbox-1.0.2.1"]}"#;
        let r = check(|_| {}, &[("scripts/a.luau", ""), ("mod.json", manifest)], Some("1.0.3.0"), ModInfo::default());
        assert!(has(&r, Level::Block, "需要 VISE 0.7") && has(&r, Level::Block, "不同的游戏版本"));
    }

    #[test]
    fn overwriting_unknown_files_is_yellow_and_identical_ones_are_fine() {
        let put = |d: &Path| fs::write(d.join("mods/a.ini"), "mine").unwrap();
        let r = check(put, &[("mods/a.asi", "MZ"), ("mods/a.ini", "theirs")], None, ModInfo::default());
        assert!(has(&r, Level::Warn, "会替换已存在的文件"));
        let r = check(put, &[("mods/a.asi", "MZ"), ("mods/a.ini", "mine")], None, ModInfo::default());
        assert!(!has(&r, Level::Warn, "会替换已存在的文件"));
    }

    #[test]
    fn same_library_in_two_loaders_is_flagged() {
        let r = check(|d| fs::write(d.join("plugins/a.asi"), "MZ").unwrap(), &[("mods/a.asi", "MZ")], None, ModInfo::default());
        assert!(has(&r, Level::Warn, "加载两次"));
    }

    #[test]
    fn another_loaders_proxy_blocks_vise() {
        let sum = |s: &str| {
            use sha2::Digest;
            hex::encode(sha2::Sha256::digest(s.as_bytes()))
        };
        let bundle = r#"{"schema":"vise.bundle_manifest.v1","platform":"windows-x64","target_build":"1.0.2.1","preserved_user_files":["vise.ini"]}"#;
        let sums = format!("{}  vise-bundle.json\n{}  vise_core.dll\n{}  xinput1_4.dll\n", sum(bundle), sum("MZc"), sum("MZp"));
        let files = [("V/vise-bundle.json", bundle), ("V/vise_core.dll", "MZc"), ("V/xinput1_4.dll", "MZp"), ("V/SHA256SUMS.txt", sums.as_str())];
        assert_ne!(check(|_| {}, &files, Some("1.0.2.1"), ModInfo::default()).verdict, Verdict::Red);
        let r = check(|d| fs::write(d.join("xinput1_4.dll"), "MZ other").unwrap(), &files, None, ModInfo::default());
        assert!(has(&r, Level::Block, "另一个加载器"));
    }

    /// Two installed mods, each one library with a settings file, in a real folder.
    fn two(dir: &Path, r: &Runner, a: &str, b: &str) -> Vec<Record> {
        [("one", a), ("two", b)]
            .map(|(n, ini)| {
                let path = dir.join(format!("mods/{n}.asi"));
                fs::write(&path, n).unwrap();
                fs::write(path.with_extension("ini"), ini).unwrap();
                serde_json::from_value(serde_json::json!({
                    "id": n, "change": n, "info": ModInfo { uid: n.into(), name: n.into(), category: "menus".into(), ..Default::default() },
                    "version": null, "asset": "", "runnerDir": r.dir, "installedAt": "", "updatedAt": "",
                    "files": [{ "path": path, "sha256": "", "slot": "native", "backup": null }],
                    "dirs": [], "framework": null, "manifestId": null, "needs": [], "adopted": false, "report": null
                }))
                .unwrap()
            })
            .into()
    }

    #[test]
    fn a_mod_that_is_off_clashes_with_nothing() {
        let (_t, exe) = fixture();
        let dir = exe.parent().unwrap();
        let r = runner::inspect(&exe, None, None).unwrap();
        let recs = two(dir, &r, "MenuKey=F5", "toggle_key = 0x74");
        let look = || health(&recs[0], &Env::new(Some(&r), None, &recs, &[]));
        let on = look();
        assert!(has(&on, Level::Warn, "模组菜单") && has(&on, Level::Warn, "相同的按键"), "{:#?}", on.findings);
        assert!(on.findings.iter().any(|f| f.detail.contains("two: F5")));
        fs::rename(dir.join("mods/two.asi"), dir.join("mods/two.asi.disabled")).unwrap();
        assert_eq!(look().verdict, Verdict::Green, "{:#?}", look().findings);
    }

    #[test]
    fn a_shared_letter_is_mentioned_but_does_not_stop_anyone() {
        let (_t, exe) = fixture();
        let r = runner::inspect(&exe, None, None).unwrap();
        let recs = two(exe.parent().unwrap(), &r, "UseKey=E", "UseKey=E");
        let h = health(&recs[0], &Env::new(Some(&r), None, &recs, &[]));
        assert!(has(&h, Level::Unknown, "相同的按键"), "{:#?}", h.findings);
    }

    #[test]
    fn a_game_update_is_noticed_until_the_user_confirms() {
        let (_t, exe) = fixture();
        let r = runner::inspect(&exe, None, None).unwrap();
        let mut rec = two(exe.parent().unwrap(), &r, "", "").remove(0);
        let moved = |rec: &Record, build| has(&health(rec, &Env::new(Some(&r), build, &[], &[])), Level::Warn, GAME_MOVED);
        assert!(!moved(&rec, Some("1.0.3.0")), "older records name no version");
        rec.seen_build = Some("1.0.2.1".into());
        assert!(!moved(&rec, Some("1.0.2.1")) && !moved(&rec, None));
        assert!(moved(&rec, Some("1.0.3.0")));
        rec.builds = Some((vec!["1.0.3.0".into()], "mod.json".into()));
        assert!(!moved(&rec, Some("1.0.3.0")), "its author names the new version");
        rec.builds = Some((vec!["1.0.2.1".into()], "mod.json".into()));
        assert!(moved(&rec, Some("1.0.3.0")));
        rec.seen_build = Some("1.0.3.0".into());
        assert!(!moved(&rec, Some("1.0.3.0")), "confirmed");
    }

    #[test]
    fn tester_words_never_overclaim() {
        for (y, n, dev, kind) in [(3, 3, true, "works"), (3, 4, false, "works"), (2, 4, false, "mixed"), (1, 4, false, "broken"), (1, 1, true, "author"), (2, 2, false, "early"), (0, 1, false, "broken")] {
            assert_eq!(vodka_word(&works(y, n, dev)).kind, kind, "{y}/{n}");
        }
        assert_eq!(vodka_word(&ModInfo::default()).kind, "none");
    }
}
