//! Repositories their authors tagged for GTA VI, through GitHub's documented search API.
//! Nobody reviews these, so the app labels them as unreviewed.

use anyhow::Result;
use futures_util::future::BoxFuture;
use serde::Deserialize;

use super::{Listing, ModInfo, Source, SourceInfo};
use crate::net::Net;

const QUERIES: &[&str] = &["topic:gta6-mods", "topic:vicehook", "topic:vise+gta"];

pub struct GitHub;

#[derive(Deserialize)]
struct Page {
    items: Vec<Repo>,
}

#[derive(Deserialize)]
pub struct Repo {
    full_name: String,
    name: String,
    description: Option<String>,
    html_url: String,
    stargazers_count: u32,
    pushed_at: Option<String>,
    created_at: Option<String>,
    archived: bool,
    #[serde(default)]
    topics: Vec<String>,
    owner: Owner,
    license: Option<Licence>,
}
#[derive(Deserialize)]
struct Owner {
    login: String,
}
#[derive(Deserialize)]
struct Licence {
    spdx_id: Option<String>,
}

/// GitHub has no categories, so the author's own words have to do.
pub fn category(text: &str) -> &'static str {
    let t = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&["multiplayer", "co-op", "coop"]) {
        "multiplayer"
    } else if has(&["trainer", "mod menu", "mod-menu"]) {
        "menus"
    } else if has(&["script hook", "scripthook", "mod loader", "framework", "toolkit", "sdk"]) {
        "hooks"
    } else if has(&["graphics", "reshade", "hdr", "lighting", "weather", "texture"]) {
        "graphics"
    } else {
        "fun"
    }
}

pub fn convert(r: Repo, source: &str) -> ModInfo {
    ModInfo {
        category: category(&format!("{} {}", r.name, r.description.as_deref().unwrap_or_default())).into(),
        uid: format!("github:{}", r.full_name.to_lowercase()),
        source: source.into(),
        name: r.name.replace(['-', '_'], " "),
        summary: r.description.unwrap_or_default(),
        author: r.owner.login,
        updated: r.pushed_at,
        listed: r.created_at,
        stars: r.stargazers_count,
        licence: r.license.and_then(|l| l.spdx_id).filter(|l| l != "NOASSERTION"),
        page: r.html_url.clone(),
        repo_url: r.html_url,
        forge: "github".into(),
        repo: r.full_name,
        archived: r.archived,
        ..Default::default()
    }
}

/// Topics like `vise` are shared with unrelated projects.
fn is_gta_vi(r: &Repo) -> bool {
    // VIper mods only come through VIper's own launcher, and templates are not mods.
    if r.owner.login.eq_ignore_ascii_case("viper-mods") || r.name.to_lowercase().contains("template") {
        return false;
    }
    super::facts::names_gta_vi(&format!("{} {} {}", r.full_name, r.description.as_deref().unwrap_or_default(), r.topics.join(" ")))
}

impl Source for GitHub {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: "github",
            name: "GitHub",
            home: "https://github.com/topics/gta6-mods",
            access: "使用 GitHub 的公开搜索 API 获取标记为 GTA VI 模组的仓库。未经任何人审核。",
            browsable: true,
            checked: super::CHECKED,
        }
    }
    fn list<'a>(&'a self, net: &'a Net, fresh: bool) -> BoxFuture<'a, Result<Listing>> {
        Box::pin(async move {
            let mut out = Listing { mods: vec![], fetched_at: u64::MAX, stale: None };
            for q in QUERIES {
                let url = format!("https://api.github.com/search/repositories?q={q}&per_page=100");
                let (page, body) = net.json::<Page>(&url, 6 * 3600, fresh).await?;
                out.fetched_at = out.fetched_at.min(body.fetched_at);
                out.stale = out.stale.or(body.stale);
                for r in page.items.into_iter().filter(is_gta_vi) {
                    let m = convert(r, "github");
                    if !out.mods.iter().any(|o| o.uid == m.uid) {
                        out.mods.push(m);
                    }
                }
            }
            Ok(out)
        })
    }
}
