// Session-local cut. Store identity and paths only. No open handles while
// navigating and no Windows clipboard ownership or delete-after-copy step.
use super::{Direction, Edit, FileId, Identity, Journal, Path, PathBuf};

#[derive(Clone)]
pub(super) struct Cut {
    pub(super) source: PathBuf,
    id: Identity,
    parents: Vec<FileId>,
}

pub(super) struct Movement {
    pub(super) cut: Cut,
    pub(super) target: PathBuf,
    parents: Vec<FileId>,
}

impl Movement {
    fn route(
        &self,
        direction: Direction,
        folder: &Path,
    ) -> Result<(&Path, &Path, &[FileId], &[FileId]), &'static str> {
        if self.target.parent() != Some(folder) {
            return Err("Folder changed");
        }
        let a = &self.cut.source;
        let b = &self.target;
        Ok(match direction {
            Direction::Undo => (b, a, &self.parents, &self.cut.parents),
            Direction::Redo => (a, b, &self.cut.parents, &self.parents),
        })
    }
}

impl<T> Journal<T> {
    pub(super) fn replay_move<R>(
        &mut self,
        direction: Direction,
        folder: &Path,
        apply: impl FnOnce(&Path, &Path, Identity, &[FileId], &[FileId]) -> Result<R, &'static str>,
    ) -> Result<R, &'static str> {
        let Some(Edit::Move(record)) = self.source(direction).last() else {
            return Err("Move unavailable");
        };
        let (from, to, source_ids, target_ids) = record.route(direction, folder)?;
        let result = apply(from, to, record.cut.id, source_ids, target_ids)?;
        let edit = self.source(direction).pop().unwrap();
        match direction {
            Direction::Undo => self.undone.push(edit),
            Direction::Redo => self.done.push(edit),
        }
        Ok(result)
    }
}

#[cfg(windows)]
pub(super) mod native {
    use super::*;
    use crate::{
        rename::{
            native::{file_id, matches_path, move_when_ready},
            valid,
        },
        transfer::native::{Replayed, Scope},
    };
    use std::{
        fs::{File, OpenOptions},
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
    };

    // Directory guards share reads and writes, but exclude parent replacement.
    // Use attribute access so two chains can hold the same ancestor.
    fn guard(path: &Path, directory: bool) -> Option<(File, Identity)> {
        let file = OpenOptions::new()
            .access_mode(if directory { 0x80 } else { 0x10080 })
            .share_mode(3)
            .custom_flags(0x02200000)
            .open(path)
            .ok()?;
        let h = file.as_raw_handle() as isize;
        let meta = file.metadata().ok()?;
        if meta.file_attributes() & 0x400 != 0
            || meta.is_dir() != directory
            || !matches_path(h, path)
        {
            return None;
        }
        let id = Identity {
            file: file_id(h)?,
            created: meta.creation_time(),
        };
        Some((file, id))
    }

    struct Folder {
        path: PathBuf,
        ids: Vec<FileId>,
        _pins: Vec<File>,
    }
    fn pin(scope: &Scope, folder: &Path) -> Option<Folder> {
        let (root, relative) = scope.move_parts(folder)?;
        let mut path = root.to_owned();
        let mut ids = Vec::new();
        let mut pins = Vec::new();
        for part in std::iter::once(None).chain(relative.components().map(Some)) {
            if let Some(part) = part {
                if ids.len() > 16 || !valid(part.as_os_str().to_str()?) {
                    return None;
                }
                path.push(part.as_os_str());
            }
            let (file, id) = guard(&path, true)?;
            ids.push(id.file);
            pins.push(file);
        }
        Some(Folder {
            path,
            ids,
            _pins: pins,
        })
    }

