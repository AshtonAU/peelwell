//! Checking for a newer Peelwell release and installing it, without a window.
//!
//! Nothing here runs by itself: the owner asks for a check (or turns on the check at launch),
//! and only an explicit Install puts a new version in place. Everything outside the process
//! sits behind small seams, so the tests never reach the network, `gh` or a shell:
//!
//! - [`Fetch`] reads a URL into a file. [`net::Curl`] is the real one; a fixture file
//!   (`PEELWELL_UPDATE_FIXTURE`) stands in for it in headless runs and screenshots.
//! - [`Credentials`] finds the GitHub sign-in: `GITHUB_TOKEN`, then `GH_TOKEN`, then
//!   `gh auth token`. The token only ever travels as an HTTP header.
//! - [`Installer`] runs the bundled `install.sh` from a verified, unpacked release.
//!
//! An update installs only from a release that is newer than this copy, whose Linux archive
//! matches the release's recorded size and its published SHA-256, and whose every archive entry
//! stays inside one top folder. A copy that a package manager, Flatpak or AppImage installed is
//! never replaced: those update the way they were installed.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

pub mod fixture;
pub mod install;
pub mod net;

pub use install::{Installed, Installer, Stage};
pub use net::{Credentials, Fetch, FetchError, Request, Token};

/// The repository whose releases are Peelwell's.
pub const REPOSITORY: &str = "AshtonAU/peelwell";
/// The API address listing the releases, newest first.
pub const RELEASES_URL: &str =
    "https://api.github.com/repos/AshtonAU/peelwell/releases?per_page=30";
/// The page people read the releases on.
pub const RELEASES_PAGE: &str = "https://github.com/AshtonAU/peelwell/releases";
/// The variable naming a fixture that replaces GitHub, for headless runs and screenshots.
pub const FIXTURE_VAR: &str = "PEELWELL_UPDATE_FIXTURE";
/// The most of a release list this reads.
const LIST_LIMIT: u64 = 4 << 20;
/// The most release-note text kept for display.
const NOTES_LIMIT: usize = 20_000;

/// A release version: `major.minor.patch` with an optional pre-release (`0.6.1-rc.1`).
/// Ordered by semantic-versioning precedence; build metadata (`+…`) is ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pre: Vec<Ident>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Ident {
    Number(u64),
    Text(String),
}

impl Version {
    /// Reads a version or a release tag: `0.6.0`, `v0.6.0`, `0.6.1-rc.1`. Anything else is
    /// `None`, so a stray tag is skipped rather than offered.
    pub fn parse(tag: &str) -> Option<Version> {
        let tag = tag.trim();
        let tag = tag
            .strip_prefix('v')
            .or_else(|| tag.strip_prefix('V'))
            .unwrap_or(tag);
        let tag = tag.split_once('+').map_or(tag, |(version, _)| version);
        let (core, pre) = match tag.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (tag, None),
        };
        let number = |part: &str| -> Option<u64> {
            if part.is_empty()
                || !part.bytes().all(|b| b.is_ascii_digit())
                || (part.len() > 1 && part.starts_with('0'))
            {
                return None;
            }
            part.parse().ok()
        };
        let mut parts = core.split('.');
        let (major, minor, patch) = (
            number(parts.next()?)?,
            number(parts.next()?)?,
            number(parts.next()?)?,
        );
        if parts.next().is_some() {
            return None;
        }
        let pre = match pre {
            None => Vec::new(),
            Some(pre) => pre
                .split('.')
                .map(|part| {
                    if part.is_empty()
                        || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        None
                    } else if part.bytes().all(|b| b.is_ascii_digit()) {
                        number(part).map(Ident::Number)
                    } else {
                        Some(Ident::Text(part.to_string()))
                    }
                })
                .collect::<Option<Vec<_>>>()?,
        };
        Some(Version {
            major,
            minor,
            patch,
            pre,
        })
    }

    /// This build's own version.
    pub fn running() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("the package version is a version")
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                // A release outranks its own pre-releases.
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let order = match (a, b) {
                            (Ident::Number(a), Ident::Number(b)) => a.cmp(b),
                            (Ident::Number(_), Ident::Text(_)) => Ordering::Less,
                            (Ident::Text(_), Ident::Number(_)) => Ordering::Greater,
                            (Ident::Text(a), Ident::Text(b)) => a.cmp(b),
                        };
                        if order != Ordering::Equal {
                            return order;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        for (i, part) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            match part {
                Ident::Number(n) => write!(f, "{n}")?,
                Ident::Text(t) => f.write_str(t)?,
            }
        }
        Ok(())
    }
}

