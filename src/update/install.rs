//! Installing a downloaded release: choose its Linux archive and checksum, download both into
//! a fresh folder, refuse anything whose size or SHA-256 doesn't match, unpack it without
//! letting any entry escape its folder, then run the bundled `install.sh` for this user.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

use super::net::{self, Fetch, FetchError, Request, Token};
use super::{Asset, CheckError, Release, Version};

/// The largest archive accepted.
const ARCHIVE_LIMIT: u64 = 1 << 30;
/// The most an unpacked archive may hold.
const UNPACKED_LIMIT: u64 = 2 << 30;
const ENTRY_LIMIT: usize = 20_000;
/// The largest checksum file accepted.
const CHECKSUM_LIMIT: u64 = 64 << 10;

/// Where an install has got to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Downloading,
    Verifying,
    Installing,
}

/// A finished install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub version: Version,
    /// The installed `peelwell`, which a restart starts.
    pub binary: PathBuf,
}

/// Why an install was refused or failed. Nothing is installed in any of these cases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    /// This copy is managed some other way.
    NotSelfUpdating,
    /// The release isn't newer than this copy.
    NotNewer(Version),
    /// The release has no archive for this system.
    NoArchive(String),
    /// The release publishes no checksum for its archive.
    NoChecksum(String),
    /// The download's size differs from the release's record.
    SizeMismatch,
    /// The download's SHA-256 differs from the published one.
    ChecksumMismatch,
    /// An archive entry would land outside its folder, or isn't a plain file or folder.
    UnsafeEntry(String),
    /// The archive holds no installer or no program.
    Incomplete,
    /// The bundled installer failed, with the end of what it said.
    Installer(String),
    /// A download failed.
    Check(CheckError),
    /// A local file operation failed.
    Io(String),
}

impl InstallError {
    pub fn message(&self) -> String {
        match self {
            InstallError::NotSelfUpdating => t!("update.install.not_self_updating").into(),
            InstallError::NotNewer(version) => t!("update.install.not_newer", version = version),
            InstallError::NoArchive(arch) => t!("update.install.no_archive", arch = arch),
            InstallError::NoChecksum(name) => t!("update.install.no_checksum", name = name),
            InstallError::SizeMismatch => t!("update.install.size").into(),
            InstallError::ChecksumMismatch => t!("update.install.checksum").into(),
            InstallError::UnsafeEntry(path) => t!("update.install.unsafe", path = path),
            InstallError::Incomplete => t!("update.install.incomplete").into(),
            InstallError::Installer(detail) => t!("update.install.installer", detail = detail),
            InstallError::Check(e) => e.message(),
            InstallError::Io(error) => t!("update.install.io", error = error),
        }
    }
}

/// Runs a release's bundled installer.
pub trait Installer {
    /// Runs `script` from its own folder, installing the programs into `bindir`, and returns the
    /// installed `peelwell`.
    fn run(&self, script: &Path, bindir: &Path) -> Result<PathBuf, String>;
}

/// `sh install.sh`, with `XDG_BIN_HOME` pointing at the running copy's folder so the new
/// programs replace exactly the ones running. The sign-in variables stay behind.
pub struct ShellInstaller;

impl Installer for ShellInstaller {
    fn run(&self, script: &Path, bindir: &Path) -> Result<PathBuf, String> {
        let dir = script.parent().ok_or("the installer has no folder")?;
        let output = Command::new("sh")
            .arg(script)
            .current_dir(dir)
            .env("XDG_BIN_HOME", bindir)
            .env_remove("GITHUB_TOKEN")
            .env_remove("GH_TOKEN")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let tail: Vec<&str> = said.lines().rev().take(3).collect();
            let tail: Vec<&str> = tail.into_iter().rev().collect();
            return Err(if tail.is_empty() {
                output.status.to_string()
            } else {
                tail.join(" ")
            });
        }
        let binary = bindir.join("peelwell");
        if binary.is_file() {
            Ok(binary)
        } else {
            Err(format!("{} is missing after the install", binary.display()))
        }
    }
}

