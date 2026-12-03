//! Reading release information and files from GitHub, and finding the GitHub sign-in.
//!
//! Transfers go through the system's `curl`, so Peelwell carries no HTTP or TLS stack of its
//! own. The sign-in token reaches `curl` on its standard input as a config line, never on its
//! command line where other processes could read it, and it never appears in an error.

use std::fmt;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

/// The only address a sign-in is sent to.
const API: &str = "https://api.github.com/";
/// What the API answers with JSON.
pub const JSON: &str = "application/vnd.github+json";
/// What makes the API answer an asset's address with the file itself.
pub const BINARY: &str = "application/octet-stream";

/// A GitHub sign-in token. It prints as `Token(…)`, so it can't leak into a log by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// A token, if `text` looks like one: GitHub's tokens are letters, digits and `_`. Anything
    /// else (a stray space, a quote) is refused, so it can't change curl's configuration.
    pub fn new(text: &str) -> Option<Token> {
        let text = text.trim();
        (!text.is_empty()
            && text.len() <= 1024
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')))
        .then(|| Token(text.to_string()))
    }

    fn secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

/// Where a sign-in can come from.
pub trait Credentials {
    /// An environment variable.
    fn var(&self, name: &str) -> Option<String>;
    /// What `gh auth token` prints, when the GitHub CLI is installed and signed in.
    fn gh_token(&self) -> Option<String>;
}

/// The process's environment and the installed GitHub CLI.
pub struct SystemCredentials;

impl Credentials for SystemCredentials {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn gh_token(&self) -> Option<String> {
        let output = Command::new("gh")
            .args(["auth", "token", "--hostname", "github.com"])
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8(output.stdout).ok()
    }
}

/// The first sign-in found: `GITHUB_TOKEN`, then `GH_TOKEN`, then the GitHub CLI's. A source
/// that is empty or holds something that isn't a token is passed over.
pub fn find_token(from: &dyn Credentials) -> Option<Token> {
    ["GITHUB_TOKEN", "GH_TOKEN"]
        .iter()
        .find_map(|name| from.var(name).as_deref().and_then(Token::new))
        .or_else(|| from.gh_token().as_deref().and_then(Token::new))
}

/// One GET request.
pub struct Request<'a> {
    pub url: &'a str,
    pub token: Option<&'a Token>,
    pub accept: &'a str,
}

/// Why a transfer didn't finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// There's no `curl` to make the request.
    NoClient,
    /// The server couldn't be reached: no network, no name lookup, a timeout.
    Offline,
    /// The reply was larger than allowed.
    TooLarge,
    /// Another failure, described briefly (never with the sign-in).
    Failed(String),
}

