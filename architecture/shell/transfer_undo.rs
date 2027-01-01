// Keep one bounded, complete paste in memory. A missing identity or snapshot
// disables replay for the entire paste, never just the affected entry.
use std::{
    io::Read,
    path::{Path, PathBuf},
};

const MAX_FILES: usize = 32;
const MAX_BYTES: u64 = 1024 * 1024;

fn eligible(requested: usize, captured: usize, report: super::Report) -> bool {
    (1..=MAX_FILES).contains(&requested)
        && requested == captured
        && report
            == super::Report {
                copied: requested,
                ..Default::default()
            }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Reverted(&'static str),
    Split,
}

// All handles remain pinned until both the move and any compensation finish.
// Attempt every rollback even if a competing name blocks one of them.
pub(super) fn relocate<T>(
    moves: &[(T, PathBuf, PathBuf)],
    verify: impl FnOnce() -> bool,
    mut apply: impl FnMut(&T, &Path) -> Result<(), &'static str>,
) -> Result<(), Failure> {
    let mut completed = 0;
    let result = moves
        .iter()
        .try_for_each(|(handle, _, target)| {
            apply(handle, target)?;
            completed += 1;
            Ok(())
        })
        .and_then(|()| verify().then_some(()).ok_or("Copy changed"));
    result.map_err(|reason| {
        let mut failure = Failure::Reverted(reason);
        for (prior, original, _) in moves[..completed].iter().rev() {
            if apply(prior, original).is_err() {
                failure = Failure::Split;
            }
        }
        failure
    })
}

// Reserve all selected roots first. Only descendants spend the remaining
// entry allowance. File data spends the same byte allowance at every depth.
#[derive(Clone, Copy, Default)]
struct Budget {
    descendants: usize,
    bytes: u64,
}

impl Budget {
    fn new(roots: usize) -> Option<Self> {
        Some(Self {
            descendants: MAX_FILES.checked_sub(roots)?,
            bytes: MAX_BYTES,
        })
    }

    fn charge(&mut self, length: u64) -> Option<()> {
        self.bytes = self.bytes.checked_sub(length)?;
        Some(())
    }
}

fn snapshot(reader: impl Read) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(MAX_BYTES + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= MAX_BYTES).then_some(data)
}

// A loose source needs comparison only. Keep one bounded scratch buffer
// instead of a second full payload while other roots are already retained.
fn matches_bytes(mut reader: impl Read, expected: &[u8]) -> bool {
    let mut block = [0u8; 8192];
    for part in expected.chunks(block.len()) {
        let current = &mut block[..part.len()];
        if reader.read_exact(current).is_err() || current != part {
            return false;
        }
    }
    matches!(reader.read(&mut block[..1]), Ok(0))
}

// Compare relative names independently of enumeration order. None represents
// a directory, including an empty one. An empty file has Some(Vec::new()).
type Manifest<T> = std::collections::BTreeMap<PathBuf, (T, Option<Vec<u8>>)>;

fn manifest<T>(
    folder: &Path,
    budget: &mut Budget,
    active: impl Fn() -> bool,
    mut open: impl FnMut(&Path, bool) -> Option<(T, std::fs::File)>,
) -> Option<Manifest<T>> {
    let plan = super::tree::plan(folder, &mut budget.descendants, || {
        active()
            .then_some(())
            .ok_or(std::io::ErrorKind::Interrupted.into())
    })
    .ok()?;
    let mut result = Manifest::new();
    for child in plan {
        active().then_some(())?;
        let path = folder.join(&child.relative);
        let (tag, file) = open(&path, child.directory)?;
        let data = if child.directory {
            None
        } else {
            let length = file.metadata().ok()?.len();
            budget.charge(length)?;
            let bytes = snapshot(&file)?;
            if bytes.len() as u64 != length {
                return None;
            }
            Some(bytes)
        };
        if result.insert(child.relative, (tag, data)).is_some() {
            return None;
        }
    }
    Some(result)
}