/// What to install and where.
pub struct Job<'a> {
    pub release: &'a Release,
    pub current: &'a Version,
    /// The machine, as `uname -m` names it in the archive's name (`x86_64`).
    pub arch: &'a str,
    pub bindir: &'a Path,
    /// A fresh, empty folder for the download and the unpacked files.
    pub work: &'a Path,
}

/// The release's Linux archive for `arch`, as `packaging/release-linux.sh` names it, and the
/// checksum file published with it: `<archive>.sha256`, else `SHA256SUMS`.
pub fn choose_assets<'a>(
    release: &'a Release,
    arch: &str,
) -> Result<(&'a Asset, &'a Asset), InstallError> {
    let name = format!("peelwell-{}-linux-{arch}.tar.gz", release.version);
    let archive = release
        .assets
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| InstallError::NoArchive(arch.to_string()))?;
    let own = format!("{name}.sha256");
    let checksum = ["own", "SHA256SUMS", "SHA256SUMS.txt"]
        .iter()
        .find_map(|want| {
            let want = if *want == "own" { own.as_str() } else { want };
            release.assets.iter().find(|a| a.name == want)
        })
        .ok_or_else(|| InstallError::NoChecksum(name.clone()))?;
    Ok((archive, checksum))
}

/// The SHA-256 `checksums` (`sha256sum` output) records for `name`. A file holding a single
/// bare hash counts for the archive it's named after (`<name>.sha256`) when `own` is set.
pub fn expected_sha256(checksums: &str, name: &str, own: bool) -> Option<[u8; 32]> {
    let hex = |text: &str| -> Option<[u8; 32]> {
        let text = text.trim();
        if text.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some(out)
    };
    let lines: Vec<&str> = checksums.lines().filter(|l| !l.trim().is_empty()).collect();
    for line in &lines {
        let line = line.trim();
        let (hash, file) = match line.split_once(char::is_whitespace) {
            Some((hash, file)) => (hash, Some(file.trim_start().trim_start_matches('*'))),
            None => (line, None),
        };
        match file {
            Some(file) if file == name || file.rsplit('/').next() == Some(name) => {
                return hex(hash);
            }
            None if own && lines.len() == 1 => return hex(hash),
            _ => {}
        }
    }
    None
}

