// Only an explicit profile can persist preferences. An empty directory is a
// one-bit marker: creating it is atomic and removal refuses non-empty data.
use super::notifications::QuietMode;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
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
    if inspect(root)? != enabled {
        let path = root.join(MARKER);
        if enabled {
            fs::create_dir(path)?;
        } else {
            fs::remove_dir(path)?;
        }
    }
    inspect(root)
}

pub struct Settings {
    pub quiet: QuietMode,
    root: Option<PathBuf>,
    saved: Mutex<Option<bool>>,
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
            saved: Mutex::new(saved),
        }
    }

    pub fn has_profile(&self) -> bool {
        self.root.is_some()
    }

    pub fn label(&self) -> Option<&'static str> {
        // Never wait on a sibling doing filesystem work.
        let saved = self.saved.try_lock().ok()?;
        Some(match *saved {
            Some(true) => "Startup: Quiet",
            Some(false) => "Startup: Alerts on",
            None => "Profile unavailable. Session only.",
        })
    }

    pub fn save(&self, enabled: bool) -> bool {
        let Some(root) = self.root.as_deref() else {
            return false;
        };
        // Serialize explicit commits. Status reads in ordinary frame updates
        // use try_lock and skip the update until the completion wake.
        let Ok(mut saved) = self.saved.lock() else {
            return false;
        };
        *saved = apply(root, enabled).ok().filter(|&state| state == enabled);
        saved.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::Inbox;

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
        assert_eq!(f.load().label(), Some("Startup: Quiet"));
        assert!(restored.save(false) && restored.save(false));
        assert_eq!(f.load().label(), Some("Startup: Alerts on"));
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
    fn session_only_missing_and_busy_profiles_never_write() {
        assert!(!Settings::load(None).save(true));
        assert!(!Settings::load(Some("relative".into())).save(true));
        let f = Fixture::new("busy");
        let missing = f.0.join("missing");
        assert!(!Settings::load(Some(missing.clone())).save(true));
        assert!(!missing.exists());
        let prefs = f.load();
        let writer = prefs.saved.lock().unwrap();
        assert!(prefs.label().is_none());
        drop(writer);
        assert_eq!(prefs.label(), Some("Startup: Alerts on"));
        assert!(fs::read_dir(&f.0).unwrap().next().is_none());
    }
}
