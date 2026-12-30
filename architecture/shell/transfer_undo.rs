// A single small copy can be moved aside without deleting anything. Use exact
// bytes so equal sizes and restored timestamps cannot disguise a content edit.
use std::io::Read;

const MAX_BYTES: u64 = 1024 * 1024;

fn snapshot(reader: impl Read) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(MAX_BYTES + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= MAX_BYTES).then_some(data)
}

#[cfg(windows)]
pub(super) use native::Receipt;

#[cfg(windows)]
mod native {
    use super::super::checked;
    use super::{snapshot, MAX_BYTES};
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
    fn reserve(root: &Path) -> Option<PathBuf> {
        if checked(root, root, true).ok()? != root {
            return None;
        }
        for index in 1..=128 {
            let dir = root.join(format!("Lacksan Undo {index}"));
            match fs::create_dir(&dir) {
                Ok(()) => return Some(dir),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return None,
            }
        }
        None
    }

    pub(in crate::transfer) struct Receipt {
        original: PathBuf,
        recovery: Option<PathBuf>,
        id: FileId,
        stamp: Stamp,
        parked: bool,
    }

    impl Receipt {
        pub(in crate::transfer) fn capture(
            root: &Path,
            source: &Path,
            target: &Path,
            id: FileId,
        ) -> Option<Self> {
            let (_pin, stamp) = verified(root, target, id)?;
            if snapshot(File::open(source).ok()?)? != stamp.bytes {
                return None;
            }
            Some(Self {
                original: target.to_owned(),
                recovery: None,
                id,
                stamp,
                parked: false,
            })
        }

        pub(in crate::transfer) fn replay(
            &mut self,
            root: &Path,
            folder: &Path,
            direction: Direction,
        ) -> Result<OsString, &'static str> {
            if self.original.parent() != Some(folder)
                || checked(root, folder, true).as_deref().ok() != Some(folder)
            {
                return Err("Folder changed");
            }
            let name = self.original.file_name().ok_or("Invalid name")?.to_owned();
            let from = match (direction, self.parked) {
                (Direction::Undo, false) => &self.original,
                (Direction::Redo, true) => self.recovery.as_ref().ok_or("Copy unavailable")?,
                (Direction::Undo, true) => return Err("Nothing to undo"),
                (Direction::Redo, false) => return Err("Nothing to redo"),
            };
            let (file, current) = verified(root, from, self.id).ok_or("Copy unavailable")?;
            if current != self.stamp {
                return Err("Copy changed");
            }
            let target = if self.parked {
                &self.original
            } else {
                if self.recovery.is_none() {
                    self.recovery = Some(reserve(root).ok_or("Recovery unavailable")?.join(&name));
                }
                self.recovery.as_ref().unwrap()
            };
            let parent = target.parent().ok_or("Folder changed")?;
            if checked(root, parent, true).as_deref().ok() != Some(parent) {
                return Err("Folder changed");
            }
            move_exclusive(file.as_raw_handle() as isize, target)?;
            self.parked = !self.parked;
            Ok(name)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
