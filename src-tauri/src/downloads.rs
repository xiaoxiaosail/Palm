//! Download queue: two at a time, pause and resume, checksum check, and a list that
//! survives a restart.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::{io::AsyncWriteExt, sync::Semaphore};

use crate::{
    fsx,
    net::{Net, friendly},
    sources::ModInfo,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Queued,
    Active,
    Paused,
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub info: ModInfo,
    pub version: Option<String>,
    pub file: String,
    pub url: String,
    pub path: PathBuf,
    pub sha256: Option<String>,
    pub size: u64,
    pub received: u64,
    pub state: State,
    pub error: Option<String>,
    /// Bytes per second; only meaningful while active.
    #[serde(skip_deserializing, default)]
    pub speed: u64,
    pub etag: Option<String>,
    pub added: String,
}

const RUN: u8 = 0;
const PAUSE: u8 = 1;
const CANCEL: u8 = 2;

type Notify = Box<dyn Fn(&[Item]) + Send + Sync>;

pub struct Downloads {
    file: PathBuf,
    net: Arc<Net>,
    items: Mutex<Vec<Item>>,
    signals: Mutex<HashMap<String, Arc<AtomicU8>>>,
    slots: Semaphore,
    notify: Notify,
}

/// The connection failed, so trying again may help. Anything else will fail the same way.
#[derive(Debug)]
struct Lost(String);
impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Lost {}

enum End {
    Done,
    Stopped(u8),
}

impl Downloads {
    pub fn new(file: PathBuf, net: Arc<Net>, notify: Notify) -> Result<Arc<Self>> {
        let mut items: Vec<Item> = fsx::read_json(&file)?;
        for i in &mut items {
            // Interrupted by the app closing: keep what arrived and let the user resume.
            if matches!(i.state, State::Active | State::Queued) {
                i.state = State::Paused;
            }
            if i.state == State::Paused {
                i.received = std::fs::metadata(part(&i.path)).map(|m| m.len()).unwrap_or(0);
            }
            if i.state == State::Done && !i.path.exists() {
                i.state = State::Failed;
                i.error = Some("已下载的文件被移动或删除了".into());
                i.received = 0;
            }
        }
        Ok(Arc::new(Self { file, net, items: Mutex::new(items), signals: Mutex::default(), slots: Semaphore::new(2), notify }))
    }

    pub fn list(&self) -> Vec<Item> {
        self.items.lock().unwrap().clone()
    }
    pub fn get(&self, id: &str) -> Result<Item> {
        self.list().into_iter().find(|i| i.id == id).context("此下载已不在列表中")
    }

