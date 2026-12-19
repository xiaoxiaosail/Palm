//! Releases and READMEs from a mod's own repository, through each host's documented API.

use std::sync::LazyLock;

use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use super::{ModInfo, github};
use crate::net::Net;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub tag: String,
    pub notes: String,
    pub at: Option<String>,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: Option<String>,
    /// Why Palm cannot install it, if so.
    pub unusable: Option<String>,
    pub recommended: bool,
    #[serde(skip)]
    score: i32,
}

static OTHER_GAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"gta[-_ ]?(?:v|5|iv|4)(?:[^a-z0-9]|$)|rdr2").unwrap());

/// Judge a release file by name: can Palm open it, and is it meant for Vodka on Windows?
fn judge(name: &str) -> (Option<String>, i32) {
    let n = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    let ext = n.rsplit('.').next().unwrap_or_default();
    if has(&["sha256", "checksum"]) || matches!(ext, "sig" | "asc" | "txt" | "md" | "json" | "png" | "jpg" | "pdb") {
        return (Some("不是模组文件".into()), -100);
    }
    if matches!(ext, "exe" | "msi" | "cmd" | "bat" | "ps1") {
        return (Some("安装程序。Palm 从不运行这类文件。".into()), -50);
    }
    if has(&["linux", "macos", "darwin", "android", "ps5", "steamdeck"]) || matches!(ext, "elf" | "so" | "pkg" | "dmg" | "deb" | "appimage" | "gz" | "xz" | "tar") {
        return (Some("不适用于 Windows".into()), -60);
    }
    if OTHER_GAME.is_match(&n) {
        return (Some("适用于其他游戏".into()), -75);
    }
    if has(&["-sdk", "_sdk", "source", "-src", "symbols", "developer"]) {
        return (Some("面向模组开发者".into()), -70);
    }
    if !matches!(ext, "zip" | "7z" | "rar" | "asi" | "dll" | "luau" | "rpf") {
        return (Some("Palm 无法打开的文件类型".into()), -80);
    }
    let mut score = 10;
    if has(&["vodka"]) {
        score += 20;
    } else if has(&["larp"]) {
        score += 8;
    } else if has(&["victory", "darner", "foxhound", "revictory", "vesper"]) {
        score -= 8;
    }
    if has(&["x64", "win64", "windows"]) {
        score += 3;
    }
    if matches!(ext, "zip" | "7z" | "rar") {
        score += 2; // archives carry the files a bare library may need
    }
    (None, score)
}

fn finish(mut assets: Vec<Asset>) -> Vec<Asset> {
    for a in &mut assets {
        (a.unusable, a.score) = judge(&a.name);
        if !a.url.starts_with("https://") {
            a.unusable = Some("不是安全的下载链接".into());
        }
    }
    assets.sort_by_key(|a| -a.score);
    if let Some(a) = assets.first_mut().filter(|a| a.unusable.is_none()) {
        a.recommended = true;
    }
    assets
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn repo_path(repo: &str) -> Result<()> {
    let ok = repo.split('/').count() >= 2
        && repo.split('/').all(|p| !p.is_empty() && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    ensure!(ok, "异常的仓库名：{repo}");
    Ok(())
}

pub async fn releases(net: &Net, m: &ModInfo, fresh: bool) -> Result<Vec<Release>> {
    repo_path(&m.repo)?;
    let url = match m.forge.as_str() {
        "github" => format!("https://api.github.com/repos/{}/releases?per_page=10", m.repo),
        "codeberg" => format!("https://codeberg.org/api/v1/repos/{}/releases?limit=10", m.repo),
        "codefloe" => format!("https://codefloe.com/api/v1/repos/{}/releases?limit=10", m.repo),
        "gitlab" => format!("https://gitlab.com/api/v4/projects/{}/releases?per_page=10", m.repo.replace('/', "%2F")),
        other => bail!("Palm 无法在 {other} 上查找下载。请打开该模组的页面。"),
    };
    let (json, _) = net.json::<Value>(&url, 1800, fresh).await?;
    let list = json.as_array().context("发布列表异常")?;
    Ok(list.iter().filter(|r| r["draft"] != true).map(|r| read_release(r, m.forge == "gitlab")).collect())
}

fn read_release(r: &Value, gitlab: bool) -> Release {
    let raw = if gitlab { &r["assets"]["links"] } else { &r["assets"] };
    let assets = raw
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| Asset {
            name: s(&a["name"]),
            url: if gitlab { s(&a["direct_asset_url"]) } else { s(&a["browser_download_url"]) },
            size: a["size"].as_u64().unwrap_or(0),
            sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase),
            unusable: None,
            recommended: false,
            score: 0,
        })
        .collect();
    Release {
        tag: s(&r["tag_name"]),
        notes: s(if gitlab { &r["description"] } else { &r["body"] }),
        at: r["published_at"].as_str().or(r["released_at"].as_str()).map(str::to_owned),
        prerelease: r["prerelease"] == true,
        assets: finish(assets),
    }
}

