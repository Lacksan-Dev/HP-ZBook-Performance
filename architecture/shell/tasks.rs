// Keep tasks in discovery order, independent of EnumWindows' changing Z order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
}
impl Task {
    pub fn same(&self, other: &Self) -> bool {
        self.hwnd == other.hwnd && self.pid == other.pid
    }
    pub fn label(&self, slot: usize) -> String {
        let mut title: String = self.title.chars().take(19).collect();
        if self.title.chars().nth(19).is_some() {
            title.push('…');
        }
        format!("{}  {}", slot + 1, title)
    }
}
pub const SLOTS: usize = 4;

pub fn reconcile(old: &[Task], mut fresh: Vec<Task>) -> Vec<Task> {
    // Stable sort keeps newly discovered windows in enumeration order.
    fresh.sort_by_key(|t| old.iter().position(|s| s.same(t)).unwrap_or(old.len()));
    fresh
}
// Keep the global switcher intact. Filtering before the slot limit lets local
// windows beyond the first four global entries reach the taskbar.
pub fn bar(all: &[Task], mut local: impl FnMut(isize) -> bool) -> Vec<Task> {
    all.iter()
        .filter(|t| local(t.hwnd))
        .take(SLOTS)
        .cloned()
        .collect()
}

pub fn selection(old: &[Task], index: usize, next: &[Task]) -> Option<usize> {
    let selected = old.get(index)?;
    next.iter().position(|t| t.same(selected))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn task(hwnd: isize, pid: u32, title: &str) -> Task {
        Task {
            hwnd,
            pid,
            title: title.into(),
        }
    }
    #[test]
    fn focus_changes_and_renames_preserve_slots() {
        let a = task(1, 11, "A");
        let b = task(2, 12, "B");
        let c = task(3, 13, "C");
        let old = vec![a.clone(), b.clone()];
        let now = task(2, 12, "東京");
        let next = reconcile(&old, vec![c.clone(), now.clone(), a.clone()]);
        assert_eq!(next, vec![a, now, c]);
        assert_eq!(selection(&old, 1, &next), Some(1));
    }
    #[test]
    fn reused_handles_and_duplicate_titles_are_distinct() {
        let old = vec![task(1, 1, "A"), task(2, 2, "A")];
        let next = reconcile(&old, vec![task(1, 3, "A"), old[1].clone()]);
        assert_eq!(selection(&old, 0, &next), None);
        assert_eq!(selection(&old, 1, &next), Some(0));
        assert_eq!(selection(&old, usize::MAX, &next), None);
        assert!(reconcile(&old, vec![]).is_empty());
    }
    #[test]
    fn overflow_keeps_full_titles() {
        let all: Vec<_> = (1..=8)
            .map(|i| task(i, 7, "東京🍚東京🍚東京🍚東京🍚東京🍚東京🍚東京🍚"))
            .collect();
        assert_eq!(reconcile(&all, all.iter().rev().cloned().collect()), all);
        assert!(all[0].label(0).ends_with('…'));
        assert_eq!(all[0].title.chars().count(), 21);
    }

    #[test]
    fn monitor_filter_precedes_overflow_and_keeps_global_order() {
        let all: Vec<_> = (1..=10).map(|h| task(h, 42, "same")).collect();
        let left = bar(&all, |h| h <= 5);
        let right = bar(&all, |h| h > 5);
        assert_eq!(left, all[..4]);
        assert_eq!(right, all[5..9]);
        assert_eq!(bar(&all, |_| true), left);
        assert!(bar(&all, |_| false).is_empty());
        assert_eq!(all.len(), 10);
    }
    #[test]
    fn crossing_monitors_recomputes_slots_without_reordering_switcher() {
        let all: Vec<_> = (1..=7).map(|h| task(h, 9, "test")).collect();
        let next = reconcile(&all, all.iter().rev().cloned().collect());
        let moved = bar(&next, |h| h != 1);
        assert_eq!(moved, all[1..5]);
        assert_eq!(bar(&next, |h| h == 1), all[..1]);
        assert_eq!(selection(&all, 0, &next), Some(0));
    }
}
