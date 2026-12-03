use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::install::{self, InstallError, Job, Stage};
use super::net::{self, Credentials, Fetch, FetchError, Request, Token};
use super::*;

fn v(text: &str) -> Version {
    Version::parse(text).unwrap_or_else(|| panic!("{text} is a version"))
}

#[test]
fn versions_read_with_or_without_a_v() {
    assert_eq!(v("0.6.0"), v("v0.6.0"));
    assert_eq!(v("V1.2.3").to_string(), "1.2.3");
    assert_eq!(v(" v0.6.1-rc.1 ").to_string(), "0.6.1-rc.1");
    assert_eq!(v("1.0.0+build.7"), v("1.0.0"));
    assert!(v("0.6.1-rc.1").is_prerelease());
    assert!(!v("0.6.1").is_prerelease());
}

#[test]
fn malformed_tags_are_not_versions() {
    for tag in [
        "",
        "v",
        "latest",
        "nightly",
        "0.6",
        "0.6.0.1",
        "01.2.3",
        "1.02.3",
        "1.2.x",
        "1..2",
        "1.2.3-",
        "1.2.3-rc..1",
        "1.2.3-rc_1",
        "-1.2.3",
        "v 1.2.3",
        "1.2.3-01",
    ] {
        assert_eq!(Version::parse(tag), None, "{tag:?}");
    }
}

#[test]
fn versions_follow_semantic_precedence() {
    assert!(v("0.6.1") > v("0.6.0"));
    assert!(v("0.10.0") > v("0.9.9"));
    assert!(v("1.0.0") > v("0.99.99"));
    // A pre-release sits between the release before and its own release.
    assert!(v("0.6.1-rc.1") > v("0.6.0"));
    assert!(v("0.6.1-rc.1") < v("0.6.1"));
    assert!(v("0.6.1-rc.2") < v("0.6.1-rc.10"));
    assert!(v("1.0.0-alpha") < v("1.0.0-alpha.1"));
    assert!(v("1.0.0-alpha.1") < v("1.0.0-beta"));
    assert!(v("1.0.0-1") < v("1.0.0-alpha"));
    assert_eq!(v("v0.6.0").cmp(&v("0.6.0")), std::cmp::Ordering::Equal);
}

fn release_json(tag: &str, prerelease: bool, draft: bool) -> serde_json::Value {
    serde_json::json!({
        "tag_name": tag,
        "name": format!("Peelwell {tag}"),
        "body": format!("## What's new\r\n- {tag}"),
        "html_url": format!("https://github.com/AshtonAU/peelwell/releases/tag/{tag}"),
        "prerelease": prerelease,
        "draft": draft,
        "assets": [],
    })
}

fn list(releases: &[serde_json::Value]) -> Vec<u8> {
    serde_json::to_vec(releases).unwrap()
}

#[test]
fn the_newest_stable_release_is_offered_to_a_stable_copy() {
    let body = list(&[
        release_json("v0.7.0", false, true),
        release_json("v0.6.2-rc.1", false, false),
        release_json("v0.6.3", true, false),
        release_json("nightly", false, false),
        release_json("v0.6.1", false, false),
        release_json("v0.6.0", false, false),
    ]);
    let best = newest(&body, &v("0.6.0")).unwrap().unwrap();
    assert_eq!(best.version, v("0.6.1"));
    assert_eq!(best.title, "Peelwell v0.6.1");
    assert_eq!(best.notes, "## What's new\n- v0.6.1");
    assert!(best.page.ends_with("/tag/v0.6.1"));
}

#[test]
fn a_pre_release_is_never_offered_over_an_equal_or_higher_stable_copy() {
    let body = list(&[release_json("v0.6.1-rc.1", false, false)]);
    assert_eq!(newest(&body, &v("0.6.1")).unwrap(), None);
    assert_eq!(newest(&body, &v("0.6.0")).unwrap(), None);
    let stub = Stub::answer(200, &body);
    assert_eq!(check(&stub, None, &v("0.6.0")), Ok(Outcome::UpToDate));
    assert_eq!(check(&stub, None, &v("0.6.1")), Ok(Outcome::UpToDate));
}