    fn edit(&self, id: &str, save: bool, f: impl FnOnce(&mut Item)) {
        let snapshot = {
            let mut items = self.items.lock().unwrap();
            if let Some(i) = items.iter_mut().find(|i| i.id == id) {
                f(i);
            }
            items.clone()
        };
        if save {
            // Losing the list is not worth failing a download over; the next change retries.
            let _ = fsx::write_json(&self.file, &snapshot);
        }
        (self.notify)(&snapshot);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add(self: &Arc<Self>, dir: &Path, info: ModInfo, version: Option<String>, file: String, url: String, size: u64, sha256: Option<String>) -> Result<String> {
        ensure!(fsx::safe_name(&file), "文件名不安全：{file}");
        ensure!(url.starts_with("https://"), "只允许使用安全（HTTPS）下载");
        std::fs::create_dir_all(dir).with_context(|| format!("无法使用下载文件夹 {}", dir.display()))?;
        if let Some(i) = self.list().into_iter().find(|i| i.url == url && i.sha256 == sha256) {
            match i.state {
                State::Failed | State::Paused => self.start(&i.id),
                State::Done if !i.path.exists() => self.start(&i.id),
                _ => {}
            }
            return Ok(i.id);
        }
        let id = format!("{}-{}", chrono::Utc::now().timestamp_millis(), self.list().len());
        let path = free_name(dir, &file, &self.list());
        let item = Item {
            id: id.clone(), info, version, file, url, path, sha256, size, received: 0,
            state: State::Queued, error: None, speed: 0, etag: None, added: chrono::Utc::now().to_rfc3339(),
        };
        self.items.lock().unwrap().insert(0, item);
        self.start(&id);
        Ok(id)
    }

    /// Start, resume or retry.
    pub fn start(self: &Arc<Self>, id: &str) {
        let signal = Arc::new(AtomicU8::new(RUN));
        {
            let mut signals = self.signals.lock().unwrap();
            if signals.contains_key(id) {
                return; // already running or waiting
            }
            signals.insert(id.into(), signal.clone());
        }
        self.edit(id, true, |i| {
            i.state = State::Queued;
            i.received = std::fs::metadata(part(&i.path)).map(|m| m.len()).unwrap_or(0);
            i.error = None;
        });
        let (me, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            let end = {
                // Paused or cancelled while waiting: give the place up at once.
                let slot = tokio::select! {
                    s = me.slots.acquire() => Some(s),
                    () = stopped(&signal) => None,
                };
                match slot {
                    Some(_held) => {
                        let mut end = me.transfer(&id, &signal).await;
                        for pause in [2, 6] {
                            if !end.as_ref().is_err_and(|e| e.is::<Lost>()) {
                                break;
                            }
                            tokio::select! {
                                () = tokio::time::sleep(Duration::from_secs(pause)) => {}
                                () = stopped(&signal) => {}
                            }
                            end = me.transfer(&id, &signal).await;
                        }
                        end
                    }
                    None => Ok(End::Stopped(signal.load(Ordering::SeqCst))),
                }
            };
            me.signals.lock().unwrap().remove(&id);
            match end {
                Ok(End::Done) => me.edit(&id, true, |i| i.state = State::Done),
                Ok(End::Stopped(CANCEL)) => me.forget(&id),
                Ok(End::Stopped(_)) => me.edit(&id, true, |i| i.state = State::Paused),
                Err(e) => me.edit(&id, true, |i| {
                    i.state = State::Failed;
                    i.error = Some(format!("{e:#}"));
                }),
            }
        });
    }

    fn signal(&self, id: &str, what: u8) -> bool {
        let signals = self.signals.lock().unwrap();
        signals.get(id).inspect(|s| s.store(what, Ordering::SeqCst)).is_some()
    }
    pub fn pause(&self, id: &str) {
        self.signal(id, PAUSE);
    }
    /// Stop and remove, including whatever was downloaded so far.
    pub fn cancel(&self, id: &str) {
        if !self.signal(id, CANCEL) {
            self.forget(id);
        }
    }
    fn forget(&self, id: &str) {
        if let Ok(i) = self.get(id) {
            let _ = std::fs::remove_file(part(&i.path));
        }
        self.items.lock().unwrap().retain(|i| i.id != id);
        self.edit(id, true, |_| {});
    }
    /// Take finished entries off the list. The files stay unless `delete` is set.
    pub fn clear_done(&self, delete: bool) {
        for i in self.list().iter().filter(|i| i.state == State::Done) {
            if delete {
                let _ = std::fs::remove_file(&i.path);
            }
            self.forget(&i.id);
        }
    }

