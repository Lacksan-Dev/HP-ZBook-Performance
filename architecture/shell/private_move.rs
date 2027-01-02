// Session-local cut. Store identity and paths only. No open handles while
// navigating and no Windows clipboard ownership or delete-after-copy step.
use super::{Direction, Edit, FileId, Identity, Journal, Path, PathBuf};

#[path = "move_record.rs"]
mod record;
#[cfg(windows)]
#[path = "move_recovery.rs"]
pub(super) mod recovery;

pub(super) const SPLIT: &str = "Move incomplete - inspect folders";

#[derive(Clone)]
pub(super) struct Item {
    leaf: String,
    id: Identity,
    directory: bool,
}

#[derive(Clone)]
pub(super) struct Cut {
    source: PathBuf,
    items: Vec<Item>,
    parents: Vec<FileId>,
}

impl Cut {
    pub(super) fn single_file(&self) -> bool {
        self.items.len() == 1 && !self.items[0].directory
    }

    fn check_destination(&self, folder: &Path) -> Result<(), &'static str> {
        if self
            .items
            .iter()
            .any(|item| item.directory && folder.starts_with(self.source.join(&item.leaf)))
        {
            return Err("Choose outside selection");
        }
        Ok(())
    }
}

pub(super) struct Movement {
    pub(super) cut: Cut,
    target: PathBuf,
    parents: Vec<FileId>,
}

impl Movement {
    pub(super) fn selected(&self) -> Vec<PathBuf> {
        self.cut
            .items
            .iter()
            .map(|item| self.target.join(&item.leaf))
            .collect()
    }