#[test]
fn a_pre_release_copy_follows_pre_releases() {
    let body = list(&[
        release_json("v0.6.1-rc.2", true, false),
        release_json("v0.6.0", false, false),
    ]);
    let Ok(Outcome::Available(release)) = check(&Stub::answer(200, &body), None, &v("0.6.1-rc.1"))
    else {
        panic!("rc.2 is offered to rc.1");
    };
    assert_eq!(release.version, v("0.6.1-rc.2"));
    // ...but the stable release wins once it's out.
    let body = list(&[
        release_json("v0.6.1", false, false),
        release_json("v0.6.1-rc.2", true, false),
    ]);
    let Ok(Outcome::Available(release)) = check(&Stub::answer(200, &body), None, &v("0.6.1-rc.1"))
    else {
        panic!("0.6.1 is offered to rc.1");
    };
    assert_eq!(release.version, v("0.6.1"));
}

#[test]
fn up_to_date_and_newer_copies_are_not_offered_a_downgrade() {
    let body = list(&[release_json("v0.6.0", false, false)]);
    assert_eq!(
        check(&Stub::answer(200, &body), None, &v("0.6.0")),
        Ok(Outcome::UpToDate)
    );
    assert_eq!(
        check(&Stub::answer(200, &body), None, &v("0.7.0")),
        Ok(Outcome::UpToDate)
    );
}

/// A fetch that answers every request the same way and remembers what it was asked.
struct Stub {
    answer: Result<(u16, Vec<u8>), FetchError>,
    tokens: RefCell<Vec<bool>>,
}

impl Stub {
    fn answer(status: u16, body: &[u8]) -> Stub {
        Stub {
            answer: Ok((status, body.to_vec())),
            tokens: RefCell::new(Vec::new()),
        }
    }

    fn failing(e: FetchError) -> Stub {
        Stub {
            answer: Err(e),
            tokens: RefCell::new(Vec::new()),
        }
    }
}

impl Fetch for Stub {
    fn fetch(&self, request: &Request<'_>, dest: &Path, _limit: u64) -> Result<u16, FetchError> {
        self.tokens.borrow_mut().push(request.token.is_some());
        let (status, body) = self.answer.clone()?;
        std::fs::write(dest, body).unwrap();
        Ok(status)
    }
}

#[test]
fn a_hidden_release_list_asks_for_a_sign_in() {
    let token = Token::new("ghp_test").unwrap();
    let stub = Stub::answer(404, b"{\"message\":\"Not Found\"}");
    assert_eq!(
        check(&stub, None, &v("0.6.0")),
        Err(CheckError::SignIn { had_token: false })
    );
    assert_eq!(
        check(&stub, Some(&token), &v("0.6.0")),
        Err(CheckError::SignIn { had_token: true })
    );
    assert_eq!(*stub.tokens.borrow(), [false, true]);
    assert_eq!(
        check(&Stub::answer(401, b""), Some(&token), &v("0.6.0")),
        Err(CheckError::SignIn { had_token: true })
    );
    assert_eq!(
        check(&Stub::answer(403, b""), None, &v("0.6.0")),
        Err(CheckError::SignIn { had_token: false })
    );
    assert_eq!(
        check(&Stub::answer(403, b""), Some(&token), &v("0.6.0")),
        Err(CheckError::Status(403))
    );
}

#[test]
fn each_failed_check_says_what_happened() {
    let at = v("0.6.0");
    let cases = [
        (Stub::failing(FetchError::Offline), CheckError::Offline),
        (Stub::failing(FetchError::NoClient), CheckError::NoClient),
        (Stub::failing(FetchError::TooLarge), CheckError::BadReply),
        (
            Stub::failing(FetchError::Failed("curl exit 22".into())),
            CheckError::Failed("curl exit 22".into()),
        ),
        (Stub::answer(500, b""), CheckError::Status(500)),
        (Stub::answer(200, b"<html>"), CheckError::BadReply),
        (Stub::answer(200, b"[]"), CheckError::NoReleases),
        (
            Stub::answer(200, &list(&[release_json("nightly", false, false)])),
            CheckError::NoReleases,
        ),
    ];
    for (stub, expected) in cases {
        assert_eq!(check(&stub, None, &at), Err(expected));
    }
    let messages = [
        (CheckError::SignIn { had_token: false }, "gh auth login"),
        (CheckError::SignIn { had_token: true }, "gh auth login"),
        (CheckError::Offline, "connection"),
        (CheckError::NoClient, "curl"),
        (CheckError::Status(502), "502"),
        (CheckError::BadReply, "read"),
        (CheckError::NoReleases, "No release"),
        (CheckError::Failed("curl exit 22".into()), "curl exit 22"),
        (CheckError::Disabled, "test"),
    ];
    for (error, words) in messages {
        let message = error.message();
        assert!(message.contains(words), "{error:?}: {message}");
        assert!(!error.title().is_empty());
    }
    assert_eq!(
        CheckError::SignIn { had_token: false }.title(),
        "Can't reach the release page"
    );
}

