// Rename accepts one component. It never passes edit text to navigation.
fn valid(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > 255
        || name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !matches!(
        stem.strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT")),
        Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    )
}

fn highlight(name: &str, directory: bool) -> usize {
    let stem = if directory {
        name
    } else {
        name.rsplit_once('.')
            .filter(|(base, _)| !base.is_empty())
            .map_or(name, |(base, _)| base)
    };
    stem.encode_utf16().count()
}

use std::path::{Path, PathBuf};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FileId {
    volume: u64,
    id: [u8; 16],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    file: FileId,
    created: u64,
}

struct Change {
    before: PathBuf,
    after: PathBuf,
    identity: Identity,
}

#[derive(Default)]
struct Journal {
    done: Vec<Change>,
    undone: Vec<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Undo,
    Redo,
}

pub fn shortcut(ctrl: bool, key: usize) -> Option<Direction> {
    match (ctrl, key) {
        (true, 0x5a) => Some(Direction::Undo),
        (true, 0x59) => Some(Direction::Redo),
        _ => None,
    }
}

impl Journal {
    const LIMIT: usize = 32;

    fn record(&mut self, before: &Path, after: &Path, identity: Option<Identity>) {
        if before == after {
            return;
        }
        self.undone.clear();
        let Some(identity) = identity else {
            // Avoid undoing an older edit across an untracked mutation.
            self.done.clear();
            return;
        };
        if self.done.len() == Self::LIMIT {
            self.done.remove(0);
        }
        self.done.push(Change {
            before: before.to_owned(),
            after: after.to_owned(),
            identity,
        });
    }

    fn replay(
        &mut self,
        direction: Direction,
        folder: &Path,
        apply: impl FnOnce(&Path, &str, Identity) -> Result<PathBuf, &'static str>,
    ) -> Result<(PathBuf, PathBuf), &'static str> {
        let (source, target, empty) = match direction {
            Direction::Undo => (&mut self.done, &mut self.undone, "Nothing to undo"),
            Direction::Redo => (&mut self.undone, &mut self.done, "Nothing to redo"),
        };
        let entry = source.last().ok_or(empty)?;
        let (from, to) = match direction {
            Direction::Undo => (&entry.after, &entry.before),
            Direction::Redo => (&entry.before, &entry.after),
        };
        if from.parent() != Some(folder) || to.parent() != Some(folder) {
            return Err("Folder changed");
        }
        let name = to
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid name")?;
        // Only a successful, identity-checked rename advances history.
        let new = apply(from, name, entry.identity)?;
        let old = from.clone();
        target.push(source.pop().unwrap());
        Ok((old, new))
    }
}

