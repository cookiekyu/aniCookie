//! Your AniList account: signing in, and what still has to be sent to your list.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows_sys::Win32::Foundation::{LocalFree, SYSTEMTIME};
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

use crate::library::Video;
use crate::titles::{Guess, guess};

pub const REGISTER_PAGE: &str = "https://anilist.co/settings/developer";
/// Shows the code to copy, for apps without a website of their own.
pub const REDIRECT: &str = "https://anilist.co/api/v2/oauth/pin";

/// A video you finished. Only its names are kept, because a stream's file is deleted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Watched {
    pub file: String,
    pub group: String,
}

impl Watched {
    pub fn guess(&self) -> Guess {
        guess(&Video { path: self.file.clone().into(), group: self.group.clone(), ..Default::default() })
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub app_id: String,
    /// Kept when AniList ends the sign-in, so finished videos still wait for the next one.
    pub name: String,
    /// The code, encrypted by Windows for this user, as hexadecimal digits.
    secret: String,
    pub waiting: Vec<Watched>,
    #[serde(skip)]
    token: String,
    #[serde(skip)]
    file: PathBuf,
}

impl Account {
    /// Also returns a message when an existing file could not be used.
    pub fn load(file: PathBuf) -> (Self, Option<String>) {
        let (mut account, problem) = match std::fs::read_to_string(&file) {
            Ok(text) => match serde_json::from_str::<Self>(&text) {
                Ok(a) => (a, None),
                Err(e) => {
                    let _ = std::fs::rename(&file, file.with_extension("damaged.json"));
                    (Self::default(), Some(format!("The AniList sign-in was damaged. Sign in again under Settings: {e}")))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Self::default(), None),
            Err(e) => (Self::default(), Some(format!("Could not read the AniList sign-in: {e}"))),
        };
        account.file = file;
        // Fails for a file copied from another PC or user: that only means signing in again.
        account.token = open(&account.secret).unwrap_or_default();
        (account, problem)
    }

    pub fn save(&self) -> Result<()> {
        let tmp = self.file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)
            .and_then(|()| std::fs::rename(&tmp, &self.file))
            .context("Could not save the AniList account")
    }

    pub fn token(&self) -> Option<&str> {
        Some(self.token.as_str()).filter(|t| !t.is_empty())
    }

    /// Whether finished videos should be sent, now or after signing in again.
    pub fn is_linked(&self) -> bool {
        !self.name.is_empty()
    }

    pub fn sign_in(&mut self, name: String, token: String) -> Result<()> {
        if name != self.name {
            self.waiting.clear(); // watched while someone else was signed in
        }
        self.secret = seal(&token)?;
        (self.name, self.token) = (name, token);
        self.save()
    }

    /// AniList no longer accepts the code.
    pub fn expire(&mut self) -> Result<()> {
        self.token.clear();
        self.secret.clear();
        self.save()
    }

    pub fn sign_out(&mut self) -> Result<()> {
        self.name.clear();
        self.waiting.clear();
        self.expire()
    }
}

/// Where you allow the app to change your list.
pub fn sign_in_page(app_id: &str) -> Option<String> {
    let id = app_id.trim();
    let is_id = !id.is_empty() && id.chars().all(|c| c.is_ascii_digit());
    is_id.then(|| format!("https://anilist.co/api/v2/oauth/authorize?client_id={id}&response_type=token"))
}

/// Tidies a pasted code. `None` if it cannot be one.
pub fn read_code(text: &str) -> Option<String> {
    let code: String = text.split_whitespace().collect();
    let fits = code.len() > 20 && code.chars().all(|c| c.is_ascii_alphanumeric() || "-_.~+/=".contains(c));
    fits.then_some(code)
}

/// Runs one of Windows' two data protection calls, which work the same way round.
fn protect(data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len().try_into()?, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let (none, flags) = (std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN);
    // SAFETY: `input` points at `data`, which is only read; the other pointers may be null.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, none, std::ptr::null(), std::ptr::null(), std::ptr::null(), flags, &mut output)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), flags, &mut output)
        }
    };
    if ok == 0 || output.pbData.is_null() {
        bail!("Windows could not protect the AniList sign-in: {}", std::io::Error::last_os_error());
    }
    // SAFETY: on success Windows hands over `cbData` bytes, to be freed with `LocalFree`.
    unsafe {
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

fn seal(token: &str) -> Result<String> {
    Ok(protect(token.as_bytes(), true)?.iter().map(|b| format!("{b:02x}")).collect())
}

fn open(secret: &str) -> Option<String> {
    let bytes = secret.as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok());
    let bytes = bytes.collect::<Option<Vec<u8>>>().filter(|b| !b.is_empty())?;
    String::from_utf8(protect(&bytes, false).ok()?).ok()
}

/// Year, month and day where you are.
fn today() -> (u16, u16, u16) {
    let mut t = SYSTEMTIME::default();
    // SAFETY: it only fills in the structure.
    unsafe { GetLocalTime(&mut t) };
    (t.wYear, t.wMonth, t.wDay)
}

/// What finishing an episode means for a list.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// The list already says this, or more.
    Nothing,
    /// The show does not have this episode, so it is probably numbered differently.
    NoSuchEpisode,
    Change { arguments: String, progress: u32, completed: bool },
}

