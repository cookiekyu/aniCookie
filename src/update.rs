//! Finds newer versions among the releases on GitHub, and puts one in place of the running program.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/cookiekyu/aniCookie/releases/latest";
const PAGES: &str = "https://github.com/cookiekyu/aniCookie/releases";
/// The name of the program in a release.
const FILE: &str = "anicookie.exe";
const MAX_SIZE: u64 = 300 * 1024 * 1024;

/// The program to start once this one has closed.
pub static RESTART: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    url: String,
    size: u64,
    /// In lower case.
    sha256: String,
}

impl Update {
    /// The page that says what is new.
    pub fn page(&self) -> String {
        format!("{PAGES}/tag/v{}", self.version)
    }
}

#[derive(Clone)]
pub struct Updater {
    agent: ureq::Agent,
    api: String,
    /// Where the program has to be downloaded from.
    files: String,
}

impl Updater {
    pub fn new() -> Self {
        Self::at(LATEST, &format!("{PAGES}/download/"))
    }

    pub fn at(api: &str, files: &str) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_global(Some(Duration::from_secs(30 * 60)))
            .https_only(api.starts_with("https:"))
            .user_agent(concat!("anicookie/", env!("CARGO_PKG_VERSION")))
            .build();
        Self { agent: config.into(), api: api.into(), files: files.into() }
    }

    /// The latest release, if it is newer than `current`.
    pub fn check(&self, current: &str) -> Result<Option<Update>> {
        let request = self.agent.get(&self.api).config().timeout_global(Some(Duration::from_secs(30))).build();
        let mut answer = match request.header("Accept", "application/vnd.github+json").call() {
            Ok(a) => a,
            Err(ureq::Error::StatusCode(404)) => return Ok(None), // there is no release
            Err(ureq::Error::StatusCode(403 | 429)) => bail!("GitHub is limiting requests. Try again in an hour"),
            Err(ureq::Error::StatusCode(code)) => bail!("GitHub answered with error {code}"),
            Err(e) => return Err(e).context("Could not reach GitHub"),
        };
        let mut text = Vec::new();
        answer.body_mut().as_reader().take(4 << 20).read_to_end(&mut text)?;
        self.read(&serde_json::from_slice(&text)?, current)
    }

    fn read(&self, release: &Value, current: &str) -> Result<Option<Update>> {
        let version = release["tag_name"].as_str().unwrap_or_default().trim_start_matches('v');
        let new = numbers(version).with_context(|| format!("The latest release has an odd version: {version}"))?;
        if Some(new) <= numbers(current) {
            return Ok(None);
        }
        let file = release["assets"].as_array().into_iter().flatten().find(|a| a["name"] == FILE);
        let file = file.with_context(|| format!("Version {version} has no {FILE}"))?;
        let url = file["browser_download_url"].as_str().unwrap_or_default();
        ensure!(url.starts_with(&self.files), "Unexpected download address: {url}");
        let size = file["size"].as_u64().filter(|s| (1..=MAX_SIZE).contains(s)).context("The new version has an odd size")?;
        let sha256 = file["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).filter(|d| d.len() == 64);
        let sha256 = sha256.context("GitHub gave no checksum for the new version")?.to_lowercase();
        Ok(Some(Update { version: version.into(), url: url.into(), size, sha256 }))
    }

    /// Downloads the new version, checks it and puts it in place of `program`, which may be running.
    pub fn install(&self, update: &Update, program: &Path, mut progress: impl FnMut(f32)) -> Result<()> {
        let mut answer = self.agent.get(&update.url).call().context("Could not download the new version")?;
        let mut body = answer.body_mut().as_reader().take(update.size + 1);
        let mut data = Vec::with_capacity(update.size as usize + 1);
        let mut shown = 0;
        while body.by_ref().take(1 << 18).read_to_end(&mut data).context("The download was interrupted")? > 0 {
            let percent = data.len() as u64 * 100 / update.size;
            if percent > shown {
                shown = percent;
                progress(percent as f32 / 100.0);
            }
        }
        ensure!(
            data.len() as u64 == update.size && sha256(&data)? == update.sha256 && data.starts_with(b"MZ"),
            "The download is damaged, so it was not installed. Try again"
        );
        replace(program, &data)
    }
}

/// `1.2.3` as numbers that can be compared.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let all: Vec<u32> = version.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    all.try_into().ok()
}

fn sha256(data: &[u8]) -> Result<String> {
    let mut hash = [0u8; 32];
    let length = u32::try_from(data.len())?;
    let status = unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), length, hash.as_mut_ptr(), hash.len() as u32)
    };
    ensure!(status == 0, "Windows could not check the download ({status:#x})");
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

fn beside(program: &Path, ending: &str) -> PathBuf {
    let mut name: OsString = program.into();
    name.push(ending);
    name.into()
}

