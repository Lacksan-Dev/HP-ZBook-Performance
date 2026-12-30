// A private, per-frame copy shelf. The opt-in root is a trusted disposable
// fixture, not a security boundary against concurrent directory substitution.
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

const LIMIT: usize = 4096;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Report {
    copied: usize,
    skipped: usize,
    failed: usize,
    cancelled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Ready(usize),
    SelectFiles,
    TooMany,
    Running(usize, usize),
    Stopping,
    Done(Report),
    Failed,
}

impl Stage {
    pub fn label(self) -> String {
        match self {
            Self::Ready(n) => format!("{n} ready to paste"),
            Self::SelectFiles => "Select files first".into(),
            Self::TooMany => format!("Limit: {LIMIT} files"),
            Self::Running(i, n) => format!("Copying {i}/{n}"),
            Self::Stopping => "Stopping copy".into(),
            Self::Done(r) if r.cancelled => format!("Stopped, {} copied", r.copied),
            Self::Done(r) if r.failed > 0 => format!("{} copied, {} failed", r.copied, r.failed),
            Self::Done(r) if r.skipped > 0 => format!("{} copied, {} skipped", r.copied, r.skipped),
            Self::Done(r) => format!("{} copied", r.copied),
            Self::Failed => "Copy failed".into(),
        }
    }
}

#[derive(Default)]
struct Progress {
    stop: AtomicBool,
    processed: AtomicUsize,
}

fn ordinary(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        } // FILE_ATTRIBUTE_REPARSE_POINT
    }
    !meta.is_symlink()
}

// Validate each component on the worker, including after a folder was renamed.
// Resolve the root once at startup. Never rebase the shelf on the current visit.
fn checked(root: &Path, path: &Path, directory: bool) -> io::Result<PathBuf> {
    let reject = || io::Error::from(io::ErrorKind::InvalidInput);
    let relative = path.strip_prefix(root).map_err(|_| reject())?;
    let mut current = root.to_owned();
    if !ordinary(&fs::symlink_metadata(root)?) {
        return Err(reject());
    }
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err(reject());
        };
        current.push(name);
        if !ordinary(&fs::symlink_metadata(&current)?) {
            return Err(reject());
        }
    }
    let meta = fs::symlink_metadata(&current)?;
    let expected = if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    if !expected || !ordinary(&meta) {
        return Err(reject());
    }
    let resolved = current.canonicalize()?;
    if !resolved.starts_with(root) {
        return Err(reject());
    }
    Ok(resolved)
}