/// Only ever moves a list forward. `media` is AniList's answer about the show, with your entry in it.
pub fn step(media: &Value, episode: Option<u32>) -> Step {
    let number = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    let total = number(&media["episodes"]).filter(|n| *n > 0);
    let single = total == Some(1) || media["format"] == "MOVIE";
    let Some(episode) = (if single { Some(1) } else { episode }).filter(|e| *e > 0) else { return Step::NoSuchEpisode };
    let aired = number(&media["nextAiringEpisode"]["episode"]).map(|next| next.saturating_sub(1));
    if [total, aired].into_iter().flatten().any(|last| episode > last) && !single {
        return Step::NoSuchEpisode;
    }

    let entry = &media["mediaListEntry"];
    let status = entry["status"].as_str().unwrap_or("");
    let before = number(&entry["progress"]).unwrap_or(0);
    let completed = single || total == Some(episode);
    if status == "COMPLETED" || (episode <= before && !completed) {
        return Step::Nothing;
    }
    let progress = episode.max(before);
    let again = status == "REPEATING";
    let state = if completed { "COMPLETED" } else if again { "REPEATING" } else { "CURRENT" };
    let mut arguments = format!("status:{state},progress:{progress}");
    if again && completed {
        arguments += &format!(",repeat:{}", number(&entry["repeat"]).unwrap_or(0) + 1);
    }
    let (year, month, day) = today();
    let date = format!("{{year:{year},month:{month},day:{day}}}");
    let unset = |key: &str| entry[key]["year"].is_null();
    if episode == 1 && before == 0 && !again && unset("startedAt") {
        arguments += &format!(",startedAt:{date}");
    }
    if completed && unset("completedAt") {
        arguments += &format!(",completedAt:{date}");
    }
    Step::Change { arguments, progress, completed }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_moves_a_list_forward() {
        let show = |entry: Value| json!({ "episodes": 12, "format": "TV", "mediaListEntry": entry });
        let change = |media: &Value, episode| match step(media, episode) {
            Step::Change { arguments, .. } => arguments,
            other => format!("{other:?}"),
        };
        let first = change(&show(Value::Null), Some(1));
        assert!(first.starts_with("status:CURRENT,progress:1,startedAt:{year:20"), "{first}");
        assert_eq!(change(&show(Value::Null), Some(5)), "status:CURRENT,progress:5", "the start is not known");
        for status in ["PLANNING", "PAUSED", "DROPPED", "CURRENT"] {
            assert_eq!(change(&show(json!({ "status": status, "progress": 3 })), Some(4)), "status:CURRENT,progress:4");
        }
        let watching = show(json!({ "status": "CURRENT", "progress": 8 }));
        assert_eq!(step(&watching, Some(8)), Step::Nothing);
        assert_eq!(step(&watching, Some(2)), Step::Nothing);
        assert!(change(&watching, Some(12)).starts_with("status:COMPLETED,progress:12,completedAt:{"));
        assert_eq!(step(&show(json!({ "status": "COMPLETED", "progress": 12 })), Some(3)), Step::Nothing);

        // Watching it again.
        let dated = |progress| json!({ "status": "REPEATING", "progress": progress, "repeat": 1, "completedAt": { "year": 2020 } });
        assert_eq!(change(&show(dated(0)), Some(1)), "status:REPEATING,progress:1");
        assert_eq!(change(&show(dated(11)), Some(12)), "status:COMPLETED,progress:12,repeat:2");

        // Numbered on from an earlier season, not aired yet, or unknown.
        assert_eq!(step(&show(Value::Null), Some(29)), Step::NoSuchEpisode);
        assert_eq!(step(&show(Value::Null), Some(0)), Step::NoSuchEpisode);
        assert_eq!(step(&show(Value::Null), None), Step::NoSuchEpisode);
        let airing = json!({ "episodes": null, "format": "TV", "nextAiringEpisode": { "episode": 6 } });
        assert_eq!(step(&airing, Some(6)), Step::NoSuchEpisode);
        assert_eq!(change(&airing, Some(5)), "status:CURRENT,progress:5");
        // The number in a film's name is not an episode.
        assert!(change(&json!({ "episodes": 1, "format": "MOVIE" }), Some(3)).starts_with("status:COMPLETED,progress:1"));
        assert!(change(&json!({ "episodes": null, "format": "MOVIE" }), None).starts_with("status:COMPLETED,progress:1"));
    }

    #[test]
    fn keeps_the_code_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("account.json");
        let code = "abcDEF123.abcDEF123-abc_DEF";
        assert_eq!(read_code(&format!("  {code}\n")).as_deref(), Some(code));
        assert!(read_code("hello").is_none() && read_code("this is <not> a code at all, sorry").is_none());
        assert!(sign_in_page("12&x=1").is_none() && sign_in_page("").is_none());
        assert!(sign_in_page(" 123 ").unwrap().ends_with("client_id=123&response_type=token"));

        let (mut a, problem) = Account::load(file.clone());
        assert!(problem.is_none() && a.token().is_none() && !a.is_linked());
        a.sign_in("Someone".into(), code.into()).unwrap();
        a.waiting.push(Watched { file: "Show - 01.mkv".into(), group: "Show".into() });
        a.save().unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains(&code[..8]));

        let (mut a, _) = Account::load(file.clone());
        assert_eq!((a.token(), a.waiting.len()), (Some(code), 1));
        a.expire().unwrap();
        let (mut a, _) = Account::load(file.clone());
        assert!(a.token().is_none() && a.is_linked() && a.waiting.len() == 1);
        a.sign_out().unwrap();
        assert!(!a.is_linked() && a.waiting.is_empty());
        std::fs::write(&file, "{oops").unwrap();
        assert!(Account::load(file).1.is_some());
    }
}