fn same_payload<T>(a: &Manifest<T>, b: &Manifest<T>) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(name, (_, data))| b.get(name).is_some_and(|(_, other)| data == other))
}

// Acquire parent first and retain every handle through the operation.
// Bound both handle pressure and repeated canonicalization on the worker.
fn pin_chain<T, I: PartialEq>(
    root: &Path,
    path: &Path,
    expected: Option<&[I]>,
    mut open: impl FnMut(&Path) -> Option<(T, I)>,
) -> Option<(Vec<T>, Vec<I>)> {
    let relative = path.strip_prefix(root).ok()?;
    let count = relative.components().count();
    if !(1..=16).contains(&count) || expected.is_some_and(|ids| ids.len() != count) {
        return None;
    }
    let mut current = root.to_owned();
    let mut pins = Vec::with_capacity(count);
    let mut ids = Vec::with_capacity(count);
    for (index, part) in relative.components().enumerate() {
        let std::path::Component::Normal(name) = part else {
            return None;
        };
        current.push(name);
        let (handle, id) = open(&current)?;
        if expected.is_some_and(|chain| chain[index] != id) {
            return None;
        }
        pins.push(handle);
        ids.push(id);
    }
    Some((pins, ids))
}

#[cfg(windows)]
pub(super) use native::Receipt;

#[cfg(windows)]
mod native {
    use super::super::{
        checked,
        replay::{slots, Context},
    };
    use super::{
        eligible, manifest, matches_bytes, relocate, same_payload, snapshot, Budget, Failure,
        Manifest, MAX_BYTES,
    };
    use crate::rename::{
        native::{file_id, matches_path, move_exclusive},
        Direction, FileId,
    };
    use std::{
        ffi::OsString,
        fs::{self, File, OpenOptions},
        io,
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        path::{Path, PathBuf},
    };

    #[derive(PartialEq, Eq)]
    struct Stamp {
        created: u64,
        written: u64,
        bytes: Vec<u8>,
    }

    // Pin the checked file through verification and publication. Deny open
    // writers and competing moves. Release immediately after each command.
    fn verified(root: &Path, path: &Path, id: FileId) -> Option<(File, Stamp)> {
        if checked(root, path, false).ok()? != path {
            return None;
        }
        let mut file = OpenOptions::new()
            .access_mode(0x80010000) // GENERIC_READ | DELETE
            .share_mode(1)
            .custom_flags(0x00200000) // FILE_FLAG_OPEN_REPARSE_POINT
            .open(path)
            .ok()?;
        let handle = file.as_raw_handle() as isize;
        let meta = file.metadata().ok()?;
        if meta.len() > MAX_BYTES
            || !meta.is_file()
            || !super::super::ordinary(&meta)
            || file_id(handle)? != id
            || !matches_path(handle, path)
        {
            return None;
        }
        let stamp = Stamp {
            created: meta.creation_time(),
            written: meta.last_write_time(),
            bytes: snapshot(&mut file)?,
        };
        Some((file, stamp))
    }

