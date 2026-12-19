//! HTTPS with an on-disk cache. Repeats are answered locally until they expire, then
//! revalidated with ETags, and a host that says "slow down" is left alone until it is ready.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::fsx;

/// Identifies the program and nothing about the person using it.
const AGENT: &str = concat!("PalmModManager/", env!("CARGO_PKG_VERSION"));

pub struct Net {
    pub client: reqwest::Client,
    dir: PathBuf,
    /// Host -> unix time before which it must not be asked again.
    wait: Mutex<HashMap<String, u64>>,
}

#[derive(Serialize, Deserialize, Default)]
struct Meta {
    url: String,
    etag: Option<String>,
    at: u64,
}

pub struct Body {
    pub bytes: Vec<u8>,
    pub fetched_at: u64,
    /// Served from cache because the source could not be reached; holds the reason.
    pub stale: Option<String>,
}

pub fn unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Net {
    pub fn new(dir: PathBuf) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(AGENT)
            .https_only(true)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self { client, dir, wait: Mutex::default() })
    }

    /// Error text when `host` asked us to wait.
    pub fn waiting(&self, host: &str) -> Option<String> {
        let until = *self.wait.lock().unwrap().get(host)?;
        let left = until.checked_sub(unix()).filter(|s| *s > 0)?;
        Some(format!("{host} 限制了请求频率。请在 {} 分钟后重试。", left.div_ceil(60)))
    }

    /// Note a rate-limit answer. Returns true when the response was one.
    pub fn limited(&self, resp: &reqwest::Response) -> bool {
        let h = |n: &str| resp.headers().get(n).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
        let code = resp.status().as_u16();
        if code != 429 && !(code == 403 && (h("x-ratelimit-remaining") == Some(0) || h("retry-after").is_some())) {
            return false;
        }
        let until = h("retry-after").map(|s| unix() + s).or(h("x-ratelimit-reset")).unwrap_or(unix() + 300);
        let host = resp.url().host_str().unwrap_or_default().to_string();
        self.wait.lock().unwrap().insert(host, until.min(unix() + 86_400));
        true
    }

    /// Fetch at most `max` bytes, at most once per `ttl` seconds.
    pub async fn get(&self, url: &str, ttl: u64, max: usize, fresh: bool) -> Result<Body> {
        let key = hex::encode(Sha256::digest(url.as_bytes()));
        let (body, meta_path) = (self.dir.join(&key), self.dir.join(format!("{key}.json")));
        let meta: Meta = fsx::read_json(&meta_path).unwrap_or_default();
        let cached = std::fs::read(&body).ok().filter(|_| meta.url == url);
        // Even "refresh" will not ask for the same thing twice within a minute.
        let ttl = if fresh { 60 } else { ttl };
        if let Some(bytes) = &cached
            && unix().saturating_sub(meta.at) < ttl
        {
            return Ok(Body { bytes: bytes.clone(), fetched_at: meta.at, stale: None });
        }
        match self.fetch(url, cached.is_some().then_some(meta.etag.as_deref()).flatten(), max).await {
            Ok(Some((bytes, etag))) => {
                let at = unix();
                fsx::write_atomic(&body, &bytes)?;
                fsx::write_json(&meta_path, &Meta { url: url.into(), etag, at })?;
                Ok(Body { bytes, fetched_at: at, stale: None })
            }
            Ok(None) => {
                let at = unix();
                fsx::write_json(&meta_path, &Meta { at, ..meta })?;
                Ok(Body { bytes: cached.context("缓存缺失")?, fetched_at: at, stale: None })
            }
            Err(e) => match cached {
                Some(bytes) => Ok(Body { bytes, fetched_at: meta.at, stale: Some(format!("{e:#}")) }),
                None => Err(e),
            },
        }
    }

    /// `None` means "not modified".
    async fn fetch(&self, url: &str, etag: Option<&str>, max: usize) -> Result<Option<(Vec<u8>, Option<String>)>> {
        let host = reqwest::Url::parse(url)?.host_str().unwrap_or_default().to_string();
        if let Some(why) = self.waiting(&host) {
            bail!(why);
        }
        let mut req = self.client.get(url);
        if let Some(t) = etag {
            req = req.header("If-None-Match", t);
        }
        let resp = req.send().await.map_err(|e| friendly(&host, &e))?;
        if self.limited(&resp) {
            bail!(self.waiting(&host).unwrap_or_else(|| format!("{host} 限制了请求频率。")));
        }
        match resp.status().as_u16() {
            304 => return Ok(None),
            404 => bail!("{host} 上没有此页面（404）"),
            s if s >= 400 => bail!("{host} 返回了错误 {s}"),
            _ => {}
        }
        let etag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).map(str::to_owned);
        let mut bytes = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(part) = stream.next().await {
            bytes.extend_from_slice(&part.map_err(|e| friendly(&host, &e))?);
            ensure!(bytes.len() <= max, "{host} 发送的数据超出了预期");
        }
        Ok(Some((bytes, etag)))
    }

    pub async fn json<T: serde::de::DeserializeOwned>(&self, url: &str, ttl: u64, fresh: bool) -> Result<(T, Body)> {
        let body = self.get(url, ttl, 32 << 20, fresh).await?;
        let value = serde_json::from_slice(&body.bytes).with_context(|| format!("来自 {url} 的响应异常"))?;
        Ok((value, body))
    }

    pub fn clear(&self) -> Result<()> {
        if self.dir.exists() {
            std::fs::remove_dir_all(&self.dir)?;
        }
        Ok(())
    }
}

pub fn friendly(host: &str, e: &reqwest::Error) -> anyhow::Error {
    if e.is_timeout() {
        anyhow!("{host} 响应超时")
    } else if e.is_connect() {
        anyhow!("无法连接到 {host}。请检查网络连接。")
    } else {
        anyhow!("连接 {host} 失败：{}", e.to_string().split(" for url").next().unwrap_or_default())
    }
}