/// Windows does not let a running program be overwritten, but it can be renamed.
fn replace(program: &Path, data: &[u8]) -> Result<()> {
    let (new, old) = (beside(program, ".new"), beside(program, ".old"));
    let folder = program.parent().unwrap_or(program).display();
    if let Err(e) = std::fs::write(&new, data) {
        let _ = std::fs::remove_file(&new);
        return Err(e).with_context(|| format!("Could not save the new version in {folder}"));
    }
    std::fs::rename(program, &old).with_context(|| format!("Could not replace the program in {folder}"))?;
    if let Err(e) = std::fs::rename(&new, program) {
        std::fs::rename(&old, program).with_context(|| format!("The update failed. Your program is now called {}", old.display()))?;
        return Err(e).with_context(|| format!("Could not replace the program in {folder}"));
    }
    Ok(())
}

/// Removes what an update left behind. The old program may take a moment to close.
pub fn clean_up(program: &Path) {
    let left = [beside(program, ".old"), beside(program, ".new")];
    for _ in 0..20 {
        for file in &left {
            let _ = std::fs::remove_file(file);
        }
        if !left.iter().any(|f| f.exists()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// Stands in for GitHub with a release of `version`. Returns the updater that asks it.
    pub fn stand_in(version: &str, file: &'static [u8], checksum: Option<&str>) -> Updater {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let sum = checksum.map_or_else(|| sha256(file).unwrap(), str::to_owned);
        let release = json!({ "tag_name": format!("v{version}"), "assets": [
            { "name": "THIRD-PARTY-NOTICES.txt" },
            { "name": FILE, "size": file.len(), "digest": format!("sha256:{sum}"), "browser_download_url": format!("{address}/files/{FILE}") },
        ]});
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut reader = BufReader::new(stream.unwrap());
                let lines: Vec<String> = reader.by_ref().lines().map_while(|l| l.ok().filter(|l| !l.is_empty())).collect();
                let body = if lines[0].contains("/files/") { file.to_vec() } else { release.to_string().into_bytes() };
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let mut stream = reader.into_inner();
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
            }
        });
        Updater::at(&format!("{address}/latest"), &format!("{address}/files/"))
    }

    #[test]
    fn only_newer_versions() {
        let updater = stand_in("0.10.0", b"MZ new", None);
        assert_eq!(updater.check("0.9.9").unwrap().unwrap().version, "0.10.0");
        assert_eq!(updater.check("0.10.0").unwrap(), None);
        assert_eq!(updater.check("1.0.0").unwrap(), None);
    }

    #[test]
    fn refuses_what_is_not_right() {
        let updater = Updater::new();
        let release = |url: &str, digest: Value| {
            json!({ "tag_name": "v9.0.0", "assets": [{ "name": FILE, "size": 5, "digest": digest, "browser_download_url": url }] })
        };
        let (good, sum) = (format!("{PAGES}/download/v9.0.0/{FILE}"), json!(format!("sha256:{}", "a".repeat(64))));
        assert!(updater.read(&release(&good, sum.clone()), "0.1.0").unwrap().is_some());
        assert!(updater.read(&release("https://example.com/anicookie.exe", sum.clone()), "0.1.0").is_err());
        assert!(updater.read(&release(&good, Value::Null), "0.1.0").is_err());
        assert!(updater.read(&json!({ "tag_name": "v9.0.0", "assets": [] }), "0.1.0").is_err());
        assert!(updater.read(&json!({ "tag_name": "nightly" }), "0.1.0").is_err());
    }

    #[test]
    fn replaces_a_running_program() {
        let tmp = tempfile::tempdir().unwrap();
        let program = tmp.path().join("my anicookie.exe");
        // Any program that keeps running for a while.
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &program).unwrap();
        let before = std::fs::read(&program).unwrap();
        let mut running = std::process::Command::new(&program).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();

        let damaged = stand_in("9.0.0", b"MZ new", Some(&"0".repeat(64)));
        let update = damaged.check(VERSION).unwrap().unwrap();
        assert!(damaged.install(&update, &program, |_| {}).unwrap_err().to_string().contains("damaged"));
        assert!(std::fs::read(&program).unwrap() == before, "untouched");

        let updater = stand_in("9.0.0", b"MZ new", None);
        let mut last = 0.0;
        updater.install(&updater.check(VERSION).unwrap().unwrap(), &program, |p| last = p).unwrap();
        assert_eq!((std::fs::read(&program).unwrap(), last), (b"MZ new".to_vec(), 1.0));
        assert!(running.try_wait().unwrap().is_none(), "still running");

        let path = program.clone();
        let cleaning = std::thread::spawn(move || clean_up(&path));
        std::thread::sleep(Duration::from_millis(200));
        running.kill().unwrap();
        cleaning.join().unwrap();
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1, "nothing is left behind");
    }

    #[test]
    #[ignore = "needs the network"]
    fn live_downloads_the_latest_release() {
        let tmp = tempfile::tempdir().unwrap();
        let program = tmp.path().join(FILE);
        std::fs::write(&program, "old").unwrap();
        let updater = Updater::new();
        let update = updater.check("0.0.1").unwrap().unwrap();
        updater.install(&update, &program, |_| {}).unwrap();
        assert_eq!(std::fs::metadata(&program).unwrap().len(), update.size);
    }
}
