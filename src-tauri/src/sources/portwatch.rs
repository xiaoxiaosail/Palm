//! PortWatch's catalogue. The site publishes no API and no terms for one. Its own page
//! loads a public static file, `data/mods.json`; Palm reads only that, at most every two
//! hours (how often the site rebuilds it), and credits the site. It never calls `/api/`.

use anyhow::Result;
use futures_util::future::BoxFuture;
use serde::Deserialize;

use super::{Listing, ModInfo, Source, SourceInfo, Works};
use crate::net::Net;

const FILE: &str = "https://portwatch-vi.xyz/data/mods.json";

pub struct PortWatch;

#[derive(Deserialize)]
struct File {
    mods: Vec<Entry>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Entry {
    id: String,
    name: String,
    repo: String,
    repo_url: Option<String>,
    forge: Option<String>,
    category: String,
    listed_at: Option<String>,
    likes: u32,
    works: Vec<Works>,
    /// Set when the project is gone or was taken down.
    hidden: Option<serde_json::Value>,
    gh: Option<Repo>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Repo {
    description: Option<String>,
    lead: Option<String>,
    image: Option<String>,
    stars: Option<u32>,
    pushed_at: Option<String>,
    licence: Option<String>,
    archived: bool,
    release: Option<Release>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Release {
    tag: Option<String>,
    at: Option<String>,
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

fn convert(e: Entry) -> Option<ModInfo> {
    let parts: Vec<_> = e.repo.split('/').collect();
    if e.hidden.is_some() || e.id.is_empty() || e.name.is_empty() || parts.len() < 2 {
        return None;
    }
    let forge = e.forge.unwrap_or_else(|| "github".into());
    let repo_url = e.repo_url.unwrap_or_else(|| format!("https://github.com/{}", e.repo));
    if !repo_url.starts_with("https://") {
        return None;
    }
    let gh = e.gh.unwrap_or_default();
    let text = [gh.description, gh.lead].into_iter().flatten().find(|s| !s.trim().is_empty());
    Some(ModInfo {
        uid: format!("{forge}:{}", e.repo.to_lowercase()),
        source: "portwatch".into(),
        name: unescape(&e.name),
        summary: unescape(&text.unwrap_or_default()),
        author: parts[0].into(),
        category: e.category,
        version: gh.release.as_ref().and_then(|r| r.tag.clone()),
        updated: gh.release.and_then(|r| r.at).or(gh.pushed_at),
        listed: e.listed_at,
        stars: gh.stars.unwrap_or(0),
        likes: e.likes,
        licence: gh.licence,
        image: gh.image.filter(|u| u.starts_with("https://")),
        page: format!("https://portwatch-vi.xyz/mods/#{}", e.id),
        repo_url,
        forge,
        repo: e.repo,
        works: e.works,
        archived: gh.archived,
    })
}

impl Source for PortWatch {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: "portwatch",
            name: "PortWatch",
            home: "https://portwatch-vi.xyz/mods/",
            access: "读取该站公开的目录文件，最多每两小时一次。下载来自各模组自己的仓库。",
            browsable: true,
            checked: super::CHECKED,
        }
    }
    fn list<'a>(&'a self, net: &'a Net, fresh: bool) -> BoxFuture<'a, Result<Listing>> {
        Box::pin(async move {
            let (file, body) = net.json::<File>(FILE, 7200, fresh).await?;
            Ok(Listing {
                mods: file.mods.into_iter().filter_map(convert).collect(),
                fetched_at: body.fetched_at,
                stale: body.stale,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_published_shape_and_survives_gaps() {
        let f: File = serde_json::from_str(
            r#"{"mods":[
            {"id":"a","name":"A","repo":"o/A","category":"fun","works":[{"build":"vodka","name":"vodka","yes":1,"n":1,"dev":true}],
             "gh":{"description":"","lead":"x &amp; y","image":"http://plain/img","release":{"tag":"v1"}}},
            {"id":"b","name":"B","repo":"o/B","forge":"gitlab","repoUrl":"https://gitlab.com/o/B","category":"other","gh":null},
            {"id":"c","name":"C","repo":"broken","category":"other"}]}"#,
        )
        .unwrap();
        assert!(convert(serde_json::from_str(r#"{"id":"d","name":"D","repo":"o/D","hidden":"gone"}"#).unwrap()).is_none());
        let m: Vec<_> = f.mods.into_iter().filter_map(convert).collect();
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].uid.as_str(), m[0].summary.as_str(), m[0].image.clone()), ("github:o/a", "x & y", None));
        assert_eq!(m[1].forge, "gitlab");
    }
}