    fn source(scope: &Scope, path: &Path) -> Result<(Folder, File, Identity), &'static str> {
        let parent = pin(scope, path.parent().ok_or("Source changed")?).ok_or("Source changed")?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| valid(s))
            .ok_or("Invalid name")?;
        let resolved = parent.path.join(name);
        if !scope
            .source(path)
            .is_some_and(|(actual, directory)| !directory && actual == resolved)
        {
            return Err("Select one file");
        }
        let (file, id) = guard(&resolved, false).ok_or("Source changed")?;
        Ok((parent, file, id))
    }

    pub(in crate::rename) fn capture(scope: &Scope, path: PathBuf) -> Result<Cut, &'static str> {
        let (parent, _file, id) = source(scope, &path)?;
        Ok(Cut {
            source: path,
            id,
            parents: parent.ids,
        })
    }

    fn relocate(
        scope: &Scope,
        from: &Path,
        to: &Path,
        id: Identity,
        source_ids: &[FileId],
        target_ids: Option<&[FileId]>,
        commit: impl FnOnce() -> Result<(), &'static str>,
    ) -> Result<(Folder, PathBuf, PathBuf), &'static str> {
        let (parent, file, current) = source(scope, from).map_err(|_| "Source changed")?;
        if id != current || parent.ids != source_ids {
            return Err("Source changed");
        }
        let dest = pin(scope, to.parent().ok_or("Folder changed")?).ok_or("Folder changed")?;
        if target_ids.is_some_and(|expected| expected != dest.ids)
            || dest.ids.first() != parent.ids.first()
        {
            return Err("Folder changed");
        }
        if parent.ids.last() == dest.ids.last() {
            return Err("Choose another folder");
        }
        let name = from.file_name().ok_or("Invalid name")?;
        if to.file_name() != Some(name) {
            return Err("Invalid name");
        }
        let original = parent.path.join(name);
        let target = dest.path.join(name);
        move_when_ready(file.as_raw_handle() as isize, &target, commit)?;
        Ok((dest, original, target))
    }

    pub(in crate::rename) fn paste(
        scope: &Scope,
        cut: Cut,
        folder: &Path,
        commit: impl FnOnce() -> Result<(), &'static str>,
    ) -> Result<Movement, &'static str> {
        let target = folder.join(cut.source.file_name().ok_or("Invalid name")?);
        let (dest, _, _) = relocate(
            scope,
            &cut.source,
            &target,
            cut.id,
            &cut.parents,
            None,
            commit,
        )?;
        Ok(Movement {
            cut,
            target,
            parents: dest.ids,
        })
    }

    pub(in crate::rename) fn replay<T>(
        history: &mut Journal<T>,
        scope: &Scope,
        folder: &Path,
        direction: Direction,
        commit: impl FnOnce() -> Result<(), &'static str>,
    ) -> Result<Replayed, &'static str> {
        history.replay_move(direction, folder, |from, to, id, src, dst| {
            let (_, old, new) = relocate(scope, from, to, id, src, Some(dst), commit)?;
            Ok(Replayed::Move {
                old,
                new,
                selected: to.to_owned(),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn movement() -> Movement {
        let cut = Cut {
            source: "A/item".into(),
            id: Identity {
                file: FileId::default(),
                created: 9,
            },
            parents: vec![FileId::default()],
        };
        Movement {
            cut,
            target: "B/item".into(),
            parents: vec![FileId::default(); 2],
        }
    }
    #[test]
    fn move_history_retries_both_directions_in_destination_only() {
        let mut journal = Journal::<usize>::default();
        journal.push(Edit::Move(movement()));
        for dir in [Direction::Undo, Direction::Redo] {
            assert_eq!(
                journal.replay_move::<()>(dir, Path::new("A"), |_, _, _, _, _| unreachable!()),
                Err("Folder changed")
            );
            assert_eq!(
                journal.replay_move::<()>(dir, Path::new("B"), |_, _, _, _, _| Err("Name exists")),
                Err("Name exists")
            );
            journal
                .replay_move(dir, Path::new("B"), |from, to, id, src, dst| {
                    let undo = dir == Direction::Undo;
                    assert_eq!(from, Path::new(if undo { "B/item" } else { "A/item" }));
                    assert_eq!(to, Path::new(if undo { "A/item" } else { "B/item" }));
                    assert_eq!((src.len(), dst.len()), if undo { (2, 1) } else { (1, 2) });
                    assert_eq!(id.created, 9);
                    Ok(())
                })
                .unwrap();
        }
    }
    #[test]
    fn cut_move_respects_copy_order_and_new_branch() {
        let mut journal = Journal::<usize>::default();
        journal.paste(2);
        journal.push(Edit::Move(movement()));
        assert_eq!(journal.take_paste(Direction::Undo), None);
        journal
            .replay_move(Direction::Undo, Path::new("B"), |_, _, _, _, _| Ok(()))
            .unwrap();
        assert_eq!(journal.top_paste(Direction::Undo), Some(&2));
        journal.paste(3);
        assert_eq!(
            journal.ensure_available(Direction::Redo),
            Err("Nothing to redo")
        );
    }
}
