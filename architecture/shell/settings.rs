// Only an explicit profile can persist preferences. An empty directory is a
// one-bit marker: creating it is atomic and removal refuses non-empty data.
use super::notifications::QuietMode;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
};

const MARKER: &str = "lacksan-quiet-v1";

fn inspect(root: &Path) -> io::Result<bool> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(root.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    if !root.is_absolute() || !root.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = root.join(MARKER);
    let info = match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 {
            // FILE_ATTRIBUTE_REPARSE_POINT
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    if !info.is_dir() || fs::read_dir(path)?.next().is_some() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(true)
}

fn apply(root: &Path, enabled: bool) -> io::Result<bool> {
    let current = inspect(root)?;
    // The simulated monitor build can hold one write inside the disposable
    // fixture. Bound it even if the observer exits without releasing it.
    #[cfg(scope_probe)]
    {
        let hold = root.join("hold-save");
        let start = std::time::Instant::now();
        while hold.try_exists()? {
            if start.elapsed().as_secs() >= 12 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    if current != enabled {
        let path = root.join(MARKER);
        if enabled {
            fs::create_dir(path)?;
        } else {
            fs::remove_dir(path)?;
        }
    }
    inspect(root)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Saved(bool),
    Saving,
    Unavailable,
}
impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Saved(true) => "Startup: Quiet",
            Self::Saved(false) => "Startup: Alerts on",
            Self::Saving => "Saving alert settings...",
            Self::Unavailable => "Profile unavailable. Session only.",
        }
    }
}

pub enum Change {
    Save(bool),
    Reset(u64), // revision displayed when Reset was pressed
}

struct State {
    status: Status,
    writer: Option<thread::JoinHandle<()>>,
}

pub struct Settings {
    pub quiet: QuietMode,
    root: Option<PathBuf>,
    state: Arc<Mutex<State>>,
}

impl Settings {
    pub fn load(root: Option<PathBuf>) -> Self {
        let saved = root.as_deref().and_then(|dir| inspect(dir).ok());
        let quiet = QuietMode::default();
        if saved == Some(true) {
            quiet.set(true);
        }
        Self {
            quiet,
            root,
            state: Arc::new(Mutex::new(State {
                status: saved.map_or(Status::Unavailable, Status::Saved),
                writer: None,
            })),
        }
    }

    pub fn has_profile(&self) -> bool {
        self.root.is_some()
    }

    pub fn status(&self) -> Status {
        self.state.lock().unwrap().status
    }

    pub fn submit(&self, change: Change, wake: impl FnOnce() + Send + 'static) -> bool {
        self.start(change, apply, wake)
    }