/// A file attached to a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    /// The API address that serves the file's bytes to a signed-in request.
    pub url: String,
}

/// A published release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    /// The release's own title, or its tag.
    pub title: String,
    /// The release notes, as written (Markdown), trimmed to a readable length.
    pub notes: String,
    /// The release's web page.
    pub page: String,
    pub assets: Vec<Asset>,
}

#[derive(serde::Deserialize)]
struct RawRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(serde::Deserialize)]
struct RawAsset {
    name: String,
    size: u64,
    url: String,
}

/// The newest release this copy may move to, from GitHub's release list. Drafts and tags that
/// aren't versions are skipped. Pre-releases are offered only to a copy that is itself a
/// pre-release; a stable copy only ever sees stable releases.
/// `Ok(None)` when the list holds published versions but none this copy may move to.
pub fn newest(list: &[u8], current: &Version) -> Result<Option<Release>, CheckError> {
    let raw: Vec<RawRelease> = serde_json::from_slice(list).map_err(|_| CheckError::BadReply)?;
    let published: Vec<(Version, RawRelease)> = raw
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| Version::parse(&r.tag_name).map(|v| (v, r)))
        .collect();
    if published.is_empty() {
        return Err(CheckError::NoReleases);
    }
    let best = published
        .into_iter()
        .filter(|(v, r)| current.is_prerelease() || !(v.is_prerelease() || r.prerelease))
        .max_by(|(a, _), (b, _)| a.cmp(b));
    Ok(best.map(|(version, r)| {
        let mut notes = r.body.unwrap_or_default().replace("\r\n", "\n");
        if notes.len() > NOTES_LIMIT {
            let mut end = NOTES_LIMIT;
            while !notes.is_char_boundary(end) {
                end -= 1;
            }
            notes.truncate(end);
            notes.push('…');
        }
        Release {
            title: r
                .name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| r.tag_name.clone()),
            tag: r.tag_name,
            notes: notes.trim().to_string(),
            page: r
                .html_url
                .filter(|u| u.starts_with("https://github.com/"))
                .unwrap_or_else(|| RELEASES_PAGE.to_string()),
            assets: r
                .assets
                .into_iter()
                .map(|a| Asset {
                    name: a.name,
                    size: a.size,
                    url: a.url,
                })
                .collect(),
            version,
        }
    }))
}

/// What a check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing newer: this copy is the newest release it may move to.
    UpToDate,
    Available(Box<Release>),
}

/// Why a check couldn't say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckError {
    /// GitHub hid the private release list: no sign-in, or one without access (`had_token`).
    SignIn { had_token: bool },
    /// No connection to GitHub.
    Offline,
    /// `curl` isn't installed.
    NoClient,
    /// GitHub answered with another status.
    Status(u16),
    /// The answer wasn't a release list.
    BadReply,
    /// The list held no release with a version number.
    NoReleases,
    /// The transfer failed another way, with a short technical detail.
    Failed(String),
    /// This session never reaches the network (tests, the simulated printer, headless runs).
    Disabled,
}

impl CheckError {
    /// The headline the Settings page shows for this failure.
    pub fn title(&self) -> &'static str {
        match self {
            CheckError::SignIn { .. } => t!("update.check.sign_in_title"),
            CheckError::Offline => t!("update.check.offline_title"),
            _ => t!("update.check.failed_title"),
        }
    }

    /// What happened and what to do, in a sentence or two.
    pub fn message(&self) -> String {
        match self {
            CheckError::SignIn { had_token: false } => t!("update.check.sign_in").into(),
            CheckError::SignIn { had_token: true } => t!("update.check.sign_in_again").into(),
            CheckError::Offline => t!("update.check.offline").into(),
            CheckError::NoClient => t!("update.check.no_curl").into(),
            CheckError::Status(status) => t!("update.check.status", status = status),
            CheckError::BadReply => t!("update.check.bad_reply").into(),
            CheckError::NoReleases => t!("update.check.no_releases").into(),
            CheckError::Failed(detail) => t!("update.check.failed", detail = detail),
            CheckError::Disabled => t!("update.check.disabled").into(),
        }
    }

    /// The failure a transfer error means for a check.
    pub(crate) fn from_fetch(e: FetchError) -> CheckError {
        match e {
            FetchError::NoClient => CheckError::NoClient,
            FetchError::Offline => CheckError::Offline,
            FetchError::TooLarge => CheckError::BadReply,
            FetchError::Failed(detail) => CheckError::Failed(detail),
        }
    }
}

