// Folder copies are all-or-skip per selected root. Create an exclusive sibling,
// populate it, then publish it without merging into a concurrent destination.
use super::{checked, ordinary, Progress};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

const MAX_DEPTH: usize = 64;

pub(super) struct Entry {
    pub(super) relative: PathBuf,
    pub(super) directory: bool,
}

fn checkpoint(progress: &Progress) -> io::Result<()> {
    if progress.stop.load(Ordering::Relaxed) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

// Plan before writing. Parents precede children, including empty directories.
// The shared budget bounds traversal across a whole multi-selection.
pub(super) fn plan(
    source: &Path,
    remaining: &mut usize,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut pending = vec![(PathBuf::new(), 0)];
    while let Some((parent, depth)) = pending.pop() {
        check()?;
        for child in fs::read_dir(source.join(&parent))? {
            check()?;
            if *remaining == 0 || depth >= MAX_DEPTH {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            *remaining -= 1;
            let child = child?;
            let meta = child.metadata()?;
            if !ordinary(&meta) || !(meta.is_dir() || meta.is_file()) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let relative = parent.join(child.file_name());
            if meta.is_dir() {
                pending.push((relative.clone(), depth + 1));
            }
            entries.push(Entry {
                relative,
                directory: meta.is_dir(),
            });
        }
    }
    Ok(entries)
}

fn staging(dest: &Path, target: &Path) -> io::Result<PathBuf> {
    static ID: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..32 {
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let path = dest.join(format!(".lacksan-{}-{id}.partial", std::process::id()));
        if path.as_os_str().eq_ignore_ascii_case(target.as_os_str()) {
            continue;
        }
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("Staging unavailable"))
}

#[cfg(windows)]
pub(super) fn publish(staged: &Path, target: &Path) -> io::Result<()> {
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileW(existing: *const u16, new: *const u16) -> i32;
    }
    // Same parent on the same volume. MoveFileW fails if the target exists.
    if unsafe { MoveFileW(crate::wide(staged).as_ptr(), crate::wide(target).as_ptr()) } == 0 {
        let error = io::Error::last_os_error();
        if fs::symlink_metadata(target).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn publish(staged: &Path, target: &Path) -> io::Result<()> {
    // Portable fixture only. The Windows build uses the exclusive move above.
    if fs::symlink_metadata(target).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(staged, target)
}

fn discard(staged: &Path, created: &[Entry]) -> io::Result<()> {
    // Never recursively delete a destination. An unexpected extra entry
    // prevents removal and surfaces an error instead.
    for entry in created.iter().rev() {
        let path = staged.join(&entry.relative);
        if entry.directory {
            fs::remove_dir(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    fs::remove_dir(staged)
}

pub(super) fn copy_folder(
    source: &Path,
    target: &Path,
    remaining: &mut usize,
    progress: &Progress,
    copy: &mut impl FnMut(&Path, &Path, &AtomicBool) -> io::Result<()>,
    finish: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let dest = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if dest.starts_with(source) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let entries = plan(source, remaining, || checkpoint(progress))?;
    checkpoint(progress)?;
    let staged = staging(dest, target)?;
    let mut completed = 0;
    let result = (|| {
        for entry in &entries {
            checkpoint(progress)?;
            let from = checked(source, &source.join(&entry.relative), entry.directory)?;
            let to = staged.join(&entry.relative);
            if entry.directory {
                fs::create_dir(&to)?;
            } else {
                copy(&from, &to, &progress.stop)?;
            }
            completed += 1;
            progress.children.store(completed, Ordering::Relaxed);
        }
        checkpoint(progress)?;
        finish(&staged)
    })();
    progress.children.store(0, Ordering::Relaxed);
    if result.is_err() {
        discard(&staged, &entries[..completed])?;
    }
    result
}
