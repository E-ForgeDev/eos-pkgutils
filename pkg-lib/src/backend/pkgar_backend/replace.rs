//! Which files an upgrade writes, keeps and removes.
//!
//! `pkgar::Transaction::replace` is documented to spare files that were changed locally, but it
//! compares the file on disk with the *new* package. Only a file that already had the new content
//! passed, so an upgrade recorded the new version and left every changed file as it was. Here the
//! comparison is with the version that was installed.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use pkgar::ext::EntryExt;
use pkgar_core::Entry;

use crate::backend::{wrap_io_err, Error};

/// Hash the way pkgar does: the content of a file, the target of a symlink. `None` if absent.
fn hash_on_disk(path: &Path) -> Result<Option<[u8; 32]>, Error> {
    let kind = match fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).map_err(wrap_io_err!(path, "Reading metadata")),
    };
    if kind.is_symlink() {
        let target = fs::read_link(path).map_err(wrap_io_err!(path, "Reading link"))?;
        return Ok(Some(blake3::hash(target.as_os_str().as_bytes()).into()));
    }
    let file = File::open(path).map_err(wrap_io_err!(path, "Opening"))?;
    let mut hasher = blake3::Hasher::new();
    hasher
        .update_reader(file)
        .map_err(wrap_io_err!(path, "Hashing"))?;
    Ok(Some(hasher.finalize().into()))
}

/// The files `pkg` itself put on disk, with every content they may have right now.
#[derive(Default)]
pub(super) struct Installed(HashMap<PathBuf, Vec<([u8; 32], u32)>>);

impl Installed {
    pub fn add(&mut self, entries: Vec<Entry>) -> Result<(), Error> {
        for entry in entries {
            let mode = entry.mode().map_err(pkgar::Error::from)?.bits();
            let path = entry.check_path()?.to_path_buf();
            let known = self.0.entry(path).or_default();
            known.push((entry.blake3().into(), mode));
        }
        Ok(())
    }

    fn is_ours(&self, path: &Path, hash: &[u8; 32]) -> bool {
        self.0
            .get(path)
            .is_some_and(|known| known.iter().any(|(h, _)| h == hash))
    }

    /// Leave only the entries that have to be written, and return the paths kept as they are
    /// because somebody changed them.
    pub fn changed(
        &self,
        root: &Path,
        entries: Vec<Entry>,
    ) -> Result<(Vec<Entry>, Vec<PathBuf>), Error> {
        let mut write = Vec::new();
        let mut kept = Vec::new();
        for entry in entries {
            let path = entry.check_path()?;
            let new: [u8; 32] = entry.blake3().into();
            let mode = entry.mode().map_err(pkgar::Error::from)?.bits();
            match hash_on_disk(&root.join(path))? {
                Some(hash) if hash == new => {
                    // Same content; a different mode still has to be applied.
                    let known = self.0.get(path);
                    if !known.is_some_and(|k| k.iter().all(|(_, m)| *m == mode)) {
                        write.push(entry);
                    }
                }
                Some(hash) if !self.is_ours(path, &hash) => kept.push(path.to_path_buf()),
                _ => write.push(entry),
            }
        }
        Ok((write, kept))
    }

    /// Remove the files that no package of this run provides. One that was changed stays.
    pub fn remove_obsolete(
        &self,
        root: &Path,
        provided: &HashSet<PathBuf>,
    ) -> Result<usize, Error> {
        let mut removed = 0;
        for path in self.0.keys().filter(|path| !provided.contains(*path)) {
            let target = root.join(path);
            if hash_on_disk(&target)?.is_some_and(|hash| self.is_ours(path, &hash)) {
                fs::remove_file(&target).map_err(wrap_io_err!(&target, "Removing file"))?;
                removed += 1;
            }
        }
        Ok(removed)
    }
}
