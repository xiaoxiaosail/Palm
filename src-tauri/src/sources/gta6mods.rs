//! GTA6-Mods.io. Its terms allow automated reading as far as robots.txt does, and that
//! allows every page but closes `/api/`. So Palm reads the mod sitemap and the structured
//! data in each public mod page, and reads a page again only when the sitemap says it
//! changed. File downloads go through `/api/`: those are left to the user's browser.

use anyhow::{Result, ensure};
use futures_util::{StreamExt, future::BoxFuture};
use regex::Regex;
use serde_json::Value;

use super::{Listing, ModInfo, Source, SourceInfo, forge::Release, github::category};
use crate::net::{Net, unix};

pub const ID: &str = "gta6mods";
const SITEMAP: &str = "https://gta6-mods.io/hub-sitemap.xml";
const PAGES: &str = "https://gta6-mods.io/mods/";
/// shortcut: only the first pages of the sitemap are read, raise it when the site outgrows this.
const MOST: usize = 200;

pub struct Gta6Mods;

/// Mod page addresses with the time of their last change.
fn pages(sitemap: &str) -> Vec<(String, u64)> {
    let re = Regex::new(r"<url>\s*<loc>([^<]+)</loc>(?:\s*<lastmod>([^<]+)</lastmod>)?").unwrap();
    re.captures_iter(sitemap)
        .filter(|c| c[1].strip_prefix(PAGES).is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')))
        .map(|c| {
            let at = c.get(2).and_then(|d| chrono::DateTime::parse_from_rfc3339(d.as_str()).ok());
            (c[1].to_string(), at.map_or(0, |d| d.timestamp().max(0) as u64))
        })
        .take(MOST)
        .collect()
}

fn convert(url: &str, html: &str) -> Option<ModInfo> {
    let re = Regex::new(r#"(?s)<script[^>]+application/ld\+json[^>]*>(.*?)</script>"#).unwrap();
    let app = re
        .captures_iter(html)
        .filter_map(|c| serde_json::from_str::<Value>(&c[1]).ok())
        .flat_map(|v| v["@graph"].as_array().cloned().unwrap_or_default())
        .find(|n| n["@type"] == "SoftwareApplication")?;
    let s = |v: &Value| v.as_str().unwrap_or_default().trim().to_string();
    let some = |v: &Value| Some(s(v)).filter(|t| !t.is_empty());
    let (name, summary, kind) = (s(&app["name"]), s(&app["description"]), s(&app["applicationSubCategory"]));
    // Saves are not mods, and the site could open sections for other games.
    if name.is_empty() || !super::facts::names_gta_vi(&kind) || name.to_lowercase().contains("save game") {
        return None;
    }
    let author_url = s(&app["author"]["url"]);
    Some(ModInfo {
        uid: format!("{ID}:{}", url.strip_prefix(PAGES)?),
        source: ID.into(),
        category: match category(&format!("{name} {summary}")) {
            "fun" if !kind.contains("script") => "other",
            c => c,
        }
        .into(),
        name,
        summary,
        author: s(&app["author"]["name"]),
        version: some(&app["softwareVersion"]),
        updated: some(&app["dateModified"]),
        listed: some(&app["datePublished"]),
        image: some(&app["image"]).filter(|u| u.starts_with("https://media.gta6-mods.io/")),
        page: url.into(),
        // Set only for mods the site links to on GitHub; tells `same` whose repository it is.
        repo_url: if author_url.starts_with("https://github.com/") { author_url } else { String::new() },
        ..Default::default()
    })
}

/// The versions a mod page lists, newest first. They carry no files: only the page has those.
fn changelog(html: &str) -> Vec<Release> {
    let entry = Regex::new(r#"(?s)<li[^>]*data-testid="changelog-[^"]*".*?</li>"#).unwrap();
    let tag = Regex::new(r"(?s)<h3[^>]*>(.*?)</h3>").unwrap();
    let at = Regex::new(r#"(?i)<time[^>]*datetime="([^"]+)""#).unwrap();
    let build = Regex::new(r"game build (\d+(?:\.\d+)+\+?)").unwrap();
    let notes = Regex::new(r"(?s)<p[^>]*>(.*?)</p>").unwrap();
    let marks = Regex::new(r"(?s)<!--.*?-->|<[^>]+>").unwrap();
    let plain = |s: &str| {
        let s = marks.replace_all(s, "");
        let s = s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#x27;", "'").replace("&#39;", "'");
        s.replace("&amp;", "&").trim().to_string()
    };
    entry
        .find_iter(html)
        .filter_map(|e| {
            let e = e.as_str();
            let tag = tag.captures(e).map(|c| plain(&c[1])).filter(|t| !t.is_empty())?;
            let mut text = notes.captures(e).map(|c| plain(&c[1])).unwrap_or_default();
            if let Some(b) = build.captures(&marks.replace_all(e, "")) {
                text = format!("适用于游戏版本 {}。\n\n{text}", &b[1]);
            }
            let at = at.captures(e).map(|c| c[1].to_string());
            Some(Release { tag, notes: text, at, prerelease: false, assets: vec![] })
        })
        .collect()
}

pub async fn versions(net: &Net, m: &ModInfo, fresh: bool) -> Result<Vec<Release>> {
    ensure!(m.page.starts_with(PAGES), "异常的页面地址：{}", m.page);
    let body = net.get(&m.page, 6 * 3600, 4 << 20, fresh).await?;
    Ok(changelog(&String::from_utf8_lossy(&body.bytes)))
}

/// Is `m`, linked from this site to GitHub, already listed straight from its repository?
pub fn same(m: &ModInfo, other: &ModInfo) -> bool {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    // Files hosted on the site itself always carry a version; the rest are links elsewhere.
    if m.source != ID || m.version.is_some() {
        return false;
    }
    let (a, b) = (plain(&m.name), plain(other.repo.rsplit('/').next().unwrap_or_default()));
    match m.repo_url.strip_prefix("https://github.com/") {
        Some(owner) => {
            let owns = other.repo.split('/').next().is_some_and(|o| o.eq_ignore_ascii_case(owner));
            owns && !b.is_empty() && (a.contains(&b) || b.contains(&a))
        }
        None => b.len() > 5 && a.starts_with(&b),
    }
}

impl Source for Gta6Mods {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: ID,
            name: "GTA6-Mods.io",
            home: "https://gta6-mods.io/mods",
            access: "读取该站公开的模组页面，这是其规则允许的。该站的下载仅限人工操作，因此 Palm 会打开页面并安装你在那里获取的文件。",
            browsable: true,
            checked: super::CHECKED,
        }
    }
    fn list<'a>(&'a self, net: &'a Net, fresh: bool) -> BoxFuture<'a, Result<Listing>> {
        Box::pin(async move {
            let map = net.get(SITEMAP, 6 * 3600, 4 << 20, fresh).await?;
            let todo = pages(&String::from_utf8_lossy(&map.bytes));
            let found: Vec<Option<ModInfo>> = futures_util::stream::iter(todo)
                .map(|(url, changed)| async move {
                    // A copy read after the last change is still good, however old.
                    let body = net.get(&url, unix().saturating_sub(changed), 4 << 20, false).await.ok()?;
                    convert(&url, &String::from_utf8_lossy(&body.bytes))
                })
                .buffered(3)
                .collect()
                .await;
            Ok(Listing { mods: found.into_iter().flatten().collect(), fetched_at: map.fetched_at, stale: map.stale })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_versions_on_a_page() {
        let page = r#"<ol><li class="a" data-testid="changelog-2.0.2"><h3 class="b">v<!-- -->2.0.2</h3><span>Latest</span><time dateTime="2026-12-16T19:16:29.801Z" class="c">December 16, 2026</time><span>· game build <!-- -->1.0.2.1<!-- -->+</span><p class="d">It&#x27;s fixed &amp; &lt;b&gt;.

- One</p></li><li class="a" data-testid="changelog-2.0.1"><h3>v<!-- -->2.0.1</h3><p>No notes for this release.</p></li></ol><li>comment</li>"#;
        let v = changelog(page);
        assert_eq!(v.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(), ["v2.0.2", "v2.0.1"]);
        assert_eq!(v[0].notes, "适用于游戏版本 1.0.2.1+。\n\nIt's fixed & <b>.\n\n- One");
        assert_eq!(v[0].at.as_deref(), Some("2026-12-16T19:16:29.801Z"));
        assert!(v[1].at.is_none() && v.iter().all(|r| r.assets.is_empty()));
        assert!(changelog("<html></html>").is_empty());
    }

    #[test]
    fn reads_the_sitemap_and_the_page_data() {
        let map = "<url><loc>https://gta6-mods.io/mods</loc></url><url><loc>https://gta6-mods.io/mods/category/tools</loc></url>\n<url><loc>https://gta6-mods.io/mods/real-handling</loc><lastmod>2026-12-15T19:14:11.918Z</lastmod></url><url><loc>https://gta6-mods.io/u/maf</loc></url>";
        let p = pages(map);
        assert_eq!((p.len(), p[0].0.as_str()), (1, "https://gta6-mods.io/mods/real-handling"));
        assert!(p[0].1 > 1_700_000_000);

        let page = |name: &str, kind: &str, author: &str| {
            let version = if author.contains("github") { "" } else { "1.0.0" };
            format!(r#"<script type="application/ld+json">{{"@graph":[{{"@type":"WebSite"}}]}}</script><script type="application/ld+json">{{"@graph":[{{"@type":"SoftwareApplication","name":"{name}","description":"Cars grip","image":"https://media.gta6-mods.io/covers/a.webp","applicationSubCategory":"{kind}","softwareVersion":"{version}","author":{{"name":"maf","url":"{author}"}}}}]}}</script>"#)
        };
        let m = convert(&p[0].0, &page("Real Handling", "GTA 6 script mod", "https://gta6-mods.io/u/maf")).unwrap();
        assert_eq!((m.uid.as_str(), m.version.as_deref(), m.category.as_str()), ("gta6mods:real-handling", Some("1.0.0"), "fun"));
        assert!(m.image.is_some() && m.repo_url.is_empty());
        assert!(convert(&p[0].0, &page("100% Save Game", "GTA 6 misc mod", "")).is_none());
        assert!(convert(&p[0].0, &page("Old", "GTA 5 script mod", "")).is_none());

        let hook = convert(&p[0].0, &page("Menyoo DX12", "GTA 6 script mod", "https://github.com/joe")).unwrap();
        let repo = |r: &str| ModInfo { repo: r.into(), ..Default::default() };
        assert!(same(&hook, &repo("Joe/menyoo-dx12")));
        assert!(!same(&hook, &repo("joe/other")) && !same(&hook, &repo("ann/menyoo-dx12")) && !same(&m, &repo("maf/real-handling")));
    }
}