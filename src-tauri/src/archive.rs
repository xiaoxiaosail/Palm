//! Safe extraction. The format is read from the file's first bytes, never its name.
//! Nothing here runs or loads what it extracts.

use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};

use crate::fsx;

const MAX_FILES: usize = 20_000;
const MAX_TOTAL: u64 = 20 * 1024 * 1024 * 1024;
/// Archives that expand past this ratio (and past 512 MB) are treated as bombs.
const MAX_RATIO: u64 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Zip,
    SevenZ,
    Rar,
    /// A bare `.asi` / `.dll` / script, installed as it is.
    Loose,
}

pub fn detect(path: &Path) -> Result<Kind> {
    let mut head = [0u8; 8];
    let n = fs::File::open(path)
        .with_context(|| format!("正在打开 {}", path.display()))?
        .read(&mut head)?;
    let head = &head[..n];
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return Ok(Kind::Zip);
    }
    if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Ok(Kind::SevenZ);
    }
    if head.starts_with(b"Rar!\x1a\x07") {
        return Ok(Kind::Rar);
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "asi" | "dll" => {
            ensure!(head.starts_with(b"MZ"), "这个 .{ext} 文件不是 Windows 库文件");
            Ok(Kind::Loose)
        }
        "luau" | "lua" | "rpf" => Ok(Kind::Loose),
        "exe" | "msi" | "cmd" | "bat" | "ps1" => bail!(
            "这是一个安装程序。Palm 从不运行模组中的文件。请打开该模组的页面并按其作者的说明操作。"
        ),
        _ => bail!("未知的文件类型。Palm 支持 ZIP、7Z 和 RAR 压缩包，以及单个 .asi、.dll、.luau 或 .rpf 文件。"),
    }
}

struct Budget {
    files: usize,
    total: u64,
    packed: u64,
}

impl Budget {
    fn file(&mut self) -> Result<()> {
        self.files += 1;
        ensure!(self.files <= MAX_FILES, "压缩包内的文件数超过 {MAX_FILES} 个");
        Ok(())
    }
    fn bytes(&mut self, n: u64) -> Result<()> {
        self.total += n;
        ensure!(self.total <= MAX_TOTAL, "压缩包解压后超过 20 GB");
        ensure!(
            self.total < 512 << 20 || self.total / self.packed.max(1) < MAX_RATIO,
            "压缩包解压后的体积异常大（可能是 zip 炸弹）"
        );
        Ok(())
    }
}

/// Copy with the budget applied to real bytes, since declared sizes can lie.
fn pump(from: &mut dyn Read, to: &Path, budget: &mut Budget) -> Result<()> {
    ensure!(!to.exists(), "压缩包内有重复的文件：{}", to.display());
    fs::create_dir_all(to.parent().context("没有上级文件夹")?)?;
    let mut out = fs::File::create(to)?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        budget.bytes(n as u64)?;
        out.write_all(&buf[..n])?;
    }
}

/// Extract into `dest`, which must be new or empty.
pub fn extract(path: &Path, dest: &Path) -> Result<Kind> {
    let kind = detect(path)?;
    fs::create_dir_all(dest)?;
    ensure!(fs::read_dir(dest)?.next().is_none(), "暂存文件夹不是空的");
    let mut budget = Budget { files: 0, total: 0, packed: fs::metadata(path)?.len() };
    match kind {
        Kind::Zip => zip(path, dest, &mut budget)?,
        Kind::SevenZ => seven(path, dest, &mut budget)?,
        Kind::Rar => rar(path, dest, &mut budget)?,
        Kind::Loose => {
            let name = path.file_name().and_then(|n| n.to_str()).context("无法读取文件名")?;
            fs::copy(path, fsx::join_checked(dest, name)?)?;
        }
    }
    Ok(kind)
}

fn zip(path: &Path, dest: &Path, budget: &mut Budget) -> Result<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?).context("ZIP 压缩包已损坏")?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).context("ZIP 压缩包已损坏或有密码保护")?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().context("ZIP 压缩包中有无法读取的文件名")?.into_owned();
        ensure!(!entry.is_symlink(), "压缩包内含有链接文件：{name}");
        budget.file()?;
        let to = fsx::join_checked(dest, &name)?;
        pump(&mut entry, &to, budget)?;
    }
    Ok(())
}

