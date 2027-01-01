// Keep directory hints only for the icon surface. Read them from the directory
// entries on the worker, so painting never has to probe each path.
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub struct Desktop {
    pub personal: PathBuf,
    pub public: Option<PathBuf>,
}
pub static DESKTOP: OnceLock<Desktop> = OnceLock::new();

pub fn desktop(path: &Path) -> Option<&'static Desktop> {
    DESKTOP.get().filter(|d| d.personal == path)
}
pub fn shared(path: &Path) -> Option<&'static Path> {
    desktop(path)?.public.as_deref().filter(|p| *p != path)
}
pub const GRID_LIMIT: usize = 512;

#[derive(Default, Debug, PartialEq)]
pub struct Listing {
    // Only explicit companion navigation can bind a new drop destination.
    #[cfg(windows)]
    pub drop_target: Option<std::sync::Arc<crate::transfer::native::DropTarget>>,
    pub paths: Vec<PathBuf>,
    pub folders: HashSet<PathBuf>,
    pub public_unavailable: bool,
    // Even an invisible public item may reappear after a personal rename.
    pub shadowed: bool,
}
// Match names across roots using Windows ordinal case rules. Keep the original
// OsString and absolute path for display, selection and activation.
#[cfg(windows)]
fn key(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.file_name().unwrap_or_default().encode_wide().collect()
}
#[cfg(windows)]
fn compare(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    #[link(name = "kernel32")]
    extern "system" {
        fn CompareStringOrdinal(a: *const u16, na: i32, b: *const u16, nb: i32, ignore: i32)
            -> i32;
    }
    match unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) }
    {
        1 => std::cmp::Ordering::Less,
        2 => std::cmp::Ordering::Equal,
        3 => std::cmp::Ordering::Greater,
        _ => a.cmp(b),
    }
}
#[cfg(not(windows))]
fn key(path: &Path) -> Vec<u16> {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_uppercase()
        .encode_utf16()
        .collect()
}
#[cfg(not(windows))]
fn compare(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    a.cmp(b)
}

fn scan(
    path: &Path,
    hints: bool,
    personal_names: &[Vec<u16>],
    check: &mut impl FnMut() -> io::Result<()>,
) -> io::Result<Listing> {
    let mut listing = Listing::default();
    check()?;
    for entry in path.read_dir()? {
        check()?;
        let entry = entry?;
        let name = entry.path();
        if !personal_names.is_empty() {
            let name_key = key(&name);
            if personal_names
                .binary_search_by(|a| compare(a, &name_key))
                .is_ok()
            {
                listing.shadowed = true;
                continue;
            }
        }
        if hints && listing.paths.len() < GRID_LIMIT && entry.file_type().is_ok_and(|t| t.is_dir())
        {
            listing.folders.insert(name.clone());
        }
        listing.paths.push(name);
    }
    check()?;
    Ok(listing)
}