    // Reserve a new directory. Existing folders, including reparse points,
    // never become a recovery destination.
    fn reserve(root: &Path, slot: &mut usize) -> Option<PathBuf> {
        if checked(root, root, true).ok()? != root {
            return None;
        }
        for index in slots(*slot) {
            let dir = root.join(format!("Lacksan Undo {index}"));
            match fs::create_dir(&dir) {
                Ok(()) => {
                    *slot = index % 128;
                    return Some(dir);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return None,
            }
        }
        None
    }

    #[derive(PartialEq, Eq)]
    struct Identity {
        id: FileId,
        created: u64,
        written: u64,
    }

    // Shared reads only for descendants. Release them before renaming the root.
    fn contents(
        root: &Path,
        dir: &Path,
        budget: &mut Budget,
        active: impl Fn() -> bool,
    ) -> Option<Manifest<Identity>> {
        if checked(root, dir, true).ok()? != dir {
            return None;
        }
        manifest(dir, budget, active, |path, directory| {
            if checked(root, path, directory).ok()? != path {
                return None;
            }
            let file = OpenOptions::new()
                .read(true)
                .share_mode(1)
                .custom_flags(0x02200000)
                .open(path)
                .ok()?;
            let meta = file.metadata().ok()?;
            let handle = file.as_raw_handle() as isize;
            if !super::super::ordinary(&meta)
                || meta.is_dir() != directory
                || !matches_path(handle, path)
            {
                return None;
            }
            Some((
                Identity {
                    id: file_id(handle)?,
                    created: meta.creation_time(),
                    written: meta.last_write_time(),
                },
                file,
            ))
        })
    }

    fn directory_pin(root: &Path, path: &Path) -> Option<(File, FileId)> {
        if checked(root, path, true).ok()? != path {
            return None;
        }
        let file = OpenOptions::new()
            .access_mode(0x10080)
            .share_mode(3)
            .custom_flags(0x02200000)
            .open(path)
            .ok()?;
        let handle = file.as_raw_handle() as isize;
        let meta = file.metadata().ok()?;
        if !meta.is_dir() || !super::super::ordinary(&meta) || !matches_path(handle, path) {
            return None;
        }
        Some((file, file_id(handle)?))
    }

    enum Payload {
        File(Stamp),
        Folder(Manifest<Identity>),
    }

    struct Entry {
        original: PathBuf,
        id: FileId,
        payload: Payload,
    }

    #[derive(Default)]
    pub(crate) struct Receipt {
        entries: Vec<Entry>,
        dropped_into: Option<(PathBuf, Vec<FileId>)>,
        budget: Budget,
        recovery: Option<PathBuf>,
        parked: bool,
        pub(in crate::transfer) split: bool,
    }

    impl Receipt {
        pub(in crate::transfer) fn new(requested: usize) -> Option<Self> {
            (requested > 0).then_some(Self {
                budget: Budget::new(requested)?,
                ..Self::default()
            })
        }

        pub(in crate::transfer) fn drop_ids(root: &Path, path: &Path) -> Option<Vec<FileId>> {
            Some(super::pin_chain(root, path, None, |p| directory_pin(root, p))?.1)
        }

        pub(in crate::transfer) fn pin_drop(
            root: &Path,
            target: &Path,
            receipt: Option<&mut Self>,
            expected: Option<&[FileId]>,
        ) -> Option<Vec<File>> {
            if expected.is_none() && target.parent() != Some(root) {
                return None;
            }
            let (pins, ids) = super::pin_chain(root, target, expected, |p| directory_pin(root, p))?;
            if let Some(record) = receipt {
                record.dropped_into = Some((target.to_owned(), ids));
            }
            Some(pins)
        }

        pub(in crate::transfer) fn capture(
            mut self,
            root: &Path,
            source: &Path,
            target: &Path,
            id: FileId,
        ) -> Option<Self> {
            let (_pin, stamp) = verified(root, target, id)?;
            self.budget.charge(stamp.bytes.len() as u64)?;
            if !matches_bytes(File::open(source).ok()?, &stamp.bytes) {
                return None;
            }
            self.entries.push(Entry {
                original: target.to_owned(),
                id,
                payload: Payload::File(stamp),
            });
            Some(self)
        }

        // Capture once before publication, even if Keep Both needs several tries.
        pub(in crate::transfer) fn folder(
            mut self,
            root: &Path,
            source_root: &Path,
            source: &Path,
            staged: &Path,
            progress: &super::super::Progress,
        ) -> Option<Self> {
            let active = || !progress.stop.load(std::sync::atomic::Ordering::Relaxed);
            let (_pin, id) = directory_pin(root, staged)?;
            let mut source_budget = self.budget;
            let children = contents(root, staged, &mut self.budget, active)?;
            if !same_payload(
                &children,
                &contents(source_root, source, &mut source_budget, active)?,
            ) {
                return None;
            }
            self.entries.push(Entry {
                original: staged.to_owned(),
                id,
                payload: Payload::Folder(children),
            });
            Some(self)
        }

        pub(in crate::transfer) fn published(mut self, path: &Path) -> Self {
            self.entries.last_mut().unwrap().original = path.to_owned();
            self
        }

        pub(in crate::transfer) fn complete(
            &self,
            requested: usize,
            report: super::super::Report,
        ) -> bool {
            eligible(requested, self.entries.len(), report)
        }

        // Map a recorded destination to the display root for routing only.
        // Replay always pins and validates the actual directory chain again.
        pub(in crate::transfer) fn replay_target(
            &self,
            root: &Path,
            display: &Path,
        ) -> Option<super::super::native::DropTarget> {
            let (target, ids) = self.dropped_into.as_ref()?;
            Some(super::super::native::DropTarget {
                path: display.join(target.strip_prefix(root).ok()?),
                ids: ids.clone(),
            })
        }

        pub(in crate::transfer) fn replay(
            &mut self,
            root: &Path,
            folder: &Path,
            direction: Direction,
            context: &mut Context,
        ) -> Result<Vec<OsString>, &'static str> {
            if self.split {
                return Err("Check both folders");
            }
            match (direction, self.parked) {
                (Direction::Undo, true) => return Err("Nothing to undo"),
                (Direction::Redo, false) => return Err("Nothing to redo"),
                _ => {}
            }
            // The desktop owns replay. Restore focus to its top-level icon
            // even when the companion was several folders deeper.
            let _pin;
            let mut drop_name = None;
            let folder = if let Some((target, expected)) = &self.dropped_into {
                if folder != root {
                    return Err("Folder changed");
                }
                _pin =
                    Self::pin_drop(root, target, None, Some(expected)).ok_or("Folder changed")?;
                drop_name = target
                    .strip_prefix(root)
                    .ok()
                    .and_then(|p| p.iter().next())
                    .map(|n| n.to_owned());
                target.as_path()
            } else {
                folder
            };
            if checked(root, folder, true).as_deref().ok() != Some(folder) {
                return Err("Folder changed");
            }
            let mut names = Vec::new();
            let mut pins = Vec::new();
            let mut budget = Budget::new(self.entries.len()).ok_or("Copy unavailable")?;
            for entry in &self.entries {
                context.gate.check()?;
                if entry.original.parent() != Some(folder) {
                    return Err("Folder changed");
                }
                let name = entry.original.file_name().ok_or("Invalid name")?.to_owned();
                let from = if self.parked {
                    self.recovery
                        .as_ref()
                        .ok_or("Copy unavailable")?
                        .join(&name)
                } else {
                    entry.original.clone()
                };
                let file = match &entry.payload {
                    Payload::File(stamp) => {
                        let (file, current) =
                            verified(root, &from, entry.id).ok_or("Copy unavailable")?;
                        budget
                            .charge(current.bytes.len() as u64)
                            .ok_or("Copy changed")?;
                        if current != *stamp {
                            return Err("Copy changed");
                        }
                        file
                    }
                    Payload::Folder(expected) => {
                        let (file, id) = directory_pin(root, &from).ok_or("Copy unavailable")?;
                        if id != entry.id {
                            return Err("Copy unavailable");
                        }
                        let current =
                            contents(root, &from, &mut budget, || context.gate.check().is_ok());
                        context.gate.check()?;
                        if current.as_ref() != Some(expected) {
                            return Err("Copy changed");
                        }
                        file
                    }
                };
                pins.push((file, from));
                names.push(name);
            }
            #[cfg(load_probe)]
            {
                match folder.file_name().and_then(|name| name.to_str()) {
                    Some("Inbox")
                        if unsafe {
                            #[link(name = "user32")]
                            extern "system" {
                                fn GetPropW(frame: crate::H, key: *const u16) -> crate::H;
                            }
                            GetPropW(context.frame, crate::wide("Lacksan.Hold.History").as_ptr())
                                == 1
                        } =>
                    {
                        crate::hold_probe(context.frame, 16)
                    }
                    Some("HeldRecovery") => crate::hold_probe(context.frame, 7),
                    Some("LeaveRecovery") => crate::hold_probe(context.frame, 8),
                    _ => {}
                }
                context.stamp();
            }
            // Cancellation must win before even reserving a directory.
            context.gate.commit()?;
            if self.recovery.is_none() {
                self.recovery =
                    Some(reserve(root, &mut context.slot).ok_or("Recovery unavailable")?);
            }
            let parent = if self.parked {
                folder
            } else {
                self.recovery.as_deref().unwrap()
            };
            if checked(root, parent, true).as_deref().ok() != Some(parent) {
                return Err("Folder changed");
            }
            let mut moves = Vec::new();
            for ((file, from), name) in pins.into_iter().zip(&names) {
                let target = parent.join(name);
                match target.symlink_metadata() {
                    Ok(_) => return Err("Name exists"),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => return Err("Target unavailable"),
                }
                moves.push((file, from, target));
            }
            #[cfg(load_probe)]
            context.stamp();
            // Child handles must close before moving a directory. Revalidate
            // every tree after the last move while all root handles remain pinned.
            let verify = || {
                #[cfg(load_probe)]
                if folder.file_name().and_then(|n| n.to_str()) == Some("HeldMixed") {
                    crate::hold_probe(context.frame, 9);
                }
                let mut budget = Budget::new(self.entries.len()).unwrap();
                self.entries
                    .iter()
                    .zip(&moves)
                    .all(|(entry, (file, _, target))| match &entry.payload {
                        Payload::File(stamp) => budget.charge(stamp.bytes.len() as u64).is_some(),
                        Payload::Folder(expected) => {
                            matches_path(file.as_raw_handle() as isize, target)
                                && contents(root, target, &mut budget, || true).as_ref()
                                    == Some(expected)
                        }
                    })
            };
            match relocate(&moves, verify, |file, path| {
                move_exclusive(file.as_raw_handle() as isize, path)
            }) {
                Ok(()) => {
                    self.parked = !self.parked;
                    Ok(drop_name.map(|name| vec![name]).unwrap_or(names))
                }
                Err(Failure::Reverted(reason)) => Err(reason),
                Err(Failure::Split) => {
                    self.split = true;
                    Err("Check both folders")
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_checks_each_parent_and_stops_before_a_replaced_subtree() {
        let root = Path::new("fixture");
        let path = root.join("anchor/middle/end");
        let mut opened = vec![];
        let result = pin_chain(root, &path, Some(&[1, 2, 3]), |p| {
            opened.push(p.to_owned());
            Some(((), if opened.len() == 2 { 9 } else { 1 }))
        });
        assert!(result.is_none());
        assert_eq!(opened, [root.join("anchor"), root.join("anchor/middle")]);
        let (pins, ids) = pin_chain(root, &path, None, |p| {
            Some((p.to_owned(), p.components().count()))
        })
        .unwrap();
        assert_eq!(ids, [2, 3, 4]);
        assert_eq!(pins.last(), Some(&path));
        assert!(pin_chain(root, &path, Some(&ids), |p| Some((
            (),
            p.components().count()
        )))
        .is_some());
    }

    #[test]
    fn chain_rejects_root_siblings_traversal_wrong_depth_and_overflow() {
        let root = Path::new("fixture");
        let deepest = root.join("x/".repeat(16));
        assert!(pin_chain(root, &deepest, None, |_| Some(((), 1))).is_some());
        for p in [
            root.to_owned(),
            PathBuf::from("fixture2/end"),
            root.join("one/../two"),
            deepest.join("x"),
        ] {
            assert!(pin_chain(root, &p, None, |_| Some(((), 1))).is_none());
        }
        assert!(pin_chain(root, &root.join("child"), Some(&[1, 2]), |_| Some(((), 1))).is_none());
    }

    fn read_tree(folder: &Path) -> Option<Manifest<()>> {
        manifest(
            folder,
            &mut Budget::new(1)?,
            || true,
            |path, _| {
                let mut open = std::fs::OpenOptions::new();
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    open.custom_flags(0x02200000);
                }
                Some(((), open.read(true).open(path).ok()?))
            },
        )
    }

    #[test]
    fn manifest_distinguishes_empty_folders_files_names_and_edits() {
        use std::fs;
        let f = super::super::tests::Fixture::new();
        let dir = f.0.join("out");
        fs::create_dir(dir.join("empty")).unwrap();
        fs::write(dir.join("東京"), b"abc").unwrap();
        let original = read_tree(&dir).unwrap();
        let matches = || same_payload(&original, &read_tree(&dir).unwrap());
        assert!(matches());
        fs::write(dir.join("東京"), b"abd").unwrap();
        assert!(!matches());
        fs::write(dir.join("東京"), b"abc").unwrap();
        fs::rename(dir.join("empty"), dir.join("other")).unwrap();
        assert!(!matches());
        fs::remove_dir(dir.join("other")).unwrap();
        fs::write(dir.join("empty"), b"").unwrap();
        assert!(!matches());
        assert!(manifest::<()>(
            &dir,
            &mut Budget::new(1).unwrap(),
            || false,
            |_, _| panic!("opened after cancel")
        )
        .is_none());
    }

    #[test]
    fn manifest_counts_root_and_combines_leaf_bytes() {
        use std::fs;
        let f = super::super::tests::Fixture::new();
        let dir = f.0.join("out");
        for n in 1..MAX_FILES {
            fs::write(dir.join(n.to_string()), []).unwrap();
        }
        fs::write(dir.join("1"), vec![42; MAX_BYTES as usize]).unwrap();
        assert!(read_tree(&dir).is_some());
        fs::write(dir.join("2"), [1]).unwrap();
        assert!(read_tree(&dir).is_none());
        fs::write(dir.join("2"), []).unwrap();
        fs::create_dir(dir.join("extra")).unwrap();
        assert!(read_tree(&dir).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn manifest_rejects_redirected_children() {
        let f = super::super::tests::Fixture::new();
        let dir = f.0.join("out");
        std::os::unix::fs::symlink(&f.0, dir.join("loop")).unwrap();
        assert!(read_tree(&dir).is_none());
    }

    #[test]
    fn mixed_roots_share_the_descendant_and_data_limits() {
        use std::fs;
        let f = super::super::tests::Fixture::new();
        let dir = f.0.join("out");
        fs::write(dir.join("nested"), [4, 5]).unwrap();
        let scan =
            |b: &mut Budget| manifest(&dir, b, || true, |p, _| Some(((), fs::File::open(p).ok()?)));
        let mut budget = Budget::new(MAX_FILES - 1).unwrap();
        budget.charge(MAX_BYTES - 2).unwrap();
        assert!(scan(&mut budget).is_some());
        assert_eq!((budget.descendants, budget.bytes), (0, 0));
        assert!(budget.charge(1).is_none());
        assert!(scan(&mut Budget::new(MAX_FILES).unwrap()).is_none());
        let mut short = Budget::new(3).unwrap();
        short.charge(MAX_BYTES - 1).unwrap();
        assert!(scan(&mut short).is_none());
        assert!(Budget::new(MAX_FILES + 1).is_none());
    }

    #[test]
    fn post_move_mismatch_returns_every_root_even_after_rollback_conflict() {
        for blocked in [None, Some(2)] {
            let mut order = Vec::new();
            let result = relocate(
                &plan(),
                || false,
                |&i, path| {
                    if path.starts_with("before") {
                        order.push(i);
                        if Some(i) == blocked {
                            return Err("occupied");
                        }
                    }
                    Ok(())
                },
            );
            assert_eq!(order, [3, 2, 1, 0]);
            assert_eq!(
                result,
                Err(if blocked.is_some() {
                    Failure::Split
                } else {
                    Failure::Reverted("Copy changed")
                })
            );
        }
    }

    #[test]
    fn only_complete_file_batches_get_history() {
        use super::super::Report;
        let ok = Report {
            copied: 8,
            ..Default::default()
        };
        assert!(eligible(8, 8, ok));
        assert!(!eligible(8, 7, ok));
        assert!(!eligible(
            8,
            7,
            Report {
                copied: 7,
                failed: 1,
                ..ok
            }
        ));
        assert!(!eligible(
            8,
            7,
            Report {
                copied: 7,
                skipped: 1,
                ..ok
            }
        ));
        assert!(!eligible(
            8,
            8,
            Report {
                cancelled: true,
                ..ok
            }
        ));
        assert!(!eligible(0, 0, Report::default()));
        assert!(eligible(32, 32, Report { copied: 32, ..ok }));
        assert!(!eligible(33, 33, Report { copied: 33, ..ok }));
    }

    fn plan() -> Vec<(usize, PathBuf, PathBuf)> {
        (0..4)
            .map(|i| {
                (
                    i,
                    PathBuf::from("before").join(i.to_string()),
                    PathBuf::from("after").join(i.to_string()),
                )
            })
            .collect()
    }

    #[test]
    fn every_failure_position_unwinds_only_completed_moves_in_reverse() {
        for fail in 0..4 {
            let mut order = vec![];
            let result = relocate(
                &plan(),
                || true,
                |&i, path| {
                    let forward = path.starts_with("after");
                    order.push((i, forward));
                    if i == fail && forward {
                        Err("collision")
                    } else {
                        Ok(())
                    }
                },
            );
            assert_eq!(result, Err(Failure::Reverted("collision")));
            assert_eq!(
                order,
                (0..=fail)
                    .map(|i| (i, true))
                    .chain((0..fail).rev().map(|i| (i, false)))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn rollback_conflict_is_explicit_and_other_entries_still_return() {
        let mut moved = [false; 4];
        let result = relocate(
            &plan(),
            || true,
            |&i, path| {
                if i == 3 || (i == 1 && moved[i]) {
                    return Err("collision");
                }
                moved[i] = path.starts_with("after");
                Ok(())
            },
        );
        assert_eq!(result, Err(Failure::Split));
        assert_eq!(moved, [false, true, false, false]);
    }

    #[test]
    fn streamed_source_requires_exact_length_and_all_chunks() {
        let mut source = vec![5; 16385];
        let expected = source.clone();
        assert!(matches_bytes(&source[..], &expected));
        assert!(matches_bytes(&b""[..], &[]));
        assert!(!matches_bytes(&source[1..], &expected));
        assert!(!matches_bytes(&source[..], &expected[1..]));
        source[8192] = 7;
        assert!(!matches_bytes(&source[..], &expected));
    }

    #[test]
    fn snapshot_is_exact_and_bounded() {
        let bytes = vec![0x42; MAX_BYTES as usize];
        assert_eq!(snapshot(bytes.as_slice()).unwrap(), bytes);
        assert!(snapshot(std::io::repeat(0x42)).is_none());
        assert_eq!(snapshot(&b""[..]), Some(vec![]));
        assert_ne!(snapshot(&b"abc"[..]), snapshot(&b"abd"[..]));
    }

    #[test]
    fn read_failure_never_looks_like_an_empty_copy() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::PermissionDenied.into())
            }
        }
        assert!(snapshot(Broken).is_none());
        assert!(!matches_bytes(Broken, &[]));
    }
}