fn seven(path: &Path, dest: &Path, budget: &mut Budget) -> Result<()> {
    let mut reader = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())
        .context("7Z 压缩包已损坏或有密码保护")?;
    let mut failed = None;
    reader
        .for_each_entries(|entry, data| {
            if entry.is_directory() {
                return Ok(true);
            }
            let result = (|| {
                // Windows reparse-point attribute, or a Unix symlink mode in the high half.
                let attr = entry.windows_attributes();
                ensure!(
                    attr & 0x400 == 0 && (attr >> 16) & 0o170000 != 0o120000,
                    "压缩包内含有链接文件：{}",
                    entry.name()
                );
                budget.file()?;
                pump(data, &fsx::join_checked(dest, entry.name())?, budget)
            })();
            match result {
                Ok(()) => Ok(true),
                Err(e) => {
                    failed = Some(e);
                    Ok(false)
                }
            }
        })
        .context("7Z 压缩包已损坏")?;
    failed.map_or(Ok(()), Err)
}

fn rar(path: &Path, dest: &Path, budget: &mut Budget) -> Result<()> {
    let mut archive = unrar::Archive::new(path).open_for_processing().context("RAR 压缩包已损坏")?;
    while let Some(header) = archive.read_header().context("RAR 压缩包已损坏或有密码保护")? {
        let entry = header.entry();
        if !entry.is_file() {
            archive = header.skip()?;
            continue;
        }
        // The library reads a whole entry into memory, so check the declared size first.
        ensure!(entry.unpacked_size <= 2 << 30, "此 RAR 中有文件超过 2 GB");
        budget.file()?;
        let to = fsx::join_checked(dest, &entry.filename.to_string_lossy())?;
        let (data, next) = header.read().context("RAR 压缩包已损坏或有密码保护")?;
        pump(&mut data.as_slice(), &to, budget)?;
        archive = next;
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::PathBuf;

    pub fn make_zip(path: &Path, files: &[(&str, &[u8])]) {
        let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, data) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }

    fn setup(files: &[(&str, &[u8])]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let (a, d) = (t.path().join("a.bin"), t.path().join("out"));
        make_zip(&a, files);
        (t, a, d)
    }

    #[test]
    fn extracts_zip_by_content_not_name() {
        let (_t, a, d) = setup(&[("mods/x.asi", b"MZ"), ("README.md", b"hi")]);
        assert_eq!(extract(&a, &d).unwrap(), Kind::Zip);
        assert_eq!(fsx::walk(&d).unwrap(), ["mods/x.asi", "README.md"]);
    }

    #[test]
    fn traversal_writes_nothing_outside() {
        let (t, a, d) = setup(&[("../evil.asi", b"MZ")]);
        assert!(extract(&a, &d).is_err());
        assert!(!t.path().join("evil.asi").exists());
    }

    #[test]
    fn names_differing_only_by_case_are_refused() {
        let (_t, a, d) = setup(&[("a/X.asi", b"1"), ("a/x.ASI", b"2")]);
        assert!(extract(&a, &d).unwrap_err().to_string().contains("重复的文件"));
    }

    #[test]
    fn bomb_is_stopped() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("b.zip");
        let mut z = zip::ZipWriter::new(fs::File::create(&a).unwrap());
        z.start_file("x", zip::write::SimpleFileOptions::default()).unwrap();
        let block = vec![0u8; 1 << 20];
        for _ in 0..600 {
            z.write_all(&block).unwrap();
        }
        z.finish().unwrap();
        let e = extract(&a, &t.path().join("o")).unwrap_err();
        assert!(e.to_string().contains("异常大"), "{e}");
    }

    #[test]
    fn extracts_7z() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        fs::create_dir_all(src.join("plugins")).unwrap();
        fs::write(src.join("plugins/p.asi"), b"MZdata").unwrap();
        let a = t.path().join("a.7z");
        sevenz_rust2::compress_to_path(&src, &a).unwrap();
        let d = t.path().join("out");
        assert_eq!(extract(&a, &d).unwrap(), Kind::SevenZ);
        assert!(fsx::walk(&d).unwrap().iter().any(|f| f.ends_with("plugins/p.asi")));
    }

    #[test]
    fn installers_and_junk_are_refused() {
        let t = tempfile::tempdir().unwrap();
        for (name, data) in [("setup.exe", &b"MZ"[..]), ("x.asi", b"nope"), ("x.html", b"<html>")] {
            let p = t.path().join(name);
            fs::write(&p, data).unwrap();
            assert!(detect(&p).is_err(), "{name}");
        }
    }
}
