// Folder history is per-window and memory-only. Listing a destination must
// succeed before a visit can move the cursor or truncate the forward branch.
use std::{
    io,
    path::{Path, PathBuf},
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
    selection: Option<PathBuf>,
}
#[derive(Clone)]
pub struct History {
    visits: Vec<Visit>,
    cursor: usize,
}
const LIMIT: usize = 64;
impl History {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            visits: vec![Visit {
                folder,
                selection: None,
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
    pub fn remember(&mut self, selection: Option<&PathBuf>) {
        self.visits[self.cursor].selection = selection.cloned();
    }
    pub fn selection(&self, entries: &[PathBuf]) -> Option<usize> {
        let path = self.visits[self.cursor].selection.as_ref()?;
        entries.iter().position(|entry| entry == path)
    }
    pub fn navigate(
        &mut self,
        action: Action,
        mut list: impl FnMut(&Path) -> io::Result<Vec<PathBuf>>,
    ) -> io::Result<Option<Vec<PathBuf>>> {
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
                selection,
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
