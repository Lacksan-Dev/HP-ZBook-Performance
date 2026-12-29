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

// Only the simulated monitor build recognizes fixture gates.
#[cfg(scope_probe)]
fn hold(root: &Path, name: &str) -> io::Result<()> {
    let gate = root.join(name);
    let start = std::time::Instant::now();
    while gate.try_exists()? {
        if start.elapsed().as_secs() >= 12 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(std::time::Duration::from_millis(5));
    }
    Ok(())
}

fn apply(root: &Path, enabled: bool) -> io::Result<bool> {
    let current = inspect(root)?;
    #[cfg(scope_probe)]
    hold(root, "hold-save")?;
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
    Loading,
    Saved(bool),
    Saving,
    Unavailable,
}
impl Status {
    pub fn busy(self) -> bool {
        matches!(self, Self::Loading | Self::Saving)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Saved(true) => "Startup: Quiet",
            Self::Saved(false) => "Startup: Alerts on",
            Self::Loading => "Loading alert settings...",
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
    loaded: Option<Box<dyn FnOnce() + Send>>,
    writer: Option<thread::JoinHandle<()>>,
}

pub struct Settings {
    pub quiet: QuietMode,
    pub contrast: std::sync::atomic::AtomicBool,
    root: Option<PathBuf>,
    state: Arc<Mutex<State>>,
}

impl Settings {
    pub fn load(root: Option<PathBuf>) -> Self {
        Self::with_reader(root, |path| {
            #[cfg(scope_probe)]
            hold(path, "hold-load")?;
            inspect(path)
        })
    }

    fn with_reader(
        root: Option<PathBuf>,
        read: impl FnOnce(&Path) -> io::Result<bool> + Send + 'static,
    ) -> Self {
        let prefs = Self {
            quiet: QuietMode::default(),
            contrast: Default::default(),
            root,
            state: Arc::new(Mutex::new(State {
                status: Status::Unavailable,
                loaded: None,
                writer: None,
            })),
        };
        let Some(path) = prefs.root.clone() else {
            return prefs;
        };
        let shared = prefs.state.clone();
        let quiet = prefs.quiet.clone();
        shared.lock().unwrap().status = Status::Loading;
        let load = move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&path)));
            let wake = {
                let mut state = shared.lock().unwrap();
                state.status = match result {
                    Ok(Ok(value)) => {
                        if value {
                            quiet.restore_if_untouched();
                        }
                        Status::Saved(value)
                    }
                    _ => Status::Unavailable,
                };
                state.loaded.take()
            };
            if let Some(wake) = wake {
                wake();
            }
        };
        if cfg!(sync_profile) {
            // Disposable comparison build with the former startup barrier.
            load();
        } else if thread::Builder::new()
            .name("alert-profile".into())
            .spawn(load)
            .is_err()
        {
            prefs.state.lock().unwrap().status = Status::Unavailable;
        }
        prefs
    }

    // Registration races with completion. The caller syncs immediately
    // afterwards. In monitor mode one callback wakes the whole session.
    pub fn on_loaded(&self, wake: impl FnOnce() + Send + 'static) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.status != Status::Loading {
            return false;
        }
        state.loaded = Some(Box::new(wake));
        true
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
        if state.status.busy() {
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
        let handle = {
            let mut state = self.state.lock().unwrap();
            // Read-only work can outlive the windows. Discard its wake target.
            state.loaded.take();
            state.writer.take()
        };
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
        fn ready(root: Option<PathBuf>) -> Self {
            let prefs = Self::load(root);
            let (tx, rx) = mpsc::channel();
            if prefs.on_loaded(move || tx.send(()).unwrap()) {
                rx.recv_timeout(WAIT).unwrap();
            }
            assert_ne!(prefs.status(), Status::Loading);
            prefs
        }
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
            Settings::ready(Some(self.0.clone()))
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
        assert!(!Settings::ready(Some("relative".into())).save(true));
        let f = Fixture::new("busy");
        let missing = f.0.join("missing");
        assert!(!Settings::ready(Some(missing.clone())).save(true));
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

    #[cfg(not(sync_profile))]
    #[test]
    fn held_read_protects_live_overrides_and_blocks_writes() {
        for touched in [false, true] {
            let (release, gate) = mpsc::channel();
            let (done, finish) = mpsc::channel();
            let prefs = Settings::with_reader(Some(PathBuf::new()), move |_| {
                gate.recv_timeout(WAIT).unwrap();
                Ok(true)
            });
            assert!(prefs.on_loaded(move || done.send(()).unwrap()));
            assert_eq!(prefs.status(), Status::Loading);
            assert!(!prefs.submit(Change::Reset(0), || panic!("early reset")));
            assert!(!prefs.submit(Change::Save(false), || panic!("early save")));
            if touched {
                assert!(prefs.quiet.set(true) && prefs.quiet.set(false));
            }
            release.send(()).unwrap();
            finish.recv_timeout(WAIT).unwrap();
            let mut inbox = Inbox::default();
            assert!(inbox.sync(&prefs.quiet));
            assert_eq!(inbox.quiet(), !touched);
            assert_eq!(prefs.status(), Status::Saved(true));
            assert!(!prefs.on_loaded(|| panic!("late wake")));
        }
    }

    #[cfg(not(sync_profile))]
    #[test]
    fn closing_while_reading_discards_the_wake_without_waiting() {
        let (release, gate) = mpsc::channel();
        let (done, finish) = mpsc::channel();
        let (closed, dropped) = mpsc::channel();
        let prefs = Settings::with_reader(Some(PathBuf::new()), move |_| {
            gate.recv_timeout(WAIT).unwrap();
            Ok(false)
        });
        assert!(prefs.on_loaded(move || done.send(()).unwrap()));
        let handle = thread::spawn(move || {
            drop(prefs);
            closed.send(()).unwrap();
        });
        dropped.recv_timeout(WAIT).unwrap();
        assert_eq!(finish.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        release.send(()).unwrap();
        handle.join().unwrap();
    }

    #[test]
    fn failed_startup_preserves_session_and_supports_retry() {
        let f = Fixture::new("read-failure");
        let prefs = Settings::with_reader(Some(f.0.clone()), |_| {
            Err(io::ErrorKind::PermissionDenied.into())
        });
        let (done, finish) = mpsc::channel();
        if prefs.on_loaded(move || done.send(()).unwrap()) {
            finish.recv_timeout(WAIT).unwrap();
        }
        assert_eq!(prefs.status(), Status::Unavailable);
        assert!(prefs.quiet.set(true));
        assert!(prefs.save(true));
        assert_eq!(f.load().status(), Status::Saved(true));
    }
}
