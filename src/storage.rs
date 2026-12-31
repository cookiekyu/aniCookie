//! How much room files take, and how much is left on a drive.

use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, Prefix};

use windows_sys::Win32::Storage::FileSystem::{GetCompressedFileSizeW, GetDiskFreeSpaceExW, INVALID_FILE_SIZE};

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// Room left for you on the drive that `path` is on, or will be on, and the size of that drive.
pub fn space(path: &Path) -> Option<(u64, u64)> {
    let folder = path.ancestors().find(|p| p.is_dir())?;
    let folder = wide(&folder.join("")); // ends in a backslash, which network folders need
    let (mut free, mut all) = (0, 0);
    let ok = unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), &mut free, &mut all, std::ptr::null_mut()) };
    (ok != 0).then_some((free, all))
}

/// What a file really takes. A video that is still arriving has its full length from the start,
/// but the missing parts take no room. 0 if there is no such file.
pub fn on_disk(path: &Path) -> u64 {
    // This form of the path has no limit on its length.
    let Ok(path) = path.canonicalize() else { return 0 };
    let mut high = 0;
    let low = unsafe { GetCompressedFileSizeW(wide(&path).as_ptr(), &mut high) };
    if low == INVALID_FILE_SIZE && std::io::Error::last_os_error().raw_os_error() != Some(0) {
        return 0;
    }
    u64::from(high) << 32 | u64::from(low)
}

/// Everything in a folder and the folders in it. Links are not followed.
pub fn folder(path: &Path) -> u64 {
    let entries = std::fs::read_dir(path).into_iter().flatten().flatten();
    entries
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => folder(&e.path()),
            Ok(t) if t.is_file() => on_disk(&e.path()),
            _ => 0,
        })
        .sum()
}

/// For example `C:`.
pub fn drive(path: &Path) -> String {
    match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => format!("{}:", letter.to_ascii_uppercase() as char),
            _ => p.as_os_str().to_string_lossy().into_owned(),
        },
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_files_and_drives() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        for name in ["one", "a/two", "a/b/three"] {
            std::fs::write(dir.path().join(name), vec![1; 100_000]).unwrap();
        }
        let one = on_disk(&dir.path().join("one"));
        assert!(one > 0 && one <= 200_000, "{one}");
        assert_eq!(folder(dir.path()), 3 * one);
        assert_eq!((on_disk(&dir.path().join("missing")), folder(&dir.path().join("missing"))), (0, 0));

        let (free, all) = space(dir.path()).unwrap();
        assert!(free > 0 && all > free && space(&dir.path().join("not/there/yet")).is_some());
        assert_eq!(space(Path::new("relative-and-missing")), None);
        assert_eq!((drive(Path::new("c:\\x")), drive(Path::new("\\\\?\\D:\\x"))), ("C:".into(), "D:".into()));
    }
}