fn batch(
    root: &Path,
    files: &[PathBuf],
    dest: &Path,
    progress: &Progress,
    mut copy: impl FnMut(&Path, &Path, &AtomicBool) -> io::Result<()>,
) -> io::Result<Report> {
    let dest = checked(root, dest, true)?;
    let mut report = Report::default();
    for (i, file) in files.iter().enumerate() {
        if progress.stop.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        let result = checked(root, file, false).and_then(|source| {
            let name = source.file_name().ok_or(io::ErrorKind::InvalidInput)?;
            let target = dest.join(name);
            // Skip even dangling links. The copy primitive independently
            // enforces exclusive creation if a name appears after this check.
            match fs::symlink_metadata(&target) {
                Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
            copy(&source, &target, &progress.stop)
        });
        match result {
            Ok(()) => report.copied += 1,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => report.skipped += 1,
            Err(e)
                if e.kind() == io::ErrorKind::Interrupted
                    && progress.stop.load(Ordering::Relaxed) =>
            {
                report.cancelled = true;
                break;
            }
            Err(_) => report.failed += 1,
        }
        progress.processed.store(i + 1, Ordering::Relaxed);
    }
    Ok(report)
}

#[cfg(windows)]
pub mod native {
    use super::*;
    use crate::{wide, SetTimer, H};
    use std::{path::Prefix, sync::Arc, thread::JoinHandle};

    const TIMER: usize = 4;
    type Callback =
        extern "system" fn(i64, i64, i64, i64, u32, u32, H, H, *const AtomicBool) -> u32;
    #[link(name = "kernel32")]
    extern "system" {
        fn CopyFileExW(
            from: *const u16,
            to: *const u16,
            callback: Callback,
            data: *const AtomicBool,
            cancel: *mut i32,
            flags: u32,
        ) -> i32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn KillTimer(hwnd: H, id: usize) -> i32;
    }

    extern "system" fn progress(
        _: i64,
        _: i64,
        _: i64,
        _: i64,
        _: u32,
        _: u32,
        _: H,
        _: H,
        data: *const AtomicBool,
    ) -> u32 {
        // CopyFileExW calls synchronously while the worker owns the Arc.
        // PROGRESS_CANCEL asks Windows to remove the incomplete destination.
        unsafe { (*data).load(Ordering::Relaxed) as u32 }
    }

    pub(super) fn copy_new(from: &Path, to: &Path, stop: &AtomicBool) -> io::Result<()> {
        let ok = unsafe {
            CopyFileExW(
                wide(from).as_ptr(),
                wide(to).as_ptr(),
                progress,
                stop,
                std::ptr::null_mut(),
                1,
            )
        }; // COPY_FILE_FAIL_IF_EXISTS
        if ok != 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() == Some(1235) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Err(e)
    }

    struct Job {
        progress: Arc<Progress>,
        worker: JoinHandle<io::Result<Report>>,
    }
    impl Job {
        fn stop(&self) {
            self.progress.stop.store(true, Ordering::Relaxed);
        }
    }

    pub struct Shelf {
        base: PathBuf,
        root: PathBuf,
        files: Vec<PathBuf>,
        job: Option<Job>,
        stage: Option<Stage>,
    }

    impl Shelf {
        pub fn new(base: &Path) -> Option<Self> {
            let Some(Component::Prefix(p)) = base.components().next() else {
                return None;
            };
            let Prefix::Disk(letter) = p.kind() else {
                return None;
            };
            let drive = [letter as u16, 58, 92, 0];
            if unsafe { GetDriveTypeW(drive.as_ptr()) } != 3
                || !base.is_absolute()
                || base.parent().is_none()
            {
                return None;
            }
            let root = base.canonicalize().ok()?;
            if !root.is_dir()
                || root.parent().is_none()
                || !matches!(root.components().next(), Some(Component::Prefix(p)) if p.kind()==Prefix::VerbatimDisk(letter))
            {
                return None;
            }
            Some(Self {
                base: base.to_owned(),
                root,
                files: vec![],
                job: None,
                stage: None,
            })
        }

        pub fn dismiss(&mut self) {
            if self.job.is_none() {
                self.stage = None;
            }
        }
        pub fn cancel(&mut self) -> bool {
            if let Some(job) = &self.job {
                job.stop();
                self.stage = Some(Stage::Stopping);
                return true;
            }
            false
        }

        pub fn stage(
            &mut self,
            paths: &[PathBuf],
            count: usize,
            indices: impl FnOnce() -> Vec<usize>,
        ) {
            if self.job.is_some() {
                return;
            }
            self.files.clear();
            self.stage = Some(if count == 0 {
                Stage::SelectFiles
            } else if count > LIMIT {
                Stage::TooMany
            } else {
                // Reject the entire request if any source lies outside the lab.
                for index in indices() {
                    let Some(relative) = paths
                        .get(index)
                        .and_then(|p| p.strip_prefix(&self.base).ok())
                    else {
                        break;
                    };
                    self.files.push(self.root.join(relative));
                }
                if self.files.len() != count {
                    self.files.clear();
                    Stage::Failed
                } else {
                    Stage::Ready(count)
                }
            });
        }

        pub fn paste(&mut self, frame: H, dest: &Path) {
            if self.job.is_some() {
                return;
            }
            self.stage = Some(Stage::Failed);
            if self.files.is_empty() {
                self.stage = Some(Stage::SelectFiles);
                return;
            }
            let Ok(relative) = dest.strip_prefix(&self.base) else {
                return;
            };
            let dest = self.root.join(relative);
            let files = self.files.clone();
            let root = self.root.clone();
            let progress = Arc::new(Progress::default());
            let shared = progress.clone();
            // Refuse to start without a way to poll the worker. One fixed-rate
            // timer bounds UI traffic independently of file or chunk count.
            if unsafe { SetTimer(frame, TIMER, 50, 0) } == 0 {
                return;
            }
            let worker = std::thread::Builder::new().spawn(move || {
                #[cfg(load_probe)]
                crate::gate(frame, &dest, true);
                batch(&root, &files, &dest, &shared, copy_new)
            });
            match worker {
                Ok(worker) => self.job = Some(Job { progress, worker }),
                Err(_) => unsafe {
                    KillTimer(frame, TIMER);
                },
            }
        }

        pub fn poll(&mut self, frame: H) -> Option<Stage> {
            if let Some(job) = &self.job {
                if !job.worker.is_finished() {
                    return Some(if job.progress.stop.load(Ordering::Relaxed) {
                        Stage::Stopping
                    } else {
                        Stage::Running(
                            job.progress.processed.load(Ordering::Relaxed),
                            self.files.len(),
                        )
                    });
                }
                unsafe {
                    KillTimer(frame, TIMER);
                }
                let result = self.job.take().unwrap().worker.join();
                self.stage = Some(match result {
                    Ok(Ok(report)) => Stage::Done(report),
                    _ => Stage::Failed,
                });
            }
            self.stage
        }
    }
    impl Drop for Shelf {
        fn drop(&mut self) {
            if let Some(job) = self.job.take() {
                job.stop();
                let _ = job.worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static ID: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "copy-{}-{}-{}",
                std::process::id(),
                ID.fetch_add(1, Ordering::Relaxed),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&dir).unwrap();
            fs::create_dir(dir.join("out")).unwrap();
            Self(dir.canonicalize().unwrap())
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[cfg(windows)]
    use super::native::copy_new;
    #[cfg(not(windows))]
    fn copy_new(src: &Path, dst: &Path, _: &AtomicBool) -> io::Result<()> {
        let mut input = fs::File::open(src)?;
        let mut output = fs::File::create_new(dst)?;
        io::copy(&mut input, &mut output).map(|_| ())
    }
    #[test]
    fn mixed_batch_retains_conflicts_and_continues_after_missing_source() {
        let f = Fixture::new();
        let dest = f.0.join("out");
        let files = ["missing", "out", "conflict", "東京.txt"].map(|s| f.0.join(s));
        fs::write(&files[2], b"input").unwrap();
        fs::write(dest.join("conflict"), b"keep").unwrap();
        fs::write(&files[3], b"hello").unwrap();
        let progress = Progress::default();
        let r = batch(&f.0, &files, &dest, &progress, copy_new).unwrap();
        assert_eq!(
            r,
            Report {
                copied: 1,
                skipped: 1,
                failed: 2,
                cancelled: false
            }
        );
        assert_eq!(progress.processed.load(Ordering::Relaxed), 4);
        assert_eq!(fs::read(dest.join("conflict")).unwrap(), b"keep");
        assert_eq!(fs::read(dest.join("東京.txt")).unwrap(), b"hello");
        assert_eq!(
            batch(&f.0, &files, &dest, &progress, copy_new)
                .unwrap()
                .copied,
            0
        );
    }
    #[test]
    fn concurrent_creator_wins_without_truncation() {
        let f = Fixture::new();
        let src = f.0.join("a");
        fs::write(&src, b"input").unwrap();
        let dest = f.0.join("out");
        let r = batch(
            &f.0,
            &[src],
            &dest,
            &Progress::default(),
            |from, to, stop| {
                fs::write(to, b"winner")?;
                copy_new(from, to, stop)
            },
        )
        .unwrap();
        assert_eq!(r.skipped, 1);
        assert_eq!(fs::read(dest.join("a")).unwrap(), b"winner");
    }
    #[test]
    fn stop_retains_completed_files_and_prevents_next_write() {
        let f = Fixture::new();
        let files = ["a", "b"].map(|s| f.0.join(s));
        for file in &files {
            fs::write(file, b"data").unwrap();
        }
        let dest = f.0.join("out");
        let r = batch(
            &f.0,
            &files,
            &dest,
            &Progress::default(),
            |from, to, stop| {
                copy_new(from, to, stop)?;
                stop.store(true, Ordering::Relaxed);
                Ok(())
            },
        )
        .unwrap();
        assert!(r.cancelled);
        assert_eq!(r.copied, 1);
        assert!(dest.join("a").exists() && !dest.join("b").exists());
    }
    #[test]
    fn reject_parent_components_and_other_trees() {
        let f = Fixture::new();
        let other = Fixture::new();
        assert!(checked(&f.0, &other.0, true).is_err());
        let mut parent = f.0.join("out").into_os_string();
        parent.push(std::path::MAIN_SEPARATOR_STR);
        parent.push("..");
        assert!(checked(&f.0, Path::new(&parent), true).is_err());
        assert!(checked(&f.0, &f.0, false).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn reject_nested_link_even_if_target_inside() {
        let f = Fixture::new();
        let link = f.0.join("redirect");
        std::os::unix::fs::symlink(f.0.join("out"), &link).unwrap();
        assert!(checked(&f.0, &link, true).is_err());
    }
}
