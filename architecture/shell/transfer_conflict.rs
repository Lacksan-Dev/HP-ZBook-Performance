// One decision per paste. Number only the top-level name. The underlying
// exclusive copy or move remains authoritative when another writer races us.
use super::{Progress, LIMIT};
use std::{
    collections::HashSet,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Skip,
    KeepBoth,
    Cancel,
}

pub(super) struct Conflicts<'a, F> {
    files: &'a [PathBuf],
    reserved: Option<HashSet<OsString>>,
    ask: F,
    choice: Option<Choice>,
    remaining: usize,
}

fn occupied(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true), // Includes dangling links.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn numbered(path: &Path, directory: bool, index: usize) -> OsString {
    let mut name = if directory {
        path.file_name()
    } else {
        path.file_stem()
    }
    .expect("checked file name")
    .to_owned();
    name.push(format!(" ({index})"));
    if !directory {
        if let Some(extension) = path.extension() {
            name.push(".");
            name.push(extension);
        }
    }
    name
}

impl<'a, F: FnMut() -> Choice> Conflicts<'a, F> {
    pub(super) fn new(files: &'a [PathBuf], ask: F) -> Self {
        Self {
            files,
            reserved: None,
            ask,
            choice: None,
            remaining: LIMIT,
        }
    }

    fn resolve(&mut self, progress: &Progress) -> io::Result<()> {
        match *self.choice.get_or_insert_with(&mut self.ask) {
            Choice::KeepBoth => Ok(()),
            Choice::Skip => Err(io::ErrorKind::AlreadyExists.into()),
            Choice::Cancel => {
                progress.stop.store(true, Ordering::Relaxed);
                Err(io::ErrorKind::Interrupted.into())
            }
        }
    }

    // Avoid building an entire tree when the user will skip it.
    pub(super) fn before_folder(&mut self, target: &Path, progress: &Progress) -> io::Result<()> {
        if occupied(target)? {
            self.resolve(progress)?;
        }
        Ok(())
    }

    pub(super) fn place(
        &mut self,
        target: &Path,
        directory: bool,
        progress: &Progress,
        mut create: impl FnMut(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut candidate = target.to_path_buf();
        let mut index = 1;
        loop {
            if progress.stop.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if !occupied(&candidate)? {
                match create(&candidate) {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                    Ok(()) => {
                        progress.published(&candidate);
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                }
            }
            self.resolve(progress)?;
            // A duplicate should avoid taking another selected item's original
            // name. Defer the set allocation until the first conflict.
            let reserved = self.reserved.get_or_insert_with(|| {
                self.files
                    .iter()
                    .filter_map(|p| p.file_name())
                    .map(|n| n.to_ascii_lowercase())
                    .collect()
            });
            loop {
                if progress.stop.load(Ordering::Relaxed) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                self.remaining = self
                    .remaining
                    .checked_sub(1)
                    .ok_or_else(|| io::Error::other("Duplicate name limit"))?;
                index += 1;
                let name = numbered(target, directory, index);
                if !reserved.contains(&name.to_ascii_lowercase()) {
                    candidate = target.with_file_name(name);
                    break;
                }
            }
        }
    }
}