/// Reads URLs into files.
pub trait Fetch {
    /// Saves the reply's body for `request` in `dest`, reading at most `limit` bytes, and
    /// returns the HTTP status. Redirects are followed; a sign-in is never sent to another host.
    fn fetch(&self, request: &Request<'_>, dest: &Path, limit: u64) -> Result<u16, FetchError>;
}

/// [`Fetch::fetch`] into memory.
pub fn get(
    fetch: &dyn Fetch,
    request: &Request<'_>,
    limit: u64,
) -> Result<(u16, Vec<u8>), FetchError> {
    let dir = tempfile::tempdir().map_err(|e| FetchError::Failed(e.to_string()))?;
    let path = dir.path().join("reply");
    let status = fetch.fetch(request, &path, limit)?;
    let mut body = Vec::new();
    match std::fs::File::open(&path) {
        Ok(file) => {
            file.take(limit + 1)
                .read_to_end(&mut body)
                .map_err(|e| FetchError::Failed(e.to_string()))?;
        }
        // An empty reply leaves no file.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(FetchError::Failed(e.to_string())),
    }
    if body.len() as u64 > limit {
        return Err(FetchError::TooLarge);
    }
    Ok((status, body))
}

/// The system's `curl`.
pub struct Curl;

/// The configuration curl reads from its standard input: the request's headers, the sign-in
/// among them. Only token characters reach it ([`Token::new`]), so nothing can escape a line.
fn curl_config(request: &Request<'_>) -> String {
    let mut config = format!(
        "header = \"Accept: {}\"\nheader = \"User-Agent: Peelwell/{}\"\nheader = \"X-GitHub-Api-Version: 2022-11-28\"\n",
        request.accept,
        env!("CARGO_PKG_VERSION"),
    );
    // The sign-in only ever goes to GitHub's API; curl drops it on a redirect elsewhere.
    if let Some(token) = request.token.filter(|_| request.url.starts_with(API)) {
        config.push_str(&format!(
            "header = \"Authorization: Bearer {}\"\n",
            token.secret()
        ));
    }
    config
}

/// What a curl exit code means. See curl's `EXIT CODES`.
fn curl_failure(code: Option<i32>) -> FetchError {
    match code {
        Some(5 | 6 | 7 | 28 | 35 | 52 | 55 | 56) => FetchError::Offline,
        Some(63) => FetchError::TooLarge,
        Some(code) => FetchError::Failed(format!("curl exit {code}")),
        None => FetchError::Failed("curl was stopped".into()),
    }
}

impl Fetch for Curl {
    fn fetch(&self, request: &Request<'_>, dest: &Path, limit: u64) -> Result<u16, FetchError> {
        if !request.url.starts_with("https://") {
            return Err(FetchError::Failed("not an https address".into()));
        }
        let mut child = Command::new("curl")
            .args([
                "--silent",
                "--show-error",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "15",
                "--max-time",
                "900",
                "--max-filesize",
            ])
            .arg(limit.to_string())
            .arg("--output")
            .arg(dest)
            .args(["--write-out", "%{http_code}", "--config", "-", "--"])
            .arg(request.url)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => FetchError::NoClient,
                _ => FetchError::Failed(e.to_string()),
            })?;
        let config = curl_config(request);
        let wrote = child
            .stdin
            .take()
            .map(|mut stdin| stdin.write_all(config.as_bytes()));
        let output = child
            .wait_with_output()
            .map_err(|e| FetchError::Failed(e.to_string()))?;
        if let Some(Err(e)) = wrote {
            return Err(FetchError::Failed(e.to_string()));
        }
        if !output.status.success() {
            return Err(curl_failure(output.status.code()));
        }
        let status = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u16>()
            .map_err(|_| FetchError::Failed("no HTTP status".into()))?;
        if std::fs::metadata(dest).is_ok_and(|m| m.len() > limit) {
            return Err(FetchError::TooLarge);
        }
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_never_prints() {
        let token = Token::new("ghp_secret123").unwrap();
        assert_eq!(format!("{token:?}"), "Token(…)");
        assert!(!format!("{:?}", Some(&token)).contains("secret"));
    }

    #[test]
    fn only_token_characters_reach_curls_configuration() {
        assert!(Token::new("ghp_abc\"\nheader = \"X: y").is_none());
        assert!(Token::new("has space").is_none());
        assert!(Token::new("   ").is_none());
        assert_eq!(Token::new(" gho_abc123\n").unwrap().secret(), "gho_abc123");
        let token = Token::new("github_pat_11AB").unwrap();
        let config = curl_config(&Request {
            url: "https://api.github.com/",
            token: Some(&token),
            accept: JSON,
        });
        assert!(config.contains("header = \"Authorization: Bearer github_pat_11AB\"\n"));
        assert_eq!(config.lines().count(), 4);
        let anonymous = curl_config(&Request {
            url: "https://api.github.com/",
            token: None,
            accept: JSON,
        });
        assert!(!anonymous.contains("Authorization"));
        let elsewhere = curl_config(&Request {
            url: "https://example.com/peelwell.tar.gz",
            token: Some(&token),
            accept: BINARY,
        });
        assert!(!elsewhere.contains("Authorization"));
    }

    #[test]
    fn curl_exit_codes_say_what_went_wrong() {
        assert_eq!(curl_failure(Some(6)), FetchError::Offline);
        assert_eq!(curl_failure(Some(28)), FetchError::Offline);
        assert_eq!(curl_failure(Some(63)), FetchError::TooLarge);
        assert_eq!(
            curl_failure(Some(22)),
            FetchError::Failed("curl exit 22".into())
        );
    }
}