    async fn transfer(&self, id: &str, signal: &AtomicU8) -> Result<End> {
        let item = self.get(id)?;
        let tmp = part(&item.path);
        let host = reqwest::Url::parse(&item.url)?.host_str().unwrap_or_default().to_string();
        if let Some(why) = self.net.waiting(&host) {
            bail!(why);
        }
        let mut have = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
        // Without an ETag there is no telling whether the rest belongs to the same file.
        if item.etag.is_none() || (item.size > 0 && have >= item.size) {
            have = 0;
        }
        let mut req = self.net.client.get(&item.url);
        if let (true, Some(tag)) = (have > 0, &item.etag) {
            req = req.header("Range", format!("bytes={have}-")).header("If-Range", tag);
        }
        self.edit(id, true, |i| i.state = State::Active);
        let resp = tokio::select! {
            r = req.send() => r.map_err(|e| Lost(friendly(&host, &e).to_string()))?,
            () = stopped(signal) => return Ok(End::Stopped(signal.load(Ordering::SeqCst))),
        };
        if self.net.limited(&resp) {
            bail!("{host} 当前正在限制下载。请稍后再试。");
        }
        if resp.status().is_server_error() {
            bail!(Lost(format!("{host} 返回了错误 {}", resp.status().as_u16())));
        }
        ensure!(resp.status().is_success(), "{host} 返回了错误 {}", resp.status().as_u16());
        let page = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|t| t.starts_with("text/html"));
        ensure!(!page, "{host} 返回的是网页而不是文件。请打开该模组的页面并在那里下载。");
        let resuming = resp.status().as_u16() == 206;
        if !resuming {
            have = 0;
        }
        let total = resp.content_length().map_or(item.size, |n| n + have);
        // Weak tags cannot be used to resume.
        let etag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).filter(|t| !t.starts_with("W/")).map(str::to_owned);
        self.edit(id, true, |i| {
            i.size = total;
            i.received = have;
            if !resuming {
                i.etag = etag;
            }
        });
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resuming)
            .truncate(!resuming)
            .open(&tmp)
            .await
            .with_context(|| format!("无法写入 {}", tmp.display()))?;
        let mut stream = resp.bytes_stream();
        let (mut tick, mut mark) = (Instant::now(), have);
        loop {
            let next = tokio::select! {
                n = stream.next() => n,
                () = stopped(signal) => {
                    file.flush().await?;
                    return Ok(End::Stopped(signal.load(Ordering::SeqCst)));
                }
            };
            let Some(chunk) = next else { break };
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    file.flush().await?; // keep it for a resume
                    bail!(Lost(friendly(&host, &e).to_string()));
                }
            };
            file.write_all(&chunk).await.context("无法写入下载内容。磁盘是否已满？")?;
            have += chunk.len() as u64;
            let dt = tick.elapsed();
            if dt >= Duration::from_millis(300) {
                let speed = ((have - mark) as f64 / dt.as_secs_f64()) as u64;
                (tick, mark) = (Instant::now(), have);
                self.edit(id, false, |i| {
                    i.received = have;
                    i.speed = speed;
                });
            }
        }
        file.sync_all().await?;
        drop(file);
        if total > 0 && have != total {
            bail!(Lost(format!("下载提前结束（已下载 {have} 字节，共 {total} 字节）。重试即可继续。")));
        }
        if let Some(want) = &item.sha256 {
            let t = tmp.clone();
            let got = tokio::task::spawn_blocking(move || fsx::sha256_file(&t)).await??;
            if !got.eq_ignore_ascii_case(want) {
                let _ = std::fs::remove_file(&tmp);
                self.edit(id, false, |i| i.received = 0);
                bail!("文件与公布的 SHA-256 不匹配，因此 Palm 已将其删除。请重试；如果反复出现，请联系模组作者。");
            }
        }
        std::fs::rename(&tmp, &item.path).with_context(|| format!("正在保存 {}", item.path.display()))?;
        self.edit(id, false, |i| {
            i.received = have;
            i.size = have;
        });
        Ok(End::Done)
    }
}

async fn stopped(signal: &AtomicU8) {
    while signal.load(Ordering::SeqCst) == RUN {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn part(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part", path.display()))
}

/// `name.zip`, or `name (2).zip` when that is taken on disk or in the queue.
fn free_name(dir: &Path, file: &str, items: &[Item]) -> PathBuf {
    let (stem, ext) = file.rsplit_once('.').map_or((file, String::new()), |(s, e)| (s, format!(".{e}")));
    (1..)
        .map(|n| dir.join(if n == 1 { file.to_string() } else { format!("{stem} ({n}){ext}") }))
        .find(|p| !p.exists() && !items.iter().any(|i| i.path == *p))
        .expect("unbounded")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_never_collide() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.zip"), "").unwrap();
        assert_eq!(free_name(t.path(), "a.zip", &[]), t.path().join("a (2).zip"));
        assert_eq!(free_name(t.path(), "b.zip", &[]), t.path().join("b.zip"));
    }
}
