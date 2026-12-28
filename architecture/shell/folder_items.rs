// Keep directory hints only for the icon surface. Read them from the directory
// entries on the worker, so painting never has to probe each path.
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub static DESKTOP: OnceLock<PathBuf> = OnceLock::new();
pub const GRID_LIMIT: usize = 512;

#[derive(Default, Debug, PartialEq)]
pub struct Listing {
    pub paths: Vec<PathBuf>,
    pub folders: HashSet<PathBuf>,
}
pub fn read(path: &Path, mut check: impl FnMut() -> io::Result<()>) -> io::Result<Listing> {
    let mut listing = Listing::default();
    let desktop = DESKTOP.get().is_some_and(|p| p == path);
    check()?;
    for entry in path.read_dir()? {
        check()?;
        let entry = entry?;
        let name = entry.path();
        if desktop
            && listing.paths.len() < GRID_LIMIT
            && entry.file_type().is_ok_and(|t| t.is_dir())
        {
            listing.folders.insert(name.clone());
        }
        listing.paths.push(name);
    }
    check()?;
    if listing.paths.len() > GRID_LIMIT {
        listing.folders.clear();
    }
    listing.paths.sort_unstable();
    Ok(listing)
}

#[cfg(test)]
impl From<Vec<PathBuf>> for Listing {
    fn from(paths: Vec<PathBuf>) -> Self {
        Self {
            paths,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_hints_follow_the_fixture_and_discard_cancelled_reads() {
        let dir = std::env::temp_dir().join(format!("grid-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let folder = dir.join("A.exe");
        let file = dir.join("B.lnk");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, b"").unwrap();
        let plain = read(&dir, || Ok(())).unwrap();
        assert!(plain.folders.is_empty());
        DESKTOP.set(dir.clone()).unwrap();
        let icons = read(&dir, || Ok(())).unwrap();
        assert_eq!(plain.paths, icons.paths);
        assert_eq!(icons.paths, [folder.clone(), file]);
        assert_eq!(icons.folders, HashSet::from([folder]));
        let mut calls = 0;
        let result = read(&dir, || {
            calls += 1;
            if calls == 3 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }
}