    fn route(
        &self,
        direction: Direction,
        folder: &Path,
    ) -> Result<(&Path, &Path, &[FileId], &[FileId]), &'static str> {
        if self.target != folder {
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
        apply: impl FnOnce(&Path, &Path, &[Item], &[FileId], &[FileId]) -> Result<R, &'static str>,
    ) -> Result<R, &'static str> {
        let Some(Edit::Move(record)) = self.source(direction).last() else {
            return Err("Move unavailable");
        };
        let (from, to, source_ids, target_ids) = record.route(direction, folder)?;
        let result = match apply(from, to, &record.cut.items, source_ids, target_ids) {
            Err(SPLIT) => {
                self.clear();
                return Err(SPLIT);
            }
            other => other?,
        };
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
            native::{file_id, matches_path, move_exclusive},
            valid,
        },
        transfer::{
            self,
            native::{Replayed, Scope},
            MoveFailure,
        },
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
    fn guard(path: &Path, directory: bool, moving: bool) -> Option<(File, Identity)> {
        let file = OpenOptions::new()
            .access_mode(if moving { 0x10080 } else { 0x80 })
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

    pub(super) struct Folder {
        pub(super) path: PathBuf,
        pub(super) ids: Vec<FileId>,
        _pins: Vec<File>,
    }
    pub(super) fn pin(scope: &Scope, folder: &Path) -> Option<Folder> {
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
            let (file, id) = guard(&path, true, false)?;
            ids.push(id.file);
            pins.push(file);
        }
        Some(Folder {
            path,
            ids,
            _pins: pins,
        })
    }

    pub(super) fn open_item(
        scope: &Scope,
        parent: &Folder,
        path: &Path,
        allow_folder: bool,
        remaining: &mut usize,
    ) -> Result<(File, Item), &'static str> {
        let leaf = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| valid(s))
            .ok_or("Invalid name")?;
        let (actual, directory) = scope.source(path).ok_or("Source changed")?;
        if actual != parent.path.join(leaf) {
            return Err("Source changed");
        }
        if directory && !allow_folder {
            return Err("Select one file");
        }
        let (file, id) = guard(&actual, directory, true).ok_or("Source changed")?;
        if directory {
            transfer::check_move_tree(&actual, remaining).map_err(|_| "Check folder contents")?;
        }
        Ok((
            file,
            Item {
                leaf: leaf.to_owned(),
                id,
                directory,
            },
        ))
    }

    pub(in crate::rename) fn capture(
        scope: &Scope,
        paths: Vec<PathBuf>,
        batch: bool,
    ) -> Result<Cut, &'static str> {
        let source = paths
            .first()
            .and_then(|p| p.parent())
            .ok_or("Select items first")?;
        let parent = pin(scope, source).ok_or("Source changed")?;
        let mut items: Vec<Item> = Vec::new();
        let mut remaining = transfer::LIMIT - paths.len();
        for path in &paths {
            if path.parent() != Some(source) {
                return Err("Source changed");
            }
            let (_file, item) = open_item(scope, &parent, path, batch, &mut remaining)?;
            if items.iter().any(|s| s.id.file == item.id.file) {
                return Err("Duplicate selection");
            }
            items.push(item);
        }
        Ok(Cut {
            source: source.to_owned(),
            items,
            parents: parent.ids,
        })
    }

    struct Route<'a> {
        from: &'a Path,
        to: &'a Path,
        source_ids: &'a [FileId],
        target_ids: Option<&'a [FileId]>,
    }
    fn relocate(
        scope: &Scope,
        route: Route<'_>,
        items: &[Item],
        commit: impl FnOnce() -> Result<(), &'static str>,
        after_first: impl FnOnce(),
    ) -> Result<(Folder, Vec<(PathBuf, PathBuf)>), &'static str> {
        let Route {
            from,
            to,
            source_ids,
            target_ids,
        } = route;
        let parent = pin(scope, from).ok_or("Source changed")?;
        if parent.ids != source_ids {
            return Err("Source changed");
        }
        let dest = pin(scope, to).ok_or("Folder changed")?;
        if target_ids.is_some_and(|expected| expected != dest.ids)
            || dest.ids.first() != parent.ids.first()
        {
            return Err("Folder changed");
        }
        if parent.ids.last() == dest.ids.last() {
            return Err("Choose another folder");
        }
        let mut moves = Vec::with_capacity(items.len());
        let mut remaining = transfer::LIMIT - items.len();
        for item in items {
            if item.directory && dest.ids.contains(&item.id.file) {
                return Err("Choose outside selection");
            }
            let (file, current) =
                open_item(scope, &parent, &from.join(&item.leaf), true, &mut remaining)?;
            if current.id != item.id || current.directory != item.directory {
                return Err("Source changed");
            }
            let target = dest.path.join(&item.leaf);
            match target.symlink_metadata() {
                Ok(_) => return Err("Name exists"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => return Err("Folder changed"),
            }
            moves.push((file, parent.path.join(&item.leaf), target));
        }
        // One cancellation point for the entire set. Keep all handles alive
        // through final path checks and reverse compensation on any failure.
        commit()?;
        let intent = scope
            .journal
            .then(|| recovery::Intent::prepare(scope, from, to, &parent.ids, &dest.ids, items))
            .transpose()?;
        let mut first = Some(after_first);
        let result = transfer::relocate_batch(
            &moves,
            || {
                moves
                    .iter()
                    .all(|(file, _, path)| matches_path(file.as_raw_handle() as isize, path))
            },
            |file, path| {
                move_exclusive(file.as_raw_handle() as isize, path)?;
                if let Some(probe) = first.take() {
                    probe();
                }
                Ok(())
            },
        );
        if let Some(intent) = intent {
            if !matches!(result, Err(MoveFailure::Split)) {
                intent.retire()?;
            }
        }
        result.map_err(|e| match e {
            MoveFailure::Split => SPLIT,
            MoveFailure::Reverted("Copy changed") => "Source changed",
            MoveFailure::Reverted(reason) => reason,
        })?;
        Ok((
            dest,
            moves.into_iter().map(|(_, old, new)| (old, new)).collect(),
        ))
    }

    pub(in crate::rename) fn paste(
        scope: &Scope,
        cut: Cut,
        folder: &Path,
        commit: impl FnOnce() -> Result<(), &'static str>,
        after_first: impl FnOnce(),
    ) -> Result<Movement, &'static str> {
        cut.check_destination(folder)?;
        let route = Route {
            from: &cut.source,
            to: folder,
            source_ids: &cut.parents,
            target_ids: None,
        };
        let (dest, _) = relocate(scope, route, &cut.items, commit, after_first)?;
        Ok(Movement {
            cut,
            target: folder.to_owned(),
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
        history.replay_move(direction, folder, |from, to, items, src, dst| {
            let route = Route {
                from,
                to,
                source_ids: src,
                target_ids: Some(dst),
            };
            let (_, paths) = relocate(scope, route, items, commit, || {})?;
            Ok(Replayed::Move {
                paths,
                selected: items.iter().map(|item| to.join(&item.leaf)).collect(),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn movement() -> Movement {
        let cut = Cut {
            source: "A".into(),
            items: vec![Item {
                leaf: "item".into(),
                directory: false,
                id: Identity {
                    file: FileId::default(),
                    created: 9,
                },
            }],
            parents: vec![FileId::default()],
        };
        Movement {
            cut,
            target: "B".into(),
            parents: vec![FileId::default(); 2],
        }
    }
    #[test]
    fn folder_selection_refuses_descendants_and_preserves_all_leaf_names() {
        let mut record = movement();
        assert!(record.cut.single_file());
        record.cut.items.push(Item {
            leaf: "Pack".into(),
            directory: true,
            id: record.cut.items[0].id,
        });
        assert!(!record.cut.single_file());
        assert_eq!(
            record.selected(),
            vec![PathBuf::from("B/item"), PathBuf::from("B/Pack")]
        );
        for path in ["A/Pack", "A/Pack/sub"] {
            assert!(record.cut.check_destination(Path::new(path)).is_err());
        }
        assert!(record.cut.check_destination(Path::new("A/Pack2")).is_ok());
    }
    #[test]
    fn failed_compensation_invalidates_both_history_stacks() {
        let mut journal = Journal::<usize>::default();
        journal.paste(1);
        journal.push(Edit::Move(movement()));
        journal
            .replay_move(Direction::Undo, Path::new("B"), |_, _, _, _, _| Ok(()))
            .unwrap();
        assert_eq!(
            journal.replay_move::<()>(Direction::Redo, Path::new("B"), |_, _, _, _, _| Err(SPLIT)),
            Err(SPLIT)
        );
        assert!(journal.done.is_empty() && journal.undone.is_empty());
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
                    assert_eq!(from, Path::new(if undo { "B" } else { "A" }));
                    assert_eq!(to, Path::new(if undo { "A" } else { "B" }));
                    assert_eq!((src.len(), dst.len()), if undo { (2, 1) } else { (1, 2) });
                    assert_eq!(id[0].id.created, 9);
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
