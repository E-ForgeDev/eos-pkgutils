//! Replace a file in one step, so an interrupted write cannot leave half of it behind.
//!
//! `std::fs::write` truncates first and writes second. Losing power between the two left
//! `etc/pkg/packages.toml` empty, and an empty file parses as "nothing is installed".

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use crate::repo_manager::create_file_nofollow;

/// Write `contents` next to `path`, flush it, then rename it over `path`.
///
/// A reader sees the old file or the complete new one. The temporary name is fixed on purpose:
/// a leftover from an interrupted run is overwritten by the next one instead of piling up.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".new");
    let tmp_path = path.with_file_name(tmp_name);

    let result = (|| {
        let mut file = create_file_nofollow(&tmp_path)?;
        if let Ok(old) = fs::metadata(path) {
            file.set_permissions(old.permissions())?;
        }
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
        return result;
    }
    // The rename itself must reach the disk too. Not every filesystem lets a directory be
    // synced, and the content is already safe either way, so a refusal here is not an error.
    if let Some(dir) = path.parent() {
        let _ = File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("{name}.{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn replaces_the_content_and_leaves_no_temporary_file() {
        let dir = scratch("pkg_test_atomic_ok");
        let path = dir.join("state.toml");
        write_atomic(&path, b"one").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        write_atomic(&path, b"two").unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"two");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640, "the mode of the replaced file must survive");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }

    /// The point of the module: a write that cannot finish must not touch the old content.
    #[test]
    fn a_failed_write_keeps_the_old_content() {
        let dir = scratch("pkg_test_atomic_fail");
        let path = dir.join("state.toml");
        write_atomic(&path, b"old").unwrap();
        // A directory in the place of the temporary file makes the write fail.
        fs::create_dir(dir.join("state.toml.new")).unwrap();

        assert!(write_atomic(&path, b"new").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
    }
}
