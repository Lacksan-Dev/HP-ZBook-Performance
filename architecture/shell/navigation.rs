// Folder history is per-window and memory-only. Listing a destination must
// succeed before a visit can move the cursor or truncate the forward branch.
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

pub enum Action {
    Back,
    Forward,
    Up,
    Open(PathBuf),
}
#[derive(Clone)]
struct Visit {
    folder: PathBuf,
    selection: Arc<[PathBuf]>,
}
#[derive(Clone)]
pub struct History {
    visits: Vec<Visit>,
    cursor: usize,
}
const LIMIT: usize = 64;

pub fn rebase(path: &mut PathBuf, old: &Path, new: &Path) {
    if let Ok(rest) = path.strip_prefix(old) {
        *path = if rest.as_os_str().is_empty() {
            new.to_owned()
        } else {
            new.join(rest)
        };
    }
}
impl History {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            visits: vec![Visit {
                folder,
                selection: Arc::default(),
            }],
            cursor: 0,
        }
    }
    pub fn current(&self) -> &Path {
        &self.visits[self.cursor].folder
    }
    pub fn can_back(&self) -> bool {
        self.cursor > 0
    }
    pub fn can_forward(&self) -> bool {
        self.cursor + 1 < self.visits.len()
    }
    pub fn renamed(&mut self, old: &Path, new: &Path) {
        for visit in &mut self.visits {
            rebase(&mut visit.folder, old, new);
            if visit.selection.iter().any(|p| p.starts_with(old)) {
                for path in Arc::make_mut(&mut visit.selection) {
                    rebase(path, old, new);
                }
            }
        }
    }
    pub fn remember_paths(&mut self, selection: Vec<PathBuf>) {
        self.visits[self.cursor].selection = selection.into();
    }
    pub fn remember(&mut self, selection: Option<&PathBuf>) {
        self.visits[self.cursor].selection = selection.into_iter().cloned().collect();
    }

    // Keep the focused path first. Worker requests share immutable selections.
    pub fn remember_rows(&mut self, entries: &[PathBuf], rows: &[usize]) {
        self.visits[self.cursor].selection = rows
            .iter()
            .filter_map(|&i| entries.get(i))
            .cloned()
            .collect();
    }

    pub fn selected_rows(&self, entries: &[PathBuf]) -> Vec<usize> {
        let saved = &self.visits[self.cursor].selection;
        match saved.len() {
            0 => Vec::new(),
            1 => entries
                .iter()
                .position(|p| p == &saved[0])
                .into_iter()
                .collect(),
            _ => {
                let wanted: HashSet<_> = saved.iter().collect();
                let mut rows = Vec::with_capacity(saved.len().min(entries.len()));
                for (i, path) in entries.iter().enumerate() {
                    if wanted.contains(path) {
                        rows.push(i);
                        if path == &saved[0] {
                            let last = rows.len() - 1;
                            rows.swap(0, last);
                        }
                    }
                }
                rows
            }
        }
    }
    #[cfg(test)]
    pub fn selection(&self, entries: &[PathBuf]) -> Option<usize> {
        self.selected_rows(entries).first().copied()
    }
    pub fn navigate<T>(
        &mut self,
        action: Action,
        mut list: impl FnMut(&Path) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let (target, selection) = match action {
            Action::Back | Action::Forward => {
                let mut i = self.cursor;
                let mut error = None;
                loop {
                    let next = match action {
                        Action::Back => i.checked_sub(1),
                        _ => (i + 1 < self.visits.len()).then_some(i + 1),
                    };
                    let Some(next) = next else {
                        return error.map_or(Ok(None), Err);
                    };
                    i = next;
                    match list(&self.visits[i].folder) {
                        Ok(entries) => {
                            self.cursor = i;
                            return Ok(Some(entries));
                        }
                        Err(e) => error = Some(e),
                    }
                }
            }
            Action::Up => {
                let Some(parent) = self
                    .current()
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                else {
                    return Ok(None);
                };
                (parent.to_owned(), Some(self.current().to_owned()))
            }
            Action::Open(path) => (path, None),
        };
        let entries = list(&target)?;
        if target != self.current() {
            self.visits.truncate(self.cursor + 1);
            self.visits.push(Visit {
                folder: target,
                selection: selection.into_iter().collect(),
            });
            if self.visits.len() > LIMIT {
                self.visits.remove(0);
            }
            self.cursor = self.visits.len() - 1;
        }
        Ok(Some(entries))
    }
}
#[cfg(test)]
mod tests {
    use super::{Action::*, *};
    fn ok(_: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec![])
    }
    fn unavailable(_: &Path) -> io::Result<Vec<PathBuf>> {
        Err(io::ErrorKind::NotFound.into())
    }
    #[test]
    fn selection_tracks_exact_paths_across_history_and_live_reordering() {
        let mut h = History::new("desk".into());
        let original = ["user/a".into(), "shared/b".into(), "user/c".into()];
        h.remember_rows(&original, &[2, 0, 99]);
        h.navigate(Open("other".into()), ok).unwrap();
        assert!(h.selected_rows(&original).is_empty());
        h.remember_rows(&original, &[1]);
        h.navigate(Back, ok).unwrap();
        assert_eq!(h.selected_rows(&original), [2, 0]);
        let next = ["shared/a".into(), "user/c".into(), "user/a".into()];
        assert_eq!(h.selected_rows(&next), [1, 2]);
        assert_eq!(h.selected_rows(&next[2..]), [0]);
        h.remember_rows(&next, &[]);
        h.navigate(Forward, ok).unwrap();
        assert_eq!(h.selected_rows(&original), [1]);
        h.navigate(Back, ok).unwrap();
        assert!(h.selected_rows(&original).is_empty());
    }
    #[test]
    fn rename_rebases_forward_visits_and_selection_by_component() {
        let mut h = History::new("root".into());
        let paths = ["root/a".into(), "root/ab".into()];
        h.remember_rows(&paths, &[0, 1]);
        h.navigate(Open("root/a/child".into()), ok).unwrap();
        h.navigate(Back, ok).unwrap();
        let snapshot = h.clone();
        h.renamed(Path::new("root/a"), Path::new("root/z"));
        assert_eq!(
            h.selected_rows(&["root/ab".into(), "root/z".into()]),
            [1, 0]
        );
        assert_eq!(snapshot.selected_rows(&paths), [0, 1]);
        h.navigate(Forward, ok).unwrap();
        assert_eq!(h.current(), Path::new("root/z/child"));
    }
    #[test]
    fn rollback_and_branch() {
        let mut h = History::new("a".into());
        h.navigate(Open("b".into()), ok).unwrap();
        h.navigate(Back, ok).unwrap();
        assert!(h.navigate(Forward, unavailable).is_err());
        assert!(h.navigate(Open("missing".into()), unavailable).is_err());
        assert_eq!(h.current(), Path::new("a"));
        h.navigate(Open("a".into()), ok).unwrap();
        assert!(h.can_forward() && !h.can_back());
        h.navigate(Open("c".into()), ok).unwrap();
        assert!(!h.can_forward());
        assert!(h.navigate(Forward, ok).unwrap().is_none());
    }
    #[test]
    fn stale_intermediate_and_boundaries() {
        let mut h = History::new("a".into());
        for p in ["b", "c"] {
            h.navigate(Open(p.into()), ok).unwrap();
        }
        let skip = |p: &Path| {
            if p == Path::new("b") {
                unavailable(p)
            } else {
                ok(p)
            }
        };
        h.navigate(Back, skip).unwrap();
        assert_eq!(h.current(), Path::new("a"));
        assert!(h.navigate(Back, ok).unwrap().is_none());
        h.navigate(Forward, skip).unwrap();
        assert_eq!(h.current(), Path::new("c"));
    }
    #[test]
    fn selection_uses_identity_after_reorder() {
        let mut h = History::new("root".into());
        let child = PathBuf::from("root/東京");
        h.remember(Some(&child));
        h.navigate(Open(child.clone()), ok).unwrap();
        h.navigate(Back, ok).unwrap();
        assert_eq!(h.selection(&["root/a".into(), child.clone()]), Some(1));
        assert_eq!(h.selection(&["root/a".into()]), None);
        h.navigate(Forward, ok).unwrap();
        h.navigate(Up, ok).unwrap();
        assert_eq!(h.selection(&[child]), Some(0));
    }
    #[test]
    fn bounded() {
        let mut h = History::new("0".into());
        for i in 1..100 {
            h.navigate(Open(i.to_string().into()), ok).unwrap();
        }
        assert_eq!(h.visits.len(), LIMIT);
        while h.can_back() {
            h.navigate(Back, ok).unwrap();
        }
        assert_eq!(h.current(), Path::new("36"));
    }
}
