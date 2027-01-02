// A single, exclusively held intent, retired by handle. Recovery runs only
// for the explicit command and never trusts a saved absolute path.
use super::{
    native::{open_item, pin},
    record, FileId, Item, Path,
};
use crate::{
    rename::native::{file_id, matches_path, move_exclusive, SetFileInformationByHandle},
    transfer::{self, native::Scope},
};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
};

fn handle(file: &File) -> isize {
    file.as_raw_handle() as isize
}

pub(super) struct Intent(File);
impl Intent {
    pub(super) fn prepare(
        scope: &Scope,
        from: &Path,
        to: &Path,
        src: &[FileId],
        dst: &[FileId],
        items: &[Item],
    ) -> Result<Self, &'static str> {
        let (root, a) = scope.move_parts(from).ok_or("Source changed")?;
        let (_, b) = scope.move_parts(to).ok_or("Folder changed")?;
        let path = root.join(record::NAME);
        let mut intent = Self(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .access_mode(0xc0010000) // GENERIC_READ | GENERIC_WRITE | DELETE
                .share_mode(0)
                .custom_flags(0x00200000)
                .open(&path)
                .map_err(|e| {
                    if e.kind() == io::ErrorKind::AlreadyExists {
                        "Recover pending move"
                    } else {
                        "Journal unavailable"
                    }
                })?,
        );
        let result = (|| {
            let id = file_id(handle(&intent.0))?;
            let data = record::encode(id, [(a, src), (b, dst)], items)?;
            intent.0.write_all(&data).ok()?;
            intent.0.sync_all().ok()
        })();
        if result.is_none() {
            intent.retire()?;
            return Err("Journal unavailable");
        }
        Ok(intent)
    }

    pub(super) fn retire(self) -> Result<(), &'static str> {
        // FileDispositionInfo. Keep the original handle throughout so there
        // is no close/reopen window for another file to take its place.
        let delete = 1i32;
        let ok = unsafe {
            SetFileInformationByHandle(handle(&self.0), 4, (&delete as *const i32).cast(), 4)
        };
        if ok == 0 {
            return Err(super::SPLIT);
        }
        Ok(())
    }
}

pub(crate) fn journal_absent(scope: &Scope) -> bool {
    let Some((root, _)) = scope.move_parts(&scope.base) else {
        return false;
    };
    root.join(record::NAME)
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

// Exit codes: 2 absent, 3 invalid or busy, 4 conflict, 5 retirement failed.
pub(crate) fn recover(scope: &Scope) -> Result<(), i32> {
    let root = pin(scope, &scope.base).ok_or(3)?;
    let path = root.path.join(record::NAME);
    let mut journal = Intent(
        OpenOptions::new()
            .read(true)
            .access_mode(0x80010000)
            .share_mode(0)
            .custom_flags(0x00200000)
            .open(&path)
            .map_err(|e| {
                if e.kind() == io::ErrorKind::NotFound {
                    2
                } else {
                    3
                }
            })?,
    );
    let meta = journal.0.metadata().map_err(|_| 3)?;
    let h = handle(&journal.0);
    if !meta.is_file()
        || meta.file_attributes() & 0x400 != 0
        || !matches_path(h, &path)
        || meta.len() > record::MAX as u64
    {
        return Err(3);
    }
    let mut data = Vec::new();
    (&mut journal.0)
        .take(record::MAX as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| 3)?;
    let plan = record::decode(&data, file_id(h).ok_or(3)?, &scope.base).ok_or(3)?;
    let src = pin(scope, &plan.from).ok_or(4)?;
    let dst = pin(scope, &plan.to).ok_or(4)?;
    if src.ids != plan.source || dst.ids != plan.target {
        return Err(4);
    }
    let mut remaining = transfer::LIMIT - plan.items.len();
    let mut pinned = Vec::new();
    // A matching original is already safe, even if a late collision occupies
    // the other side. A different original is a blocker, never a replacement.
    for item in &plan.items {
        let original = src.path.join(&item.leaf);
        let moved = match original.symlink_metadata() {
            Ok(_) => false,
            Err(e) if e.kind() == io::ErrorKind::NotFound => true,
            Err(_) => return Err(4),
        };
        let (folder, base) = if moved {
            (&dst, &plan.to)
        } else {
            (&src, &plan.from)
        };
        let (file, current) =
            open_item(scope, folder, &base.join(&item.leaf), true, &mut remaining)
                .map_err(|_| 4)?;
        if current.id != item.id || current.directory != item.directory {
            return Err(4);
        }
        pinned.push((file, original, moved));
    }
    // Recovery itself can be interrupted. Every retry observes both sides
    // afresh and returns only roots still away from their recorded origin.
    for (file, path, moved) in pinned.iter().rev() {
        if *moved {
            move_exclusive(handle(file), path).map_err(|_| 4)?;
        }
        if !matches_path(handle(file), path) {
            return Err(4);
        }
    }
    journal.retire().map_err(|_| 5)
}