#[derive(Default)]
struct Creds {
    vars: BTreeMap<&'static str, &'static str>,
    gh: Option<&'static str>,
    asked_gh: Cell<u32>,
}

impl Credentials for Creds {
    fn var(&self, name: &str) -> Option<String> {
        self.vars.get(name).map(|v| v.to_string())
    }

    fn gh_token(&self) -> Option<String> {
        self.asked_gh.set(self.asked_gh.get() + 1);
        self.gh.map(str::to_string)
    }
}

#[test]
fn the_sign_in_comes_from_github_token_then_gh_token_then_the_gh_cli() {
    let token = |creds: &Creds| net::find_token(creds);
    let all = Creds {
        vars: [("GITHUB_TOKEN", "ghp_first"), ("GH_TOKEN", "ghp_second")].into(),
        gh: Some("gho_third\n"),
        ..Default::default()
    };
    assert_eq!(token(&all), Token::new("ghp_first"));
    assert_eq!(
        all.asked_gh.get(),
        0,
        "gh only runs when the variables are empty"
    );
    let second = Creds {
        vars: [("GITHUB_TOKEN", "  "), ("GH_TOKEN", "ghp_second")].into(),
        gh: Some("gho_third"),
        ..Default::default()
    };
    assert_eq!(token(&second), Token::new("ghp_second"));
    let cli = Creds {
        vars: [("GH_TOKEN", "not a token")].into(),
        gh: Some("gho_third\n"),
        ..Default::default()
    };
    assert_eq!(token(&cli), Token::new("gho_third"));
    assert_eq!(cli.asked_gh.get(), 1);
    let none = Creds::default();
    assert_eq!(token(&none), None);
    assert_eq!(none.asked_gh.get(), 1);
}

fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
    move |name| {
        vars.iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| OsString::from(v))
    }
}

#[test]
fn only_a_copy_installed_for_this_user_updates_itself() {
    let home = [("HOME", "/home/owner")];
    let channel =
        |exe: &str, vars: &[(&str, &str)]| channel_for("linux", Path::new(exe), &env(vars), true);
    assert_eq!(
        channel("/home/owner/.local/bin/peelwell", &home),
        Channel::User {
            bindir: "/home/owner/.local/bin".into()
        }
    );
    // Replaced on disk while running, as after an install.
    assert_eq!(
        channel("/home/owner/.local/bin/peelwell (deleted)", &home),
        Channel::User {
            bindir: "/home/owner/.local/bin".into()
        }
    );
    assert_eq!(
        channel(
            "/home/owner/bin/peelwell",
            &[("HOME", "/home/owner"), ("XDG_BIN_HOME", "/home/owner/bin")]
        ),
        Channel::User {
            bindir: "/home/owner/bin".into()
        }
    );
    assert_eq!(
        channel("/usr/bin/peelwell", &home),
        Channel::Package { arch_linux: true }
    );
    assert_eq!(
        channel_for(
            "linux",
            Path::new("/opt/peelwell/bin/peelwell"),
            &env(&home),
            false
        ),
        Channel::Package { arch_linux: false }
    );
    assert_eq!(
        channel(
            "/app/bin/peelwell",
            &[("FLATPAK_ID", "io.github.AshtonAU.Peelwell")]
        ),
        Channel::Flatpak
    );
    assert_eq!(
        channel(
            "/tmp/.mount_Peel/usr/bin/peelwell",
            &[("APPIMAGE", "/home/owner/Peelwell.AppImage")]
        ),
        Channel::AppImage
    );
    assert_eq!(
        channel("/home/owner/src/peelwell/target/release/peelwell", &home),
        Channel::Unmanaged
    );
    assert_eq!(
        channel("/home/owner/.local/bin/peelwell", &[]),
        Channel::Unmanaged
    );
    assert_eq!(
        channel_for(
            "macos",
            Path::new("/Applications/Peelwell.app"),
            &env(&home),
            false
        ),
        Channel::OtherSystem
    );
    assert!(
        Channel::User {
            bindir: PathBuf::new()
        }
        .self_updates()
    );
    for other in [
        Channel::Package { arch_linux: true },
        Channel::Flatpak,
        Channel::AppImage,
        Channel::Unmanaged,
        Channel::OtherSystem,
    ] {
        assert!(!other.self_updates());
        assert!(!other.advice(&v("0.6.1")).is_empty());
    }
    assert!(
        Channel::Package { arch_linux: true }
            .advice(&v("0.6.1"))
            .contains("yay -Syu peelwell")
    );
}