fn listing(
    path: &Path,
    icons: bool,
    public: Option<&Path>,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<Listing> {
    let mut rows = scan(path, icons, &[], &mut check)?;
    if let Some(root) = public {
        // Only personal names suppress a public row. Keep distinct entries
        // within either root, including case-sensitive directory contents.
        let mut names: Vec<_> = rows.paths.iter().map(|p| key(p)).collect();
        names.sort_unstable_by(|a, b| compare(a, b));
        match scan(root, rows.paths.len() < GRID_LIMIT, &names, &mut check) {
            Ok(extra) => {
                rows.shadowed = extra.shadowed;
                rows.paths.extend(extra.paths);
                rows.folders.extend(extra.folders);
                // Full paths would sort by source directory first.
                rows.paths
                    .sort_unstable_by(|a, b| a.file_name().cmp(&b.file_name()));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
            Err(_) => {
                // Publish only complete sources. The watcher retries the public root.
                rows.public_unavailable = true;
                rows.paths.sort_unstable();
            }
        }
    } else {
        rows.paths.sort_unstable();
    }
    if rows.paths.len() > GRID_LIMIT {
        rows.folders = HashSet::new();
    }
    check()?;
    Ok(rows)
}
pub fn read(path: &Path, check: impl FnMut() -> io::Result<()>) -> io::Result<Listing> {
    listing(path, desktop(path).is_some(), shared(path), check)
}

// Single-root listings are sorted by full path. Insert the replacement
// before removing the source so a failed native allocation leaves it intact.
#[derive(Debug, PartialEq)]
pub struct RowMove {
    pub source: usize,
    pub insert: usize,
    pub remove: usize,
    pub selected: usize,
}

impl RowMove {
    // Move only the affected range, keeping the allocation and every
    // unaffected path intact. The item count stays constant throughout.
    pub fn apply(&self, rows: &mut [PathBuf], new: &Path) {
        rows[self.source] = new.to_owned();
        if self.source < self.selected {
            rows[self.source..=self.selected].rotate_left(1);
        } else if self.source > self.selected {
            rows[self.selected..=self.source].rotate_right(1);
        }
    }
}

pub fn rename_row(rows: &[PathBuf], folder: &Path, old: &Path, new: &Path) -> Option<RowMove> {
    if old.parent() != Some(folder) || new.parent() != Some(folder) {
        return None;
    }
    let from = rows.binary_search_by(|p| p.as_path().cmp(old)).ok()?;
    let insert = rows.binary_search_by(|p| p.as_path().cmp(new)).err()?;
    Some(row_move(from, insert))
}

// Merged desktops sort by display name. Public entries can share a label
// under ordinal case folding. Any change in membership requires a rescan.
pub fn grid_move(rows: &[PathBuf], folder: &Path, old: &Path, new: &Path) -> Option<RowMove> {
    if rows.len() > GRID_LIMIT || old.parent() != Some(folder) || new.parent() != Some(folder) {
        return None;
    }
    let from = rows.iter().position(|p| p == old)?;
    let target = key(new);
    if rows.iter().any(|p| compare(&key(p), &target).is_eq()) {
        return None;
    }
    let insert = rows.partition_point(|p| p.file_name() < new.file_name());
    Some(row_move(from, insert))
}

fn row_move(from: usize, insert: usize) -> RowMove {
    RowMove {
        source: from,
        insert,
        remove: from + usize::from(insert <= from),
        selected: insert - usize::from(from < insert),
    }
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
    fn row_moves_match_a_full_sort_in_both_directions() {
        let root = Path::new("fixture");
        let items: Vec<_> = ["A", "C", "E", "G"].map(|name| root.join(name)).into();
        for old in &items {
            for name in ["0", "B", "D", "F", "Z", "東京"] {
                let new = root.join(name);
                let plan = rename_row(&items, root, old, &new).unwrap();
                let mut control = items.clone();
                control[items.binary_search(old).unwrap()] = new.clone();
                control.sort_unstable();
                assert_eq!(&items[plan.source], old);
                let mut actual = items.clone();
                actual.insert(plan.insert, new.clone());
                assert_eq!(&actual.remove(plan.remove), old);
                let mut snapshot = items.clone();
                plan.apply(&mut snapshot, &new);
                assert_eq!(snapshot, control);
                assert_eq!(actual, control);
                assert_eq!(actual[plan.selected], new);
            }
        }
    }

    #[test]
    fn large_reports_retain_storage_and_match_full_sort() {
        let root = Path::new("fixture");
        for size in [1024, 2048, 16384] {
            let rows: Vec<_> = (0..size).map(|i| root.join(format!("M{i:05}"))).collect();
            for (source, name) in [
                (0, "Zulu"),
                (size - 1, "Alpha"),
                (size / 2, "M00003a"),
                (0, "M00000a"),
                (1, "東京"),
            ] {
                let new = root.join(name);
                let mut expected = rows.clone();
                expected[source] = new.clone();
                expected.sort_unstable();
                let mut actual = rows.clone();
                let storage = actual.as_ptr();
                let plan = rename_row(&rows, root, &rows[source], &new).unwrap();
                plan.apply(&mut actual, &new);
                assert_eq!(storage, actual.as_ptr());
                assert_eq!(actual[plan.selected], new);
                assert!(actual == expected);
            }
        }
    }

    #[test]
    fn ambiguous_or_unrelated_changes_require_a_scan() {
        let root = Path::new("fixture");
        let a = root.join("A");
        let b = root.join("B");
        let c = root.join("C");
        let rows = [a.clone(), b.clone()];
        for (old, new) in [
            (&c, &a),
            (&a, &b),
            (&a, &a),
            (&a, &PathBuf::from("other/C")),
        ] {
            assert_eq!(rename_row(&rows, root, old, new), None);
        }
        assert_eq!(rename_row(&rows, Path::new("other"), &a, &c), None);
        assert_eq!(rename_row(&[], root, &a, &c), None);
    }

    #[test]
    fn grid_moves_use_leaf_order_and_preserve_public_identity() {
        let local = Path::new("Z-personal");
        let public = Path::new("A-public");
        let rows = vec![local.join("Alpha"), public.join("Beta"), local.join("Zed")];
        for from in [0, 2] {
            for label in ["0", "Ax", "Delta", "東京"] {
                let next = local.join(label);
                let plan = grid_move(&rows, local, &rows[from], &next).unwrap();
                let mut expected = rows.clone();
                expected[from] = next.clone();
                expected.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
                let mut actual = rows.clone();
                plan.apply(&mut actual, &next);
                assert_eq!(actual, expected);
                assert_eq!(actual[plan.selected], next);
            }
        }
        for next in [local.join("bETA"), local.join("Zed"), public.join("Other")] {
            assert!(grid_move(&rows, local, &rows[0], &next).is_none());
        }
        assert!(grid_move(&rows, local, &rows[1], &local.join("Other")).is_none());
        assert!(grid_move(&rows, local, &local.join("Beta"), &local.join("Other")).is_none());
    }

    #[test]
    fn public_is_optional_and_collision_replacement_has_a_new_identity() {
        let dir = std::env::temp_dir().join(format!("merge-{}", std::process::id()));
        let personal = dir.join("Personal");
        let public = dir.join("Public");
        std::fs::create_dir(&dir).unwrap();
        std::fs::create_dir(&personal).unwrap();
        let local = personal.join("東京.LNK");
        let other = public.join("東京.lnk");
        let first = public.join("A");
        std::fs::write(&local, b"").unwrap();
        let read_both = || listing(&personal, true, Some(&public), || Ok(())).unwrap();
        let partial = read_both();
        assert!(partial.public_unavailable);
        assert_eq!(partial.paths, [local.clone()]);
        std::fs::create_dir(&public).unwrap();
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&other).unwrap();
        let merged = read_both();
        assert!(!merged.public_unavailable);
        assert!(merged.shadowed);
        assert_eq!(merged.paths, [first.clone(), local.clone()]);
        assert_eq!(merged.folders, HashSet::from([first.clone()]));
        std::fs::remove_file(&local).unwrap();
        let replaced = read_both();
        assert!(!replaced.shadowed);
        assert_eq!(replaced.paths, [first, other.clone()]);
        assert!(replaced.folders.contains(&other));
        assert!(!replaced.paths.contains(&local));
        assert!(read(&personal, || Ok(())).unwrap().paths.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelling_public_scan_never_publishes_a_partial_listing() {
        let dir = std::env::temp_dir().join(format!("cancel-share-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut calls = 0;
        let result = listing(&dir, true, Some(&dir), || {
            calls += 1;
            if calls == 3 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
        std::fs::remove_dir(dir).unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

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
        assert!(DESKTOP
            .set(Desktop {
                personal: dir.clone(),
                public: None
            })
            .is_ok());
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