/// The file a plain "Install" should fetch: from the newest full release that has one,
/// otherwise from the newest test version.
pub fn best(all: &[Release]) -> Option<(&Release, &Asset)> {
    let pick = |pre: bool| all.iter().filter(|r| r.prerelease == pre).find_map(|r| r.assets.iter().find(|a| a.recommended).map(|a| (r, a)));
    pick(false).or_else(|| pick(true))
}

/// Where a repository's own files can be read from.
pub fn raw_base(m: &ModInfo) -> Option<String> {
    Some(match m.forge.as_str() {
        "github" => format!("https://raw.githubusercontent.com/{}/HEAD", m.repo),
        "codeberg" => format!("https://codeberg.org/{}/raw/HEAD", m.repo),
        "codefloe" => format!("https://codefloe.com/{}/raw/HEAD", m.repo),
        "gitlab" => format!("https://gitlab.com/{}/-/raw/HEAD", m.repo),
        _ => return None,
    })
}

/// The README text, or an empty string when there is none. Raw files do not count
/// against GitHub's API limit.
pub async fn readme(net: &Net, m: &ModInfo) -> Result<String> {
    repo_path(&m.repo)?;
    let Some(base) = raw_base(m) else { return Ok(String::new()) };
    match net.get(&format!("{base}/README.md"), 6 * 3600, 2 << 20, false).await {
        Ok(b) => Ok(String::from_utf8_lossy(&b.bytes).into_owned()),
        Err(e) if e.to_string().contains("404") => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// A GitHub repository the user pasted a link to.
pub async fn from_link(net: &Net, link: &str) -> Result<ModInfo> {
    let rest = link.trim().strip_prefix("https://github.com/").context("请粘贴以 https://github.com/ 开头的链接")?;
    let repo = rest.split(['?', '#']).next().unwrap_or_default().split('/').take(2).collect::<Vec<_>>().join("/");
    let repo = repo.trim_end_matches(".git");
    repo_path(repo)?;
    let (r, _) = net.json::<github::Repo>(&format!("https://api.github.com/repos/{repo}"), 1800, false).await?;
    Ok(github::convert(r, "link"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best(names: &[&str]) -> Option<String> {
        let a = names
            .iter()
            .map(|n| Asset { name: (*n).into(), url: "https://x".into(), size: 0, sha256: None, unusable: None, recommended: false, score: 0 })
            .collect();
        finish(a).into_iter().find(|a| a.recommended).map(|a| a.name)
    }

    // Real release file lists.
    #[test]
    fn picks_the_file_meant_for_vodka_on_windows() {
        assert_eq!(
            best(&["Kerosene-0.12.1-alpha-victory-darner.zip", "Kerosene-0.12.1-alpha-SHA256SUMS.txt", "Kerosene-0.12.1-alpha-larp.zip"]).unwrap(),
            "Kerosene-0.12.1-alpha-larp.zip"
        );
        assert_eq!(
            best(&["VISE-Developer-SDK-0.6.2-windows-x64.zip", "VISE-Linux-Runner-Bundle-0.6.2-linux-x64.tar.gz", "VISE-Runner-Bundle-0.6.2-windows-x64.zip", "SHA256SUMS.txt"]).unwrap(),
            "VISE-Runner-Bundle-0.6.2-windows-x64.zip"
        );
        assert_eq!(best(&["mktrainervi.dll", "MKTrainerV0.1.1.zip"]).unwrap(), "MKTrainerV0.1.1.zip");
        assert_eq!(best(&["LeonidaPatrolLauncher.exe"]), None);
        assert_eq!(best(&["OpenSix-ASI-Loader-GTAV-0.3.0.zip"]), None);
        assert!(best(&["gtavi-tools.zip"]).is_some());
    }

    #[test]
    fn odd_repository_names_are_refused() {
        assert!(repo_path("a/../b").is_err() && repo_path("a/b?x").is_err() && repo_path("a").is_err());
        assert!(repo_path("Some-One/mod.name_1").is_ok());
    }
}