/// Asks GitHub for the release list and compares its newest release with `current`. A private
/// repository answers 404 to a request without a sign-in, so 401 and 404 mean "sign in".
pub fn check(
    fetch: &dyn Fetch,
    token: Option<&Token>,
    current: &Version,
) -> Result<Outcome, CheckError> {
    let (status, body) = net::get(
        fetch,
        &Request {
            url: RELEASES_URL,
            token,
            accept: net::JSON,
        },
        LIST_LIMIT,
    )
    .map_err(CheckError::from_fetch)?;
    match status {
        200 => {}
        401 | 404 => {
            return Err(CheckError::SignIn {
                had_token: token.is_some(),
            });
        }
        // Without a sign-in GitHub also refuses when the address's hourly allowance is spent.
        403 if token.is_none() => return Err(CheckError::SignIn { had_token: false }),
        status => return Err(CheckError::Status(status)),
    }
    match newest(&body, current)? {
        Some(release) if release.version > *current => Ok(Outcome::Available(Box::new(release))),
        _ => Ok(Outcome::UpToDate),
    }
}

/// How this copy was installed, which decides whether it may replace itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    /// Installed for this user by `install.sh` or `packaging/install-linux.sh`, into `bindir`:
    /// the bundled installer can update it.
    User {
        bindir: PathBuf,
    },
    /// Under `/usr`, `/opt` or another system folder: a package manager owns it.
    Package {
        arch_linux: bool,
    },
    Flatpak,
    AppImage,
    /// Run from where it was built or unpacked; nothing installed it.
    Unmanaged,
    /// Not Linux: updates come from the release page.
    OtherSystem,
}

impl Channel {
    /// Whether Install update is offered.
    pub fn self_updates(&self) -> bool {
        matches!(self, Channel::User { .. })
    }

    /// How this copy moves to `version` when it can't install it itself.
    pub fn advice(&self, version: &Version) -> String {
        match self {
            Channel::User { .. } => String::new(),
            Channel::Package { arch_linux: true } => t!("update.channel.package_arch").into(),
            Channel::Package { arch_linux: false } => t!("update.channel.package").into(),
            Channel::Flatpak => t!("update.channel.flatpak").into(),
            Channel::AppImage => t!("update.channel.appimage", version = version),
            Channel::Unmanaged => t!("update.channel.unmanaged", version = version),
            Channel::OtherSystem => t!("update.channel.other_system", version = version),
        }
    }

    /// This running copy's channel.
    pub fn this_copy() -> Channel {
        let exe = std::env::current_exe().unwrap_or_default();
        channel_for(
            std::env::consts::OS,
            &exe,
            &|name| std::env::var_os(name),
            Path::new("/etc/arch-release").exists(),
        )
    }
}

/// The folder `install.sh` puts the programs in: `$XDG_BIN_HOME`, else `~/.local/bin`.
pub fn user_bindir(var: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name: &str| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
    absolute("XDG_BIN_HOME").or_else(|| absolute("HOME").map(|home| home.join(".local/bin")))
}

/// The channel of a copy running as `exe` on `os`, with `var` reading its environment.
pub fn channel_for(
    os: &str,
    exe: &Path,
    var: &dyn Fn(&str) -> Option<OsString>,
    arch_linux: bool,
) -> Channel {
    if os != "linux" {
        return Channel::OtherSystem;
    }
    let set = |name: &str| var(name).is_some_and(|v| !v.is_empty());
    if set("FLATPAK_ID") {
        return Channel::Flatpak;
    }
    if set("APPIMAGE") {
        return Channel::AppImage;
    }
    // A replaced binary still runs from its old inode, which Linux names "… (deleted)".
    let exe = exe
        .to_str()
        .and_then(|s| s.strip_suffix(" (deleted)"))
        .map_or_else(|| exe.to_path_buf(), PathBuf::from);
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if let (Some(dir), Some(bindir)) = (exe.parent(), user_bindir(var))
        && canonical(dir) == canonical(&bindir)
    {
        return Channel::User { bindir };
    }
    const SYSTEM: [&str; 6] = ["/usr", "/opt", "/nix", "/snap", "/gnu", "/var/lib"];
    if SYSTEM.iter().any(|root| exe.starts_with(root)) {
        return Channel::Package { arch_linux };
    }
    Channel::Unmanaged
}