fn sha256_of(path: &Path) -> Result<[u8; 32], InstallError> {
    let mut file = std::fs::File::open(path).map_err(|e| InstallError::Io(e.to_string()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 << 10];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| InstallError::Io(e.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

/// Checks one archive path: relative, made of plain names only, inside `top`.
fn safe_path(path: &Path, top: &str) -> Result<(), InstallError> {
    let unsafe_entry = || InstallError::UnsafeEntry(path.display().to_string());
    let mut parts = path.components().filter(|c| *c != Component::CurDir);
    match parts.next() {
        Some(Component::Normal(first)) if first == top => {}
        _ => return Err(unsafe_entry()),
    }
    if parts.all(|c| matches!(c, Component::Normal(_))) {
        Ok(())
    } else {
        Err(unsafe_entry())
    }
}

/// Unpacks the gzip tar at `archive` into `into`. Every entry must be a file, folder or hard
/// link whose path (and link target) stays inside `top`; anything else stops the unpacking.
/// Returns `into/top`.
pub fn unpack(archive: &Path, into: &Path, top: &str) -> Result<PathBuf, InstallError> {
    let io = |e: std::io::Error| InstallError::Io(e.to_string());
    let file = std::fs::File::open(archive).map_err(io)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    tar.set_preserve_permissions(false);
    tar.set_preserve_mtime(true);
    tar.set_overwrite(false);
    let (mut total, mut count) = (0u64, 0usize);
    for entry in tar.entries().map_err(io)? {
        let mut entry = entry.map_err(io)?;
        let path = entry.path().map_err(io)?.into_owned();
        safe_path(&path, top)?;
        let kind = entry.header().entry_type();
        if kind.is_hard_link() {
            let target = entry
                .link_name()
                .map_err(io)?
                .ok_or_else(|| InstallError::UnsafeEntry(path.display().to_string()))?;
            safe_path(&target, top)?;
        } else if !(kind.is_file() || kind.is_dir()) {
            return Err(InstallError::UnsafeEntry(path.display().to_string()));
        }
        count += 1;
        total = total.saturating_add(entry.size());
        if count > ENTRY_LIMIT || total > UNPACKED_LIMIT {
            return Err(InstallError::UnsafeEntry(path.display().to_string()));
        }
        if !entry.unpack_in(into).map_err(io)? {
            return Err(InstallError::UnsafeEntry(path.display().to_string()));
        }
    }
    Ok(into.join(top))
}

/// Downloads `request` into `dest`, turning a refusal into the matching failure.
fn download(
    fetch: &dyn Fetch,
    request: &Request<'_>,
    dest: &Path,
    limit: u64,
) -> Result<(), InstallError> {
    let status = fetch.fetch(request, dest, limit).map_err(|e| match e {
        FetchError::TooLarge => InstallError::SizeMismatch,
        other => InstallError::Check(CheckError::from_fetch(other)),
    })?;
    match status {
        200 => Ok(()),
        401 | 404 => Err(InstallError::Check(CheckError::SignIn {
            had_token: request.token.is_some(),
        })),
        status => Err(InstallError::Check(CheckError::Status(status))),
    }
}

/// Installs `job.release`. Downloads the archive and its checksum into `job.work`, verifies
/// both, unpacks, and runs the bundled installer. Never installs a version that isn't newer.
pub fn install(
    job: &Job<'_>,
    fetch: &dyn Fetch,
    token: Option<&Token>,
    installer: &dyn Installer,
    progress: &dyn Fn(Stage),
) -> Result<Installed, InstallError> {
    let release = job.release;
    if release.version <= *job.current {
        return Err(InstallError::NotNewer(release.version.clone()));
    }
    let (archive, checksum) = choose_assets(release, job.arch)?;
    if archive.size == 0 || archive.size > ARCHIVE_LIMIT {
        return Err(InstallError::SizeMismatch);
    }
    progress(Stage::Downloading);
    let sums = job.work.join("checksum");
    download(
        fetch,
        &Request {
            url: &checksum.url,
            token,
            accept: net::BINARY,
        },
        &sums,
        CHECKSUM_LIMIT,
    )?;
    let sums = std::fs::read(&sums).map_err(|e| InstallError::Io(e.to_string()))?;
    let own = checksum.name.ends_with(".sha256");
    let expected = expected_sha256(&String::from_utf8_lossy(&sums), &archive.name, own)
        .ok_or_else(|| InstallError::NoChecksum(archive.name.clone()))?;
    let downloaded = job.work.join(&archive.name);
    download(
        fetch,
        &Request {
            url: &archive.url,
            token,
            accept: net::BINARY,
        },
        &downloaded,
        archive.size,
    )?;
    progress(Stage::Verifying);
    let size = std::fs::metadata(&downloaded)
        .map_err(|e| InstallError::Io(e.to_string()))?
        .len();
    if size != archive.size {
        return Err(InstallError::SizeMismatch);
    }
    if sha256_of(&downloaded)? != expected {
        return Err(InstallError::ChecksumMismatch);
    }
    let top = archive.name.trim_end_matches(".tar.gz");
    let unpacked = job.work.join("unpacked");
    std::fs::create_dir(&unpacked).map_err(|e| InstallError::Io(e.to_string()))?;
    let root = unpack(&downloaded, &unpacked, top)?;
    let script = root.join("install.sh");
    let regular = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file());
    if !regular(&script) || !regular(&root.join("bin/peelwell")) {
        return Err(InstallError::Incomplete);
    }
    progress(Stage::Installing);
    let binary = installer
        .run(&script, job.bindir)
        .map_err(InstallError::Installer)?;
    Ok(Installed {
        version: release.version.clone(),
        binary,
    })
}