#[cfg(windows)]
pub mod native {
    use super::*;
    use crate::{
        address, transfer::native::Shelf, wide, SendMessageW, SetFocus, SetWindowTextW, H,
    };
    use std::{
        fs::{File, OpenOptions},
        io,
        mem::size_of,
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
    };
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandleEx(file: H, class: u32, info: *mut FileId, size: u32) -> i32;
        fn GetFinalPathNameByHandleW(file: H, buf: *mut u16, len: u32, flags: u32) -> u32;
        fn SetFileInformationByHandle(file: H, class: u32, info: *const u8, size: u32) -> i32;
    }

    // FILE_RENAME_INFO with a variable-length UTF-16 tail.
    #[repr(C)]
    struct Info {
        replace: u32,
        root: H,
        bytes: u32,
        name: [u16; 1],
    }

    struct Draft {
        file: File,
        original: PathBuf,
        resolved: PathBuf,
        directory: bool,
    }

    impl Draft {
        fn open(shelf: &Shelf, path: &Path) -> Option<Self> {
            let (resolved, directory) = shelf.source(path)?;
            path.file_name()?.to_str()?;
            // DELETE | FILE_READ_ATTRIBUTES, shared read/write/delete. Open the
            // reparse point itself and allow a directory handle.
            let file = OpenOptions::new()
                .access_mode(0x10080)
                .share_mode(7)
                .custom_flags(0x02200000)
                .open(&resolved)
                .ok()?;
            let draft = Self {
                file,
                original: path.to_owned(),
                resolved,
                directory,
            };
            draft.matches().then_some(draft)
        }
        // Query the exact handle being renamed. Avoid holding DELETE access
        // across commands, which could block readers of the new path.
        fn identity(&self) -> Option<Identity> {
            let mut file = FileId::default();
            let ok = unsafe {
                GetFileInformationByHandleEx(
                    self.file.as_raw_handle() as H,
                    18, // FileIdInfo
                    &mut file,
                    size_of::<FileId>() as u32,
                )
            };
            if ok == 0 || file.id == [0; 16] {
                return None;
            }
            Some(Identity {
                file,
                created: self.file.metadata().ok()?.creation_time(),
            })
        }
        fn matches(&self) -> bool {
            let expected = wide(&self.resolved);
            let mut buf = vec![0u16; expected.len()];
            let n = unsafe {
                GetFinalPathNameByHandleW(
                    self.file.as_raw_handle() as H,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    0,
                )
            };
            n as usize + 1 == expected.len() && buf == expected
        }
        fn apply(&self, shelf: &mut Shelf, name: &str) -> Result<PathBuf, &'static str> {
            if !valid(name) {
                return Err("Invalid name");
            }
            if !self.matches()
                || !shelf
                    .source(&self.original)
                    .is_some_and(|(p, d)| p == self.resolved && d == self.directory)
            {
                return Err("Source changed");
            }
            let next = self.original.with_file_name(name);
            if next == self.original {
                return Ok(next);
            }
            let target = self.resolved.with_file_name(name);
            if target.symlink_metadata().is_ok() {
                return Err("Name exists");
            }
            let units = wide(&target);
            let bytes = (units.len() - 1) * 2;
            // Aligned, zeroed allocation leaves ReplaceIfExists false and
            // RootDirectory null. Include room for the UTF-16 terminator.
            let size = size_of::<Info>() + units.len() * 2;
            let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
            let info = storage.as_mut_ptr().cast::<Info>();
            let ok = unsafe {
                (*info).bytes = bytes as u32;
                std::ptr::copy_nonoverlapping(
                    units.as_ptr(),
                    std::ptr::addr_of_mut!((*info).name).cast::<u16>(),
                    units.len(),
                );
                SetFileInformationByHandle(
                    self.file.as_raw_handle() as H,
                    3,
                    info.cast(),
                    size as u32,
                )
            };
            if ok == 0 {
                return Err(
                    if io::Error::last_os_error().kind() == io::ErrorKind::AlreadyExists {
                        "Name exists"
                    } else {
                        "Rename failed"
                    },
                );
            }
            shelf.renamed(&self.resolved, &target);
            Ok(next)
        }
    }

    #[derive(Default)]
    pub struct Editor {
        draft: Option<Draft>,
        history: Journal,
        pub notice: Option<&'static str>,
    }

    impl Editor {
        pub fn forget(&mut self) {
            self.history = Journal::default();
            self.notice = None;
        }

        pub fn replay(
            &mut self,
            shelf: &mut Shelf,
            folder: &Path,
            direction: Direction,
        ) -> Option<(PathBuf, PathBuf)> {
            let result = self
                .history
                .replay(direction, folder, |from, name, expected| {
                    let draft = Draft::open(shelf, from).ok_or("Rename unavailable")?;
                    if draft.identity() != Some(expected) {
                        return Err("Source changed");
                    }
                    draft.apply(shelf, name)
                });
            match result {
                Ok(paths) => {
                    self.notice = Some(match direction {
                        Direction::Undo => "Rename undone",
                        Direction::Redo => "Rename redone",
                    });
                    Some(paths)
                }
                Err(message) => {
                    self.notice = Some(message);
                    None
                }
            }
        }
        pub fn active(&self) -> bool {
            self.draft.is_some()
        }
        pub unsafe fn begin(&mut self, shelf: &Shelf, path: Option<&PathBuf>, label: H, field: H) {
            let Some(path) = path else {
                self.notice = Some("Select one item");
                return;
            };
            let Some(draft) = Draft::open(shelf, path) else {
                self.notice = Some("Rename unavailable");
                return;
            };
            let name = path.file_name().unwrap().to_str().unwrap();
            SetWindowTextW(label, wide("&Rename").as_ptr());
            SetWindowTextW(field, wide(name).as_ptr());
            SetFocus(field);
            SendMessageW(field, 0xb1, 0, highlight(name, draft.directory) as H);
            self.draft = Some(draft);
            self.notice = Some("Enter to rename");
        }
        pub fn commit(&mut self, shelf: &mut Shelf, field: H) -> Option<(PathBuf, PathBuf)> {
            let draft = self.draft.as_ref()?;
            match draft.apply(shelf, &address::read(field)) {
                Ok(next) => {
                    self.history
                        .record(&draft.original, &next, draft.identity());
                    Some((draft.original.clone(), next))
                }
                Err(message) => {
                    self.notice = Some(message);
                    address::select(field);
                    None
                }
            }
        }
        pub unsafe fn close(&mut self, label: H, field: H, folder: &Path) {
            if self.draft.take().is_some() {
                SetWindowTextW(label, wide("&Address").as_ptr());
                address::set(field, folder);
            }
            self.notice = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: Identity = Identity {
        file: FileId {
            volume: 7,
            id: [42; 16],
        },
        created: 1,
    };

    fn simulate(from: &Path, name: &str, id: Identity) -> Result<PathBuf, &'static str> {
        assert_eq!(id, ID);
        Ok(from.with_file_name(name))
    }

    #[test]
    fn ctrl_shortcuts_leave_plain_keys_alone() {
        assert_eq!(shortcut(true, 0x5a), Some(Direction::Undo));
        assert_eq!(shortcut(true, 0x59), Some(Direction::Redo));
        assert_eq!(shortcut(false, 0x5a), None);
        assert_eq!(shortcut(true, 0x56), None);
    }

    #[test]
    fn replay_requires_same_folder_and_commits_only_on_success() {
        use Direction::*;
        let mut log = Journal::default();
        let dir = Path::new("dir");
        let a = dir.join("a");
        let b = dir.join("b");
        let c = dir.join("c");
        log.record(&a, &b, Some(ID));
        log.record(&b, &c, Some(ID));
        assert_eq!(
            log.replay(Undo, Path::new("elsewhere"), simulate),
            Err("Folder changed")
        );
        assert_eq!(
            log.replay(Undo, dir, |_, _, _| Err("Name exists")),
            Err("Name exists")
        );
        assert_eq!(
            log.replay(Undo, dir, simulate).unwrap(),
            (c.clone(), b.clone())
        );
        assert_eq!(
            log.replay(Undo, dir, simulate).unwrap(),
            (b.clone(), a.clone())
        );
        log.record(&a, &a, None);
        assert_eq!(
            log.replay(Redo, dir, simulate).unwrap(),
            (a.clone(), b.clone())
        );
        log.record(&b, &a, Some(ID));
        assert_eq!(log.replay(Redo, dir, simulate), Err("Nothing to redo"));
        assert_eq!(log.replay(Undo, dir, simulate).unwrap(), (a, b));
    }

    #[test]
    fn bounded_history_and_missing_identity_breaks_chain() {
        use Direction::*;
        let mut log = Journal::default();
        let dir = Path::new("dir");
        for i in 0..40 {
            log.record(
                &dir.join(i.to_string()),
                &dir.join((i + 1).to_string()),
                Some(ID),
            );
        }
        for i in (8..40).rev() {
            assert_eq!(
                log.replay(Undo, dir, simulate).unwrap().1,
                dir.join(i.to_string())
            );
        }
        assert_eq!(log.replay(Undo, dir, simulate), Err("Nothing to undo"));
        log.replay(Redo, dir, simulate).unwrap();
        log.record(&dir.join("9"), &dir.join("new"), None);
        assert_eq!(log.replay(Redo, dir, simulate), Err("Nothing to redo"));
        assert_eq!(log.replay(Undo, dir, simulate), Err("Nothing to undo"));
    }
    #[test]
    fn one_component_only() {
        for bad in [
            "",
            ".",
            "..",
            "x.",
            "a ",
            "a/b",
            "a\\b",
            "x:y",
            "D:\\path",
            "a\0b",
            "*",
            "a?",
            "a\nb",
            "Nul.txt",
            "CoN .log",
            "lpt².txt",
            "COM9",
            "conout$",
        ] {
            assert!(!valid(bad), "{bad:?}");
        }
        for good in ["東京 1.txt", ".env", "a.b.c", "COM10", "auxiliary"] {
            assert!(valid(good));
        }
        assert!(valid(&"a".repeat(255)));
        assert!(!valid(&"🌲".repeat(128)));
    }
    #[test]
    fn stem_selection_uses_utf16_units_and_preserves_folder_dots() {
        assert_eq!(highlight("🌲.tar.gz", false), 6);
        assert_eq!(highlight(".env", false), 4);
        assert_eq!(highlight("v1.2", true), 4);
    }
}