/// Where a session's answers come from.
pub enum Source {
    /// GitHub, through `curl`, signed in where possible.
    Network,
    /// A local fixture file standing in for GitHub and the installer.
    Fixture(PathBuf),
    /// No answers at all: tests, simulated-printer sessions and headless runs without a fixture.
    Disabled,
}

impl Source {
    /// The source for this process. A fixture wins; otherwise a test, a simulated-printer
    /// session or a headless (`--script`, `--snap`) run never reaches the network.
    pub fn pick(headless: bool) -> Source {
        if let Some(path) = std::env::var_os(FIXTURE_VAR).filter(|p| !p.is_empty()) {
            return Source::Fixture(path.into());
        }
        if headless || cfg!(test) || crate::device::simulation().is_some() {
            Source::Disabled
        } else {
            Source::Network
        }
    }
}

/// One check or install: where answers come from, this copy's version and channel.
pub struct Session {
    source: Source,
    fixture: Option<fixture::Fixture>,
    pub current: Version,
    pub channel: Channel,
}

impl Session {
    /// A session for this process. A fixture that can't be read reports itself on the first
    /// check, as a failed check.
    pub fn open(headless: bool) -> Session {
        let source = Source::pick(headless);
        let fixture = match &source {
            Source::Fixture(path) => Some(fixture::Fixture::load(path)),
            _ => None,
        };
        let current = fixture
            .as_ref()
            .and_then(|f| f.current())
            .unwrap_or_else(Version::running);
        let channel = fixture
            .as_ref()
            .and_then(|f| f.channel())
            .unwrap_or_else(Channel::this_copy);
        Session {
            source,
            fixture,
            current,
            channel,
        }
    }

    /// Whether a fixture keeps this step running forever, to capture its screen.
    pub fn holds(&self, step: fixture::Hold) -> bool {
        self.fixture.as_ref().is_some_and(|f| f.holds(step))
    }

    /// Checks for a newer release. Looks up the GitHub sign-in only for a real check.
    pub fn check(&self) -> Result<Outcome, CheckError> {
        match &self.source {
            Source::Disabled => Err(CheckError::Disabled),
            Source::Fixture(_) => {
                let fixture = self
                    .fixture
                    .as_ref()
                    .expect("a fixture source has a fixture");
                check(fixture, None, &self.current)
            }
            Source::Network => {
                let token = net::find_token(&net::SystemCredentials);
                check(&net::Curl, token.as_ref(), &self.current)
            }
        }
    }

    /// Downloads, verifies and installs `release` for this user, reporting each stage.
    pub fn install(
        &self,
        release: &Release,
        progress: &dyn Fn(Stage),
    ) -> Result<Installed, install::InstallError> {
        let Channel::User { bindir } = &self.channel else {
            return Err(install::InstallError::NotSelfUpdating);
        };
        let work = tempfile::Builder::new()
            .prefix("peelwell-update-")
            .tempdir()
            .map_err(|e| install::InstallError::Io(e.to_string()))?;
        let job = install::Job {
            release,
            current: &self.current,
            arch: std::env::consts::ARCH,
            bindir,
            work: work.path(),
        };
        match &self.source {
            Source::Disabled => Err(install::InstallError::Check(CheckError::Disabled)),
            Source::Fixture(_) => {
                let fixture = self
                    .fixture
                    .as_ref()
                    .expect("a fixture source has a fixture");
                install::install(&job, fixture, None, fixture, progress)
            }
            Source::Network => {
                let token = net::find_token(&net::SystemCredentials);
                install::install(
                    &job,
                    &net::Curl,
                    token.as_ref(),
                    &install::ShellInstaller,
                    progress,
                )
            }
        }
    }
}

#[cfg(test)]
mod tests;
