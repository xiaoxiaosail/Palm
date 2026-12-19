//! File-system primitives every other module builds on. Anything that touches the
//! user's runner folder goes through here so path checks live in one place.

use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

/// A single Windows file or folder name that cannot escape, alias or name a device.
pub fn safe_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|r| r.chars().count() == 1 && "0123456789¹²³".contains(r))
        });
    !name.is_empty()
        && !device
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
}

/// Normalise an archive or manifest path to `a/b/c`. Rejects anything that is rooted,
/// climbs out with `..`, or holds a name Windows would reinterpret.
pub fn safe_rel(raw: &str) -> Result<String> {
    ensure!(!raw.starts_with(['/', '\\']), "压缩包中包含根路径：{raw}");
    let mut parts = Vec::new();
    for part in raw.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        ensure!(part != ".." && safe_name(part), "压缩包中包含不安全的路径：{raw}");
        parts.push(part);
    }
    ensure!(!parts.is_empty(), "压缩包中包含空路径");
    Ok(parts.join("/"))
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 // reparse point: symlinks and junctions
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

/// Join a relative path onto `root`, refusing links anywhere below `root`, so a planted
/// junction cannot redirect a write outside the chosen folder.
pub fn join_checked(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel = safe_rel(rel)?;
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(m) => ensure!(!is_link(&m), "无法管理链接路径：{}", path.display()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("正在检查 {}", path.display())),
        }
    }
    Ok(path)
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("正在打开 {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hex::encode(hash.finalize()))
}

/// Read JSON, returning the default when the file does not exist. A damaged file is an
/// error, never silently replaced: install records must not vanish.
pub fn read_json<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(bytes) => {
            let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
            serde_json::from_slice(json).with_context(|| format!("正在读取 {}", path.display()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e).with_context(|| format!("正在打开 {}", path.display())),
    }
}

/// Write to a sibling temp file, flush to disk, then rename over the target.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("没有上级文件夹")?;
    fs::create_dir_all(dir)?;
    let mut name = path.file_name().context("没有文件名")?.to_os_string();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    let mut file = fs::File::create(&tmp).with_context(|| format!("正在写入 {}", tmp.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path).with_context(|| format!("正在保存 {}", path.display()))
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(value)?)
}

/// Copy and flush, then confirm the copy matches byte for byte.
pub fn copy_verified(from: &Path, to: &Path) -> Result<String> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).with_context(|| format!("正在创建 {}", dir.display()))?;
    }
    fs::copy(from, to).with_context(|| format!("正在复制到 {}", to.display()))?;
    fs::OpenOptions::new().write(true).open(to)?.sync_all()?;
    let (a, b) = (sha256_file(from)?, sha256_file(to)?);
    ensure!(a == b, "{} 的副本与源文件不一致", from.display());
    Ok(a)
}

/// Rename that fails instead of replacing an existing destination.
pub fn rename_new(from: &Path, to: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        }
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let (a, b) = (wide(from), wide(to));
        // SAFETY: both buffers are live and NUL-terminated; zero flags forbid replacement.
        if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0) } == 0 {
            let e = io::Error::last_os_error();
            bail!("无法将 {} 移动到 {}：{e}", from.display(), to.display());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        ensure!(!to.exists(), "{} 已存在", to.display());
        Ok(fs::rename(from, to)?)
    }
}

/// Remove now-empty folders from `dir` up to, but not including, `stop`.
pub fn prune_empty(dir: &Path, stop: &Path) {
    let mut at = dir;
    while at != stop && at.starts_with(stop) {
        if fs::remove_dir(at).is_err() {
            break; // not empty, or in use
        }
        let Some(parent) = at.parent() else { break };
        at = parent;
    }
}

/// Stop before a large change if a drive cannot hold it. `wants` is each folder and its bytes.
pub fn ensure_space(wants: &[(PathBuf, u64)]) -> Result<()> {
    if wants.iter().map(|w| w.1).sum::<u64>() < 256 << 20 {
        return Ok(());
    }
    // Drives that cannot be listed do not stop the change: it is undone if space runs out.
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else { return Ok(()) };
    let drive = |p: &Path| disks.iter().filter(|d| p.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len());
    for d in disks.iter() {
        let need: u64 = wants.iter().filter(|(p, _)| drive(p).is_some_and(|x| x.mount_point() == d.mount_point())).map(|w| w.1).sum();
        ensure!(
            need == 0 || need + (256 << 20) < d.available_space(),
            "{} 上空间不足。需要 {:.1} GB，当前可用 {:.1} GB。",
            d.mount_point().display(),
            need as f64 / 1e9,
            d.available_space() as f64 / 1e9
        );
    }
    Ok(())
}

/// Every file below `root` as normalised relative paths.
pub fn walk(root: &Path) -> Result<Vec<String>> {
    fn go(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let meta = fs::symlink_metadata(entry.path())?;
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                go(root, &entry.path(), out)?;
            } else {
                let rel = entry.path().strip_prefix(root)?.to_string_lossy().replace('\\', "/");
                out.push(rel);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    go(root, root, &mut out)?;
    out.sort_by_key(|s| s.to_ascii_lowercase());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escapes_and_device_names() {
        for bad in ["../x", "a/../../x", "/etc", "\\\\srv\\x", "C:/x", "a/CON", "nul.txt", "a/b ", "x:stream", "com1.asi", ""] {
            assert!(safe_rel(bad).is_err(), "{bad} should be rejected");
        }
        assert_eq!(safe_rel("./mods\\A/b.asi").unwrap(), "mods/A/b.asi");
        assert!(safe_name("common.meta") && safe_name("comet.dll"));
    }

    #[test]
    fn rename_never_replaces() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        assert!(rename_new(&a, &b).is_err());
        assert_eq!(fs::read_to_string(&b).unwrap(), "b");
    }

    #[test]
    fn damaged_json_is_an_error_not_a_reset() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("r.json");
        assert!(read_json::<Vec<u8>>(&p).unwrap().is_empty());
        fs::write(&p, "{oops").unwrap();
        assert!(read_json::<Vec<u8>>(&p).is_err());
    }
}