    fn start(
        &self,
        change: Change,
        write: impl FnOnce(&Path, bool) -> io::Result<bool> + Send + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) -> bool {
        let Some(root) = self.root.clone() else {
            return false;
        };
        let shared = self.state.clone();
        let quiet = self.quiet.clone();
        // One in-flight write across all displays. The lock protects admission
        // and publication only. Never hold it across storage I/O or a wake.
        let mut state = self.state.lock().unwrap();
        if state.status == Status::Saving {
            return false;
        }
        state.status = Status::Saving;
        let writer = thread::Builder::new()
            .name("alert-settings".into())
            .spawn(move || {
                let target = matches!(change, Change::Save(true));
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write(&root, target)));
                let status = match result {
                    Ok(Ok(actual)) if actual == target => {
                        if let Change::Reset(revision) = change {
                            quiet.reset_if_unchanged(revision);
                        }
                        Status::Saved(actual)
                    }
                    _ => Status::Unavailable,
                };
                shared.lock().unwrap().status = status;
                wake();
            });
        match writer {
            Ok(handle) => {
                state.writer = Some(handle);
                true
            }
            Err(_) => {
                state.status = Status::Unavailable;
                false
            }
        }
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        // Settings belongs to main. All frame pumps have exited by now.
        // Let the last accepted operation finish before the process returns.
        let handle = self.state.lock().unwrap().writer.take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::Inbox;

    use std::{sync::mpsc, time::Duration};
    const WAIT: Duration = Duration::from_secs(5);

    impl Settings {
        fn save(&self, enabled: bool) -> bool {
            let (tx, rx) = mpsc::channel();
            self.submit(Change::Save(enabled), move || tx.send(()).unwrap())
                && rx.recv_timeout(WAIT).is_ok()
                && self.status() == Status::Saved(enabled)
        }
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("preview-{}-{name}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn load(&self) -> Settings {
            Settings::load(Some(self.0.clone()))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn startup_reads_only_and_explicit_save_survives_restart() {
        let f = Fixture::new("restart");
        let prefs = f.load();
        prefs.quiet.set(true);
        assert!(fs::read_dir(&f.0).unwrap().next().is_none());
        assert!(prefs.save(true) && prefs.save(true));
        let restored = f.load();
        let mut inbox = Inbox::default();
        assert!(inbox.sync(&restored.quiet) && inbox.quiet() && inbox.is_empty());
        restored.quiet.set(false);
        assert_eq!(f.load().status(), Status::Saved(true));
        assert!(restored.save(false) && restored.save(false));
        assert_eq!(f.load().status(), Status::Saved(false));
        assert!(fs::read_dir(&f.0).unwrap().next().is_none());
    }

    #[test]
    fn unexpected_file_or_populated_marker_survives_reset() {
        let f = Fixture::new("invalid");
        let path = f.0.join(MARKER);
        fs::write(&path, b"unknown").unwrap();
        let prefs = f.load();
        assert!(!Inbox::default().sync(&prefs.quiet));
        assert!(!prefs.save(true) && !prefs.save(false));
        assert_eq!(fs::read(&path).unwrap(), b"unknown");
        fs::remove_file(&path).unwrap();
        assert!(prefs.save(true));
        fs::write(path.join("foreign"), b"keep").unwrap();
        assert!(!prefs.save(false));
        assert_eq!(fs::read(path.join("foreign")).unwrap(), b"keep");
    }

    #[test]
    fn session_only_and_missing_profiles_never_write() {
        assert!(!Settings::load(None).save(true));
        assert!(!Settings::load(Some("relative".into())).save(true));
        let f = Fixture::new("busy");
        let missing = f.0.join("missing");
        assert!(!Settings::load(Some(missing.clone())).save(true));
        assert!(!missing.exists());
        assert_eq!(f.load().status(), Status::Saved(false));
        assert!(fs::read_dir(&f.0).unwrap().next().is_none());
    }

    #[test]
    fn held_reset_rejects_overlap_and_keeps_newer_live_choice() {
        let f = Fixture::new("held");
        let prefs = f.load();
        assert!(prefs.save(true));
        prefs.quiet.set(true);
        let mut inbox = Inbox::default();
        inbox.sync(&prefs.quiet);
        let (started, begin) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (done, finish) = mpsc::channel();
        assert!(prefs.start(
            Change::Reset(inbox.revision()),
            move |root, enabled| {
                started.send(()).unwrap();
                gate.recv_timeout(WAIT).unwrap();
                apply(root, enabled)
            },
            move || done.send(()).unwrap()
        ));
        begin.recv_timeout(WAIT).unwrap();
        assert_eq!(prefs.status(), Status::Saving);
        assert!(!prefs.submit(Change::Save(true), || panic!("overlapping write")));
        // Off and back on is a distinct preference even with the same final bit.
        assert!(prefs.quiet.set(false) && prefs.quiet.set(true));
        assert!(inbox.sync(&prefs.quiet) && inbox.quiet());
        release.send(()).unwrap();
        finish.recv_timeout(WAIT).unwrap();
        assert_eq!(prefs.status(), Status::Saved(false));
        assert_eq!(f.load().status(), Status::Saved(false));
        assert!(!inbox.sync(&prefs.quiet) && inbox.quiet());
    }

    #[test]
    fn verification_failure_preserves_live_mode_and_allows_retry() {
        let f = Fixture::new("verify");
        let prefs = f.load();
        prefs.quiet.set(true);
        let mut inbox = Inbox::default();
        inbox.sync(&prefs.quiet);
        let (done, finish) = mpsc::channel();
        assert!(prefs.start(
            Change::Reset(inbox.revision()),
            |_, _| Ok(true),
            move || done.send(()).unwrap()
        ));
        finish.recv_timeout(WAIT).unwrap();
        assert_eq!(prefs.status(), Status::Unavailable);
        assert!(!inbox.sync(&prefs.quiet) && inbox.quiet());
        assert!(prefs.save(true));
    }

    #[test]
    fn shutdown_finishes_an_accepted_save() {
        let f = Fixture::new("exit");
        let prefs = f.load();
        let (done, finish) = mpsc::channel();
        assert!(prefs.submit(Change::Save(true), move || done.send(()).unwrap()));
        drop(prefs);
        finish.try_recv().unwrap();
        assert_eq!(f.load().status(), Status::Saved(true));
    }
}
