//! Takes over the data from when the app was called Nyaa Downloader.

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::Value;

/// Moves `old` to `new`, unless that was done before or there is nothing to move.
pub fn take_over(old: &Path, new: &Path) -> Result<()> {
    if new.exists() {
        return Ok(());
    }
    // Until everything in it is right it has another name, so that an interrupted move is finished next time.
    let halfway = new.with_extension("moving");
    if !halfway.exists() {
        if !old.exists() {
            return Ok(());
        }
        std::fs::create_dir_all(new.parent().context("No folder for the data")?)?;
        // Windows refuses this while the old app has a file open there.
        std::fs::rename(old, &halfway).context(
            "Could not take over your settings and downloads from Nyaa Downloader. If it is still open, close it and try again",
        )?;
    }
    correct(&halfway, old, new).context("Could not take over your downloads from Nyaa Downloader")?;
    std::fs::rename(&halfway, new).context("Could not take over your settings and downloads from Nyaa Downloader")?;
    if let Some(folder) = old.parent() {
        let _ = std::fs::remove_dir(folder); // only works if it is empty
    }
    Ok(())
}

/// Streams are kept in the data folder, and are listed with their full path.
fn correct(folder: &Path, old: &Path, new: &Path) -> Result<()> {
    let (old, new) = (old.to_string_lossy(), new.to_string_lossy());
    for name in ["library.json", "history.json"] {
        let file = folder.join(name);
        // A damaged file is dealt with, and reported, when it is loaded.
        let Some(mut value) = std::fs::read(&file).ok().and_then(|t| serde_json::from_slice(&t).ok()) else { continue };
        if correct_json(&mut value, &old, &new) {
            replace(&file, &serde_json::to_vec_pretty(&value)?)?;
        }
    }
    let Ok(torrents) = std::fs::read_dir(folder.join("torrents")) else { return Ok(()) };
    for file in torrents {
        let file = file?.path();
        if file.extension().is_some_and(|e| e == "resume")
            && let Some(data) = correct_resume(&std::fs::read(&file)?, &old, &new)
        {
            replace(&file, &data)?;
        }
    }
    Ok(())
}

fn replace(file: &Path, data: &[u8]) -> Result<()> {
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    Ok(std::fs::rename(&tmp, file)?)
}

/// `None` if the path is not in `old`.
fn moved(path: &str, old: &str, new: &str) -> Option<String> {
    let rest = path.strip_prefix(old)?;
    (rest.is_empty() || rest.starts_with(['\\', '/'])).then(|| format!("{new}{rest}"))
}

/// Returns whether anything changed.
fn correct_json(value: &mut Value, old: &str, new: &str) -> bool {
    let each = |v: &mut Value| correct_json(v, old, new);
    match value {
        Value::String(s) => match moved(s, old, new) {
            Some(path) => {
                *s = path;
                true
            }
            None => false,
        },
        Value::Array(list) => list.iter_mut().fold(false, |any, v| each(v) | any),
        Value::Object(map) => map.values_mut().fold(false, |any, v| each(v) | any),
        _ => false,
    }
}

/// libtorrent writes texts as their length in bytes, a colon and the text itself.
fn correct_resume(data: &[u8], old: &str, new: &str) -> Option<Vec<u8>> {
    const KEY: &[u8] = b"9:save_path";
    let start = data.windows(KEY.len()).position(|w| w == KEY)? + KEY.len();
    let colon = start + data[start..].iter().position(|b| *b == b':')?;
    let length: usize = std::str::from_utf8(&data[start..colon]).ok()?.parse().ok()?;
    let end = (colon + 1).checked_add(length)?;
    let path = moved(std::str::from_utf8(data.get(colon + 1..end)?).ok()?, old, new)?;
    Some([&data[..start], format!("{}:{path}", path.len()).as_bytes(), &data[end..]].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_once_and_corrects_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let (old, new) = (tmp.path().join("old/data"), tmp.path().join("new/data"));
        take_over(&old, &new).unwrap();
        assert!(!new.exists() && !new.parent().unwrap().exists(), "nothing to move");

        std::fs::create_dir_all(old.join("torrents")).unwrap();
        let inside = old.join("streaming").join("é.mkv");
        let list = serde_json::json!([{ "path": inside, "position": 5.5 }, { "path": "D:\\Films\\a.mkv" }]);
        std::fs::write(old.join("library.json"), list.to_string()).unwrap();
        std::fs::write(old.join("history.json"), "{damaged").unwrap();
        let resume = |path: &str| format!("d4:name1:x9:save_path{}:{path}5:totali1ee", path.len());
        std::fs::write(old.join("torrents/a.resume"), resume(&inside.to_string_lossy())).unwrap();
        std::fs::write(old.join("torrents/b.resume"), resume("D:\\Films")).unwrap();

        // Still open in the old app.
        let open = std::fs::File::create(old.join("lock")).unwrap();
        assert!(take_over(&old, &new).is_err());
        assert!(old.join("library.json").exists() && !new.exists());
        drop(open);

        take_over(&old, &new).unwrap();
        let now = new.join("streaming").join("é.mkv");
        let read = |name: &str| std::fs::read_to_string(new.join(name)).unwrap();
        let list: Value = serde_json::from_str(&read("library.json")).unwrap();
        assert_eq!(list, serde_json::json!([{ "path": now, "position": 5.5 }, { "path": "D:\\Films\\a.mkv" }]));
        assert_eq!(read("torrents/a.resume"), resume(&now.to_string_lossy()));
        assert_eq!((read("torrents/b.resume"), read("history.json")), (resume("D:\\Films"), "{damaged".into()));
        assert!(!old.parent().unwrap().exists());

        // A later old folder is left alone, and an interrupted move is finished.
        std::fs::create_dir_all(&old).unwrap();
        take_over(&old, &new).unwrap();
        assert!(old.exists());
        std::fs::rename(&new, new.with_extension("moving")).unwrap();
        take_over(&old, &new).unwrap();
        assert!(new.join("library.json").exists() && old.exists());
        assert!(moved("C:\\old\\database", "C:\\old\\data", "x").is_none());
    }
}
