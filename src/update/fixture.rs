//! A local stand-in for GitHub and the installer, named by `PEELWELL_UPDATE_FIXTURE`, so
//! headless runs can show every state of the update screen without a network or a shell.
//!
//! ```json
//! {
//!   "current": "0.6.0",
//!   "channel": "user",
//!   "check": "ok",
//!   "install": "ok",
//!   "releases": [{ "tag_name": "v0.6.1", "body": "…", "assets": [] }],
//!   "files": { "https://api.github.com/…/assets/1": "peelwell-0.6.1-linux-x86_64.tar.gz" }
//! }
//! ```
//!
//! - `current` replaces this build's version; `channel` is `user`, `package`, `package-arch`,
//!   `flatpak`, `appimage`, `unmanaged` or `other`.
//! - `check` is `ok`, `hold` (never answers), `offline`, `sign-in`, `no-curl`, `bad-reply` or
//!   an HTTP status such as `500`.
//! - `install` is `ok`, `hold` (stays downloading) or `fail` (the installer fails). Downloads
//!   are served from `files`, relative to the fixture's folder, and verified for real.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::net::{Fetch, FetchError, Request};
use super::{Channel, Installer, RELEASES_URL, Version, user_bindir};

/// A step a fixture can keep running forever, to capture its screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hold {
    Check,
    Install,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Spec {
    current: Option<String>,
    channel: Option<String>,
    check: Option<String>,
    install: Option<String>,
    releases: serde_json::Value,
    files: BTreeMap<String, String>,
}

/// A loaded fixture, or why it couldn't be read.
pub struct Fixture {
    spec: Result<Spec, String>,
    dir: PathBuf,
}

impl Fixture {
    pub fn load(path: &Path) -> Fixture {
        let spec = std::fs::read(path)
            .map_err(|e| format!("fixture {}: {e}", path.display()))
            .and_then(|bytes| {
                serde_json::from_slice(&bytes)
                    .map_err(|e| format!("fixture {}: {e}", path.display()))
            });
        Fixture {
            spec,
            dir: path.parent().map(Path::to_path_buf).unwrap_or_default(),
        }
    }

    fn spec(&self) -> Option<&Spec> {
        self.spec.as_ref().ok()
    }

    pub fn current(&self) -> Option<Version> {
        self.spec()?.current.as_deref().and_then(Version::parse)
    }

    pub fn channel(&self) -> Option<Channel> {
        Some(match self.spec()?.channel.as_deref()? {
            "user" => Channel::User {
                bindir: user_bindir(&|name| std::env::var_os(name)).unwrap_or_default(),
            },
            "package" => Channel::Package { arch_linux: false },
            "package-arch" => Channel::Package { arch_linux: true },
            "flatpak" => Channel::Flatpak,
            "appimage" => Channel::AppImage,
            "unmanaged" => Channel::Unmanaged,
            "other" => Channel::OtherSystem,
            _ => return None,
        })
    }

    pub fn holds(&self, step: Hold) -> bool {
        let Some(spec) = self.spec() else {
            return false;
        };
        let mode = match step {
            Hold::Check => &spec.check,
            Hold::Install => &spec.install,
        };
        mode.as_deref() == Some("hold")
    }
}

impl Fetch for Fixture {
    fn fetch(&self, request: &Request<'_>, dest: &Path, limit: u64) -> Result<u16, FetchError> {
        let spec = self
            .spec
            .as_ref()
            .map_err(|e| FetchError::Failed(e.clone()))?;
        let write = |bytes: &[u8]| {
            if bytes.len() as u64 > limit {
                return Err(FetchError::TooLarge);
            }
            std::fs::write(dest, bytes).map_err(|e| FetchError::Failed(e.to_string()))
        };
        if request.url == RELEASES_URL {
            return match spec.check.as_deref().unwrap_or("ok") {
                "ok" | "hold" => {
                    let list = if spec.releases.is_null() {
                        serde_json::Value::Array(Vec::new())
                    } else {
                        spec.releases.clone()
                    };
                    write(&serde_json::to_vec(&list).unwrap_or_default())?;
                    Ok(200)
                }
                "offline" => Err(FetchError::Offline),
                "no-curl" => Err(FetchError::NoClient),
                "sign-in" => Ok(404),
                "bad-reply" => {
                    write(b"<html>")?;
                    Ok(200)
                }
                other => other
                    .parse::<u16>()
                    .map_err(|_| FetchError::Failed(format!("fixture check {other:?}"))),
            };
        }
        let Some(file) = spec.files.get(request.url) else {
            return Ok(404);
        };
        let bytes =
            std::fs::read(self.dir.join(file)).map_err(|e| FetchError::Failed(e.to_string()))?;
        write(&bytes)?;
        Ok(200)
    }
}

impl Installer for Fixture {
    fn run(&self, _script: &Path, bindir: &Path) -> Result<PathBuf, String> {
        match self.spec().and_then(|s| s.install.as_deref()) {
            Some("fail") => Err("install: cannot create regular file: Permission denied".into()),
            _ => Ok(bindir.join("peelwell")),
        }
    }
}