#[test]
fn checksum_files_name_the_archive() {
    let hash = "ab".repeat(32);
    let name = "peelwell-0.6.1-linux-x86_64.tar.gz";
    let expected = Some([0xab; 32]);
    assert_eq!(
        install::expected_sha256(&format!("{hash}  {name}\n"), name, true),
        expected
    );
    assert_eq!(
        install::expected_sha256(&format!("{hash} *dist/{name}\n"), name, false),
        expected
    );
    assert_eq!(
        install::expected_sha256(&format!("{hash}\n"), name, true),
        expected
    );
    assert_eq!(
        install::expected_sha256(&format!("{hash}\n"), name, false),
        None
    );
    let other = "cd".repeat(32);
    let sums = format!("{other}  peelwell-0.6.1-linux-aarch64.tar.gz\n{hash}  {name}\n");
    assert_eq!(install::expected_sha256(&sums, name, false), expected);
    assert_eq!(
        install::expected_sha256(&format!("{other}  something-else.tar.gz"), name, true),
        None
    );
    assert_eq!(
        install::expected_sha256(&format!("{}  {name}", "zz".repeat(32)), name, true),
        None
    );
    assert_eq!(
        install::expected_sha256(&format!("abc  {name}"), name, true),
        None
    );
}

const TOP: &str = "peelwell-0.6.1-linux-x86_64";
const ARCHIVE: &str = "peelwell-0.6.1-linux-x86_64.tar.gz";

/// A gzip tar whose entries are `(path, kind, contents)`; paths are written raw, so unsafe
/// ones reach the archive as an attacker would write them.
fn archive(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (path, kind, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(if *kind == tar::EntryType::Directory {
            0o755
        } else {
            0o644
        });
        if kind.is_symlink() || kind.is_hard_link() {
            header
                .set_link_name(std::str::from_utf8(data).unwrap())
                .ok();
            if std::str::from_utf8(data).unwrap().contains("..") {
                header.as_old_mut().linkname[..data.len()].copy_from_slice(data);
            }
            header.set_size(0);
            header.set_cksum();
            builder.append(&header, std::io::empty()).unwrap();
        } else {
            header.set_size(data.len() as u64);
            header.set_cksum();
            builder.append(&header, *data).unwrap();
        }
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn good_archive() -> Vec<u8> {
    use tar::EntryType::{Directory, Link, Regular};
    archive(&[
        (&format!("{TOP}/"), Directory, b""),
        (&format!("{TOP}/install.sh"), Regular, b"#!/bin/sh\n"),
        (&format!("{TOP}/bin/peelwell"), Regular, b"\x7fELF"),
        (&format!("{TOP}/share/LICENSE"), Regular, b"MIT"),
        (
            &format!("{TOP}/LICENSE"),
            Link,
            format!("{TOP}/share/LICENSE").as_bytes(),
        ),
    ])
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A release of 0.6.1 with the archive and checksum served from memory.
struct Served {
    files: BTreeMap<String, Vec<u8>>,
}

impl Fetch for Served {
    fn fetch(&self, request: &Request<'_>, dest: &Path, limit: u64) -> Result<u16, FetchError> {
        let Some(bytes) = self.files.get(request.url) else {
            return Ok(404);
        };
        if bytes.len() as u64 > limit {
            return Err(FetchError::TooLarge);
        }
        std::fs::write(dest, bytes).unwrap();
        Ok(200)
    }
}

fn served_release(bytes: &[u8], checksum: Option<(&str, String)>) -> (Release, Served) {
    let mut assets = vec![Asset {
        name: ARCHIVE.into(),
        size: bytes.len() as u64,
        url: "https://api.github.com/assets/1".into(),
    }];
    let mut files = BTreeMap::from([(
        "https://api.github.com/assets/1".to_string(),
        bytes.to_vec(),
    )]);
    if let Some((name, text)) = checksum {
        assets.push(Asset {
            name: name.into(),
            size: text.len() as u64,
            url: "https://api.github.com/assets/2".into(),
        });
        files.insert("https://api.github.com/assets/2".into(), text.into_bytes());
    }
    let release = Release {
        version: v("0.6.1"),
        tag: "v0.6.1".into(),
        title: "Peelwell 0.6.1".into(),
        notes: String::new(),
        page: RELEASES_PAGE.into(),
        assets,
    };
    (release, Served { files })
}

#[derive(Default)]
struct Recorder {
    ran: RefCell<Option<(PathBuf, PathBuf)>>,
    fail: bool,
}

impl Installer for Recorder {
    fn run(&self, script: &Path, bindir: &Path) -> Result<PathBuf, String> {
        assert_eq!(std::fs::read(script).unwrap(), b"#!/bin/sh\n");
        *self.ran.borrow_mut() = Some((script.to_path_buf(), bindir.to_path_buf()));
        if self.fail {
            Err("install: cannot create regular file".into())
        } else {
            Ok(bindir.join("peelwell"))
        }
    }
}

fn run(
    release: &Release,
    served: &Served,
    current: &str,
    installer: &Recorder,
) -> (Result<Installed, InstallError>, Vec<Stage>) {
    let work = tempfile::tempdir().unwrap();
    let stages = RefCell::new(Vec::new());
    let current = v(current);
    let job = Job {
        release,
        current: &current,
        arch: "x86_64",
        bindir: Path::new("/home/owner/.local/bin"),
        work: work.path(),
    };
    let result = install::install(&job, served, None, installer, &|s| {
        stages.borrow_mut().push(s)
    });
    (result, stages.into_inner())
}

#[test]
fn a_verified_release_installs_through_its_bundled_installer() {
    let bytes = good_archive();
    let (release, served) = served_release(
        &bytes,
        Some((
            &format!("{ARCHIVE}.sha256"),
            format!("{}  {ARCHIVE}\n", hex(&bytes)),
        )),
    );
    let installer = Recorder::default();
    let (result, stages) = run(&release, &served, "0.6.0", &installer);
    assert_eq!(
        result,
        Ok(Installed {
            version: v("0.6.1"),
            binary: "/home/owner/.local/bin/peelwell".into()
        })
    );
    assert_eq!(
        stages,
        [Stage::Downloading, Stage::Verifying, Stage::Installing]
    );
    let (script, bindir) = installer.ran.borrow().clone().unwrap();
    assert!(script.ends_with(format!("unpacked/{TOP}/install.sh")));
    assert_eq!(bindir, Path::new("/home/owner/.local/bin"));
    // A SHA256SUMS file serves as well.
    let (release, served) = served_release(
        &bytes,
        Some(("SHA256SUMS", format!("{}  {ARCHIVE}\n", hex(&bytes)))),
    );
    assert!(
        run(&release, &served, "0.6.0", &Recorder::default())
            .0
            .is_ok()
    );
}

#[test]
fn an_install_refuses_anything_it_cannot_verify() {
    let bytes = good_archive();
    let sums = |hash: String| Some((format!("{ARCHIVE}.sha256"), format!("{hash}  {ARCHIVE}\n")));
    let refuse = |release: &Release, served: &Served, current: &str| {
        let installer = Recorder::default();
        let (result, _) = run(release, served, current, &installer);
        assert!(
            installer.ran.borrow().is_none(),
            "nothing installs on {result:?}"
        );
        result.unwrap_err()
    };
    // No checksum asset at all.
    let (release, served) = served_release(&bytes, None);
    assert_eq!(
        refuse(&release, &served, "0.6.0"),
        InstallError::NoChecksum(ARCHIVE.into())
    );
    // A checksum file that doesn't list the archive.
    let (release, served) = served_release(
        &bytes,
        Some(("SHA256SUMS", format!("{}  other.tar.gz\n", hex(&bytes)))),
    );
    assert_eq!(
        refuse(&release, &served, "0.6.0"),
        InstallError::NoChecksum(ARCHIVE.into())
    );
    // The wrong checksum.
    let (name, text) = sums("00".repeat(32)).unwrap();
    let (release, served) = served_release(&bytes, Some((&name, text)));
    assert_eq!(
        refuse(&release, &served, "0.6.0"),
        InstallError::ChecksumMismatch
    );
    // The release records another size.
    let (name, text) = sums(hex(&bytes)).unwrap();
    let (mut release, served) = served_release(&bytes, Some((&name, text)));
    release.assets[0].size += 1;
    assert_eq!(
        refuse(&release, &served, "0.6.0"),
        InstallError::SizeMismatch
    );
    release.assets[0].size -= 2;
    assert_eq!(
        refuse(&release, &served, "0.6.0"),
        InstallError::SizeMismatch
    );
    // Never the same version or a downgrade.
    let (name, text) = sums(hex(&bytes)).unwrap();
    let (release, served) = served_release(&bytes, Some((&name, text)));
    assert_eq!(
        refuse(&release, &served, "0.6.1"),
        InstallError::NotNewer(v("0.6.1"))
    );
    assert_eq!(
        refuse(&release, &served, "0.7.0"),
        InstallError::NotNewer(v("0.6.1"))
    );
    // No archive for this machine.
    let mut other = release.clone();
    other.assets[0].name = "peelwell-0.6.1-linux-aarch64.tar.gz".into();
    assert_eq!(
        refuse(&other, &served, "0.6.0"),
        InstallError::NoArchive("x86_64".into())
    );
    // The archive asset can't be downloaded without a sign-in.
    let mut hidden = Served {
        files: served.files.clone(),
    };
    hidden.files.remove("https://api.github.com/assets/1");
    assert_eq!(
        refuse(&release, &hidden, "0.6.0"),
        InstallError::Check(CheckError::SignIn { had_token: false })
    );
}

#[test]
fn archives_that_reach_outside_their_folder_are_refused() {
    use tar::EntryType::{Directory, Link, Regular, Symlink};
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "parent",
            archive(&[(&format!("{TOP}/../../evil"), Regular, b"x")]),
        ),
        ("absolute", archive(&[("/tmp/evil", Regular, b"x")])),
        (
            "outside the top",
            archive(&[("elsewhere/install.sh", Regular, b"x")]),
        ),
        (
            "symlink",
            archive(&[
                (&format!("{TOP}/"), Directory, b""),
                (&format!("{TOP}/bin"), Symlink, b"/usr/bin"),
            ]),
        ),
        (
            "hard link out",
            archive(&[(&format!("{TOP}/passwd"), Link, b"../../etc/passwd")]),
        ),
        (
            "device",
            archive(&[(&format!("{TOP}/tty"), tar::EntryType::Char, b"")]),
        ),
    ];
    for (what, bytes) in cases {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(ARCHIVE);
        std::fs::write(&path, &bytes).unwrap();
        let into = dir.path().join("unpacked");
        std::fs::create_dir(&into).unwrap();
        let result = install::unpack(&path, &into, TOP);
        assert!(
            matches!(result, Err(InstallError::UnsafeEntry(_))),
            "{what}: {result:?}"
        );
        assert!(!dir.path().join("evil").exists() && !Path::new("/tmp/evil").exists());
        // And through a whole install, nothing runs.
        let (release, served) = served_release(
            &bytes,
            Some((
                &format!("{ARCHIVE}.sha256"),
                format!("{}  {ARCHIVE}", hex(&bytes)),
            )),
        );
        let installer = Recorder::default();
        let (result, _) = run(&release, &served, "0.6.0", &installer);
        assert!(
            matches!(result, Err(InstallError::UnsafeEntry(_))),
            "{what}"
        );
        assert!(installer.ran.borrow().is_none());
    }
}

#[test]
fn an_archive_without_its_installer_or_a_failing_installer_is_reported() {
    let bytes = archive(&[(
        &format!("{TOP}/bin/peelwell"),
        tar::EntryType::Regular,
        b"x",
    )]);
    let (release, served) = served_release(
        &bytes,
        Some((
            &format!("{ARCHIVE}.sha256"),
            format!("{}  {ARCHIVE}", hex(&bytes)),
        )),
    );
    let (result, _) = run(&release, &served, "0.6.0", &Recorder::default());
    assert_eq!(result, Err(InstallError::Incomplete));
    let bytes = good_archive();
    let (release, served) = served_release(
        &bytes,
        Some((
            &format!("{ARCHIVE}.sha256"),
            format!("{}  {ARCHIVE}", hex(&bytes)),
        )),
    );
    let failing = Recorder {
        fail: true,
        ..Default::default()
    };
    let (result, _) = run(&release, &served, "0.6.0", &failing);
    assert_eq!(
        result,
        Err(InstallError::Installer(
            "install: cannot create regular file".into()
        ))
    );
}

#[test]
fn each_install_failure_says_what_happened() {
    let cases = [
        (InstallError::NotSelfUpdating, "can't update itself"),
        (InstallError::NotNewer(v("0.6.0")), "0.6.0"),
        (InstallError::NoArchive("aarch64".into()), "aarch64"),
        (InstallError::NoChecksum(ARCHIVE.into()), ARCHIVE),
        (InstallError::SizeMismatch, "size"),
        (InstallError::ChecksumMismatch, "checksum"),
        (InstallError::UnsafeEntry("../evil".into()), "../evil"),
        (InstallError::Incomplete, "installer"),
        (InstallError::Installer("denied".into()), "denied"),
        (InstallError::Check(CheckError::Offline), "connection"),
        (InstallError::Io("disk full".into()), "disk full"),
    ];
    for (error, words) in cases {
        let message = error.message();
        assert!(message.contains(words), "{error:?}: {message}");
    }
    for error in [
        InstallError::SizeMismatch,
        InstallError::ChecksumMismatch,
        InstallError::UnsafeEntry("x".into()),
        InstallError::Incomplete,
    ] {
        assert!(
            error.message().contains("Nothing was installed"),
            "{error:?}"
        );
    }
}

#[test]
fn tests_and_simulated_sessions_never_reach_the_network() {
    // `cfg!(test)` alone disables the network; a fixture is the only other source.
    assert!(matches!(
        Source::pick(false),
        Source::Disabled | Source::Fixture(_)
    ));
    let session = Session {
        source: Source::Disabled,
        fixture: None,
        current: v("0.6.0"),
        channel: Channel::User {
            bindir: "/nowhere".into(),
        },
    };
    assert_eq!(session.check(), Err(CheckError::Disabled));
}

#[test]
fn a_fixture_stands_in_for_github_and_the_installer() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = good_archive();
    std::fs::write(dir.path().join(ARCHIVE), &bytes).unwrap();
    std::fs::write(
        dir.path().join("sum"),
        format!("{}  {ARCHIVE}\n", hex(&bytes)),
    )
    .unwrap();
    let spec = serde_json::json!({
        "current": "0.6.0",
        "channel": "package-arch",
        "releases": [{
            "tag_name": "v0.6.1",
            "body": "Faster.",
            "assets": [
                {"name": ARCHIVE, "size": bytes.len(), "url": "https://api.github.com/a/1"},
                {"name": format!("{ARCHIVE}.sha256"), "size": 100, "url": "https://api.github.com/a/2"}
            ]
        }],
        "files": {"https://api.github.com/a/1": ARCHIVE, "https://api.github.com/a/2": "sum"}
    });
    let path = dir.path().join("fixture.json");
    std::fs::write(&path, serde_json::to_vec(&spec).unwrap()).unwrap();
    let fixture = fixture::Fixture::load(&path);
    assert_eq!(fixture.current(), Some(v("0.6.0")));
    assert_eq!(
        fixture.channel(),
        Some(Channel::Package { arch_linux: true })
    );
    let Ok(Outcome::Available(release)) = check(&fixture, None, &v("0.6.0")) else {
        panic!("the fixture offers 0.6.1");
    };
    assert_eq!(release.notes, "Faster.");
    let work = tempfile::tempdir().unwrap();
    let job = Job {
        release: &release,
        current: &v("0.6.0"),
        arch: "x86_64",
        bindir: Path::new("/home/owner/.local/bin"),
        work: work.path(),
    };
    let installed = install::install(&job, &fixture, None, &fixture, &|_| {}).unwrap();
    assert_eq!(
        installed.binary,
        Path::new("/home/owner/.local/bin/peelwell")
    );
    let unreadable = fixture::Fixture::load(&dir.path().join("missing.json"));
    assert!(matches!(
        check(&unreadable, None, &v("0.6.0")),
        Err(CheckError::Failed(_))
    ));
}

#[test]
fn the_launch_check_is_off_unless_turned_on_and_older_settings_still_load() {
    let old: crate::preferences::Settings = serde_json::from_str(r#"{"version":1}"#).unwrap();
    assert!(!old.check_updates_on_launch);
    assert!(!crate::preferences::Settings::default().check_updates_on_launch);
    let on: crate::preferences::Settings =
        serde_json::from_str(r#"{"version":1,"check_updates_on_launch":true}"#).unwrap();
    assert!(on.check_updates_on_launch);
}
